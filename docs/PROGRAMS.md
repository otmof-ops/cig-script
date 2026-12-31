# Compiled programs

<!-- SPDX-License-Identifier: CC-BY-4.0 -->

A **program** is a CigScript script appended to the `cig` of the same version. It is one executable that runs its script and takes no command. A stage `a` program runs its script's text on the tree-walker; a stage `b` program runs the bytecode cigcompile lowered it to, on the VM; a stage `c` program is a stage `b` program that also holds native code for some of its functions, which the VM calls. Each runs through the same run as `cig run`, with the same kernel, journal, plan and rollback.

## How one is made

`cigcompile build tools/tidy.cig` checks the script and writes the program. Its errors are `E1000` to `E1012` (`cig explain E1000`). Anyone writing a tool that makes or reads programs needs the format. A program is written in format 2; cig still reads and runs format 1, the older format, for as long as such programs exist.

### Format 2

The payload starts where the runtime's image ends (`P`) and runs to the end of the file, apart from the zero padding or PE certificate table that may follow the trailer. Integers are little-endian; offsets are from `P`.

```text
... cig ...        the runtime, as released; its image ends at P
record             JSON, {"format":2,...
zero padding       to the first body's alignment
section bodies     in table order, each at a file offset that is a multiple of 16 (`native`: of 65,536)
section table      count x 64 bytes
trailer            56 bytes, "CIGPROG2" first
```

**The trailer** (56 bytes): `CIGPROG2` (8), the payload's length from `P` to the trailer (u64), the record's length (u32, at most 65,536), the section count (u16, 1 to 32), flags (u16, `0`), and the head sha256 (32): the sha256 of the record's bytes followed by the table's. The table sits directly before the trailer; the record sits at `P`.

**A table entry** (64 bytes): the id (8, lower-case ASCII letters, digits and `-`, a letter first, zero-padded), the body's version (u16), the encoding (u8: `0` stored as is, `1` raw DEFLATE, RFC 1951), flags (u8: bit 0 required, other bits `0`), the decoded length (u32), the offset from `P` (u64), the stored length (u64), and the sha256 of the stored bytes (32).

**The record** is one JSON object without whitespace, its keys in this order: `format` (`2`), `name`, `file`, `sha256` (of the script's text, decoded, hex; as in format 1, so `cig runs` and `--unburn` work across formats), `cig`, `compiler`, `stage` (`"a"` runs the source on the tree-walker, `"b"` the bytecode on the VM, `"c"` the bytecode on the VM with the `native` section's code called from it), `opt` (the level it was built at), `target` (the target triple, at most 64 characters), `runtime_sha256` (the sha256 of the bytes before `P`), `own_flags` (`true`, written only when set), `backend` (what made the machine code, where there is some and its maker says so) and `guessed` (how many functions have machine code with a guess from a declared type, written where any has). A reader ignores keys it does not know. `name`, `file`, `compiler` and `cig` follow format 1's limits; `opt` and `target` are printable text.

**The sections:**

