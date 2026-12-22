# The released runtimes: musl, glibc, and the age of a release

Why the cig that `cigcompile` fetches ran the bytecode VM slower than a
cig built from `main`, and how a compiled program gets native code by
default. It is research R8 of #339, and what that issue's first phase is
decided from. Unlike the other files here it studies no other language:
it measures cig against itself, on two C libraries.

## The answer

1. **On one commit the musl build is faster than the glibc build.** Over
   the 25 programs of `bench/compute`, on the VM with native code off, the
   musl build of `main` takes 0.846 of the glibc build's instructions,
   0.883 of its user cycles and 0.887 of its time.
2. **The gap #339 found is the release's age.** The released 1.25.0 takes
   1.403 times the instructions of a musl build of `main`, and 1.256
   times its time. It is as true on glibc (1.358 and 1.259).
3. **The default runtime runs no native code for the same reason.** A cig
   says in its own bytes which stages of program it runs. The 1.25.0
   asset has no such mark, which means stages `a` and `b`. A musl build of
   `main` says `abc`. The C library has nothing to do with it.
4. **So one release from `main` fixes both.** It takes 20% off the default
   runtime's time in the mean and 35% off `mandel`'s, and it gives a
   compiled program its native code, with no change to the code and no new
   dependency.

## What was measured

| label | what | C library | allocator |
|---|---|---|---|
| `musl` | `main` at `ccae360`, `x86_64-unknown-linux-musl`, release | musl, linked in | mimalloc (decision 0006) |
| `gnu` | the same tree, `x86_64-unknown-linux-gnu`, release | glibc 2.39, loaded at start | glibc's `malloc` |
| `rel` | cig 1.25.0's release asset, `cig-v1.25.0-linux-x86_64` | musl, linked in | mimalloc |
| `relgnu` | the `v1.25.0` tag built as `gnu` was | glibc 2.39 | glibc's `malloc` |

All four were built by rustc 1.99.1. The glibc build does not use
mimalloc: `Cargo.toml` takes it for musl alone. Its `memcpy`, `memmove`,
`memcmp` and `memset` are glibc's, chosen for the processor when the
program is loaded. The musl builds copy with `crates/cig-copy` and take the
other three from musl.

Each program ran as `cig run --engine vm` from a kept module, with
`CIG_NATIVE=0` and no step limit. A warming run was held to the
program's `.expect` file first (100 of 100 right). Then came nine counted runs
(`perf stat`, the least kept) and eleven timed ones (the median), the four
builds taking turns inside every round on one core.

**Read the ratios and not the milliseconds.** The machine was busy: other
builds held its other cores, and the measured core ran at about half its
usual clock. Instructions do not depend on that. Two passes agree on every
musl-over-glibc ratio to 0.001 in instructions.

The rows, the binaries' hashes and the script that makes every ratio on
this page are in [data/released-runtimes/](data/released-runtimes/).

## 1. The commit and the C library, each alone

Ratios of instructions, user cycles and time, as geometric means:

| | the 25 programs | the 18 of #339's table |
|---|---|---|
| musl over glibc, `main` | 0.846 / 0.883 / 0.887 | 0.918 / 0.926 / 0.927 |
| musl over glibc, 1.25.0 | 0.874 / 0.879 / 0.885 | 0.941 / 0.930 / 0.924 |
| **1.25.0 over `main`, musl** | **1.403 / 1.325 / 1.256** | **1.345 / 1.331 / 1.294** |
| 1.25.0 over `main`, glibc | 1.358 / 1.331 / 1.259 | 1.313 / 1.325 / 1.298 |
| the 1.25.0 asset over glibc `main` | 1.187 / 1.169 / 1.114 | 1.235 / 1.233 / 1.199 |

The last row is what #339 compared. Its table gives 1.72 against 1.46 of
Lua's time, a ratio of 1.18; here it is 1.199 on the same 18 programs. That
is 1.294 for the commits times 0.927 for the C library: the release's age
hides behind a faster C library.

A few programs, `main` on musl over `main` on glibc and then 1.25.0 over
`main` on musl:

| program | musl over glibc | 1.25.0 over `main` |
|---|---|---|
| `json` | 0.622 / 0.522 / 0.476 | 1.111 / 1.119 / 1.079 |
| `trees` | 0.874 / 0.788 / 0.813 | 1.566 / 1.441 / 1.345 |
| `mandel` | 0.999 / 0.998 / 0.994 | 1.494 / 1.545 / 1.546 |
| `fib` | 0.997 / 1.065 / 1.060 | 1.617 / 1.655 / 1.608 |
| `dispatch` | 1.003 / 1.084 / 1.056 | 1.375 / 1.242 / 1.245 |
| `hello` | 0.701 / 0.859 / 0.903 | 1.934 / 1.438 / 1.194 |

