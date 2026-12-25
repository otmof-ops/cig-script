<!-- SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script) -->
<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# cig-cherry: the studies C1 to C8

cig-cherry is cig's just-in-time compiler: native code for a script's hot functions, made from what the VM saw
them do, kept in the tin, and left exactly where a guess fails. [#279](https://github.com/otmof-ops/cig-script/issues/279)
is the workflow for building it, and it asks for the reading to be done first. These eight studies are that
reading: what a just-in-time compiler has to decide that an ahead-of-time compiler does not, taken apart system
by system from pinned source.

- **C1 to C7 were written on 2026-11-25,** together with six measurements of cig itself, M1 to M6, which #279
  asked for "before any reading". On that day no native cache, no `cig-cherry` and no feedback in the VM
  existed. Each study was reviewed independently and corrected, C1 to C5 twice.
- **C8 was written on 2026-12-24,** when compiling during a run had been built and the question was which calls
  to write in place.
- **They are kept as they were written.** An entry that says "today", "at this pin" or "does not exist" speaks
  of cig on its study's date (cig-script at `48d6190` and cig-compile at `1e3583e` for C1 to C7). A verdict in a
  study is a proposal. [What became of each study](#what-became-of-each-study) says which decision record took
  each one up, changed it or turned it down.

The rules every study in `docs/research/` follows are in [the README above this folder](../README.md).

## The studies

| | study | entries | take | adapt | reject | feeds |
|---|---|---:|---:|---:|---:|---|
| C1 | [When to compile: thresholds, waits, background queues and losing the race](c1-when-to-compile.md) | 19 | 2 | 16 | 1 | decisions (c), (run) |
| C2 | [Collecting feedback cheaply: V8, CPython, SpiderMonkey, JavaScriptCore, and what one write costs on the hot path](c2-collecting-feedback.md) | 19 | 3 | 13 | 3 | decisions (b), (i) |
| C3 | [Entering a loop that is already running: V8, .NET, HotSpot, JavaScriptCore, LuaJIT and CPython against 0008's resume points](c3-entering-running-loops.md) | 18 | 1 | 14 | 3 | decisions (d), (run) |
| C4 | [Exits and recompile storms: V8, JavaScriptCore, SpiderMonkey, LuaJIT, CPython, .NET, HotSpot and Truffle, against 0008's give-up rule](c4-exits-and-recompile-storms.md) | 17 | 1 | 15 | 1 | decision (d) |
| C5 | [Caches of native code and lowered modules: refusal rules, CPU features, who answers for the bytes, and collection](c5-caches-and-signing.md) | 20 | 4 | 16 | 0 | decision (f) |
| C6 | [Code generated at run time, and what the system allows: cig-cherry under hardened Linux, macOS, Windows, and the engines' own defenses](c6-generated-code-and-the-system.md) | 20 | 4 | 14 | 2 | decisions (policy), (run), (f) |
| C7 | [The roads not taken: meta-tracing and partial evaluation, against a method JIT on cig's own VM](c7-the-roads-not-taken.md) | 20 | 1 | 12 | 6 | the written reason #279 asks for |
| C8 | [Which calls to inline, behind what guard, and how often to compile again](c8-what-to-inline.md) | three answers | | | | #279's stage S5 |

One entry of C7 is marked not applicable. In the titles, "0008" is
[cig-compile's decision 0008](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0008-native-code-on-the-vms-frame.md),
native code on the VM's frame, which C1 to C7 also call "decision 0008"; their "decision 0006" and "decision 0007"
are cig-compile's too. cig-script's own records of that number are later than the studies.

## How to read an entry

An entry of C1 to C7 is one mechanism of one system, in five parts: **what it does, and why**; **for cig**
(take, adapt or reject); **what would decide it** (a rule, or a measurement that exists or is owed); **feeds**
(the issues and decisions it bears on); and **read** (the files, with the names looked for in them).

**The rules.** A verdict cites cig's rules by number. They are #256's and #279's, numbered as the studies
number them:

1. **Burns never move.** No pass reorders, merges, hoists or drops an effect. Every effect goes through the
   one kernel, journaled before it happens and undoable after.
2. **Errors happen at the same place,** with the same code and the same span as the tree-walker's.
3. **The step budget is exact:** `E515` falls on the same statement on every engine.
4. **Floats are IEEE-exact, and maps keep insertion order.**
5. **Identical behavior on every engine.** The tree-walker is the oracle; the differential suites stay at zero
   differences.
6. **Deterministic cleanup:** reference counting, no tracing collector; cleanup that can be observed never moves.
7. **Verified bytecode, never rewritten** at run time. Only verified bytecode is compiled.
8. **No memory both writable and executable.** Native code is a signed file mapped read-and-execute.
9. **`forbid(unsafe_code)` everywhere but one small crate for each job** (`cig-native` for native code),
   audited and fuzzed.
10. **Ahead of time by default.** cig-cherry compiles in its own executable; `cig` never links a compiler.

**The decisions.** #279 ends its research in a few decisions made once for the VM, stage C and cig-cherry
together. The studies name them by these labels:

| label | the decision | recorded in |
|---|---|---|
| (b) | one inline-cache and feedback format for the VM, stage C and cig-cherry | [0003](../../decisions/0003-feedback-in-the-vm.md) |
| (c) | one counter and profile format, saved to a file that feeds cig-cherry and `cigcompile build` | [0004](../../decisions/0004-warm-functions-and-the-kept-profile.md) |
| (d) | exits for guesses: the record, recompiling wider, giving up | [0008](../../decisions/0008-exits-for-guesses.md), [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md) |
| (f) | the native cache: its key, signature, refusal rules and collection | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) |
| (i) | the type lattice for proven and observed types | [0005](../../decisions/0005-one-lattice-for-proven-and-observed-types.md) |
| (run) | how cig-cherry runs: a separate process, what crosses, what happens when it is absent, slow or refused | [cig-compile's 0009](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0009-how-cig-cherry-runs.md), [0009](../../decisions/0009-a-script-is-warmed-by-its-own-runs.md), [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) |
| (policy) | what cig-cherry may do where the system restricts generated code | not recorded yet (#279's slice 6) |

**Other names the studies use.** "Study 12" or "study 15, entry 4" is one of the seventeen studies of
cig-compile's compiler study (`cig-compile/docs/research/studies/`), and "the census" is its count of what the
VM executes (`cig-compile/docs/research/data/census/`). "The library" is the reference library of pinned trees
below; a "sparse checkout" is a tree of which only some folders were fetched. "cigo" is cig-orchestrator's
`orchestrate.cig`, the largest cig script there is. A "stage c program" is one `cigcompile build` made, with
native code in a section of its own file. C5 and C6 speak of three kinds of machine: one with no rule on
generated code, one where only signed code may run, and one where no machine code may be made at run time.

## The pinned trees

Every statement about another system cites a file of a tree at one tag and one commit, as
`tree/path` (C2, C5, C6 and C8 also by line). A tree marked **ideas only** was read for what it does, at the
level of its own documents; no passage of it is quoted and no structure of it followed. From the others no passage of
fifteen words or more is quoted, and no code is copied.

| tree, as cited | what | version | commit | license | read as | read by |
|---|---|---|---|---|---|---|
| `dotnet-runtime-v11.0.0/` | [.NET runtime](https://github.com/dotnet/runtime) | `v11.0.0` | `deae2e32bf0e018e09d64597b7c59b62b73bb3ce` | MIT | ideas freely | C1, C3, C4, C5, C6, C8 |
| `art-android-17.0.0_r1/` | [ART, the Android runtime](https://android.googlesource.com/platform/art) | `android-17.0.0_r1` | `b753cf97923c3695338d21466fa14c57b480a59a` | Apache-2.0 | ideas freely | C5, C6 |
| `cpython-v3.15.2/` | [CPython](https://github.com/python/cpython) | `v3.15.2` | `5e58eaad7c58df58dfa8ea549c87996e01dd1077` | PSF-2.0 | ideas freely | C1, C2, C3, C4, C5, C6, C7 |
| `fapolicyd-v2.0.2/` | [fapolicyd](https://github.com/linux-application-whitelisting/fapolicyd) | `v2.0.2` | `b94857b4059fe3c02e3980808cf8d12d3e2a1a26` | GPL-3.0-or-later | **ideas only** | C6 |
| `go-go1.27.4/` | [Go](https://github.com/golang/go) | `go1.27.4` | `7b2881024c95a11ddb86663a616340aa3a88b67f` | BSD-3-Clause | ideas freely | C5 |
| `graal-vm-25.2.4/` | [GraalVM (Truffle)](https://github.com/oracle/graal) | `vm-25.2.4` | `b8108f6b4f51ec52651ee6e680cba64d2f939b25` | GPL-2.0-only WITH Classpath-exception-2.0 (the compiler), UPL-1.0 (the Truffle API) | **ideas only** | C4, C7 |
| `webkit-wpewebkit-2.54.3/` | [JavaScriptCore, in WebKit](https://github.com/WebKit/WebKit) | `wpewebkit-2.54.3` | `c01fbd906b1ff9cb047c4489f8f63c68135d9c1e` | BSD-2-Clause on the files cited (the tree also holds LGPL-2.0-or-later files) | ideas freely, on the BSD-2-Clause files cited | C1, C2, C3, C4, C6, C8 |
| `julia-v1.13.4/` | [Julia](https://github.com/JuliaLang/julia) | `v1.13.4` | `c1ac32ab73354bbe9bb767f91e0a2b857141fe70` | MIT | ideas freely | C5 |
| `linux-docs-v7.3/` | [the Linux kernel's documents](https://github.com/torvalds/linux) | `v7.3` | `c03c1a14507dfaf8b856c2608f9ac216021fc222` | GPL-2.0-only WITH Linux-syscall-note | **ideas only** | C6 |
| `man-pages-man-pages-6.20/` | [the Linux man pages](https://git.kernel.org/pub/scm/docs/man-pages/man-pages.git) | `man-pages-6.20` | `1bffe43b9ff4a4d8f73d33f6bd24743f4c1254d6` | various, page by page; many are copyleft | **ideas only** | C6 |
| `luajit-v2.1/` | [LuaJIT](https://github.com/LuaJIT/LuaJIT) | `v2.1` | `63c8f1a9b479ba5518cf6a170ff7729178bc3cfd` | MIT | ideas freely | C1, C4, C8 |
| `openjdk-jdk-27-ga/` | [OpenJDK (HotSpot)](https://github.com/openjdk/jdk) | `jdk-27-ga` | `815ff4dc327fe17f2433c7d115a5a503af10f3c4` | GPL-2.0-only (parts WITH Classpath-exception-2.0) | **ideas only**, nothing quoted | C1, C3, C4, C5, C8 |
| `pypy-release-pypy3.12-v8.0.1/` | [PyPy](https://github.com/pypy/pypy) | `release-pypy3.12-v8.0.1` | `d90944c94ad60bd9bbea9e86df92c756644ce9fc` | MIT | ideas freely | C7 |
| `selinux-notebook-20240430/` | [the SELinux Notebook](https://github.com/SELinuxProject/selinux-notebook) | `20240430` | `2bf1132b22d702fdf7d0ded6ac70541687063b0e` | GFDL-1.3 | **ideas only** | C6 |
| `spidermonkey-FIREFOX_160_0_1_RELEASE/` | [SpiderMonkey, in Firefox](https://github.com/mozilla-firefox/firefox) | `FIREFOX_160_0_1_RELEASE` | `58fed86b1b6864ad71b83c910a879d6f1a6b678b` | MPL-2.0 | ideas freely; reimplemented, no file adapted | C1, C2, C4 |
| `systemd-v262.2/` | [systemd](https://github.com/systemd/systemd) | `v262.2` | `63511d7283d7d0e2a2fc28075481afaf1a7be8f5` | LGPL-2.1-or-later | **ideas only** | C6 |
| `v8-15.8.62.31/` | [V8](https://github.com/v8/v8) | `15.8.62.31` | `b601a2347f005e8bfadd32f285df97ffba5cf1bd` | BSD-3-Clause | ideas freely | C1, C2, C3, C4, C5, C6, C8 |
| `wasmtime-v50.0.1/` | [Wasmtime and Cranelift](https://github.com/bytecodealliance/wasmtime) | `v50.0.1` | `c307ec81de02852d815e9849f7c89d955c03c30d` | Apache-2.0 WITH LLVM-exception | ideas freely | C5, C6 |

C8 cites its five by file name and line alone. Three trees are partial where the studies say so: V8 has no
`src/utils/`, the man pages no `man/man2const/`, and ART no `runtime/arch/`.

## The measurements

#279 asked for six measurements of cig before any reading, and the studies rest on them. All were made on
2026-11-25, with cig-script at `48d6190`, cig-compile at `1e3583e` and cigo at `e0c21a7`, built as releases are
(static, `x86_64-unknown-linux-musl`), on one x86-64 Linux laptop that was doing other work: a count repeats on
any machine, a time does not to better than a few percent. The instruments were patches made for the
measurement and never proposed for merging. Their scripts and raw rows are not in this repository; the figures
below are the ones the studies and the decision records use.

| | what it asks | how it was made | what it found |
|---|---|---|---|
| <a id="m1"></a>**M1** | How long cig scripts really run | 116 scripts (the 25 benchmark programs, examples, feature and error scripts, cig-compile's typed corpus, benchmarks of the burn kernel) on both engines: one first run in a fresh home, then 11 warm runs, each pinned to one core. cigo's 14 benchmark cases, 21 samples each. A run's phases are cig's own timing lines. | Outside the benchmark programs 71 of 79 scripts (90%) finish in under 10 ms on the VM, 74 under 50 ms, all under 1 s. The median is 1.0 ms, and the `run` phase is 2% of it. The benchmark programs' median is 9.8 ms. cigo's commands take 11.5 to 170 ms; `cigo --version` is 9.6 ms, of which 4.6 ms is loading its kept module. |
| <a id="m2"></a>**M2** | How stable types and shapes are on real scripts | The compiler study's census (a count at every site of the VM, built on cig 1.25.0), extended to keep the count of a site's executions at which each observation was first seen. Run over thirteen of cigo's commands (5,037 sites, 491,134 executions) and the benchmark programs. Counts only. | In cigo every arithmetic, index and method-call site saw one thing; 98.6% of comparison sites and 99.7% of call sites did. 16% of field sites saw two shapes and none three: guessing the commoner is wrong at 2.7% of field executions, guessing both never. Every two-shape field site had seen both by its 32nd execution; four comparison sites took until their 128th. From one command to another the commonest observation is the same at every arithmetic, field, index and method-call site, at 99.0% of comparison sites and 99.5% of call sites. |
| <a id="m3"></a>**M3** | What collecting feedback costs the VM | A prototype that records both operands' types at every arithmetic and comparison instruction of the fast loop, built three ways (always store, store when changed, behind a flag) and a control. Machine instructions in user mode from the processor's counter, 25 benchmark programs, the least of three runs. | Recording at every site costs 4.4% more instructions at the geometric mean over the 21 compute programs and 18% at the worst (`mandel` 1.181). Storing only on change: 3.9%. A flag that is off costs 2.4% by its test alone, 8.6% at the worst. One recorded operation is 14.9 machine instructions. The control costs nothing. |
| <a id="m4"></a>**M4** | What compiling one function costs | Every function of 27 scripts (the benchmark programs, the 500-line script, cigo's 1,038 functions) timed inside `cig-codegen`, at three Cranelift settings (`speed`; no mid-end optimizer; that with the single-pass register allocator), five builds each, 810 builds. The programs were then run and timed. | cigo's median function takes 1.86 ms at `speed`, 15.7 ms at the 90th percentile, 220 ms at the longest; all 1,038 take 6.6 s and make 16.1 MB of machine code. Cranelift is 87 to 89% of the time. Without the mid-end optimizer a function takes 0.81 of the time and its code runs as fast, within the machine's noise. The single-pass allocator halves the time and makes hot loops two to nine times slower. The compiler's own plan picks 30 of cigo's functions: 125 ms and 0.29 MB. |
| <a id="m5"></a>**M5** | How often native code hands back to the interpreter | cig-cherry did not exist, so this counts stage c bodies, whose inline forms guess "a number" where nothing is proven. 119 scripts, each built with a body for every function and with the plan's bodies; each body counts its entries, its failed guesses, its steps and the resume points given up. Counts only. | On the benchmark programs a guess fails 0.03 times in 1,000 steps (63 in 2,211,211 entries). On cigo, with a body for every function, 48,462 guesses failed in 28,446 entries. The give-up rule fired in none of 222 programs: half are built so that it cannot, and in the rest the two bodies that reached it, each failing once in two of its own steps, were let pass, because the rule set a body's failures against the steps of the whole run. **The rate first published for cigo, 1,384 failures in 1,000 steps, counted only the steps a body had counted when it returned. Counted again on 2026-12-20 it is 93 in 1,000 (48,462 in 520,111)**, as [decision 0008](../../decisions/0008-exits-for-guesses.md) records. The studies give the first figure. |
| <a id="m6"></a>**M6** | Warm start: what a cache is worth to a short script | Seven scripts run six ways (the tree-walker; the VM on a first run; the VM with its kept module; a bytecode program; a stage c program with the plan's functions native; one with every function native), 21 warm runs each, with cig's phases. The steps of loading a native section were timed by a second instrument. No native code was kept in the tin yet, so a program's own section stood in for a cache entry. | Keeping cigo's lowered module turns a 277 ms lowering into a 4.4 ms load. Native code costs 0.84 ms a megabyte to load (reading 0.35, its SHA-256 0.26, comparing the mapping with what was read 0.22), all at the first call and whatever part of it runs: `cigo --version` takes 7.5 ms as a bytecode program, 22.1 ms with every function native (16.1 MB), and loses 0.93 ms to the load of the plan's 30. Where a script computes, the load disappears: `fib` goes from 8.05 ms to 1.33. |

M7 and M8, which C8 names, are #279's later measurements: long-running work, and where a warmed run's time
still goes. They are not in this table.

## The papers

A study cites a paper by its key. Every one was fetched from an open source and its first page read against
its title; the link is where it was fetched from.

| key | title | authors | venue, year | from | cited in |
|---|---|---|---|---|---|
| <a id="arnold-2000"></a>`arnold-2000` | Adaptive Optimization in the Jalapeno JVM | M. Arnold, S. Fink, D. Grove, M. Hind, P. F. Sweeney | OOPSLA 2000 | <https://people.cs.umass.edu/~emery/classes/cmpsci691s-fall2004/papers/arnold00adaptive.pdf> | C1 |
| <a id="arnold-2005"></a>`arnold-2005` | A Survey of Adaptive Optimization in Virtual Machines | M. Arnold, S. J. Fink, D. Grove, M. Hind, P. F. Sweeney | Proc. IEEE 93(2), 2005 (IBM Research Report RC23143, updated May 2004) | <https://web.archive.org/web/2020id_/https://dominoweb.draco.res.ibm.com/reports/rc23143.pdf> | C1 |
| <a id="athanasakis-2015"></a>`athanasakis-2015` | The Devil is in the Constants: Bypassing Defenses in Browser JIT Engines | M. Athanasakis, E. Athanasopoulos, M. Polychronakis, G. Portokalidis, S. Ioannidis | NDSS 2015 | <https://www.ndss-symposium.org/wp-content/uploads/2017/09/09_1_2.pdf> | C6 |
| <a id="barrett-2017"></a>`barrett-2017` | Virtual Machine Warmup Blows Hot and Cold | E. Barrett, C. F. Bolz-Tereick, R. Killick, S. Mount, L. Tratt | OOPSLA 2017 (PACMPL 1) | <https://arxiv.org/pdf/1602.00602> | C1, C7 |
| <a id="blazakis-2010"></a>`blazakis-2010` | Interpreter Exploitation: Pointer Inference and JIT Spraying | D. Blazakis | Black Hat DC 2010 / WOOT 2010 (USENIX) | <https://static.usenix.org/legacy/events/woot10/tech/full_papers/Blazakis.pdf> | C6 |
| <a id="bolz-2011-allocation-removal"></a>`bolz-2011-allocation-removal` | Allocation Removal by Partial Evaluation in a Tracing JIT | C. F. Bolz, A. Cuni, M. Fijalkowski, M. Leuschel, S. Pedroni, A. Rigo | PEPM 2011 | <https://static.aminer.org/pdf/20170130/pdfs/popl/xgd0ikt3kpj4lmf7sectoabuzpyghq1r.pdf> | C7 |
| <a id="bolz-2011-runtime-feedback"></a>`bolz-2011-runtime-feedback` | Runtime Feedback in a Meta-Tracing JIT for Efficient Dynamic Languages | C. F. Bolz, A. Cuni, M. Fijalkowski, M. Leuschel, S. Pedroni, A. Rigo | ICOOOLPS 2011 | <https://web.eecs.umich.edu/~mahlke/courses/583f25/lectures/Nov17/group24_paper.pdf> | C7 |
| <a id="bolz-2015"></a>`bolz-2015` | The Impact of Meta-Tracing on VM Design and Implementation | C. F. Bolz, L. Tratt | Sci. Comput. Program. 98, 2015 (Pt. 3, pp. 408-421) | <https://tratt.net/laurie/research/pubs/papers/bolz_tratt__the_impact_of_metatracing_on_vm_design_and_implementation.pdf> | C7 |
| <a id="brunthaler-2010"></a>`brunthaler-2010` | Inline Caching Meets Quickening | S. Brunthaler | ECOOP 2010 (LNCS 6183) | <https://www.unibw.de/ucsrl/pubs/ecoop10.pdf> | C2 |
| <a id="delia-2018"></a>`delia-2018` | On-Stack Replacement, Distilled | D. C. D'Elia, C. Demetrescu | PLDI 2018 | <https://web.archive.org/web/2024id_/https://iris.uniroma1.it/retrieve/e383531a-854c-15e8-e053-a505fe0a3de9/Cono-D%27Elia_Postprint-On-stack-replacemen_2018.pdf> | C3 |
| <a id="duboscq-2013"></a>`duboscq-2013` | An Intermediate Representation for Speculative Optimizations in a Dynamic Compiler | G. Duboscq, T. Würthinger, L. Stadler, C. Wimmer, D. Simon, H. Mössenböck | VMIL 2013 (doi 10.1145/2542142.2542143) | <https://lafo.ssw.uni-linz.ac.at/pub/papers/2013_VMIL_GraalIR.pdf> | C7 |
| <a id="edgevr-super-duper-secure-mode"></a>`edgevr-super-duper-secure-mode` | Super Duper Secure Mode | J. Weston (Microsoft Browser VR) | microsoftedge.github.io/edgevr blog, 2021-08-04 | <https://microsoftedge.github.io/edgevr/posts/Super-Duper-Secure-Mode/> | C6 |
| <a id="fluckiger-2018"></a>`fluckiger-2018` | Correctness of Speculative Optimizations with Dynamic Deoptimization | O. Flueckiger, G. Scherer, M.-H. Yee, A. Goel, A. Ahmed, J. Vitek | POPL 2018 (PACMPL 2) | <https://arxiv.org/pdf/1711.03050> | C3 |
| <a id="frassetto-2017"></a>`frassetto-2017` | JITGuard: Hardening Just-in-time Compilers with SGX | T. Frassetto, D. Gens, C. Liebchen, A.-R. Sadeghi | CCS 2017 | <https://download.hrz.tu-darmstadt.de/pub/FB20/Dekanat/Publikationen/TRUST/JITGuard-authorversion.pdf> | C6 |
| <a id="gal-2009"></a>`gal-2009` | Trace-based Just-in-Time Type Specialization for Dynamic Languages | A. Gal, B. Eich, M. Shaver, D. Anderson, D. Mandelin, M. R. Haghighat, B. Kaplan, G. Hoare, B. Zbarsky, J. Orendorff, J. Ruderman, E. Smith, R. Reitmaier, M. Bebenita, M. Chang, M. Franz | PLDI 2009 | <https://si.games.ucla.edu/student-portal/assets/pdfjs-2.4.456-dist/web/compressed.tracemonkey-pldi-09.pdf> | C2, C7 |
| <a id="gawlik-2018"></a>`gawlik-2018` | SoK: Make JIT-Spray Great Again | R. Gawlik, T. Holz | WOOT 2018 | <https://www.usenix.org/system/files/conference/woot18/woot18-paper-gawlik.pdf> | C6 |
| <a id="hacks-baseline-interpreter"></a>`hacks-baseline-interpreter` | The Baseline Interpreter: a faster JS interpreter in Firefox 70 | J. de Mooij | Mozilla Hacks, 2019-08-14 | <https://hacks.mozilla.org/2019/08/the-baseline-interpreter-a-faster-js-interpreter-in-firefox-70/> | C2, C6 |
| <a id="hacks-warp-improved-js-firefox-83"></a>`hacks-warp-improved-js-firefox-83` | Warp: Improved JS performance in Firefox 83 | Jan de Mooij, Mozilla | Mozilla Hacks blog, 2020-11-13 | <https://hacks.mozilla.org/2020/11/warp-improved-js-performance-in-firefox-83/> | C2 |
| <a id="holzle-1991"></a>`holzle-1991` | Optimizing Dynamically-Typed Object-Oriented Languages With Polymorphic Inline Caches | U. Hölzle, C. Chambers, D. Ungar | ECOOP 1991 (LNCS 512) | <https://bibliography.selflanguage.org/_static/pics.pdf> | C2 |
| <a id="holzle-1992"></a>`holzle-1992` | Debugging Optimized Code with Dynamic Deoptimization | U. Hölzle, C. Chambers, D. Ungar | PLDI 1992 (doi 10.1145/143095.143114) | <https://bibliography.selflanguage.org/_static/dynamic-deoptimization.pdf> | C3 |
| <a id="holzle-1994"></a>`holzle-1994` | Optimizing Dynamically-Dispatched Calls with Run-Time Type Feedback | U. Hoelzle, D. Ungar | PLDI 1994 | <https://bibliography.selflanguage.org/_static/type-feedback.pdf> | C1, C2 |
| <a id="homescu-2013"></a>`homescu-2013` | librando: Transparent Code Randomization for Just-in-Time Compilers | A. Homescu, S. Brunthaler, P. Larsen, M. Franz | CCS 2013 | <https://www.ics.uci.edu/~ahomescu/ccs13librando_printed.pdf> | C6 |
| <a id="jandemooij-wx-jit"></a>`jandemooij-wx-jit` | W^X JIT-code enabled in Firefox | J. de Mooij | jandemooij.nl blog, 2020 | <https://jandemooij.nl/blog/wx-jit-code-enabled-in-firefox/> | C6 |
| <a id="jep-483"></a>`jep-483` | JEP 483: Ahead-of-Time Class Loading & Linking | Dan Heidinga, Ioi Lam, John Rose, Ashutosh Mehra | openjdk.org JEP, JDK 24 | <https://openjdk.org/jeps/483> | C5 |
| <a id="jep-515"></a>`jep-515` | JEP 515: Ahead-of-Time Method Profiling | Vladimir Kozlov | openjdk.org JEP, JDK 25 | <https://openjdk.org/jeps/515> | C5 |
| <a id="kotzmann-2008"></a>`kotzmann-2008` | Design of the Java HotSpot(TM) Client Compiler for Java 6 | T. Kotzmann, C. Wimmer, H. Moessenboeck, T. Rodriguez, K. Russell, D. Cox | ACM TACO 5(1), 2008 | <https://oberon.ssw.jku.at/papers/Ko08/Ko08.pdf> | C1 |
| <a id="lameed-2013"></a>`lameed-2013` | A Modular Approach to On-Stack Replacement in LLVM | N. Lameed, L. Hendren | VEE 2013 | <http://www.sable.mcgill.ca/publications/papers/2013-1/vee13-lameed.pdf> | C3 |
| <a id="larose-2023"></a>`larose-2023` | AST vs. Bytecode: Interpreters in the Age of Meta-Compilation | O. Larose, S. Kaleba, H. Burchell, S. Marr | OOPSLA 2023 (PACMPL 7) | <https://stefan-marr.de/downloads/oopsla23-larose-et-al-ast-vs-bytecode-interpreters-in-the-age-of-meta-compilation.pdf> | C7 |
| <a id="lion-2016"></a>`lion-2016` | Don't Get Caught in the Cold, Warm-up Your JVM | D. Lion, A. Chiu, H. Sun, X. Zhuang, N. Grcevski, D. Yuan | OSDI 2016 | <https://www.usenix.org/system/files/conference/osdi16/osdi16-lion.pdf> | C1 |
| <a id="maisuradze-2017"></a>`maisuradze-2017` | Dachshund: Digging for and Securing Against (Non-)Blinded Constants in JIT Code | G. Maisuradze, M. Backes, C. Rossow | NDSS 2017 | <https://www.ndss-symposium.org/wp-content/uploads/2017/09/ndss2017_05B-1_Maisuradze_paper.pdf> | C6 |
| <a id="marr-2015"></a>`marr-2015` | Tracing vs. Partial Evaluation: Comparing Meta-Compilation Approaches for Self-Optimizing Interpreters | S. Marr, S. Ducasse | OOPSLA 2015 | <https://stefan-marr.de/downloads/oopsla15-marr-ducasse-meta-tracing-vs-partial-evaluation.pdf> | C7 |
| <a id="niu-2014"></a>`niu-2014` | RockJIT: Securing Just-In-Time Compilation Using Modular Control-Flow Integrity | B. Niu, G. Tan | CCS 2014 | <https://static.aminer.org/pdf/20170130/pdfs/ccs/slm6eypktda19zo0hfhrwgxrceujfzc2.pdf> | C6 |
| <a id="ottoni-2021"></a>`ottoni-2021` | HHVM Jump-Start: Boosting Both Warmup and Steady-State Performance at Scale | G. Ottoni, B. Liu | CGO 2021 | <https://research.facebook.com/file/625625481790027/HHVM-Jump-Start-Boosting-Both-Warmup-and-Steady-State-Performance-at-Scale.pdf> | C5 |
| <a id="pep-0659"></a>`pep-0659` | PEP 659: Specializing Adaptive Interpreter | Mark Shannon | Python PEP (Final), 2021 | <https://raw.githubusercontent.com/python/peps/main/peps/pep-0659.rst> | C2 |
| <a id="pep-0744"></a>`pep-0744` | PEP 744: JIT Compilation | Brandt Bucher, Savannah Ostrowski | Python PEP (Draft), 2024, Python 3.13 | <https://raw.githubusercontent.com/python/peps/main/peps/pep-0744.rst> | C2 |
| <a id="shanbhogue-2019"></a>`shanbhogue-2019` | Security Analysis of Processor Instruction Set Architecture for Enforcing Control-Flow Integrity | V. Shanbhogue, D. Gupta, R. Sahita | HASP 2019 | <https://www.cs.wm.edu/~smherwig/readings/papers/19-hasp-cet.pdf> | C6 |
| <a id="song-2015"></a>`song-2015` | Exploiting and Protecting Dynamic Code Generation | C. Song, C. Zhang, T. Wang, W. Lee, D. Melski | NDSS 2015 | <https://www.ndss-symposium.org/wp-content/uploads/2017/09/09_2_2.pdf> | C6 |
| <a id="source-android-configure-art"></a>`source-android-configure-art` | Configure ART (dex2oat and its compiler filters) | Android Open Source Project | source.android.com docs | <https://source.android.com/docs/core/runtime/configure> | C6 |
| <a id="titzer-2024"></a>`titzer-2024` | Whose baseline compiler is it anyway? | Ben L. Titzer | CGO 2024 (doi 10.1109/CGO57630.2024.10444855) | <https://arxiv.org/pdf/2305.13241> | C7 |
| <a id="v8-cfi"></a>`v8-cfi` | Control-flow Integrity in V8 | S. Grosse-Kampmann, J. Rupprecht (V8 team) | v8.dev blog, 2023-10 | <https://v8.dev/blog/control-flow-integrity> | C6 |
| <a id="v8-jitless"></a>`v8-jitless` | JIT-less V8 | J. Rupprecht (V8 team) | v8.dev blog, 2019 | <https://v8.dev/blog/jitless> | C6 |
| <a id="v8-lite"></a>`v8-lite` | A lighter V8 (lazy feedback allocation) | T. Chrome Nordine, M. Keynes, R. McIlroy (V8 team) | v8.dev blog, 2019-09-12 | <https://v8.dev/blog/v8-lite> | C2, C6 |
| <a id="v8-sandbox"></a>`v8-sandbox` | The V8 Sandbox | S. Grosse-Kampmann and the V8 team | v8.dev blog, 2024 | <https://v8.dev/blog/sandbox> | C6 |
| <a id="webkit-speculation-in-javascriptcore"></a>`webkit-speculation-in-javascriptcore` | Speculation in JavaScriptCore | Filip Pizlo | webkit.org blog, 2020-07-29 | <https://webkit.org/blog/10308/speculation-in-javascriptcore/> | C2 |
| <a id="wurthinger-2012"></a>`wurthinger-2012` | Self-Optimizing AST Interpreters | T. Wuerthinger, A. Woss, L. Stadler, G. Duboscq, D. Simon, C. Wimmer | DLS 2012 | <https://lafo.ssw.uni-linz.ac.at/pub/papers/2012_DLS_SelfOptimizingASTInterpreters.pdf> | C7 |
| <a id="wurthinger-2013"></a>`wurthinger-2013` | One VM to Rule Them All | T. Wuerthinger, C. Wimmer, A. Woss, L. Stadler, G. Duboscq, C. Humer, G. Richards, D. Simon, M. Wolczko | Onward! 2013 | <https://lafo.ssw.uni-linz.ac.at/pub/papers/2013_Onward_OneVMToRuleThemAll.pdf> | C7 |
| <a id="wurthinger-2017"></a>`wurthinger-2017` | Practical Partial Evaluation for High-Performance Dynamic Language Runtimes | T. Wuerthinger, C. Wimmer, C. Humer, L. Stadler, C. Seaton, G. Duboscq, D. Simon, M. Grimmer | PLDI 2017 | <https://static.aminer.org/pdf/20170130/pdfs/pldi/uliued0albjjzyskqcv7phz5qtoe2abg.pdf> | C7 |
| <a id="xu-2024"></a>`xu-2024` | Deegen: A JIT-Capable VM Generator for Dynamic Languages | H. Xu, F. Kjolstad | arXiv 2024 (arXiv:2411.11469) | <https://arxiv.org/pdf/2411.11469> | C7 |

## What became of each study

One row for each main recommendation: the bullets under "What cig should carry away" in C1 to C7, and C8's
three answers. "Taken" means built or decided as proposed; "changed", built or decided in another form;
"turned down", weighed in a record and not taken; "open", in no record yet. Records without a repository's
name are cig-script's, in [`docs/decisions/`](../../decisions/).

### C1, when to compile

| recommendation | what became of it | where |
|---|---|---|
| The hot count rides the step ticks cig already counts, as one cell on `Proto` (entries 1, 3) | **Changed.** Nothing is written in the `steps` arms. The countdown those arms already keep runs to a sample point; a sample credits the function on top of the frame stack, and its fourth sample in a run makes a function warm. | [0004](../../decisions/0004-warm-functions-and-the-kept-profile.md) section 1 and "Weighed and not taken"; [0003](../../decisions/0003-feedback-in-the-vm.md) section 1 |
| A cold run does not compile: the cache comes before the compiler (entries 4, 6, 17) | **Taken.** The native cache and `cig cherry warm` were built first. Then a script was warmed by its own runs, and last a run that goes on asks for its code while it runs, once it has run as long as the question takes. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md), [cig-compile's 0009](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0009-how-cig-cherry-runs.md), [0009](../../decisions/0009-a-script-is-warmed-by-its-own-runs.md), [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) section 2 |
| The first threshold is a wait for feedback to settle, with no timer (entries 7, 8) | **Taken, then loosened.** A run asks for a compile when its profile has settled; since 0015 a run that lasts may ask before that. No start-up delay by the clock was built. | [0009](../../decisions/0009-a-script-is-warmed-by-its-own-runs.md) section 2, [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) |
| A step count favors large functions where V8's scaled budget does not: measure before choosing (entry 5) | **Changed.** Neither is a threshold. A run asks for its code when it has run for as long as the question will take, counted in samples of its steps, and the plan compiles what pays by the profile. | [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) section 2 and "Weighed and not taken"; [cost-model.md](../cost-model.md) |
| The compiler in a process of its own, plain data across, a queue of eight (entries 9 to 13, 16) | **Taken for the process, changed for the queue.** `cig-cherry` is an executable of its own. A thread inside `cig` was built beside it, measured and turned down. One compiler runs at a time in a home, and a profile is tried three times at most. | [cig-compile's 0009](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0009-how-cig-cherry-runs.md); [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) section 1; [0009](../../decisions/0009-a-script-is-warmed-by-its-own-runs.md) sections 3 and 5 |
| The give-up rule sets a body's failures against the whole run's steps: read the body's own (entries 14, 16) | **Taken.** | [#283](https://github.com/otmof-ops/cig-script/issues/283); [0008](../../decisions/0008-exits-for-guesses.md) section 4 |
| A profile and compiled entries that outlive the run, under the tin, found by the module cache's key (entry 17) | **Taken, under another name.** Both are named by the module's own hash: no other executable can compute the module cache's key. | [0004](../../decisions/0004-warm-functions-and-the-kept-profile.md) sections 5 to 11; [0007](../../decisions/0007-the-native-cache-in-the-tin.md) point 1 |
| LuaJIT's hashed table of counters (entry 2, reject) | **Stayed rejected.** | |

### C2, collecting feedback

| recommendation | what became of it | where |
|---|---|---|
| JavaScriptCore's value profile as the recorder: one write a site, merged by OR (entry 4, take) | **Taken for its shape, moved off the fast loop.** The write is made on the general path, during a recording of 256 steps, for what M3 measured. | [0003](../../decisions/0003-feedback-in-the-vm.md) sections 2 and 5, and "Weighed and not taken" |
| Not every function pays: the recorder behind a cheap test, on only where a function is warm (entries 10 to 12) | **Changed.** There is no test in either fast loop. A warm function is recorded for a stretch on the general path. M3's own proposal, a recording copy of the loop, was weighed and not taken. | [0003](../../decisions/0003-feedback-in-the-vm.md) sections 1 to 3 |
| A side table beside the bytecode, never a rewritten instruction; a per-pc form the fast loop dispatches on (entries 5, 13, 15) | **Taken for the table.** The dispatch on a form was studied again and rejected: a typed arithmetic instruction would save 2 of 41 machine instructions. | [0003](../../decisions/0003-feedback-in-the-vm.md) section 5; [specializing.md](../specializing.md) |
| One lattice as bits, with a `generic` bit, over the lowering's nine kinds (entries 4, 5, 17) | **Changed.** Sixteen bits over the eleven run-time tags, one set an operand, and no `generic` member. | [0005](../../decisions/0005-one-lattice-for-proven-and-observed-types.md) sections 1 to 4 and "Weighed and not taken" |
| The cap by kind of site: one observation, two shapes at a field (entries 9, 16) | **Taken.** A field site keeps two shapes and a mark for more; a guess is compiled on one tag an operand. Fields of several shapes later got a path of their own. | [0003](../../decisions/0003-feedback-in-the-vm.md) section 5; [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md) section 2; [0020](../../decisions/0020-native-code-asks-once-and-finds-what-was-found.md) |
| The profile reaches the compiler as plain bytes (entry 18, take) | **Taken.** | [0004](../../decisions/0004-warm-functions-and-the-kept-profile.md); [0005](../../decisions/0005-one-lattice-for-proven-and-observed-types.md) section 7; [cig-compile's 0009](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0009-how-cig-cherry-runs.md); [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md) section 6 |
| Stage C writes feedback too, through a new `Host::record` (entry 8) | **Turned down.** No helper is added to `cig-native` and native code never records; a guess that fails comes back through `again`, on the runtime's side. | [0003](../../decisions/0003-feedback-in-the-vm.md) section 7 and "Weighed and not taken" |
| CPython's rewritten instructions, V8's shared stub cache, LuaJIT's recording (entries 7, 13, 19, reject) | **Stayed rejected.** | [specializing.md](../specializing.md) |

### C3, entering a loop that is already running

| recommendation | what became of it | where |
|---|---|---|
| A loop head has to be a way in, which it was not where the code before it is native (entries 1, 8, 10) | **Taken.** Native code has ways in at its loops' heads. | [cig-compile's 0008](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0008-native-code-on-the-vms-frame.md), as [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) reads it |
| A body that arrives during a run needs a way to a frame that is running (entry 7) | **Taken.** The run never waits for the compiler, and its frames go over to native code at a sample. | [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) sections 3 and 4 |
| A guard that fails at an entry has to be counted (entry 3) | **Taken.** A leave is counted as a miss at the resume point the body was entered at; a landing whose guard always fails is closed after 64 leaves. | [0008](../../decisions/0008-exits-for-guesses.md) section 4 |
| The hand-over stays on the VM's own frame: no copy, no buffer (entries 2, 17) | **Kept.** A frame's registers lie in the same place for bytecode and native code. | [0013](../../decisions/0013-native-code-looks-at-a-value-where-it-lies.md); [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md), Context |
| A counter at the back-edge as the trigger (entries 6, 13) | **Changed.** No counter at the back-edge. A run asks by how long it has run, and its frames go over at a sample, where every frame stands at an instruction with its step count exact. | [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) sections 2 and 4 |
| The step budget stays exact where a loop is entered in its middle (entry 14, take) | **Taken.** | [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md), "What stays exact" |
| The suites force an entry at every loop head (entry 18) | **Taken as a bar:** it is the stop point of #279's stage S4. | #279 |
| LuaJIT's traces, JavaScriptCore's entry at a `catch`, HotSpot's buffer (entries 11, 12, 17, reject) | **Stayed rejected.** | |

### C4, exits and recompile storms

| recommendation | what became of it | where |
|---|---|---|
| The guess is where the cost is: guess what was observed, not "a number" (entries 2, 6) | **Taken.** Guesses are compiled from the observed sets of a profile. | [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md) sections 1 and 2 |
| The 1-in-16 rule holds a body's failures against its own steps (entry 13, take) | **Taken, then made finer.** The body's own steps first; then a pair of counts for each resume point, looked at every 64th miss. The limits were studied again and are #279's defaults. | [#283](https://github.com/otmof-ops/cig-script/issues/283); [0008](../../decisions/0008-exits-for-guesses.md) section 4; [exits-and-demotion.md](../exits-and-demotion.md) |
| An answer from `quick` is no failed guess and is not counted (entry 7) | **Kept.** | [exits-and-demotion.md](../exits-and-demotion.md) |
| A build that lost is built wider, from what its failures showed (entry 6) | **Taken.** Sets only widen and counts only rise; a value that was held on a guess that lost is held no longer. | [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md) section 5; [0008](../../decisions/0008-exits-for-guesses.md) section 7 |
| Back-off by doubling with jitter, as LuaJIT and CPython have it (entries 9, 11) | **Turned down.** The compiler's output stays a function of its input. | [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md), "Weighed and not taken" |
| The terminal is a blacklist for a function, with `E2383` (entries 10, 12) | **Open.** The record leaves both where #256 put them. Between builds, a profile is tried three times at most. | [0008](../../decisions/0008-exits-for-guesses.md) section 11; [0009](../../decisions/0009-a-script-is-warmed-by-its-own-runs.md) section 3 |
| No code is attached at an exit: a branch that turns hot is a wider build of its function (entry 15, reject) | **Stayed rejected.** | [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md) section 5 |
| A build with a body for every function counts nothing, so the give-up path needs a test of its own (entry 17) | **Kept and named.** A build for tests is still entered whatever its guesses do; zero differences with every guess forced wrong is the bar of #279's stage S5. | [0008](../../decisions/0008-exits-for-guesses.md) section 4; #279 |

### C5, caches and signing

| recommendation | what became of it | where |
|---|---|---|
| One entry for each function of a module, read when that function is first called (entries 10, 20) | **Changed in form, taken in effect.** One file a module, loaded a function at a time: a body's bytes are read, checked against the MAC of its row and mapped when a frame of it is first on top. One file a function was weighed and not taken. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) points 1 and 9 |
| The MAC under a subkey derived from the tin's master key (entry 13, take) | **Changed.** A keyed BLAKE3 under `native.key`, a random file of its own beside `module.key`. The master key would cost every run the keyring. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) point 4 |
| The mapped bytes kept from changing: a sealed memory file, else fs-verity, else the file's ownership (entries 11, 20) | **Taken for the sealed memory file alone.** A run maps a sealed copy of the checked bytes and never the tin's file. fs-verity waits for a case; trusting the file's owner was turned down. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) point 6 and "Weighed and not taken" |
| CPU features, a compiler-filter byte and a hardening-level byte in the header (entries 8, 9, 20) | **Turned down for now.** Nothing reads them: this version compiles for the baseline only. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md), "Weighed and not taken" |
| The profile's hash in the header, not in the key (entry 18) | **Taken.** | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) point 2 |
| One ordered list of refusals, and a refused entry falls back to the bytecode (entries 1 to 7, 20) | **Taken.** An entry is used only where its header's versions are the reader's; a refused entry is a miss, and the run says nothing. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) points 3 and 8 |
| Collection by Go's clock with Julia's cap (entries 15 to 17) | **Changed.** `cig tin gc` removes an entry whose module is no longer kept, one unread for 30 days, and one that is not this cig's. No cap. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) point 10 |
| A cache that is valid and wrong: count the fall-backs and mark the function (entry 14) | **Changed.** A script's runs are timed with its native code and without it, and the script goes with the faster; a run that lasts tries its functions one by one. | [0012](../../decisions/0012-a-scripts-runs-decide-its-path.md); [0017](../../decisions/0017-a-run-that-lasts-tries-its-native-code.md) |

### C6, generated code and the system

| recommendation | what became of it | where |
|---|---|---|
| The loader stays as it is; the keyed check is the runtime's, made before anything is mapped (entry 1, take) | **Taken.** `cig` signs and checks, and checked bytes are a type of their own. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) points 4 and 7 |
| A tin file can be written under its mapping: seal a copy in a memory file (entries 6, 20) | **Taken.** Measured with `vm.memfd_noexec` at 0; settings 1 and 2 are still to be measured. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) point 6 and "Done when" |
| A table of what cherry does on each kind of machine, with `E2381` where the system refuses (entries 2 to 9, 20) | **Part built, the table open.** `cig cherry warm` loads what it made once, as a run would, and reports a refusal as [`E2381`](../../ERRORS.md#e2381-the-system-does-not-let-cig-run-generated-code); a run that meets one runs its bytecode and says nothing. The table and `cig doctor`'s probes are #279's slice 6. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) points 8 and 9; [ERRORS.md](../../ERRORS.md) |
| Turning it off, by a switch beside `CIG_NATIVE=0` (entry 19, take) | **Taken, under another name:** `cig config warm on\|off` and `CIG_WARM` turn off what cig starts by itself, and `CIG_NATIVE=0` does for one run. | [0009](../../decisions/0009-a-script-is-warmed-by-its-own-runs.md) sections 2 and 8; [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) section 6 |
| Branch-target identification and signed return addresses on aarch64 (entries 10, 15, 18) | **Open.** No record takes them up. | [cig-compile#40](https://github.com/otmof-ops/cig-compile/issues/40) |
| No constant blinding while the script is the user's own (entries 16, 17) | **Kept.** Nothing blinds. | |
| macOS and Windows stay off until a record settles how code is mapped there (entries 11, 12) | **Taken up as research.** Native code loads on Linux only; what each of the two systems lets a process do is studied. | [loaders.md](../loaders.md) |
| A writable view beside the executable one, or a protection key around a write (entries 13, 14, reject) | **Stayed rejected.** What is mapped is never writable and never changed with `mprotect`. | [0007](../../decisions/0007-the-native-cache-in-the-tin.md) point 6 |

### C7, the roads not taken

| recommendation | what became of it | where |
|---|---|---|
| The written reason: a method compiler on cig's own VM, neither meta-tracing nor partial evaluation (entries 2, 7, 14 to 16, 20) | **Taken.** What was built is that: bodies and typed entries a function at a time, from the bytecode and a profile, by a compiler outside the run. | [cig-compile's 0009](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0009-how-cig-cherry-runs.md), [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md), [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) |
| CPython's copy-and-patch as a third road (entry 11, reject) | **Stayed rejected** for cherry. cig-compile's own back end reads it again among its sources. | [cig-compile's 0011](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0011-our-own-back-end.md) |
| Virtuals within a region that cannot escape (entries 3, 18) | **Open.** Nothing short-lived is left out yet. C8 took the question up again (its section 3), and what was built for its one case makes the value in a call in place; it does not leave it out. | [cig-compile's 0018](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0018-a-function-and-what-it-calls-as-one.md) section 7 |
| Declared properties on runtime helpers and builtins (entry 17) | **Open.** | |
| One table of instruction semantics for the VM, the verifier and the code generator (entries 10, 19) | **Open.** | |

### C8, what to inline

| recommendation | what became of it | where |
|---|---|---|
| A `callf` of a function of up to 30 instructions with no loop is written in place, with no guard; functions on numbers first, leaving at the call (section 3) | **Taken, with other limits.** A function on numbers of at most 40 instructions, its own small callees counted in, three deep. Where machine code cannot go on, it forgets what it did and the runtime makes the call. | [cig-compile's 0017](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0017-a-small-function-is-written-where-it-is-called.md) |
| Then callees on lists and maps, whose guards fail in the middle (section 3) | **Taken.** A function and what it calls are compiled as one; a call in place has a frame when somebody looks. | [cig-compile's 0018](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0018-a-function-and-what-it-calls-as-one.md); [0018](../../decisions/0018-a-call-in-place-has-a-frame-when-somebody-looks.md) |
| A call through a value where the profile saw one callee, behind a compare of the function; `dispatch` needs three (section 3) | **Taken.** Written for the functions the place had. | [cig-compile's 0019](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0019-a-call-through-a-value-is-written-for-the-functions-it-had.md); [0019](../../decisions/0019-a-function-called-through-a-value-can-be-in-place.md) |
| A builtin's lambda last, once the builtin's own loop is made of instructions (section 3) | **Open.** | |
| A body may grow by 200 instructions of callees, three calls deep, a recursion once (section 3) | **Changed.** 40 instructions with the callees counted in, three deep. | [cig-compile's 0017](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0017-a-small-function-is-written-where-it-is-called.md), [cig-compile's 0018](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0018-a-function-and-what-it-calls-as-one.md) |
| Compile again as it is: when the bytecode has run as long again and something is new (section 3) | **Kept.** | [0015](../../decisions/0015-native-code-comes-while-the-script-runs.md) section 2; [cig-compile's 0010](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0010-guesses-in-the-generator.md) section 5 |
| Short-lived tables only after inlining: `closures` makes a closure for one call (section 3) | **Changed.** Both of `closures`' calls are in its loop's machine code, and warmed it takes 0.535 of its cycles. The function it makes in each turn is still made, in the runtime's quick way; nothing is sunk. | [cig-compile's 0018](https://github.com/otmof-ops/cig-compile/blob/main/docs/decisions/0018-a-function-and-what-it-calls-as-one.md) section 7 |

What all of S5 gives together, on 25 programs and in long runs, is measured in
[adaptive-tier.md](../adaptive-tier.md).
