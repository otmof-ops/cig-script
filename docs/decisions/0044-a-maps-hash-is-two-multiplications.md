<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0044: A map's hash is two multiplications, and SipHash where that isn't enough

**Status:** accepted and built, 2026-12-30 (#388). Points 5 and 6 since 2026-12-31.

- Related: [0025](0025-a-removal-from-a-map-leaves-a-gap.md) (the table of a large map; its section 4 kept SipHash until something cheaper was shown to be safe).

## Context

A map past a row's size finds a key by its hash. The hash was the library's SipHash, with a secret for each map. The secret is needed: a map's keys can come from outside (`json.parse`), and whoever knows the hash can choose keys that all walk one run of buckets. A map of a hundred thousand such keys takes minutes to fill.

What a script does with words is mostly this hash. Of a lookup `m[word]` in a map of a thousand words, 44% of the time was SipHash's. Other engines keep a text's hash with the text, or have every text once. cig does neither, so it pays for the hash at each lookup.

## The decision

1. **Two words of the key are multiplied, with the secret in both factors, and the two halves of the product are folded into one word.** That's the idea of wyhash, by which Go's maps go, too. A key of up to 16 bytes takes two such steps, and a longer one takes another for each 16 bytes more. No code of anybody's is in it.
2. **The secret is two numbers of 64 bits that each thread draws at random,** from the library's own source for that. It has to be in both factors. A key that makes one of them zero makes the product zero whatever the other one says, and with a known number in there anybody could write such keys by the thousand.
3. **A table that sees its keys pile up goes over to SipHash.** An index is at most half full. In one of four billion keys whose hashes are chance, the longest run is some 115 buckets. So when a new key's bucket lies more than 256 from its start, the hash has failed, for whatever reason. The table then hashes all its keys again with SipHash, under a secret of its own, and stays with that. So the worst that a set of chosen keys can bring about is what they could before, and one more pass over the keys.
4. **Nothing that a script can see depends on the hash.** A map goes in the order its keys were put in. So nobody can learn the secret from the order in which a map is walked, as they could elsewhere.
5. **A key of 4 to 16 bytes is two words from the hash to the comparison.** It was read for its hash, and once more, by its length, its last byte and its halves, when an entry was held to it. Now the two words are read once and do for both. Keys of that length are nearly all that scripts have.
6. **One look comes first, and it calls nobody.** Three of four keys lie in the bucket where their search begins. And where a key isn't in the map, that bucket is free in half of the cases or more, since an index is never more than half full. So one look says *here*, or *nowhere*, or *further on*. Only for the last one is the walk entered, a function of its own, and it is given the hash. What machine code asks (`Helpers::at_key`) ends with that look, so it saves no register for most keys. A key that a write puts in is looked at once, and then walked for once, by the place that puts it there.

## What it gives

One operation in machine code, in nanoseconds (the best of three starts, both builds as they ship):

| in a map of a thousand words | before | now | |
|---|---:|---:|---:|
| `m[word]` | 23 | 17 | 0.74 |
| `m.has(word)` | 47 | 30 | 0.62 |
| `m[word] = m.get(word, 0) + 1` | 78 | 52 | 0.67 |

Points 5 and 6, before and with them, in compiled programs whose loops do one thing with a map of 1,500 to 20,000 words (both builds as they ship; ratios of instructions and of cycles, 31 December 2026):

| | instructions | cycles |
|---|---:|---:|
| `m[word] += 1` | 0.89 | 0.94 |
| `m.inc(word)` | 0.75 | 0.81 |
| `m[word]` | 0.88 | 0.91 |
| `m.get(word, 0)` | 0.90 | 0.94 |
| `m.has(word)`, and it isn't there | 0.92 | 0.89 |
| `m[word] = n`, a new key each time | 1.07 | 1.1 |

The last one pays for the look that the others gain by: a new key is looked at, and then put in by another function.

On the interpreter alone, each build in five layouts of the heap: `bench/compute`'s `maps` takes 0.91 of the cycles and its `words` 0.89, a program that builds a dictionary 0.87, and small maps with fixed keys, which have no hash, what they took.

## What holds it

- The hash's own tests: every byte of a key and its length count, zeros too; one bit of a key changes half of the hash's bits; a hundred thousand keys of each of seven kinds that scripts have (numbers, words with a number, long addresses with a number in the middle, zeros in front) spread as chance would.
- The table's tests, whose hash the test chooses, as before. And one with a secret that is known, and keys chosen for it: they pile up, the table notices at the 257th, and is sound at each step.

## Weighed and not taken

- **A look where the last key was found first.** Words come again soon, so each table kept a place to try before it hashed anything. A script that groups records took 0.99 of its cycles, and one that counts words 1.04. Out again.
- **The hash kept in the text.** A word that is looked up again and again would be hashed once. It takes eight bytes more in each text, and a word that was just cut out of a line, which is what a script counts, has never been hashed. It can still be added.
- **SipHash with fewer rounds,** or a hash by the processor's AES instructions. The first is still the larger part of a lookup, and the second isn't on every processor that cig ships for.
- **No net.** Go has none, and nobody has shown keys that collide without knowing the secret. The net costs a subtraction and a compare for each new key, and with it nobody has to believe that.

## What would change it

Chosen keys that pile up without going past the limit, or that make lookups slow without a new key put in. The limit is asked about where a key goes in, and not where one is only looked for.
