<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 0007: The native cache in the tin

- Status: accepted
- Date: 2026-12-04
- Amended: 2026-12-22 (point 12: an entry names its compiler, otmof-ops/cig-script#338); 2026-12-23 (point 12: a run's own warming accepts a compiler in cig's own places, and what the record keeps of one, record 0009)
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
   machine, the versions the code depends on, the counts, and the hash
   of the profile the code was compiled from), one row an
   extent of code with that extent and its own MAC, then a section in
   the format compiled programs carry, holding the script's typed
   entries, when it has any, and its bodies. The typed entries call one
   another, so their code is one unit: it is the start of the section's
   code and has one row, the first. A body has no relocation and calls
   the runtime only through the context it is handed, so one body's
   bytes stand alone, and each has a row of its own
   (`crates/cig-native/src/cache.rs`).

   **The profile's hash** is decision 0008's (section 8), and this is
   where it lies. It is 32 bytes at byte 208 of the header, after the
   generator's text and before the header's MAC: the BLAKE3 of the
   profile's bytes as `cig` handed them to the compiler, which are the
   bytes of the file the user named to `cig cherry warm --profile`, read
   and held to be a profile of this module before any compiler was
   started. Code compiled from no profile has 32 zeros there. The
   header's MAC covers the field as it covers every field before it, so
   an entry cannot be made to name another profile, or none, without
   the key. The field is recorded and compared with nothing: a run has
   no profile to hold it to, as it has no generator (point 3), and takes
   an entry whatever it says there. It is not in the entry's name: one
   module has one entry, and `warm` with another profile, or with none,
   replaces it (point 11).

   The header had no free byte for it, so the entry's format number
   went from 1 to 2 with it. The header is 272 bytes where it was 240,
   its MAC and everything after it lie 32 bytes later, and every field
   before the new one is where it was. A row, a row's MAC and the
   section are unchanged. **An entry of format 1 is an entry whose
   versions are not the reader's own** (point 3), and is met the same
   way: it is refused by its format number when the header is read,
   before any version is compared and any MAC checked, the run says
   nothing and runs the bytecode (point 8), `cig tin gc` removes it
   (point 10), and `cig cherry warm` writes a format 2 entry over it
   (point 11). So every script warmed before this is warmed again. A
   cig that reads format 1 meets a format 2 entry the same way, by the
   number.
3. **An entry is used only where the header's versions are the reader's
   own:** cig's, the lowering's version and level, the bytecode format's,
   the section's, the interface's. They are compared as plain values
   before any hash is computed, and the MACs last. The module cache's
   build key is not among them. What the generator says of itself is in
   the header for people to read, and is compared with nothing: which
   compiler made an entry is point 12's.
4. **`cig` signs.** The MACs are keyed BLAKE3 under `native.key`, 32
   random bytes in the keys directory, made and guarded as `module.key`
   is. (The file holds one thing more after them, which is no secret:
   the compiler this cig trusts, point 12.) One key never does two jobs. The compiler is handed no key and
   writes nothing in the tin. The profile's hash is `cig`'s own too: it
   is computed from the bytes `cig` read and handed over, and nothing
   the compiler answers reaches it. A row's MAC and the header's are under
   that one key: a row's message begins with the entry's name, which is
   a hash, and the header's with the format's own first 32 bytes, so
   one cannot be passed as the other without a hash's preimage.
5. **A run that has opened its kept module makes one `stat`.** Where
   there is an entry it makes one more, of the trusted compiler's file
   (point 12), and then it reads the entry through one handle and checks every
   MAC that covers what it reads, before it uses it. A body's code, once
   checked, is copied into a memory file, that file is sealed against writing,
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
7. **Checked bytes are a type.** The cache's two reads, of an entry's
   head and of one body, each return a value only they can make, and the
   code that maps a body takes that value and nothing else. No path in
   cig hands unchecked bytes to be mapped.
8. **A refused entry is a miss:** the run says nothing and runs the
   bytecode, on the machine it would have used with no entry. With
   raised rights no entry is looked for.
