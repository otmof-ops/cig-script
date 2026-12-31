<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0026: A release of cig is loaded at another address each time, on every machine

- Status: accepted (Jay, 2026-12-26, in otmof-ops/cig-script#339: keep PIE)
- Date: 2026-12-26
- Issues: otmof-ops/cig-script#339

## Context

A position-independent executable (PIE) can be loaded anywhere, and the system puts it at another address each time. Whoever finds a way to make a program jump somewhere then still has to guess where anything is. A program at a fixed address gives that away.

It has a price. Each address that lies in the program's data has to be moved when it is loaded, and on x86-64 some code is a little longer. A cig built at a fixed address ran 4.5% faster on x86-64 and started 8 to 12% sooner. That was measured in the study of how cig is linked, and the choice was left open.

**cig's own releases were not of one kind.** On x86-64, on macOS, on Windows and on FreeBSD they are PIEs. On ARM Linux, 64-bit and 32-bit, they lay at a fixed address, and nobody had chosen that: Rust (1.99.1) links a static program as a PIE only for targets that say they can have one, and of cig's targets only x86-64's says so.

## The decision

**A release of cig is a PIE on every machine.** What a fixed address would gain is not taken.

For the two ARM targets `scripts/static-pie.sh` stands between rustc and the C compiler that links. The code is position-independent already, and the toolchain brings the start files of a static PIE (`rcrt1.o`, `crtbeginS.o`, `crtendS.o`), so it takes those for the others and asks the linker for a PIE. Nothing is compiled differently. `scripts/build-release.py` uses it for 64-bit ARM, and `Cross.toml` for 32-bit ARM, which is cross-built.

`scripts/check-static-pie.py` reads each Linux build's own bytes before it becomes an asset: a static PIE, with no dynamic linker, no other library, and no code that is written to when it is loaded. There is no asset without it.

A program that `cigcompile` builds carries this cig, so it is loaded at another address too.

## What it costs on ARM

GitHub's ARM machine (a Neoverse N2), one build linked both ways, by turns, whole processes:

| | fixed address, ms | PIE, ms | difference | rounds of each |
|---|---:|---:|---:|---:|
| an empty script | 1.41 | 1.57 | 0.16 ms | 700 |
| `hello` | 1.38 | 1.53 | 0.15 ms | 500 |
| `strings` | 7.35 | 7.43 | 0.08 ms | 60 |
| `fib` | 11.05 | 11.22 | 0.17 ms | 120 |
| `nbody` | 57.28 | 57.27 | none (p = 0.6) | 40 |

A start moves 13,151 addresses, which lie in 66 pages that are the process's own from then on. After it the same code runs, so the difference is a start's and does not grow with the run. It is what x86-64 pays as well. The file is 2% larger, 16.5 MB for 16.1.

## What it costs on x86-64 since the table is packed (2026-12-28, otmof-ops/cig-script#388)

The addresses that move stood in a table with 24 bytes for each of the 13,600, 325 KB that every start read in. `build.rs` asks the linker for the packed form (`-z pack-relative-relocs`), a bit for each word of data, which is 4 KB. The C library knows it, and looks at one bit after another, which the processor cannot foresee: 5% more cycles in cig than with the long table. So `cig_entry` (`src/begin.rs`), which asks for the data's pages already, goes from one set bit to the next and moves the addresses itself. A start takes 0.96 of the cycles it took and holds 0.3 MB less, and the file is 0.3 MB smaller.

On ARM the long table stays: `cig_entry` is x86-64's, and what the C library's way of reading a packed one costs there was not measured.

**Whoever has cig in it begins so.** A compiled program is a runtime with a script behind it. A release of the compiler takes cig's own release for that. A compiler that was built from its source has `cig-runtime` beside it, cig as cargo links it there, and until 2026-12-31 that one had the long table, 73 page faults more, and 0.6 million cycles more in a `hello` of 8. So the instructions are in the library now, as a macro (`cigscript::begins_at_once!`), and both binaries name them, each with the two flags in its `build.rs`.

## When to look again

When `rust-toolchain.toml` moves: once Rust links these targets as static PIEs by itself, `static-pie.sh` and `Cross.toml` go. The check stays.
