<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0046: A list is sorted by what its keys begin with

**Status:** accepted and built, 2026-12-30 (#388).

## Context

`sort` and `sort_by` go by the order of all values: null, truth values, numbers, texts, lists, maps. Until 1.26.0 lists and maps went by how they print, and since then they go item by item. That's right, and it made each comparison a step longer: a sort of 60,000 whole numbers took 1.13 times what it took.

But the comparison was the slow way before that as well. To compare two values means to look at both kinds, follow two pointers and compare two texts. For each item of a list of ten thousand that's done some thirteen times. And nearly all pairs differ in their first bytes.

## The decision

1. **Each key becomes a number that goes where the key goes, and the numbers are sorted.** A whole number is its own, with the sign turned round. A float is its bits, with negative ones turned round, minus zero as zero, and a NaN behind all others. A text is eleven bytes, and a twelfth that says how long the rest is. If all of the texts begin with the same eight bytes or more, the key starts behind those. That's 96 bits, and the key's place in the list makes them 128.
2. **The values are asked only where two numbers are equal and don't say it all.** That's two texts of more than eleven bytes that begin alike. If no key is such a text, the numbers are sorted as numbers, with no comparison of ours at all.
3. **A key of several parts goes part by part.** All are sorted by the first part's numbers, then each run of equal ones by the second part's, and so on. `people.sort_by(pack(p) => [p.city, -p.age])` sorts by eight cities, and then eight times by age. Nobody compares two people.
4. **Only where the keys are of one kind:** whole numbers, numbers, texts, or lists that are as long as one another with parts of one kind each. Whole numbers and floats together are one kind if each whole number is a float too, so up to 2^53. All other keys are sorted by comparing them, as before. So are a few: fewer than four numbers in a list of nothing else, or fewer than eight of anything else. (Of names, six cost the same both ways, and ten 0.8 of the instructions. Of lists with two parts, six cost 1.1 and eight 0.95.)
5. **Equal keys stay as they stand,** since the place is in the number.
6. **A list of whole numbers needs no places, and one of floats doesn't either.** Two equal ones are the same, so the numbers alone are sorted, and each is turned back into its value. A float that isn't what its number says is a NaN or a minus zero, and a list with one of those keeps the places.
7. **The numbers of up to 24 keys lie on the stack.** Most lists that a script sorts are short, and a block of memory for them would cost as much as the rest of the sort.

## What it gives

Both builds as they ship, on the interpreter alone, the middle of five layouts of the code:

| what is sorted | instructions | cycles |
|---|---:|---:|
| 10,000 whole numbers | 0.36 | **0.24** |
| 10,000 floats | 0.38 | **0.24** |
| 10,000 names | 0.34 | **0.23** |
| 10,000 names that all begin with the same seventeen letters | 0.43 | **0.28** |
| 10,000 records by two keys, `[-p.age, p.name]` | 0.41 | **0.40** |
| 10,000 records by one, `p.age` | 0.84 | **0.90** |
| 10,000 whole numbers that are in order already | 0.61 | 0.97 |
| 10,000 values of five kinds | 0.97 | 0.90 |

By one key most of the time goes into the function that says the key, once for each record. And the same for short lists, with the loop around them:

| items | whole numbers | floats | names | records of two keys |
|---:|---:|---:|---:|---:|
| 20 | 0.58 | 0.47 | 0.56 | 0.51 |
| 10 | 0.69 | 0.63 | 0.86 | 0.87 |
| 4 | 0.86 | 0.85 | 0.99 | 1.05 |

Two and three items cost what they did, within a few percent.

## What holds it

- Sixteen families of keys, 42 lengths each, against a stable sort that compares: whole numbers at both ends of their range, floats with NaNs of both signs and both zeros, texts with a zero byte, with characters of one to four bytes and with the same beginnings, and lists of one to three such parts. Each result is held to the bit, so that a minus zero or a NaN's sign can't change its place unseen.
- That the thirteen families of one kind really go by their numbers, and the other three don't. That lists of whole numbers or floats go without places, and not with a NaN, a minus zero or a text among them, wherever it stands.
- For 300 values of each kind, all pairs: a key never says anything else than the values do.

## Weighed and not taken

- **A sort by digits (radix).** It's faster for long lists of numbers and slower for short ones, and no key of a text or of two parts fits it.
- **The hash of a text or its number in the order kept with it.** Each text would be eight bytes longer for something that most are never asked.