9. **An entry is loaded a function at a time, and costs no code at the
   start.** When a run finds an entry it reads the header, the rows and
   the section's tables, and checks the header's MAC, which covers
   exactly those. It reads no code. The first time a frame of a function
   with a body is on top, that body's bytes are read through the handle
   the run opened, checked against the MAC in its row, sealed in a
   memory file of their own, and mapped. A function the run never enters
   costs nothing beyond its row and its line in the tables.

   What binds a body to its entry is the row: the header's MAC fixes
   every row when the run starts, and a row's MAC covers the entry's
   name, the function, the body's place and its bytes. So nothing read
   later is used unless it is the body this entry was signed with,
   whatever has happened to the file since. The run keeps no handle:
   it held one at first, and so held one descriptor more than the same
   run with no entry, which at a descriptor limit made a run succeed
   unwarmed and fail warmed. The entry's file is opened for each read
   and closed. An entry replaced or swept while a script runs no longer
   serves the functions not yet entered, which run their bytecode.

   A body that does not pass, or that the system will not map, is not
   used: that function runs its bytecode, the others keep their native
   code, and the run says nothing. `cig cherry warm`'s proof and a run
   under `CIG_VALIDATE=1` load every body before anything else, and take
   an entry whole or not at all.

   That a body can be mapped alone is the generator's to keep, and cig
   cannot check it: a body is one function's code with no relocation,
   reaching the runtime only through the context, so it refers to no
   byte outside its own extent. It is part of what the section's
   interface version names, and what holds a real generator to it is
   cig-compile's differential suite, which runs every script warmed
   through this load.

   Each body a run enters is a mapping of its own, so an entry holds at
   most 16,384 rows: a quarter of the mappings a process may hold where
   Linux's limit was never raised.

   The entries' unit is loaded the same way and as late: the first
   time a call finds a typed entry for the types of its arguments, and
   before that call is counted. A unit that does not pass is not used,
   and the functions it served run their bytecode.

   A warmed script runs on a compile of the VM of its own, so that what
   it needs at a call and at an entry into a body is in no function a
   compiled program runs. Only that machine asks for the typed rows, and
   they are in no structure the other machines are handed: a call cannot
   commit to an entry whose code is not there. A typed function called
   from inside a builtin's callback runs its bytecode, since a callback
   runs on the machines a compiled program uses.

   A warmed script's machine is one of two, chosen when the run starts
   from what its entry holds (one read of the entry's head, made when
   the entry is offered). An entry with a body: the machine shaped like
   the one a compiled program with bodies runs on. An entry with typed
   entries and no body: a machine shaped like the plain one, with the
   calls of a typed entry in it and nothing else, since there is no body
   for its loop to look for (#315). On the first, such a script's
   bytecode ran out of line, as the machine with bodies runs it: a turn
   of a bytecode loop that calls a function with no typed entry by the
   general path was 3,577 instructions, where the plain machine took
   3,269 before typed entries; on the second it is 3,269 again, and a
   turn that calls a typed function is 2,301 where it was 2,537. The
   fourth compile of the VM adds 61,880 bytes to the binary and moves
   no function of the other three: counted a turn at a time on a
   compiled program's seven paths and a warmed script's two with
   bodies, every function executes what it did.

   A compiled program is not changed by this: it loads its section
   whole from its own file, and the VM's functions execute for it no
   more than they executed before (counted: the same for a turn inside
   native code, through a typed entry and in bytecode, and three
   instructions fewer at an entry into a body). A body of an entry keeps
   its code beside the VM's record of the function and not in it, and
   is entered out of line, which costs a warmed script a call and a
   lookup at each entry into a body and a compiled program nothing.
10. **`cig tin gc` removes** an entry whose module is no longer kept (it
    reads each kept module's hash once), one unread for 30 days, one
    whose header is not this cig's, and one made by another compiler than
    the one this cig trusts, where it trusts one. An entry a run is using
    is safe from it, because the run maps its own copy.
11. **An entry is stored** by a private temporary file and a rename. Two
    `cig cherry warm` of one module from the same profile, or both from
    none, write the same bytes; of any two, the later rename wins.
12. **An entry names the compiler that made it, and a run uses it only
    where that is the compiler this machine trusts** (2026-12-22,
    otmof-ops/cig-script#338). A compiler's text for itself cannot say
    which compiler it is. The change that mended a wrong body in the code
    generator (otmof-ops/cig-compile#141) changed no version, and every
    entry made before it would have loaded as before. So the header has a
    field more, `maker`: 32 bytes at byte 240, after the profile's hash
    and under the header's MAC. It is the BLAKE3 of a prefix of its own,
    the BLAKE3 of the compiler's executable, and the bytes of its answer
    to `--versions`. The executable's bytes are what a compiler is. The
    answer is there for a launcher that never changes while what it
    starts does.

    **`cig cherry warm` moves the trust, and nothing else does.** It takes
    the file's mark (its length, its modified time and its changed time),
    hashes the file, asks it for its versions, and records it: the maker,
    the mark and the file's absolute path, after the key's 32 bytes in
    `native.key`'s own file, by a private temporary file, flushed and
    renamed. When the compiler's last answer is in, the mark is taken
    again: a file that was replaced while it ran is `E2382`, and nothing
    of its answer is kept. One compiler is trusted at a time. The key is
    the file's first 32 bytes whatever follows them, so a record that
    cannot be read costs one `warm`, and never the key.

    The changed time is there because the other two can stay as they
    were: a build that sets its files' times gives two versions of a
    compiler one modified time, and a small change often leaves an
    executable's length alone. The changed time is the system's own, and
    no copy keeps it.

    **What it asks of a run is one `stat`.** A run reads `native.key` to
    check the header's MAC, and has the record from the same read. It
    uses an entry where the maker is the trusted one and where the file
    at the recorded path, if a file is there, has the recorded mark. A
    file with another mark is a compiler put there since, and no entry is
    used until a `warm` accepts it; a file that cannot be asked about is
    held to be one too. The next `warm`, of any script,
    either finds the same bytes under another time, and every entry they
    made is used again; or it moves the trust, and says on standard error
    how many other scripts' native code is no longer used.

    **Where no file is at the path,** the run looks once where `warm`
    looks for a compiler: `PATH`, then cig's own two folders. One found
    there was put in another place than the last and accepted by no
    `warm`, and no entry is used. With none found the entries stay in
    use: a machine that was warmed and then lost its compiler keeps the
    code it had, and a compiler that is gone has mended nothing.

    **What a run does not see.** A second compiler put earlier on `PATH`
    changes nothing while the trusted one lies where it was: that one is
    still the last `warm` ran. And a launcher whose own file never
    changes is met by its `--versions` answer, which `warm` asks for and
    a run does not, so what changed behind it is seen at the next `warm`,
    or by the first run that warms its script after `cig` itself changed
    (record 0009, section 4).

    **Amended 2026-12-23: a run's own warming moves the trust in two
    cases** (record [0009](0009-a-script-is-warmed-by-its-own-runs.md)).
    Where no compiler is trusted yet, it takes the one in cig's own
    places: beside the running `cig`, `$CIGSCRIPT_HOME/bin`,
    `~/.cigscript/bin`. And where the trusted one lies in such a place
    and its bytes changed, it takes the new ones: the installer put them
    there. It moves the trust from no path to another, and takes nothing
    that another user could have written. The record keeps more of the
    trusted compiler for it: the last four marks its bytes were seen
    under, the hash of its executable and its answer to `--versions`, so
    the same bytes under another date are the same compiler, and a look
    that finds a known mark hashes nothing. A `warm` by hand does the
    same since 2026-12-24, for a file that is the compiler itself: its
    answer names the hash of the file that answered (`image`), and that
    is the hash of the file that was started. A launcher's answer names
    another file, and it is asked every time.

    With the field the entry's format number went from 2 to 3. The header
    is 304 bytes and its MAC is at 272; a row, a row's MAC and the section
    are unchanged. An entry of format 2 names no maker, so there is
    nothing to hold it to: it is met as one of format 1 is (point 2).

## What stays exact

- **What a script can observe** (rule 5): the code is the bodies a
  compiled program runs, on the VM's own frame. A warmed run and the
  same run with no entry are held equal in everything they print, write
  and record, and cig-compile's differential suite holds a warmed run to
  the tree-walker, with a floor of runs that loaded and ran native code.
- **A typed entry runs a function whole,** with no frame of the VM: it
  counts its own steps and depth and leaves at a site for anything it
  cannot do, and the VM raises there what the tree-walker raises. This
  is the code a compiled program runs, entered from the kept module.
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
- A run with one: the header, the rows and the tables at the start, by
  their size and not the code's; then each body the run enters, by that
  body's size, once. Loaded whole, as the first version did, the 25
  compute programs' entries cost 63,000 instructions for the smallest
  (3.5 KiB) and 818,000 for the largest (155 KiB), of which the MACs
  were four fifths.
- A warmed script's entry into a body: 19 instructions more than
  when the entry was loaded whole. A turn inside a body: nothing.
- Counted on the merged load, against the entry loaded whole:
  - **The start of a run that enters none of an entry's 30 bodies:**
    64,402 instructions with small bodies and 65,093 with large, where
    loading whole cost 2,056,071 and 9,676,328. The code's size does
    not show. A byte of rows and tables costs about 17 instructions,
    most of it the MAC.
  - **A body's first frame:** 31,469 instructions for a body of 3,168
    bytes, 72,143 for 8,420, 277,742 for 59,864 and 377,806 for
    86,728, and eight system calls. The MAC is 9.3 instructions a byte
    for the small body and 4.35 from 60 KiB up; the loader's
    comparison is 0.35 a byte, where it was 0.75.
  - **A run that enters all 30 bodies:** 43,376 instructions fewer
    with small bodies, 725,348 fewer with large.
  - **The 13 warmed compute programs:** each within 1.001 of its count
    before, or lighter. The heaviest is `nbody` at 1.0005, which
    enters a body 20,003 times; the other twelve enter one to three
    times.
  - **A compiled program,** whole run on this runtime: `loop` 28,688
    instructions fewer and `nbody` 156,071 fewer, most of it the
    comparison at its start.
- Disk: one file a warmed module.
- Any edit of a script makes a new module and so discards its entry:
  correct, and coarse.
- A new format of the entry discards every entry, as a new version of
  cig does: format 2, which added the profile's hash, discarded the
  entries of format 1. The hash costs an entry 32 bytes on disk, and a
  run that finds one reads and MACs 32 bytes more at its start. That
  was not counted when it was built (a byte of rows and tables was
  counted at about 17 instructions, above). A run that finds no entry
  does what it did: the one `stat`.
- A compiler replaced by another sets every other script's native code
  aside until the script is warmed again. That is what point 12 is for.
  For a run with an entry it is one `stat` more and, since the key and
  the record are one read, two `lstat` fewer: 2,889,358 instructions
  where the build before it took 2,888,521, on a run that enters no
  body, inside the spread of about 3,000. A run with no entry does what
  it did. An entry is 32 bytes longer.
- A home or an image copied together with its compiler runs on the VM
  where it lands until one `warm` there, because the copy's changed time
  is new. One copied without a compiler keeps its native code.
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

- **A new format number for entries with typed code.** The row that
  holds the unit is a row like any other, an entry without one keeps its
  bytes, and a cig from before meets an entry with one as a miss. (The
  number did change later, for the profile's hash: point 2. That field
  is in the header of every entry, and the header had no byte for it.)
- **The profile's hash in a row's reserved word,** the one reserved
  place the format had. It is four bytes, and it is every row's.
- **The profile's hash in the entry's name,** so that one module could
  keep an entry for each profile. A run holds a module and no profile,
  and could not compute the name; and a set is never part of a cache
  entry's key (decision 0005).
- **An `Option` for the field, or a flag beside it.** Zeros are "no
  profile", so there is one way to write it and nothing to disagree
  with it. A profile whose BLAKE3 is 32 zeros would be read as none,
  and finding one is finding a preimage.
- **Reading format 1 as well.** A format 1 entry holds code compiled
  from no profile, and a reader of both could have kept it. It would
  be a second layout to read from hostile bytes, for entries one
  `cig cherry warm` makes again.
- **Comparing the generator's version text at load** (what
  otmof-ops/cig-script#338 first proposed). That text did not change when
  the generator did, so it would have let through the very entry the
  issue is about. A number raised by hand with each change of the
  generator is the same defect again at the first change that forgets it.
- **Hashing the compiler in a run.** It is megabytes read at every start,
  to learn what a `stat` says.
- **The record in a file of its own.** A second open at every warmed
  run, for what fits behind the key it reads anyway.
- **Refusing every entry where the compiler is gone.** It would take the
  native code from a machine warmed while it was built and shipped
  without a compiler, and protect it from nothing.
- **More than one trusted compiler.** Two on one machine take turns, and
  each `warm` says what it set aside. A list would need a rule for when a
  compiler leaves it, and that rule is this point again.
- **The test for the unit inside the function that runs an entry,** or
  a cell in front of the typed rows. Either is an instruction or two on
  a compiled program's call. Counted on the change before this one: new
  code in the other arm of a `match` in a hot function moved the arm a
  compiled program runs, with its source untouched.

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
- **A script that enters so many bodies that loading them one by one
  costs more than loading them together.** Bodies can then be sealed in
  groups; nothing on disk changes, and the limit on rows can go back up.
- **A system that kills a process where the memory file is made** (a
  filter that kills on `memfd_create`, a memory limit met by its
  write). That now lands when a function is first entered, after the
  script may have burned, where it landed at the run's start. None has
  been met; a burn's journal is what brings its effects back.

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
- [x] A warmed script runs its typed entries: cig-compile's suite run
      against the change, with every script warmed (4,381 rows,
      none different; 143 scripts ran a typed entry).
- [x] A body is loaded at its function's first frame: a function never
      entered costs no read of its code (held by a test under `strace`),
      and a damaged body leaves its function alone on the bytecode.
- [x] The header says which profile the code was compiled from, under
      its MAC: written by `cig cherry warm --profile`, zeros without
      it, read back the same, and an entry of format 1 is a miss that
      the sweep removes and `warm` replaces.