No program takes more than 1.003 times glibc's instructions on musl.

## 2. Where each part goes

Sampled by symbol, cycles in user and kernel together.

**The commits.** On the five programs with the widest gap (`fib`, `loop`,
`sieve`, `spectral`, `mandel`), 92% to 99% of what 1.25.0 takes more is
in cig's own code: its `run_fast`, `call_here` and `run_frame` against the
loops that replaced them. No routine of the C library moves by as much as
0.7% of a run, but the copy on `loop`, which has a longer start in 1.25.0.

**The C library.** Over one run of each of the 25, the musl build takes
15.7% fewer cycles than the glibc build:

| | of the glibc build's cycles |
|---|---:|
| the allocator, mimalloc against glibc's `malloc` | -13.0% |
| the kernel, mostly page faults | -4.2% |
| the loader and relocation | -0.4% |
| the VM's loops, the same machine code in both | +1.9% |
| `memcmp` and `bcmp` | +0.13% |
| `memset` | +0.04% |
| everything else | -0.1% |

`json` shows both of the large ones: 11,844 page faults on glibc against
1,391.

**Where musl is slower**, it is cycles for equal instructions. `dispatch`
takes 6.6% more: 56% of that is `memcmp`, which musl does a byte at a
time, and 37% the map lookups that call it. `fib` takes 5.6% more:
about 250,000 loads a run wait on an earlier store whose address has the
same low 12 bits, where the glibc build has under a thousand in most
runs. Which two addresses collide was not found. `spectral` takes 4% more
inside `run_fast`, for a reason not found.

## 3. What was weighed

**A release asset built from `main`: take.** It is the whole of the gap
(section 1), and it is what gives a compiled program a runtime that runs
stage `c`. Nothing new comes in with it.

**`memcmp` for short lengths on musl: adapt, later.** A routine of cig's own
beside `cig-copy` would take 3.5% off `dispatch` and 1.3% off `words`, and
0.16% off the 25 together. #309 priced it by instructions and closed it at
0.17%; in cycles the routine is dearer than its instructions say, on that one
program. It waits for the change that may remove the comparison itself: a key
compared by its pointer first ([lua.md](lua.md), entry 2). A routine copied
from glibc would bring the LGPL, and is not an option.

**Another `memcpy` or `memmove`: reject.** `cig-copy` and glibc's AVX2
routines are level over the set (0.12% apart). glibc's wins on `strbuild`
and `strings`, cig's on `regex-ish`.

**Another allocator: reject for now.** mimalloc is 3.2% of the musl build's
cycles, so no allocator can win more than that. The one that was
measured, glibc's, takes 23% to 35% of a run more on `trees`,
`regex-ish`, `csv` and `json`.

**The arena in large pages: keep.** With large pages off, the same binary
takes 1.42 times as long on `json` and `sieve`, 1.29 on `regex-ish`, and
the same time on a start.

**A glibc asset beside the musl one, for speed: reject.** It would be
slower: 1.13 times the musl asset's time in the mean, and twice on `json`.
What a dynamically linked cig can do and a static one cannot is load a shared
library. That is a question for the library work (#282), not for speed.

**A static executable that is not position-independent: not decided
here.** Measured on 12 programs, it takes 0.955 of the time, and a start
is 8% to 12% sooner. It is loaded at the same address in every run, which
gives up the randomization of the executable's place. That is a security
decision, and this study does not make it.

## 4. How a compiled program gets native code by default

`cigcompile build --stage c` asks its runtime which stages it runs and,
where that is not `c`, made a stage `b` program with a note. The
runtime it fetches is cig's own release for the target, held to a sha256
built into the compiler. So the default gets native code when the pinned
release says `c`, which needs three things:

- **a runtime that runs it.** The musl build of `main` does. The loader maps
  native code from the program's own file, and needs no shared library.
  The counts in decision 0007, a compiled program's among them, were taken
  on musl builds;
- **a release that carries it.** cig 1.25.0 was cut before the VM ran native
  code;
- **a compiler that does not hide the lack of one.** A user who asks for
  native code and cannot have it is told so with an error, and a user who
  asks for nothing gets the fastest program that can be had. That is
  cig-compile's half of #339's first phase.

## Not settled

- Which two addresses alias on `fib`, and what `spectral` and `closures`
  wait on in the musl build. The bound is the VM's 1.9% above.
- The kernel's part by symbol: the measuring system hides kernel addresses.
- The milliseconds on an idle machine.
- aarch64: everything here is x86-64.
