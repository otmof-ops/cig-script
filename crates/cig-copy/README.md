# cig-copy

`memcpy` and `memmove` for cig's static build on x86_64, and `memcmp` and
`bcmp` for its static builds on every processor.

A release of cig for Linux is a static binary on musl. musl's `memcpy` for
x86_64 is the string instruction (`rep movsq`), which costs tens of cycles
to start however little it copies, and cig copies little, often: a 24-byte
value, a short string, a handful of arguments. These routines have no
start-up cost:

- a size up to 128 bytes is copied with loads that overlap, every one made
  before the first store, so one piece of code serves both functions;
- a larger size goes 64 bytes at a time, with the far end loaded first;
- from 2048 bytes a forward copy uses `rep movsb` where the processor says
  that is fast (ERMS), unless the source lies less than 64 bytes above the
  destination: there it goes byte by byte, thirty times as slow as the loop.

Nothing needs more than SSE2, which every x86_64 has.

musl's `memcmp` is one loop over single bytes for all processors, and every
`==` and `<` on two texts ends in it. The one here reads words: sixteen bytes a
turn, and at the end two words that end where the texts do and may lie over what
was read before. Only texts under four bytes are read one byte at a time, and
nothing past the end is read. The first bytes come first, since that is where
most texts that differ do so.

The root crate's build script passes `--wrap=memcpy` and `--wrap=memmove`
to the linker for the `cig` binary on x86_64 musl, so every reference in
the program, in its allocator and in the C library goes to
`__wrap_memcpy` and `__wrap_memmove` here, which `cig_copy::take!()` at the
root of `main.rs` names. A build where they are missing does not link.
`memcmp` and `bcmp` go the same way in every musl build, by
`cig_copy::take_compare!()`.
`cig-cherry`, the compiler `cig` starts, is built the same way. Every other target keeps its C library's routines, and on
those this crate is only its tests.

The tests copy every size from 0 to 400 bytes and sizes around each
threshold up to 300,001, at every alignment of source and destination
within 16, and move inside one buffer in both directions at every distance
from 1 to 150 and around the size itself, each way of a large forward copy
forced in turn. `memcmp` and `bcmp` are held to a walk over single bytes: every
size to 100 with each byte in turn one more, one less, the least and the most
there is, pairs of differences that point opposite ways, and every alignment of
the two.
