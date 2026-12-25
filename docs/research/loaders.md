# Machine code on macOS and Windows

What the two systems let a process do with machine code, how eight engines live with it, and what cig builds from that (#339, step 4c; #349; otmof-ops/cig-compile#144, O6). A compiled program loads its native code on Linux and, on x86-64, on Windows and macOS; a script's kept native code is still Linux's, and everywhere else the bytecode runs.

Sources are cited as `tree/path:line` in the pinned reference library ([README](README.md), "Pins"), and by address for a system's own document. Every cited line was looked up again by a script. cig's own code is named by file and function, since lines move. What was reasoned, and neither measured nor cited, is in section 8, and nothing is built on it before it was measured.

Three trees of the library are partial. `llvm-project-llvmorg-23.1.6` has no `llvm/lib/Target`, so the two LLVM facts below come from upstream `main` and not the pinned tag. `v8-15.8.62.31` has no `src/base` and no `unwinding-info-win64.cc`. `rust-1.100.0` has no `library/` and no `tests/`.

## 1. The answers

| # | Question | Answer |
|---|---|---|
| 1 | One convention per processor, same bytes on three systems? | Yes for cig's code as it is made today. One hazard is on the Rust side on Windows x86-64 (the red zone), and it has a one-flag fix. No engine in the library ships the same bytes across systems. |
| 2 | macOS, Apple silicon | The cache route for both uses, measured to work as written: anonymous memory, writable, then executable once, then the maximum protection lowered and read back. A page of an unsigned file maps and runs there too, which was expected to be refused; it is no route for code, for Intel's reason (row 3). |
| 3 | macOS, Intel | Same cache route, measured to work as written. The Linux file mapping works too, but macOS lets a running program's file be written, so it is no route for code. No per-thread protection exists there. |
| 4 | Windows | A read and execute view of a file section for a program; a page-file section written through one view, then mapped read and execute and left with no handle at all, for the cache. One fixed unwind record covers every x86-64 function. Under Arbitrary Code Guard neither loads. |
| 5 | Keys | The system can stay out of the code's key. Wasmtime, .NET and Julia put it in because their code differs by system; cig's would not. |
| 6 | What cig builds | The convention first, then Windows x86-64, Windows on ARM, macOS Intel, macOS Apple silicon. Section 7. |

## 2. One calling convention per processor

**Today.** Entries, bodies, the helpers' table and the functions between a body and the runtime are declared with one macro, `native!` (`crates/cig-native/src/loader.rs`): `extern "sysv64"` on x86-64 and `extern "C"` on aarch64, which is step 0 of section 7. Before it they were `extern "C"` on both. cig-compile's x86-64 back end takes arguments in `RDI RSI RDX RCX R8 R9`, keeps `RBX` and `R12` to `R15`, and keeps no float register (`crates/cig-codegen/src/own/emit.rs`). Its aarch64 back end keeps `x19` to `x28` and `d8` to `d15` (`own/a64/emit.rs`).

**The proposal holds.** Rust accepts `sysv64` on every x86-64 target (`rust-1.100.0/compiler/rustc_target/src/spec/abi_map.rs:181`) and lowers it to LLVM's `X86_64_SysV` (`rust-1.100.0/compiler/rustc_codegen_llvm/src/abi.rs:832`). What could stand against it, one by one:

| Concern | Finding |
|---|---|
| `x18` | Apple: "The platforms reserve register x18" (developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms). Windows: it points to the TEB (learn.microsoft.com/cpp/build/arm64-windows-abi-conventions). cig never names it, and a test holds that. |
| `gs`, `fs`, the TEB | cig's x86-64 encoder has no segment prefix and no system instruction. |
| Shadow space | Not used. With `sysv64` on both sides, neither the body nor a helper expects the 32 bytes. Cranelift reserves them only for its Windows convention (`wasmtime-v50.0.1/cranelift/codegen/src/isa/x64/abi.rs:110`). |
| `xmm6` to `xmm15`, `RSI`, `RDI` | Windows keeps them over a call (learn.microsoft.com/cpp/build/x64-software-conventions). cig's code does not. LLVM gives a `X86_64_SysV` call the mask `CSR_64_RegMask` whatever the target (upstream `llvm/lib/Target/X86/X86RegisterInfo.cpp`, `getCallPreservedMask`), so the Rust function that calls a body saves them itself. A test has to show it, section 7. |
| Red zone | cig's code writes nothing below the stack pointer: every function opens a frame, and the probe below it only reads. **The hazard is the Rust glue on Windows.** LLVM grants the red zone by the function's convention, not by the system: `return Is64Bit && !IsWin64CC && !Fn.hasFnAttribute(Attribute::NoRedZone)` (upstream `X86FrameLowering.cpp`, `has128ByteRedZone`). Windows says "All memory beyond the current address of RSP is considered volatile" (learn.microsoft.com/cpp/build/stack-usage). A `sysv64` helper that LLVM makes a leaf could keep a value there. |
| Apple's stack arguments | Apple packs stack arguments and has the caller extend values under 32 bits (Apple page above). The boundary has at most four arguments, all `u32`, `u64` or pointers, all in registers. Calls between cig's own functions use 8-byte slots on both sides. |
| Stack probes | cig reads each page of a frame over 4,096 bytes from the top down, which is Windows' rule on ARM (ABI page above). One gap: Windows on ARM says "4k or more", and cig probes only above 4,096. |
| Stack alignment | Sixteen at every call on all three. |
| A panic in a helper | Caught in the glue before any frame of cig's is walked, and resumed after the body returned (`loader.rs`). The convention does not change that. |
| Debugger, crash report | The frame chain serves on macOS. Windows needs a table, section 5. |

**Fix for the red zone:** build the crates that hold the glue with `-C no-redzone=yes` for Windows x86-64 (`rust-1.100.0/compiler/rustc_session/src/options.rs:2283`). cig-script says it in `.cargo/config.toml`, for `cfg(all(target_arch = "x86_64", target_os = "windows"))`. The glue is generic over the runtime's host, so its code is made in the crate that names the host, and cargo reads the configuration of the workspace that is built, not of a dependency: cig-compile, whose runtime links the same glue, has to say the same in its own.

**What the compiler does without the flag, read here (rustc 1.99.1).** A `sysv64` function that calls nothing and keeps two words on the stack was compiled for three targets. For `x86_64-unknown-linux-gnu` it keeps them below the stack pointer (`movq %rdi, -16(%rsp)`). For `x86_64-pc-windows-gnu` and `x86_64-pc-windows-msvc` it lowers the stack pointer first (`subq $24, %rsp`), with the flag and without it. So this compiler did not give that function a red zone on Windows; the rule quoted above is not all that decides it, and what else does was not read. The flag stays: with it every function carries LLVM's `noredzone` (seen in the IR of `cig-native` built for Windows), so that nothing below the stack pointer is used no longer rests on what one function showed.

**Who does this already.** Nobody in the library, at the boundary. Wasmtime is nearest: its code calls itself in one convention on every system (`wasmtime-v50.0.1/crates/cranelift/src/lib.rs:201-222`), but what the host calls uses the system's own (`lib.rs:188-189`), and an artifact is refused on another system (`crates/wasmtime/src/engine/serialization.rs:225-230`). Rust's EFI target is the mirror case, the Windows convention on a host that is not Windows (`rust-1.100.0/compiler/rustc_target/src/spec/targets/x86_64_unknown_uefi.rs:5`).

## 3. macOS on Apple silicon

**Mapping a page of an unsigned file as code.** No Apple document read here states the rule. Apple says "Apple silicon enables memory protection for all apps, regardless of whether they adopt the Hardened Runtime" (developer.apple.com/documentation/apple-silicon/porting-just-in-time-compilers-to-apple-silicon). A web search returned only reports of processes killed for an invalid page. **Measured 2026-12-26 on `macos-latest`:** a page of a file with no signature, mapped private, read and execute, is mapped, and its code runs and returns; the same in a process signed by the linker alone and in one signed ad hoc with the runtime option. So the Linux call is not refused there. What was killed in those reports is a process whose own signed pages changed, and that was measured too: a program whose file was opened for writing while it ran is ended at its next start (`SIGKILL`).

**What `MAP_JIT` gives** (same Apple page):
- The protection is per thread: "a thread cannot write to a memory region and run instructions in that region at the same time". Another thread may be writing while one runs.
- The entitlement `com.apple.security.cs.allow-jit` "is required only when an app adopts the Hardened Runtime capability".
- With both, a process "can only create one memory region with the MAP_JIT flag set".
- A callback allow-list (`pthread_jit_write_with_callback_np`) fixes which code may write. It needs the entitlement `com.apple.security.cs.jit-write-allowlist`.

**What each engine does:**

| Engine | Mechanism |
|---|---|
| V8 | Per-thread switching, and it assumes the entitlement (`v8-15.8.62.31/src/common/code-memory-access.h:68-79`). |
| SpiderMonkey | `MAP_JIT` with all three permissions and per-thread switching (`spidermonkey-FIREFOX_160_0_1_RELEASE/js/src/jit/ProcessExecutableMemory.cpp:483-488`, `:511-514`, `:999`). It notes that since macOS 11.2 `mprotect` cannot change such pages (`:479-481`). |
| JavaScriptCore | Per-thread switching where supported (`webkit-wpewebkit-2.54.3/Source/JavaScriptCore/jit/ExecutableAllocator.cpp:417-420`). Otherwise two mappings of one region, with the maximum protection of each lowered (`:315`, `:336`, `:340`). |
| LuaJIT | `MAP_JIT` and per-thread switching when built for the hardened runtime, else `mprotect` (`luajit-v2.1/src/lj_mcode.c:117-122`, `:140`, `:155-158`). |
| HotSpot | Per-thread switching (`openjdk-jdk-27-ga/src/hotspot/share/runtime/thread.inline.hpp:63-76`). |
| OTP | One mapping with `MAP_JIT`; two mappings called "horribly slow" (`otp-OTP-29.1.3/erts/emulator/beam/jit/beam_jit_main.cpp:188-195`). |
| .NET | No second mapping on Apple; it probes whether `MAP_JIT` is needed and uses it then (`dotnet-runtime-v11.0.0/src/coreclr/minipal/Unix/doublemapping.cpp:147-151`, `:166-195`, `:236-241`). |
| Wasmtime | Writable anonymous memory, then `mprotect` to read and execute, once (`wasmtime-v50.0.1/crates/wasmtime/src/runtime/vm/sys/unix/mmap.rs:140-192`). No `MAP_JIT` in `sys/unix`. |

**Which cig follows.** The engines that use `MAP_JIT` patch code for the life of the process. cig writes once, so Wasmtime's sequence fits. JavaScriptCore's `vm_protect(..., true, VM_PROT_READ | VM_PROT_EXECUTE)` (`ExecutableAllocator.cpp:336`) is the stand-in for a seal: the maximum protection only goes down. `mach_vm_region` reports it, which stands in for reading the seals back.

**Measured on Intel, where the same route is taken (section 4).** Every step is as proposed: the code runs after one `mprotect`; `vm_protect` lowers the maximum (`KERN_SUCCESS`); `mach_vm_region` reads back read and execute for both; after that `mprotect` to read and write is refused (error 13), `vm_protect` is refused (`KERN_PROTECTION_FAILURE`), a write ends the process (`SIGBUS`), and the code still runs. With `MAP_JIT` the answers are the same there. **Apple silicon answers the same** (measured 2026-12-26 on `macos-latest`, pages of 16,384 bytes): called after one `mprotect`; the maximum lowered (`KERN_SUCCESS`) and both protections read back as read and execute; `mprotect` (error 13) and `vm_protect` (`KERN_PROTECTION_FAILURE`) refuse to raise it; a write ends the process (`SIGBUS`); the code runs after the lowering. With `MAP_JIT` the same, step for step. `Mapped::of_bytes` itself, armed, was called there and returned, a panic in a helper under its frame was caught at the glue, and a backtrace was cut at the body's frame (3 frames), as on Intel.

**What it asks of the binary.** Without the hardened runtime: no entitlement. With it: `allow-jit` plus `MAP_JIT`, or `allow-unsigned-executable-memory` (developer.apple.com/documentation/security/hardened-runtime). .NET's probe shows the refusal is an error, `EACCES`, and not a kill (`doublemapping.cpp:174-184`).

**A stronger later step.** Put the code in a segment of the program's Mach-O that an ad-hoc signature covers, so the system maps it at start. Go's linker writes that signature itself, with no Apple tool (`go-go1.27.4/src/cmd/internal/codesign/codesign.go:5-10`, `:207`, `:227`).

## 4. macOS on Intel

- There is no per-thread protection: "The pthread_jit_write_protect_np API is not available on Intel" (`ProcessExecutableMemory.cpp:490-493`), and OTP says `MAP_JIT` there gives "unprotected RWX pages" (`beam_jit_main.cpp:193-194`).
- Memory protection applies "only for apps that adopt the Hardened Runtime" (Apple's page on just-in-time compilers). The Linux file mapping may therefore work as it is. Measure it. **Measured 2026-12-26 on `macos-15-intel`:** a page of a file that has no signature maps read and execute and runs.
- **A running program's file can be opened for writing there** (same run: the open is given, where Linux answers "text file busy" and Windows a sharing violation). So what `Mapped::arm` asks of its caller, that the file does not change under the mapping, has nothing of the system's behind it on macOS. What a private mapping reads once its file is written was asked once (`mac-file-written-under`, the same runner, a page the process had read before the write): it kept its byte. That is one page in one state, and nothing rests on it. A compiled program's code therefore takes the cache's route on Intel too: read, checked, copied into anonymous memory (section 7, step 5).
- **A program that has a signature must not have its own file opened for writing.** In the run under an ad-hoc signature with the runtime option, the three questions asked after the probe had opened its own file for writing were each ended at their start (`SIGKILL`, before the program's first line), and every question before it ran. That order was the evidence, and the probe then asked it by itself: with the question moved to the end, `panic`, `trace` and `fault` ran under the signature, and a process started after it (`started-after`) was ended at its start; without a signature it started (measured 2026-12-26 on `macos-15-intel`). For cig it means: nothing replaces a signed cig by writing into its file. A new file is renamed over it.
- .NET refuses its two mappings under Rosetta (`doublemapping.cpp:58-62`). An x86-64 cig on Apple silicon is a case of its own.

## 5. Windows

**Who does which:**

| Engine | Mechanism | No page both writable and executable | Nothing writes after the check |
|---|---|---|---|
| SpiderMonkey | `VirtualAlloc` reserve, commit, protection flipped (`ProcessExecutableMemory.cpp:316`, `:381`, `:978-980`) | yes | no, it flips back |
| LuaJIT | `VirtualAlloc`, `VirtualProtect` (`lj_mcode.c:86-106`) | when its security option is on | no |
| Wasmtime | A file section, a copy-on-write and execute view, then `VirtualProtect` (`wasmtime-v50.0.1/crates/wasmtime/src/runtime/vm/sys/windows/mmap.rs:98-146`, `:227`) | yes | no; the file is not held |
| .NET | A page-file section, an executable view and a writable view of the same pages (`dotnet-runtime-v11.0.0/src/coreclr/minipal/Windows/doublemapping.cpp:71-77`, `:189`, `:206-210`) | yes, per view | no; the writable view is taken again at will |

None keeps the second property by the system's own refusal. cig takes .NET's object and Wasmtime's file mapping, and leaves out the writable half of each.

**Holding a file.** Microsoft recommends "that files you intend to map be opened for exclusive access", and a `PAGE_EXECUTE_READ` section needs a handle with `GENERIC_READ` and `GENERIC_EXECUTE` (learn.microsoft.com/windows/win32/api/memoryapi/nf-memoryapi-createfilemappingw). Open with `FILE_SHARE_READ` alone and keep the handle for as long as the view. `FILE_FLAG_DELETE_ON_CLOSE` is not needed: the cache's section has no file.

**The view's offset** must be a multiple of the allocation granularity (learn.microsoft.com/windows/win32/api/memoryapi/nf-memoryapi-mapviewoffile). The section's own alignment, 65,536, covers it (`crates/cig-native/src/format.rs`).

**Arbitrary Code Guard.**
- Found out before: `GetProcessMitigationPolicy` with `ProcessDynamicCodePolicy`, field `ProhibitDynamicCode` (learn.microsoft.com/windows/win32/api/winnt/ns-winnt-process_mitigation_dynamic_code_policy).
- What happens: the call fails with `ERROR_DYNAMIC_CODE_BLOCKED` and the process lives (`chromium-158.0.8127.88/sandbox/win/src/process_mitigations_dyncode_unittest.cc:307-308`).
- Chromium's test notes that only a view asked for as both executable and writable is refused: "Any other access request will succeed even with the mitigation enabled" (`:97-98`, `:137-138`). **It does not hold for a view asked for as executable.** Measured 2026-12-26 on `windows-latest` and `windows-11-arm`: with the policy set by the process on itself, `MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE)` is refused with error 1655 for a file's section and for a page-file section alike, and the process lives. So under the guard no native code loads by either route: cig asks the policy first, names it, and runs the bytecode.

**Control Flow Guard.** No registration is needed. "The default behavior for executable pages allocated is to be marked valid call targets for CFG"; `FILE_MAP_TARGETS_INVALID` is the opt-out (MapViewOfFile page). Rust adds the checks only under `-C control-flow-guard` (`rust-1.100.0/compiler/rustc_codegen_llvm/src/context.rs:386-402`).

**Unwind tables.** Microsoft: a function that allocates stack or calls "requires a function table entry", and for generated code "Failure to do so results in unreliable exception handling and debugging" (learn.microsoft.com/cpp/build/stack-usage, learn.microsoft.com/cpp/build/exception-handling-x64). Without an entry the walker assumes a leaf and takes `[RSP]` as the return address (same page, "Unwind procedure", step 2).

| Case | Without a table |
|---|---|
| A leaf that never throws | Nothing breaks. cig's functions are not leaves by that definition. |
| A panic in a helper, caught at the glue | Nothing breaks: the search goes up from the helper through Rust frames, which have tables, and stops at the glue. Measured, section 8, point 8. |
| A stack trace | Cut at the first cig frame. Measured: the standard library's backtrace, taken in a helper under a body's frame, has 6 frames where the whole stack has 15. |
| A hardware fault in cig's code | The search goes wrong at the faulting frame; the process ends with a poor crash record. Measured on x86-64: a walk from the fault takes the saved `rbp` for a return address. |

With a record the trace is whole (15 frames) and the walk from a fault goes body, program, system, on both processors (measured 2026-12-26 on `windows-latest` and `windows-11-arm`). So the record is registered from the first loader on, not added later.

**The fix is small on x86-64.** Every function of cig's begins `push rbp; mov rbp, rsp`, so one record with two codes covers the whole mapping. SpiderMonkey does exactly this (`ProcessExecutableMemory.cpp:135-166`, registered at `:284`). Wasmtime and Julia use `RtlAddFunctionTable` (`wasmtime-v50.0.1/crates/wasmtime/src/runtime/vm/sys/windows/unwind64.rs:29-33`, `julia-v1.13.4/src/debuginfo.cpp:224-226`); .NET uses the growable form (`dotnet-runtime-v11.0.0/src/coreclr/vm/codeman.cpp:237`). The record's offsets are 32 bits from one base, so it must lie in the mapping; SpiderMonkey keeps a page inside the region for it (`:204-207`). On ARM a record covers at most 1 MiB (`:210-215`), so cig needs one per function, from the body table.

**What a process can still do to its own view.** `VirtualProtect` refuses `PAGE_READWRITE` and `PAGE_EXECUTE_READWRITE` for a read and execute view, of a file's section and of a page-file section (error 87). It does not refuse `PAGE_EXECUTE_WRITECOPY` for the view of a file: the process then has pages it can write, which are a copy of its own (measured 2026-12-26 on `windows-latest` and `windows-11-arm`; that the file keeps its bytes is the probe's `win-file-copy-write`). Linux is the same: `mprotect` makes a private mapping of a file writable, and the file is not written (measured 2026-12-26 on Linux 7.0, x86-64, this study's own machine: the probe's `linux-private-mprotect`). So the guarantee is not that a process cannot get a writable copy of its code. It is this: cig never asks for one, no page is ever both writable and executable by what cig does, and nothing outside the process can change what is mapped, since the file is held against writers and the section has no handle and no name. The view of a page-file section takes write-copy too, `PAGE_EXECUTE_WRITECOPY` and `PAGE_WRITECOPY` alike, and a byte written so changes the process's copy and never the file (`win-file-copy-write`). `SEC_NO_CHANGE` is no way out: `CreateFileMappingW` refuses it (error 87) for a file and for the page file. All measured 2026-12-26 on `windows-latest` and `windows-11-arm` (section 8, points 14 and 15).

**`FlushInstructionCache`.** "Applications should call FlushInstructionCache if they generate or modify code in memory" (learn.microsoft.com/windows/win32/api/processthreadsapi/nf-processthreadsapi-flushinstructioncache). Call it for the cache's section on both processors, as LuaJIT, Wasmtime and OTP do (`lj_mcode.c:50`, `wasmtime-v50.0.1/crates/jit-icache-coherence/src/win.rs:39`, `beam_jit_main.cpp:457`). A file view the process never wrote is not that case; calling it costs nothing.

## 6. Keys

| Engine | In the key |
|---|---|
| Wasmtime | Version text, processor, **system**, compiler flags (`serialization.rs:118-124`, `:213-231`) |
| .NET | The machine number combined with a number for the **system** (`dotnet-runtime-v11.0.0/src/coreclr/inc/pedecoder.h:102-117`) |
| Julia | Format, **system** name, processor, commit (`julia-v1.13.4/src/staticdata_utils.c:704-716`, `:1013-1020`) |
| V8 | Version hash, source hash, flag hash (`v8-15.8.62.31/src/snapshot/code-serializer.cc:792-794`) |
| HotSpot | The build's identity, and the processor's features for its code cache (`openjdk-jdk-27-ga/src/hotspot/share/cds/filemap.cpp:680-690`, `share/code/aotCodeCache.cpp:481-501`) |

The three that name the system emit different code for each. If cig's bytes are the same, the footer's processor and interface numbers are enough, and the cache entry's versions and MACs stand as they are ([the format](../../crates/cig-native/README.md)). One thing still differs by build: the runtime's value layout, which `value::agrees` already checks at run time.

## 7. What cig builds, in order

**Step 0, the convention.** Declare the entry, the body, the helpers' table and the glue `extern "sysv64"` on x86-64 and `extern "C"` on aarch64. On Linux no byte changes. Add `-C no-redzone=yes` for Windows x86-64. Done, in one macro; the glue is compiled on every system now, where it was Linux's alone.
- Test, on every runner: a fixture body that writes every float register and every register `sysv64` lets it lose, entered from a Rust function that holds live values in them. It needs no loader: the target's assembler puts the body into the test program, and it is called where it lies (`crates/cig-native/src/loader/tests.rs`, `convention`: `what_the_system_keeps_is_kept_over_a_body_that_loses_all_it_may`).
- Test: the panic-in-a-helper test, on every runner the same way (`a_panic_in_a_helper_is_resumed_once_the_body_has_returned`). The body it runs has no unwind record, which is point 8 of section 8.

**One way in on Windows and macOS (decided, and built).** A compiled program's section and a kept entry both go through `Mapped::of_bytes` (steps 2 and 4): the bytes are read from the file once, compared with their signed hash as on Linux, and copied. Step 1 below, a view of the program's own file, is not built. It would save the copy at a program's start and costs an open of its own, a check that the file is the process's image, and a second set of guarantees to keep. What the copy costs was measured on Linux, where both ways exist (`Mapped::map` of a file against `Mapped::of_bytes`, medians of 2,000, one core, a loaded machine): from the file about 1.5 microseconds whatever the length; as a copy 7 to 9 microseconds for 16 KiB, 15 for 64 KiB, 47 for 256 KiB, 182 for 1 MiB. So for a section of some tens of kilobytes the copy is 5 to 15 microseconds a start, before the pages a file's mapping would still have to read in. Windows' own numbers were not taken.

**Step 1, Windows x86-64, a compiled program.** Not built (see above); what was measured of it stands as measured.
1. `CreateFileW` on the program's own file: `GENERIC_READ | GENERIC_EXECUTE`, `FILE_SHARE_READ`.
2. `CreateFileMappingW`, `PAGE_EXECUTE_READ`, no name.
3. `MapViewOfFile`, `FILE_MAP_READ | FILE_MAP_EXECUTE`, at the section's offset.
4. `arm`'s comparison, as today.
5. `RtlAddFunctionTable` with the one record, which cig-compile writes in the padding after the code.

- Guarantee: the view is of a file, read and execute from the start, never changed.
- Weaker than Linux: nothing. Writers are refused while the handle is open, which Linux does not give.
- Test: `VirtualQuery` reports `PAGE_EXECUTE_READ` and `MEM_MAPPED`; `VirtualProtect` to `PAGE_READWRITE` and to `PAGE_EXECUTE_READWRITE` fails; opening the file for writing fails while it is mapped. All measured (section 8, points 4 and 5). `VirtualProtect` to `PAGE_EXECUTE_WRITECOPY` is done, which is section 5's "What a process can still do to its own view".

**Step 2, Windows x86-64, the cache.** Corrected by what was measured: no handle is kept.
1. `GetProcessMitigationPolicy(ProcessDynamicCodePolicy)`: where the process prohibits dynamic code, stop here and say so.
2. `CreateFileMappingW(INVALID_HANDLE_VALUE, PAGE_EXECUTE_READWRITE)`, no name.
3. `MapViewOfFile(FILE_MAP_WRITE)`, copy the checked bytes and the record, `UnmapViewOfFile`.
4. `MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE)` on the same handle.
5. `CloseHandle`. The view keeps the section alive; with no handle and no name, nobody can ask for another view of it.
6. `VirtualQuery` read back (`PAGE_EXECUTE_READ`, `MEM_MAPPED`), `FlushInstructionCache`, compare, register the table.

- Guarantee: no view is both writable and executable; the pages are written before any executable view exists; after step 5 there is no way to a second view.
- Why not a handle with less access, as first written here: a handle with read and execute access, duplicated with `SECTION_MAP_WRITE` asked for, gives a handle whose view can be written (measured 2026-12-26 on `windows-latest` and `windows-11-arm`, the probe's `win-section-more-access`). A handle's access is no guarantee inside the process.
- Weaker than Linux: there is no seal to read back. What stands in for it is that the section cannot be reached. Between steps 2 and 5 a process that may duplicate this one's handles could take one, and keep a way to write the pages; such a process may write this one's memory anyway. What `VirtualProtect` does with `PAGE_EXECUTE_WRITECOPY` on this view is not measured yet (section 8, point 15).
- Test: `VirtualQuery` as read back; `VirtualProtect` to `PAGE_READWRITE` and `PAGE_EXECUTE_READWRITE` fails; the code runs with every handle closed (the probe's `win-closed-*`).
- Built: `Mapped::of_bytes` in `crates/cig-native/src/loader.rs`. Measured 2026-12-26 on `windows-latest`: its code runs (`loader-bytes-call`), a panic in a helper under its frame is caught and resumed, a backtrace taken there is whole (15 frames) by the record `arm` registers, and under Arbitrary Code Guard it is refused by name with error 1655 before anything is tried. A compiled program for `x86_64-pc-windows-*` loads through it.

**Step 3, Windows on ARM, both.** The same calls. `FlushInstructionCache` always. One unwind record per function. Probe frames of exactly 4,096 bytes. The record's packed form (flag 1, a frame pair and no other register, the frame in units of sixteen bytes) is taken by the system and walks right for `stp x29, x30, [sp, #-N]!; mov x29, sp` (measured 2026-12-26 on `windows-11-arm`).

**Step 4, macOS, the cache, both processors.**
1. `mmap`, anonymous, private, read and write.
2. Copy the checked bytes.
3. `mprotect` to read and execute, once.
4. `sys_icache_invalidate` (Apple: "Always call" it before running a recently updated page).
5. `vm_protect` with the maximum flag set, read and execute.
6. `mach_vm_region`: give the mapping out only when both protections read back as read and execute.
7. Compare.

- Weaker than Linux: the memory is anonymous, and it is changed with `mprotect` once. No page is ever both writable and executable.
- Test: `mprotect` to writable fails afterward, and so does `vm_protect`.
- Built: `Mapped::of_bytes` in `crates/cig-native/src/loader.rs`. Its seven steps are measured one by one on both processors (`mac-anon-*`, 2026-12-26, `macos-15-intel` and `macos-latest`), under the signature cargo's build has (none on Intel, the linker's on Apple silicon) and under an ad-hoc one with the runtime option, with no entitlement in any. The function itself ran on both the same day (`loader-bytes-call`, `-panic`, `-trace`), in both runs. A compiled program and a kept entry load through it on both (`loader::LOADS`).

**Step 5, macOS, a compiled program.** Step 4's route on bytes read from the program's file, on both processors, and say so. The Linux call, a private mapping of the program's own file, is measured to work on both (point 1), and is not taken on either, for three reasons that were each measured. The system lets a running program's file be opened for writing, where Linux and Windows refuse. A program with a signature whose file was opened so is ended at every later start, so nothing that touches the file is safe to build on. And the one thing the mapping would add, that the code is the file's and not a copy, the system does not hold: the mapping kept its byte when the file was written under it, for one page that had been read, which says what a page already in memory does and nothing of the next one. The copy costs microseconds (above). The signed segment (section 3) is the follow-up.

**Falling back.** Every refusal is `MapError::Refused` with the system's error, and the script runs its bytecode, as on Linux today ([the format](../../crates/cig-native/README.md), "When the system refuses"). One line under the existing verbose output: `native code not loaded: <call>: <error>; running bytecode`. Under Arbitrary Code Guard, ask the policy first and name it: the system refuses the executable view there whatever came before (measured, section 5).

**What CI can and cannot show:**

| Runner | Shows | Cannot show |
|---|---|---|
| `windows-latest` | Steps 0 to 2; Arbitrary Code Guard, by a child that sets the policy on itself as Chromium's sandbox does (`chromium-158.0.8127.88/sandbox/win/src/process_mitigations.cc:231-233`) | Policies an administrator sets; a crash report's quality |
| `windows-11-arm` | Step 3 | The same |
| `macos-15-intel` | Steps 4 and 5; whether the file mapping works; the same under an ad-hoc signature with the runtime option | The hardened runtime with a real identity; notarization |
| `macos-latest` | Steps 4 and 5; whether an unsigned file page runs | The same; Rosetta, unless the image has it |

## 8. What has to be measured first

None of these is confirmed here. Each is a question to a system, and gets an experiment on that system before anything rests on the answer.

1. **Apple silicon, an unsigned file page mapped executable.** Expected to be refused or killed. No Apple document was found. Measure on `macos-latest`, in a child process. **Measured 2026-12-26 on `macos-latest`: it maps, and the code runs and returns 42,** under the linker's signature and under an ad-hoc one with the runtime option. The expectation was wrong. On Intel (measured the same day on `macos-15-intel`) it maps and runs too. Section 7, step 5, says why the file mapping is still not taken.
2. **Lowering the maximum protection after `mprotect`, and reading it back, on anonymous memory without `MAP_JIT`,** on both processors. JavaScriptCore does it on a remapped region; SpiderMonkey's note on macOS 11.2 concerns `MAP_JIT` pages. Measure. **Measured 2026-12-26 on `macos-15-intel`:** it is lowered (`KERN_SUCCESS`) and reads back read and execute, now and at most; `mprotect` (error 13) and `vm_protect` (`KERN_PROTECTION_FAILURE`) to read and write are refused after it, a write ends the process with `SIGBUS`, and the code runs before and after. The same with `MAP_JIT`, and the same under an ad-hoc signature with the runtime option. **Measured the same day on `macos-latest`:** the same answers, call for call, on pages of 16,384 bytes, with and without `MAP_JIT`, under the linker's signature and under the runtime option.
3. **Arbitrary Code Guard and a read-and-execute view.** Chromium's comment says it passes; Microsoft's page does not say. The same question for step 2's section, which was writable once. Measure both. **Measured 2026-12-26 on `windows-latest` and `windows-11-arm`:** neither passes. `MapViewOfFile(FILE_MAP_READ | FILE_MAP_EXECUTE)` is refused with error 1655 on both routes, and the process lives.
4. **`VirtualProtect` cannot make a read-and-execute view writable.** Reasoned from "All mapped views of the object must be compatible with this protection". Measure. **Measured 2026-12-26 on `windows-latest` and `windows-11-arm`:** `PAGE_READWRITE` and `PAGE_EXECUTE_READWRITE` are refused (error 87) for the view of a file's section and of a page-file section. `PAGE_EXECUTE_WRITECOPY` is done for the view of a file's section. A second view with `FILE_MAP_WRITE` is refused (error 5) for the file's section, and for a section's handle that has read and execute access only; but that handle, duplicated with write access asked for, gives one that maps a writable view.
5. **A running program's own file cannot be opened for writing.** Not cited. Measure. **Measured 2026-12-26 on `windows-latest` and `windows-11-arm`:** refused, sharing violation (error 32), for the program's own file and for a file mapped as step 1 maps it. On Linux 7.0 (x86-64, this study's own machine) the program's own file: refused, text file busy (26). **On `macos-15-intel`, the same day: it is opened.** macOS does not refuse it (section 4).
6. **`CSR_64` holds no `xmm` register, nor `RSI` or `RDI`.** The lists are generated and were not read. Step 0's test settles it. Read here in the meantime, in cig-native's test program built for `x86_64-pc-windows-gnu`: the Rust function that calls a body (`loader::enter_at`) pushes `rsi` and `rdi` and stores `xmm6` to `xmm15` before the call, and restores them after. **Measured 2026-12-26 on `windows-latest` and `windows-11-arm`:** the test passes there, built for the Microsoft targets.
7. **LLVM emits Windows unwind data for a `sysv64` function on a Windows target,** and whether any glue function is in fact a leaf that uses the red zone. Read the disassembly once. Read, for `x86_64-pc-windows-gnu`: the function table of the test program has an entry for the glue (`host_run_c`, a `sysv64` function), and none for the bodies the tests link in, which is as meant. For the red zone, see section 2: the one function tried used none on Windows.
8. **The panic search never reaches a cig frame.** Reasoned from Microsoft's unwind procedure. Run step 0's test once without a registered table. **Measured 2026-12-26 on `windows-latest` and `windows-11-arm`:** the panic is caught at the glue and resumed once the body has returned, without a record (the test, and the probe's `panic`) and with one (`panic-record`).
9. **ARM unwind codes for cig's prologue.** Not worked out. **Measured 2026-12-26 on `windows-11-arm`, for the fixture's prologue only:** the packed form for `stp x29, x30, [sp, #-N]!; mov x29, sp` is taken and walks right. Whether every function cig makes begins so is still to be read in cig-compile.
10. **V8 on Windows, and its unwind registration.** The tree is partial.
11. **Rust's own backtrace and stack-overflow handling on Windows.** `library/` is not in the tree. **Measured 2026-12-26 on `windows-latest` and `windows-11-arm`, the backtrace:** taken in a helper under a body's frame it has 6 frames without a record and 15 with one; nothing ends the process either way. A stack overflow in native code was not asked.
12. **`be_memory_inline_jit_restrict_*`.** V8 and JavaScriptCore call it (`v8-15.8.62.31/src/common/code-memory-access-inl.h:338-348`, `ExecutableAllocator.cpp:73`); no Apple page was read for it.
13. **The page-hash check behind the signed segment,** and whether the hardened runtime's library validation refuses a file mapping. Not cited.

14. **`SEC_NO_CHANGE`.** The kernel's headers have a flag of that name (0x400000) for a section whose views keep their protection. `CreateFileMappingW`'s page does not list it, and the number is from memory. **Measured 2026-12-26 on `windows-latest` and `windows-11-arm`:** `CreateFileMappingW` refuses the flag (error 87), with a file and with the page file. It is no way.
15. **Write-copy for the view of a page-file section.** Done for a file's (point 4). **Measured 2026-12-26 on `windows-latest` and `windows-11-arm`:** given for step 2's view too, `PAGE_EXECUTE_WRITECOPY` and `PAGE_WRITECOPY`. The guarantee is section 5's: cig never asks for it, and the copy is the process's own.
16. **The hardened runtime without an identity.** An ad-hoc signature with the runtime option (`codesign --force --sign - --options runtime`) is expected to turn it on, so that the probe can be run under it on the runner. Not cited. Run 2026-12-26 on `macos-15-intel`: the anonymous route answered as without a signature, with no entitlement. **Measured the same day, again on `macos-15-intel`:** the kernel's word for the signed process is `0x22010001` (valid, runtime, signed), and `0` for the unsigned one. So the option was in force, and step 4 ran under it with no entitlement, the loader's own function included. Apple's page says an app under the hardened runtime needs an entitlement for executable memory (section 3); on Intel, for memory that is written first and made executable once, this run says it does not. **Measured the same day on `macos-latest`:** the kernel's word is `0x22020001` for the program as cargo builds it (valid, signed by the linker) and `0x22010001` for the one the workflow signs (valid, runtime, signed); step 4 and the loader's own function ran under both with no entitlement. So on Apple silicon too, memory that is written first and made executable once needs none.
17. **What ended the three questions at their start in that run.** The probe's own opening of its file for writing just before them. **Measured 2026-12-26 on `macos-15-intel`** by `started-after` (section 4).

**Where each is asked.** The probe is `crates/cig-native/examples/loader_probe.rs`; a name below is one of its questions, each run in a child process of its own.

| Point | Asked by |
|---|---|
| 1 | `mac-file-map`, `mac-file-call` |
| 2 | `mac-anon-call`, `-max`, `-region`, `-mprotect-write`, `-vm-protect-write`, `-write`, `-call-after`; the same seven with `MAP_JIT` as `mac-jit-*` |
| 3 | `win-acg-file-call`, `win-acg-section-call`; for the loader itself `loader-bytes-acg` |
| 4 | `win-file-protect-rw`, `-rwx`, `-copy`; `win-section-protect-rw`, `-rwx`; and what else could write: `win-file-map-write`, `win-section-map-write`, `win-section-more-access` |
| 5 | `own-file-write` on every system (asked last now, with `started-after` behind it); `win-file-open-write` for a mapped file; `mac-file-written-under` for what a private mapping reads once its file is written |
| 6 | cig-native's test `what_the_system_keeps_is_kept_over_a_body_that_loses_all_it_may`, on every runner |
| 7 | read here, see the point |
| 8 | the test `a_panic_in_a_helper_is_resumed_once_the_body_has_returned` (its body has no unwind record), and `panic`, `panic-record` |
| 9 | not answered. The probe registers the packed form for `stp x29, x30, [sp, #-N]!; mov x29, sp`, the fixture's prologue, on `windows-11-arm` (`panic-record`, `trace-record`, `fault-record`); whether that is every prologue of cig's is still to be read in `own/a64/emit.rs` |
| 11 | `trace`, `trace-record` (a backtrace taken under a body's frame), `fault`, `fault-record` (a walk from a fault in a body). A stack overflow is not asked |
| 14, 15 | see the points |
| 16, 17 | `mac-signature`, `started-after` |
| the loader as written | `loader-bytes-call`, `loader-bytes-panic`, `loader-bytes-trace`: `Mapped::of_bytes` on Linux, Windows x86-64 and macOS; and `win-closed-call`, `-query`, `-protect-rw`, `-protect-rwx` for step 2 as corrected |
| 10, 12, 13 | not asked: 10 is reading, 12 and 13 need a page of Apple's or a signature |