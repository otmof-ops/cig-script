# Research notes

One file per language implementation cig has studied, holding every
decision that study made: what that language does, whether cig takes,
adapts or rejects it, the experiment and its numbers, and the pinned
source that was read. These notes are why nobody studies the same thing
twice, and why a rejected idea is not proposed again. Read the file for a
language before proposing anything from it.

Each file has one entry per design point, in four parts:

- what that language does, and why;
- **take, adapt or reject** for cig, and why;
- the experiment, with the test machine's run id and its before and after
  numbers, or that it has not been tried yet;
- the pinned tag and the files read.

A study that reads a whole source tree also has an entry for each of its
files: what the file is, and cig's verdict on it.

## The rules every study follows

1. **Read the design, reimplement it in cig's terms, never paste code.**
   That is cleaner legally, and it gives code that fits cig's rules:
   - no `unsafe` in the VM or the bytecode crate;
   - reference counting and deterministic cleanup;
   - verified bytecode;
   - every burn through the one kernel;
   - identical behavior on both engines.
2. **Every idea ends in a decision with numbers:** take, adapt or reject,
   with the before and after from the test machine (instructions and wall
   time, the differential suite at 0 differences). An idea that measures
   worse is dropped and recorded as dropped.
3. **Point a study at files, not repositories.** For example: "read
   `Python/specialize.c` and `Include/internal/pycore_code.h` and explain
   how `LOAD_ATTR` specializes and falls back", not "study CPython".
4. **Licenses:**

   | license | languages | rule |
   |---|---|---|
   | MIT, BSD, Apache-2.0, UPL-1.0 | Lua, LuaJIT, QuickJS, Wren, PyPy, Koka, Lean 4, Lobster, Go, Cranelift, V8, Node, Roc (UPL-1.0) | ideas freely; if code is ever adapted rather than reimplemented, its notice goes in `THIRD-PARTY.md` beside it |
   | PSF | CPython | the same as above |
   | Ruby's license (BSD-2 option) | Ruby | the same as above |
   | **GPL** | OpenJDK, anything else under it | **ideas only, never code**: GPL code in cig would force cig out under the GPL, and cig is FSL |

## Pins

The sources studied are pinned in the reference library's manifest
(`MANIFEST.tsv`: name, upstream URL, tag, commit, license, date pinned),
and the comparator binaries are built from the same pins. Each file here
names the tag and commit it read, so a number in it can always be traced
to the source and the comparator it was measured against.

## Files

| file | language | studied for |
|---|---|---|
| [lua.md](lua.md) | Lua 5.4 (and LuaJIT 2.1 for contrast) | #235 |
| [luajit.md](luajit.md) | LuaJIT 2.1: the interpreter, the trace compiler, and every file of its `src/` | #243, Part 1 |
| [released-runtimes.md](released-runtimes.md) | cig itself: its release on musl against a build of `main` and against glibc | #339, R8 |
| [calls.md](calls.md) | a call and its return: cig against Lua 5.4, CPython 3.15, QuickJS-ng, Wren and LuaJIT 2.1 | #339, R1 |
| [closures.md](closures.md) | captured variables and closures: cig against Lua 5.4, Wren, QuickJS-ng, CPython 3.15, Koka and Lean 4 | #339, R2 |
| [values.md](values.md) | the value's size and the string in it: cig against QuickJS-ng, Wren, Lua 5.4, CPython 3.15, Lean 4 and Roc | #339, R5 |
| [allocation.md](allocation.md) | a list made, read and freed, and the drop of a deep value: cig against CPython 3.15, QuickJS-ng, Lean 4 and Koka | #339, R6 |
| [kept-profile.md](kept-profile.md) | what an ordinary run may be asked to pay, what it leaves behind, and when compiling pays: cig against ART, .NET, V8, CPython and HotSpot's ideas | #339, R7 |
| [cost-model.md](cost-model.md) | one cost model for the engine, the plan and warming: cig against Jalapeño, JavaScriptCore, V8, LuaJIT and the ideas of HotSpot and Graal | #339, R9 |
| [exits-and-demotion.md](exits-and-demotion.md) | when a guess fails: what a miss costs, when a point or a body is given up, and what the next build hears of it | #339, R10 |
| [learning.md](learning.md) | whether a chooser that learns from its own timed runs is worth building: what it could gain on the counted cases, how many runs a verdict takes, and what bandits and auditing compilers did | #339, R11 |
| [adaptive-tier.md](adaptive-tier.md) | what compiling during a run, calls in place and the rest of the adaptive tier give together, on 25 programs and in the long runs, and where they give nothing | #279, S5 |
| [specializing.md](specializing.md) | whether the VM should rewrite an instruction for the one type its site has seen: cig against CPython 3.15, SpiderMonkey, Lua, LuaJIT and Brunthaler's quickening | #339, R3 |
| [dispatch.md](dispatch.md) | what is left between a `match` and threaded code, what a mispredicted dispatch costs, and what superinstructions could save: cig against CPython 3.15, Lua, LuaJIT and Ertl and Gregg | #339, R4 |
| [loaders.md](loaders.md) | machine code on macOS and Windows: what each system lets a process do, how eight engines load theirs, and one calling convention for all of them | #339, step 4c; #349 |
| [cherry/](cherry/README.md) | cig-cherry's research run, eight studies of what a just-in-time compiler has to decide that an ahead-of-time compiler does not: when to compile, collecting feedback, entering a running loop, exits, caches and signing, what the system allows, the roads not taken, what to inline; with the measurements M1 to M6, the papers, and what became of each recommendation | #279, C1 to C8 |
