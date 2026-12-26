<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0025: A removal from a map leaves a gap

- Status: accepted
- Date: 2026-12-26
- Issue: otmof-ops/cig-script#339 (C4, the systems set, which found it), otmof-ops/cigar-script#49
- Related: [`src/shape/table.rs`](../../src/shape/table.rs), whose opening says how the table is laid out; the model test at the end of `src/shape.rs`

## Context

A map of more than 32 keys kept its entries in an `indexmap::IndexMap`, and `remove` was its `shift_remove`: every entry behind the removed one moved up, so that the keys stayed in the order they were put in. That order is the language's promise (a loop, `keys()`, `json.stringify` and printing see it, and a key that is removed and put in again comes last), and the price was a removal that cost what the map held: 666,000 instructions for the first key of 20,000, 13.9 million for the first of 400,000. `hashmap` of the systems set was some 700 times C for it and far nearer in everything else.

`IndexMap` has two removals and no third. `swap_remove` is constant and puts the last entry where the removed one was, which breaks the order. `shift_remove` keeps the order and moves the entries.

## The decision

### 1. The table past a row is cig's own

`Entries::many` is a `Table` (`src/shape/table.rs`): the entries in one block in the order they came, each a key and a value, and an index from a key's hash to its entry's place. The index is open addressing with one word a bucket: the high half of the hash beside the place. A lookup walks from the bucket the hash names to the first free one and looks at a key only where the half of the hash is the same, so a key that is not there is nearly always told from the index alone. Nothing outside `src/shape.rs` sees any of it, as before: a map is read and changed through `Entries`.

### 2. A removal leaves a gap, and gaps are closed up once

The removed entry's key is taken out where it lies (a key is one word that is never null, so an entry without one costs no room of its own), its bucket is freed, and the buckets behind it move back where their own start allows, so the index holds no marks to walk over. Nothing in the block moves. **When more than half of the block is gaps, and more than 16, the block is closed up once** and every bucket is given its entry's new place; no key is hashed for it. The removals before it pay for it: there were more of them than entries moved. A gap at the block's end is none, the block ends before it.

One removal is 1,000 to 1,200 instructions at 1,000, at 20,000 and at 400,000 keys, taken over all the removals that empty the map: the first key, the last, a key at random, and in a loop over the keys. A queue's turn, a key put in at the end and the first taken out, is 1,330 to 1,420.

### 3. A place counts the gaps

A place (`get_index_of`, `get_index`, `insert_full`) is where an entry lies in the block. An entry keeps it until the block is closed up, and the place of a gap holds nothing. In a map nothing was removed from, a place is the entry's number, as it always was. Everything that keeps a place was read for what it rests on:

- the field hints of the VM and of the tree-walker (`field_index`) compare the key at the place they kept and ask again where it differs or nothing is there; so a gap, and another key after a closing up, are a miss and never a wrong read;
- a site's shape leads only to a row (a table has no shape), and native code reads rows alone;
- `m.inc` and the VM's `getindex` use a place at once, with nothing run between the asking and the use;
- a `for` over a map walks a copy of its keys, taken when the loop starts, and keeps no place;
- `json.parse` reads the object before it by count, and that object is one the parser made and never removed from. Where it were not, the key is compared, and a miss costs a string that is not shared.

### 4. The hash stays

`IndexMap`'s default here was `std`'s `RandomState`: SipHash 1-3 with keys drawn at random for the process, and each map with keys of its own. The table uses the same. A map's keys can come from outside (`json.parse`), and a hash without a secret lets whoever writes the data choose keys that all walk one run of buckets. Measured, the hash of a short key is 157 instructions of the about 1,300 a turn of `m["k${i}"] = i` takes, and the old table's own part of the turn was 234 where the new one's is 172 (both from the processor's trace of a fill of 20,000 keys). Nothing cheaper was measured as safe, so nothing replaced it.

### 5. What it costs elsewhere: no instructions, and memory both ways

The index is at most half full, so that a walk is short without a compare of sixteen buckets at once: a key that is there is found after a bucket and a half at the fullest, one that is not after two and a half. A free bucket is a word of zeros, so a new index is memory the system hands out zeroed.

Counted in user instructions on release builds, base against this (medians of five runs): `maps` -2.2%, `words` -0.8%, `json` -0.1%, `csv` -0.1%; a map filled, read, walked, copied and printed, of 100 keys -0.1%, of 10,000 -1.9%, of 1,000,000 -2.9%; the fill alone of 1,000 keys -0.5%, of 20,000 -1.7%, of 400,000 -2.1%.