| id | holds | stage `a` | stage `b` | stage `c` |
|---|---|---|---|---|
| `source` | the script's text: raw DEFLATE (level 9) when it is 4 KiB or more, stored as is below that | required | kept | kept |
| `bytecode` | the bytecode module, its `CIGB` header included | absent | required | required |
| `tree`, `snap` | the checked tree and the top level's constants, archived | optional | absent | absent |
| `sbom` | the program's CycloneDX SBOM, DEFLATE | optional | optional | optional |
| `native` | machine code for some of the script's functions, with its tables (the `cig-native` crate's layout), stored as is | absent | absent | present, not required |
| `pieces` | what the native code is checked by, a piece at a time ([decision 0051](decisions/0051-a-programs-machine-code-comes-as-it-is-wanted.md)): the BLAKE3 of each 16 KiB of the machine code in `native`, and of the tables behind it. `append2` makes it of that section; stored as is | absent | absent | present, not required |
| `guesses` | what the compiler guessed the native code from, beside what it proved: a profile's bytes (`cig-native`'s `profile`), made from the types a `.cigar` file declares. `cigcompile verify` compiles the program again from it. Nothing that runs a program reads it, whole or damaged or of another version | absent | absent | optional |
| `written` | for a script that was lowered from another file: that file, and where each place of the script was written in it ([below](#a-script-lowered-from-another-file)); DEFLATE when it is 4 KiB or more | optional | optional | optional |

The same inputs give the same bytes.

**The rules.** Each is refused with `E1050` and a message that names it: the trailer's magic, its flags, the payload's length (at most 64 MiB, and inside the file), the record's length, the section count, the record and table fitting the payload, the head sha256, a record that starts with `{"format":`, reads and holds format 2; ids that are well formed, not repeated, and in the order `source`, `bytecode`, `tree`, `snap`, `sbom`, then any other id by its bytes; each body between the record and the table, after the one before it, at a file offset that is a multiple of 16, and section `native` at one that is a multiple of 65,536; padding between the record, the bodies and the table that is zero and shorter than the alignment of what it lies before; a `native` section that is stored as it is, in a stage `c` program and in no other; an encoding of `0` or `1` and no flag bit but bit 0; a decoded length of at most 64 MiB, equal to the stored length for encoding `0`; a required section this cig does not know; and a stage whose section is missing (`source` for `a`, `bytecode` for `b` and `c`, and `native` for `c`).

**How it starts.** A start reads the trailer, the record and the table and checks the head sha256: a constant amount, whatever the script's size. It then refuses raised rights (`E1054`), answers cig's internal calls, refuses another cig's program (`E1051`), and checks the table's rules. `--help`, `--explain` and `--cig-program` answer there and read no body. A run and `--chains` read the `source` body, check its sha256 against the table and its text's sha256 against the record, and run it as `cig run` would. A body that does not match its table, or inflates past its decoded length, is refused with `E1050` when it is used.

**A stage `b` program** runs its bytecode on the VM. Its run reads the `bytecode` body and opens the module: its magic, its version, its flags, which must be zero, and the BLAKE3 in its header over every byte after the header; its head, string pool, directory and tree; every function's name, kind and upvalues (against its parent's registers and upvalues); and the top level, read, verified and loaded (builtins, prelude names, burn-op kinds). It runs it through the same run as `cig run`: the same kernel, run record, journal, plan, rollback, `--no-rollback`, `--max-steps`, arguments, output and exit codes. Only the engine differs. Any failure before it runs is `E1050` with the rule and, from the verifier or the loader, where it failed (`the program's bytecode does not verify: <rule> at fn<i>+<pc>`, as `docs/BYTECODE.md` words it); nothing runs, no run is recorded, and the script is never run in its place. Every other function is read, verified and loaded the first time the run enters it, before its first instruction runs, so a start does the work of the functions its command uses and no more; a function that does not verify then is `E1050` at its call, an error of the run (its burns roll back), and none of its instructions run. Only a module whose hash was recomputed after a change can get that far: a changed byte anywhere is refused at the start. `CIG_VALIDATE=1` reads and verifies every function at the start instead, before anything runs. What a start checks, byte by byte: the head's sha256 covers the record and the table entry that says where the `bytecode` body lies, how long it is and how it is stored; the module's header is compared field by field; its BLAKE3 covers the stored hash and every byte after the header. A start does not also hash the body with the table's sha256 (decision 0004, section 5: a start never hashes a large body with sha256); `CIG_VALIDATE=1` and `cigcompile verify` do. The run's record carries the script's sha256 from the program's record, so `cig runs` and `--unburn` see one program at either stage.

**A stage `c` program** is a stage `b` program in every way above, with native code beside its bytecode. Its `native` section holds machine code of two kinds:

- **An entry** is a function compiled for one row of argument types (ints, floats, bools and null). When the run calls such a function with arguments of one of its rows, the VM runs the entry; for any other call it runs the function as it would otherwise.
- **A body** is a function's own code, the top level's included, run on the frame the VM made for it: the same registers, holding the same values the bytecode would find. A body can stop at any instruction, and the bytecode goes on from there; whatever it has no machine code for, the interpreter runs, on that frame. The VM enters a body at its **resume points**, which the compiler lists: where its machine code starts (a loop's start, the instruction after a call). Between two of them the bytecode runs as it does in a function without a body. A body's machine code for an instruction covers its usual operands (two numbers for `+`) and tests for them; for any others the interpreter runs that instruction. When the tests of a body entered at one resume point keep failing (more than one in 16 steps the body counted entered there, over 64 failures), the VM stops entering it at that resume point and the bytecode has the loop back: what a wrong guess can cost is bounded. Each resume point is judged on its own counts, so a way in that always fails is closed whatever a loop of the same body does, and the loop stays. A value that owns memory (a string, a list, a map, a function) is moved, written over and pushed to a list by the runtime, which a body asks through three small functions: only the runtime keeps the count such a value is shared and freed by. A call of one of the script's functions among the instructions the interpreter runs for a body is made there, and the callee runs to its return under the body, in its own body where it has one; where the stack has no room for that, the body is left at the call and the VM's loop makes it, as it makes every call of a program without bodies.

**What the program does is the same either way**: its output, an error's code, message and position, the statement the step budget stops on, the call the depth limit stops on. Native code makes no error of its own. Where the tree-walker would raise one, an entry hands the place and the operands back and the interpreter's own operator makes the error; a body stops at the instruction, and the interpreter runs it and raises.

- **The code is mapped as it's wanted.** The first time the run calls one of the script's functions, the program reads the section's tables, and no code. On Linux a function's machine code comes when the function is first called: the 16 KiB pieces that it lies in are read, held to their hashes in section `pieces`, and mapped from the program's own file, read and execute, never writable: no memory is ever both. That is why the section lies on a 65,536-byte boundary of the file, the largest unit any target maps files in. So a piece is looked at once, at that call, which may be long after the start. One that doesn't match then leaves its functions on their bytecode, and nobody else. (Windows and macOS read the section whole, check it against the table's sha256, and copy its code.) A run that calls no function of the script never reads any of it.
- **The section must be this program's.** Its footer names the bytecode module it was compiled from, by that module's hash; every entry names a function of that module, with that function's parameter count. A section for another module or another machine, or one whose bytes do not match the table, is not used.
- **The bytecode is the whole program.** On a machine that cannot map the code (Windows on ARM today, a file system mounted `noexec` on Linux, a policy that refuses, such as Arbitrary Code Guard on Windows), or with a section that is not usable, the program runs its bytecode and says nothing: nothing it does depends on the native code being used. Asked, it says why: `--explain-tiers` gives the loader's own reason in its `native code` sentence, and the run's record has it as `engine.unloaded` beside `engine.loader`. `--cig-program` says what the section holds and whether this machine runs it. `CIG_VALIDATE=1` loads the section at the start, and a damaged one is `E1050` there.
- **`CIG_NATIVE=0`** makes a stage `c` program run its bytecode and never load its native code: to see that the two agree, or to run only what the VM verifies.
- **The stack is checked, not assumed.** Native code is entered only where the stack has room for the deepest chain of calls the depth limit leaves it; otherwise that call runs the bytecode.
- **A program with a body loads its native code before its first statement;** one with entries alone loads it at its first call of a function, as before. A function's body is looked at when the function is first entered, as its bytecode is: a body that cannot be entered there (a resume point that starts no instruction) is not used, and `CIG_VALIDATE=1` finds one before anything runs (`E1050`).
- **A native call needs no registers.** The ceiling on the VM's registers (`E514`, `CIG_MAX_ALLOC`) is the VM's own, which the tree-walker has not: a call that runs as native code does not count toward it.

`--interp` runs a stage `b` or `c` program's script on the tree-walker instead: it reads the `source` body, checks it, and runs it as a stage `a` program runs. On a stage `a` program it changes nothing. The source runs only when asked for: a damaged bytecode is never a reason to run it.

The `source` body of a stage `b` program is read only when something uses it, and checked the first time: `--interp`, `--chains`, `--light` when the name is not a chain the program declared (for the list of chains in the hint), and an error that quotes its line. When an error is reported and the `source` body does not match, the program's own error is still reported, with its position and without the quoted line, followed by `= note: the line is not shown: this program's source section is damaged (E1050): ...` (`note` in `--json`); the exit code is the program's error's.

**`CIG_VALIDATE=1`** makes a start read, hash and decode every section before the program runs, so a damaged body anywhere is refused at once, `--help` included.

#### A script lowered from another file

A program made from a `.cig` script runs the script's text, and an error's place in that text is its place in the file. A program made from a file in another language of the family (a medium or full CigarScript file) runs the CigScript the file was lowered to. Such a program carries section `written`, version 1, and shows a run-time error **where the file was written**: `file` names that file, and the line, the column, the quoted line and the caret are its own ([decision 0021](decisions/0021-a-program-knows-where-its-file-was-written.md)).

```text
rows        u32, how many rows follow
row         12 bytes each: lowered (u32), written (u32), kind (u32)
the file    every byte after the rows: the file as written, UTF-8
```

A row says where the script's text from offset `lowered` on, up to the next row's `lowered`, was written. Offsets are bytes; the rows are in the order of `lowered`, each greater than the one before; text before the first row has no place.

| kind | the script's text is | its place in the file | an error there is shown |
|---|---|---|---|
| `0` copied | the file's own, byte for byte | `written` plus the distance from `lowered` | at that place, with a caret from the error's start to its end as written, up to the line's end |
| `1` made | what the lowering wrote in place of something in the file | `written`, for all of it | as the whole line at `written`, from its first character that is not blank to its last |
| `2` appended | what the lowering put after the file | none | in the script's text, as a program without the section shows it |

- **Who reads it.** No start does: the section is one more entry of the table. An error about to be shown reads the body, checks it against the table's sha256 and finds its row. A program without the section behaves as it always did.
- **`--json`** gives `line` and `col` as written, and the run's record keeps the diagnostic as it was shown. The journal keeps a burn's line in the script's text, as before.
- **The rules,** held before anything of the body is used: the rows fit in the body; each kind is `0`, `1` or `2`; the rows are in order; a copied or made row's `written` lies in the file, on a character's first byte; the file is UTF-8. A copied place that runs past the file's end or lands inside a character is no place, and the error is shown in the script's text.
- **A section that does not read** (it does not match the table, breaks a rule, or has a version this cig does not read) never hides the program's error: the error is reported as a program without the section reports it, followed by `= note: the place is shown as lowered: this program's written section is damaged (E1050): ...` (`note` in `--json`); the exit code is the program's error's. `CIG_VALIDATE=1` refuses such a program at its start.
- **A cig that does not know the section** skips it: it is not required, and its id sorts where any id a reader does not know sorts. Such a program shows its places in the script's text.

### Format 1

```text
... cig ...                                the runtime, as released
payload                                    len bytes of JSON
"CIGPROG1"  len (u64, LE)  sha256(payload) the trailer, 48 bytes
```

- **Payload.** One JSON record, fields in a fixed order: `format` (1), `name`, `file`, `source`, `sha256` (of `source`, hex), `cig` (the version it runs on) and `compiler`. A start hashes the whole payload. A format 1 program is stage `a`, without own flags.
- **Limits.** A payload is at most 16 MiB.

The library keeps format 1's writer for one release, so the two formats can be run side by side.

### Both formats

- **The runtime's version.** Every cig from 1.15.0 carries `\0cig-runtime-version=<version>\0` in its bytes, so a tool can tell which cig a binary is without running it (one built for another machine cannot run here).
- **Words.** `name` is a letter or digit, then letters, digits, `.`, `_` or `-`, 64 at most. `file`, `compiler` and `cig` are printable text: no control characters, and none of Unicode's invisible ones (the format characters, the bidi controls among them, and the line and paragraph separators), so no name reads differently on a terminal from what it is.
- **Older cigs.** A cig from 1.15.1 to 1.21.x does not know `CIGPROG2`: it finds `{"format":` where its image ends and refuses a format 2 program as damaged (`E1050`, "its trailer is not at its end"); it never runs it as `cig`.

## Running one

```text
tidy [run flags] [--] [arguments...]
```

Leading flags are the run's. The first word that is not a flag, or everything after `--`, is the program's own. An unknown flag before that is refused (`E1052`), so a mistyped `--dry-run` never becomes a real run.

| flag | does |
|---|---|
| `--dry-run` | plans every burn and prints the plan |
| `--no-rollback` | leaves the burns in place if the program fails |
| `--max-steps N` | the step budget; `0` turns it off |
| `--json`, `--plain`, `--no-color` | output |
| `--no-doctor` | no automatic diagnosis on errors |
| `--light <chain>` | runs the program, then lights a chain it declares |
| `--chains` | lists the chains the program declares |
| `--interp` | runs a stage `b` or `c` program's script on the tree-walker instead of its bytecode; changes nothing on a stage `a` program |
| `--unburn <run>` | puts back a past run of this program |
| `--unburn-last N`, `--unburn-since AGE`, `--unburn-to <run>` | puts back a stretch of this program's own runs, newest first, as `cig unburn --last`, `--since` and `--to` do for any: one plan, then run by run, stopping at the first refusal (`cig unburn --continue` carries on) |
| `--seal-key-fd N` | reads the tin's key from open descriptor `N` (Unix): the key in no file and no environment variable |
| `--explain <code>` | what an error code means |
| `--cig-program` | what the program is and what it was compiled from; for format 2 also its stage, level, target, runtime sha256 and section table (id, stored and decoded bytes, encoding, required, sha256), with `--json` as `sections`; for a stage `c` program, what its native section holds and whether this machine runs it |
| `--help`, `-h` | the program's usage |

`--max-steps`, `--unburn`, `--unburn-last`, `--unburn-since`, `--unburn-to`, `--explain`, `--light` and `--seal-key-fd` also take `--flag=value`. Exit codes are those of `cig run`: `0` ok, `1` script error, `2` syntax error, `3` usage.

### A program with its own flags

A script that says `own_flags: true` in its `pack` (`pack { ".", own_flags: true }`) compiles to a program whose record carries `own_flags`. Every argument on such a program's command line goes to its script as written, flags included: `tool --version`, `tool --help` and `tool -- x` all reach the script, which is what a program that stands in for a command-line tool needs.

Such a program takes **no run flags**, from its command line or from anywhere else: nothing outside the program can turn its run into a dry run, a help page or the undoing of an earlier run. What the run flags do is still available from outside it:

- `cig runs` lists its runs, and `cig unburn <run>` puts one back;
- `cig run <script>` runs the same script on the interpreter, with every run flag;
- the record and the section table are in the file (the format is above).

A program without `own_flags` is unchanged.

## Same as `cig run`, and what differs

The same: the kernel, burns, rollback, `--dry-run`, error positions (they point at `file` as compiled; for a script lowered from another file, at that file [as written](#a-script-lowered-from-another-file)), and the burn protocol.

- **No check at start.** The script was checked when it was compiled, and the warnings were shown then. Its names are still resolved as the check resolves them, by the check's own walk without its diagnostics, so the tree-walker (stage `a`, and `--interp`) reads a variable from its place as `cig run` does: the top level before the first line runs, a function's body the first time it is called. Nothing is reported there; a name it cannot place is looked up by name when it is read, as it always was. `cig run --no-check` does the same.
- **No pin, no trial.** The program is its cig, so there is nothing to dispatch to or compare against.
- **Named runs.** `cig runs` lists a run as `<name> (program)` and shows the file it was compiled from, its sha256, its compiler and the binary. The record also carries `no_rollback`.
- **`--unburn` is for its own runs.** A run made by another script or program is refused (`E1053`); `cig unburn <run>` puts back any run. A journal written by a newer cig is not handed on: the program refuses and names `cig unburn`.
- **The undo line.** Run inside another cig's hop, a program reports `[<binary>, "--unburn", <run>]`, where `cig run` reports `[cig, "unburn", <run>]`.

## Integrity, not authenticity

The sha256s catch damage and truncation. They do not catch an edit, because anyone can recompute them, and they do not cover the runtime. Programs are unsigned until signing lands (cig-compile#40). A program whose bytes, record, table, sections, format or script do not match refuses to run (`E1050`). A program compiled for another cig refuses too (`E1051`).

**A stage `c` program's native section is machine code.** The VM verifies bytecode before it runs any of it, and bytecode does only what the VM does for it: every effect goes through the kernel and its journal. Native code is run as it is, as the runtime's own code is. cigcompile writes native code that computes on numbers, reads and writes the registers of its own frame, and calls nothing but the runtime's own functions, through a table the VM hands it; the format cannot show that a given section is such code, and the sha256s say only that it is whole. So a stage `c` program is as trusted as whoever built it, in the way an executable is and a script is not: `runtime_sha256` names its runtime, not its native code, and reading its script does not tell what it runs. `--cig-program` says when a program holds native code, and `CIG_NATIVE=0` runs it without.

A program knows it is one even when its trailer is gone: its payload starts where its runtime's image ends (the end of the last segment, section or header an ELF, Mach-O, universal or PE header places in the file), so a program cut short, or with bytes written after its trailer, is damaged (`E1050`), never `cig`. Two things may follow a trailer and leave a program whole: zero padding, and a PE certificate table, which Authenticode writes when a Windows program is signed after it is built (cig-compile#10).

## A program is never a general `cig`

A program's binary is `cig` for two calls only: the ashtray's background send (`crash flush --quiet`) and the box's network forwarder (`internal-forward <absolute socket> <port>`). Cig makes them with `CIG_INTERNAL_SELF` set, and the program answers that exact command line and nothing else. The marker is removed from the environment on start. A program never runs `cig update` (it never replaces itself) and never runs a repro.

- **A program never runs with raised rights** (`E1054`). Started setuid, setgid or with file capabilities (`AT_SECURE` on Linux, a real and effective id that differ elsewhere), it refuses before it reads its caller's environment: `PATH` for the commands it runs by name, `CIGSCRIPT_HOME` and `HOME` for its runs and keys. To let other users run one as its owner, give them a sudo rule for it.
- **A program that cannot read itself refuses** (`E1055`). Installed execute-only and run by someone without read permission, it cannot find its script, so it cannot tell that it is a program; rather than act as `cig`, it refuses. A binary named `cig`, `cig-runtime` or as a release asset (`cig-v1.15.1-linux-x86_64`) is `cig`, and runs as `cig` either way.

## Platforms

- **Linux:** the program reads its own image through `/proc/self/exe`, so replacing or removing its path while it runs changes nothing. A stage `c` program maps its native code from that image, on x86-64 and aarch64, and only from it: a program that cannot show its file is the image it runs uses its bytecode.
- **Windows:** it reads the file `current_exe` names. A stage `c` program for x86-64 runs its native code: the section is read from that file once, held to its sha256, and copied into a section of the page file that is viewed read and execute and left with no handle and no name ([decision 0024](decisions/0024-native-code-on-windows-and-macos.md)). Only the file that is shown to be the process's image is read (by its volume and file index). Under Arbitrary Code Guard nothing is mapped and the program runs its bytecode. On ARM it runs its bytecode.
- **macOS:** running is tested in CI; signing is cig-compile#40. A stage `c` program runs its native code, on Intel and on Apple silicon: it is copied into anonymous memory that is made read and execute once and whose maximum protection is then lowered. A hardened runtime with no entitlement refused none of it when it was measured, on either processor.

## Codes

| code | means |
|---|---|
| `E1050` | a damaged program |
| `E1051` | a program for another cig |
| `E1052` | not one of the program's run flags, a missing value, or an argument that is not UTF-8 |
| `E1053` | `--unburn` of a run this program did not make |
| `E1054` | a program started with raised rights (setuid, setgid, capabilities) |
| `E1055` | a program that cannot read its own file |

`E1000` to `E1012` are cigcompile's. The families `E1000` to `E1799` are listed in `errors/registry.toml`.
