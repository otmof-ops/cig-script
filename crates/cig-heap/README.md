# cig-heap

The heap of cig's static builds: mimalloc, with its first megabytes in small
pages.

A release of cig for Linux is a static binary on musl. musl's allocator makes
a script that allocates much take 2 to 5 times as long as the same code on
glibc, and a third of the time `cig-cherry` took to compile went to it. A
binary takes this heap with one line at the root of its `main.rs`:

```rust
cig_heap::take!();
```

- **The allocator** asks mimalloc the ordinary way for the alignments every
  block has by itself, and the aligned way for the others
  ([decision 0006](../../docs/decisions/0006-mimalloc-asked-the-ordinary-way.md)).
- **The head of the heap is in 4 KiB pages.** Left alone, mimalloc reserves a
  gigabyte at the first allocation and asks for all of it in pages of 2 MiB,
  and a short program zeroes several of those for a few hundred kilobytes.
  Before `main` this maps that gigabyte itself, its first 8 MiB in small
  pages and the rest in large ones, and hands it to mimalloc. What a long run
  gains from large pages it keeps.

On any target but musl the line is nothing: the C library's allocator stays.