**A new index is written to before it is read.** Its memory is handed out zeroed, a page at its first touch, and a walk reads a bucket before anything is put there. A page that is read first is made twice: once as the page of zeros everybody shares, and again as its own at the first write. The first version had that, and instructions did not show it: filling a map of 50,000 keys took 2,188 page faults where 1,694 do now, 500 of them the index's. On an Intel laptop that is some 2% of its cycles. On a virtual machine a page fault costs several times as much, and cig-compile's speed gate read `maps` as 11 to 12% slower there (otmof-ops/cig-compile#174). A test counts the pages now.

**Memory is less at some counts and more at others.** An entry is 32 bytes where `IndexMap`'s was 40 (it kept the hash), and a bucket is 8 bytes at up to half full where its was 9 at up to seven eighths: 48 to 64 bytes an entry against 50 to 61. The two indexes double at different counts, this one at each power of two and the old one at seven eighths of it, and an index that doubles is there twice for a moment, the old one beside the new. So the peak of a map being filled is lower where the old table had just doubled and this one has not, and higher just past a power of two:

| keys | what is done | peak before | peak after | |
|---|---|---|---|---|
| 1,000,000 | filled | 95.0 MB | 81.4 MB | -14% |
| 1,000,000 | filled, read, walked, copied, printed | 194.5 MB | 174.8 MB | -10% |
| 600,000 | filled | 56.9 MB | 63.1 MB | +11% |
| 600,000 | filled, read, walked, copied, printed | 116.4 MB | 124.1 MB | +7% |

At 600,000 the index has four buckets an entry (16.8 MB) where `IndexMap`'s had under two (9.4 MB), and the peak is the doubling at 524,288 entries. How full the index may get is one line of the table, and nothing outside it sees a change of it.

**An index or a block with room for four times what it holds is made anew smaller** at the removal that finds it so, whether or not that removal left a gap; `IndexMap` gave nothing back until the map was cleared.

## Weighed and not taken

- **A linked list through the entries.** Each entry keeps the place of the one before and the one after, a removed entry's room goes on a list of free ones, and the order is the links'. A removal is constant with nothing to close up. Against it: two links are 8 bytes more on each of every map's entries, where this table is 8 bytes less than before; an insert writes three links more, on the path where nothing may get dearer; and a walk follows links instead of the block, so that after some removals and inserts the order a loop reads in is no longer the order of memory. A place would stop rising with the order of the entries, and a new key would take a removed key's place.
- **`IndexMap` with a mark for removed entries.** The entry stays and its value says "removed". `IndexMap` cannot take a key out of its index without moving entries or changing their order, so the marked key is still found: every read tests the mark, and the key put in again either comes back at its old place, which breaks the order, or is taken out for good first, which is the move this was to save. A mark is also a value the rest of cig would have to know, or a value with a word more. And the entry stays 40 bytes.

## What holds it

- The model test of `src/shape.rs`: an `Entries` and an `IndexMap` go through the same random histories and read alike after every step, every way a map is read. It now takes keys out in runs (from the front, from the end, anywhere), closes the gaps up at any step, holds places to "rising, and the entry's number where there is no gap", and asks the table after every step whether its index is sound.
- The table's own tests (`src/shape/table.rs`), with a hash the test chooses: every key one hash, seven hashes side by side, hashes that start at the index's last buckets, hashes that differ and start at one bucket. The limits of closing up, a queue's block, room given back, a copy.
- Eleven faults planted one at a time, each caught by a test: a gap counted by `len`, a walk that shows one, a walk whose length counts them, a place kept across a closing up, a key put in again at an old place, the index not made anew (growing, and closing up), a hash compared by its part alone, a freed bucket with nothing moved back, gaps never closed, room never given back.

## What would change it

- **Memory just past a power of two that matters to somebody.** Then the index is let get fuller (three quarters full, a key that is not there is found after eight buckets and a half at the fullest where it is two and a half now), or it grows where it lies and is never there twice.
- **A map that is walked far more than it is changed, with many gaps in it.** A walk passes over up to as many gaps as entries. Then the limit for closing up goes down.
- **A hash measured as safe against chosen keys and cheaper than SipHash 1-3.** The hash is the table's one type parameter.
- **A need for a place that survives a closing up.** Nothing has one today; whoever gets one has to be told when the block is closed up.
