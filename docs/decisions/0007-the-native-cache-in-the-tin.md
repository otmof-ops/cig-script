<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0007: The native cache in the tin

- Status: accepted
- Date: 2026-12-04
- Issues: otmof-ops/cig-script#279 (decision (f)), otmof-ops/cig-script#256

## Context

cig-cherry compiles a script's hot code outside the run, and a later run
loads it. A compiled program already runs such code from a section of
its own file (cig-compile's decisions 0006 and 0008); a script under
`cig run` has no file of its own to carry one.

Measured on 2026-11-25:

- Outside the benchmark programs, 71 of 79 scripts finish in under 10 ms
  on the VM, with a median of 1.0 ms.
- A function takes 1.86 ms to compile at the median.
- A section of native code takes 0.84 ms a megabyte to read, hash and
  compare, all of it before the first call.
- As a compiled program `cigo --version` took 7.48 ms with no native
  code, 9.39 ms with the 30 functions the plan picks, and 22.14 ms with
  every function native.

So the cache comes before any compiler in the run, and what is loaded
has to be no more than what is used.

What the code holds, checked against it:

- The module cache finds an entry by a key that takes in the running
  executable's size and modification time, so no other executable can
  find or accept one. Its MAC is under `module.key`, a random file of
  its own, and not under the tin's master key, which would cost every
  run the keyring.
- The loader maps a section only from the file the process itself runs,
  because its contract is that the mapped bytes are not written while
  they are mapped.
- Any process of the same user can write a file in the tin, and a
  private mapping of a file still shows later writes to that file on
  pages not yet touched.

## The decision

1. **One file a module,** in a folder of its own under the tin
   (`native/`), named by a hash of the module's own hash, `cig-native`'s
   interface and the machine. Any reader that holds the module can
   compute it.
2. **The entry** is a header (its own magic, a format number, the
   machine, the versions the code depends on, the counts), one row a
   body with the body's extent and its own MAC, then a section in the
   format compiled programs carry, holding bodies only. A body has no
   relocation and calls the runtime only through the context it is
   handed, so one body's bytes stand alone
   (`crates/cig-native/src/cache.rs`).
3. **An entry is used only where the header's versions are the reader's
   own:** cig's, the lowering's version and level, the bytecode format's,
   the section's, the interface's. They are compared as plain values
   before any hash is computed, and the MACs last. The module cache's
   build key is not among them.
4. **`cig` signs.** The MACs are keyed BLAKE3 under `native.key`, 32
   random bytes in the keys directory, made and guarded as `module.key`
   is. One key never does two jobs. The compiler is handed no key and
   writes nothing in the tin.
5. **A run that has opened its kept module makes one `stat`.** Where
   there is an entry it reads it through one handle and checks every
   MAC before it offers the code to the VM. The code that was checked is
   then copied into a memory file, that file is sealed against writing,
   growing, shrinking and unsealing, and the sealed copy is mapped read
   and execute from its descriptor.
6. **What is mapped, said plainly.** #256 says cherry "writes its native
   code to a file in the tin, signs it, and maps it read-and-execute. It
   never makes anonymous executable memory." The code is written to a
   file in the tin and signed there. What a run maps is a sealed copy of
   that file's checked bytes in a memory file: a file mapping made from
   a descriptor, not `MAP_ANONYMOUS` memory; never writable, and never
   changed with `mprotect`. The tin's own file is not mapped, because
   nothing stops it being written after its MAC was checked, and the
   mapping would show the write.
7. **Checked bytes are a type.** The cache's read returns a value only
   it can make, and the code that maps a section from the cache takes
   that value and nothing else. No path in cig hands unchecked bytes to
   be mapped.
8. **A refused entry is a miss:** the run says nothing and runs the
   bytecode, on the machine it would have used with no entry. With
   raised rights no entry is looked for.
9. **In this version an entry is loaded whole,** when the run's first
   frame asks for its native code. The format is a body at a time, so
   that loading one at its function's first call changes the runtime and
   nothing on disk.
10. **`cig tin gc` removes** an entry whose module is no longer kept (it
    reads each kept module's hash once), one unread for 30 days, and one
    whose header is not this cig's. An entry a run is using is safe from
    it, because the run maps its own copy.
11. **An entry is stored** by a private temporary file and a rename. Two
    `cig cherry warm` of one module write the same bytes, and the later
    rename wins.

## What stays exact

- **What a script can observe** (rule 5): the code is the bodies a
  compiled program runs, on the VM's own frame. A warmed run and the
  same run with no entry are held equal in everything they print, write
  and record, and cig-compile's differential suite holds a warmed run to
  the tree-walker, with a floor of runs that loaded and ran native code.
- **The bytecode** (rule 7) is not touched.
- **No page is ever writable and executable,** at once or in turn
  (rule 8): the memory file is sealed before it is mapped.
- **The new `unsafe`** (rule 9), the memory file and its seals, is in
  `cig-native`'s loader, beside the mapping's. `src/vm/` has none.
- **`cig` links no compiler** (rule 10).

## What it costs

- A run with no entry: one `stat`, and nothing made. Counted: exactly
  one more system call, and 8,467 more instructions on a run from a
  kept module, of which about 2,600 are the lookup and about 5,800 one
  more top-level command in the command tree, which every start pays
  (#306). The VM's own functions execute the same instructions for a
  turn of a loop.
- A run with one: reading, checking, copying and mapping the whole
  entry, by its size. Counted on the 25 compute programs: 63,000
  instructions for the smallest entry (3.5 KiB) and 818,000 for the
  largest (155 KiB), of which the MACs are four fifths.
- Disk: one file a warmed module.
- Any edit of a script makes a new module and so discards its entry:
  correct, and coarse.
- A new version of cig discards every entry. A cig rebuilt at the same
  version keeps them, and finds one again once it has kept the script's
  module itself: the module cache's name takes in the executable, so a
  rebuilt cig lowers the script anew, and the module it gets has the
  hash the entry is named by.

## What the first version measured (2026-12-04)

On the 25 programs of `bench/compute`, counted in instructions on musl
builds made by the pinned compiler, 15 runs a side beside a control:

- 13 are warmed and execute 0.56 of their cold instructions at the
  geometric mean (`mandel` 0.11, `loop` 0.24, `fannkuch` 0.30, `sieve`
  0.36, `deltablue` 0.43, `nbody` 0.57); over all 25 it is 0.74. In
  time, the ten whose timing control held take 0.65.
- Three execute more warmed (`richards` 1.024, `maps` 1.015, `spectral`
  1.005), and a compiled program of each is slower than its bytecode
  program by the same ratio: it is the planned native code, not the
  cache (otmof-ops/cig-compile#117).
- Over the 13, a compiled program executes 0.99 of the warmed run's
  instructions: a warmed script runs what its compiled program runs.
  `fib` is the exception (0.069): its gain is a typed entry, which an
  entry of this cache does not hold.

## Weighed and not taken

- **One file a function:** a failed `open` at every function's first
  call.
- **The module cache's key:** no other executable can compute it.
- **A MAC under the master key:** the keyring's cost on every run, and a
  rekey would discard every entry.
- **Mapping the tin's file and trusting its owner:** the loader's
  contract is that mapped bytes do not change.
- **fs-verity:** it waits for a case.
- **CPU features in the name, a filter byte, hardening bits:** nothing
  reads them. This version compiles for the baseline only.
- **The generator's version as a test at load:** a run has no generator
  to compare with. It is recorded, and `warm` always replaces.

## What would change it

- **A system that refuses the sealed memory file.** It was measured on
  Linux 7.0, x86-64, with `vm.memfd_noexec` at 0: a memory file made
  with `MFD_NOEXEC_SEAL` took its seals, mapped read and execute, and
  refused every later change (a write, a shrink, a shared writable
  mapping, a new seal, a write through a reopened handle). Settings 1
  and 2 are read from the kernel's documentation as allowing it and have
  not been measured.
- **A measured loss from loading whole** on a script with short
  commands, which brings the second half of point 9 forward.

## Done when

- [x] An entry in this format is written by `cig` alone and read back,
      with every byte under a MAC.
- [x] A run with no entry makes one `stat` more and nothing else (held
      by a test under `strace`).
- [x] A changed entry, another version's, and one met with raised rights
      are silent misses.
- [x] The sweep removes an entry with its module.
- [x] A run with an entry gives what the tree-walker gives: cig-compile's
      differential suite, run warmed, with its floors (4,189 rows, none
      different; 125 scripts warmed, all loaded, 105 ran native steps).
- [ ] The memory file is measured at `vm.memfd_noexec` 1 and 2.
- [ ] A body is loaded at its function's first call.
