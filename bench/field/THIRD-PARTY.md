# Third parties of the field

Nothing in the first table lies in this repository. `field.py` fetches each release from the address in
`versions.toml`, holds it to the sha256 written there, checks the project's signature where there is
one, and installs it into the field's folder outside the repository. Nothing is redistributed. The
licences are written down because every language is read and measured, and because issue #388 asks
for the licence of everything read.

Looked up on 2026-12-26 at each project's own site, and read again in the licence file of each
release that carries one.

## Languages and toolchains (fetched, never committed)

| table | what | version | from | licence | checked by |
|---|---|---|---|---|---|
| `luajit` | LuaJIT | 2.1.1795877850 (commit `b82d612f` of `v2.1`) | github.com/LuaJIT/LuaJIT, the mirror of luajit.org/git/luajit.git | MIT | sha256 of the commit's archive, taken by us: the project publishes no releases and no sums |
| `lua` | Lua | 5.5.1 | lua.org/ftp | MIT | sha256 from lua.org |
| `lua54` | Lua | 5.4.9 | lua.org/ftp | MIT | sha256 from lua.org |
| `node` | Node.js (V8) | 26.15.1 | nodejs.org/dist | MIT; V8 is BSD-3-Clause; other parts in its `LICENSE` | sha256, in a list signed with GPG by a Node.js release key |
| `bun` | Bun (JavaScriptCore) | 1.5.0 | github.com/oven-sh/bun | MIT; JavaScriptCore and WebKit are LGPL-2.0, statically linked; other parts in its `LICENSE.md` | sha256, in a list signed with GPG by Bun's release key |
| `pypy` | PyPy | 3.12 v8.1.1 | downloads.python.org/pypy | MIT; the standard library is PSF-2.0 | sha256 from pypy.org |
| `cpython`, `cpython-jit` | CPython | 3.15.3 | python.org/ftp/python | PSF-2.0 | sha256 and the release manager's sigstore signature |
| `ruby` | Ruby | 4.1.0 | cache.ruby-lang.org | Ruby OR BSD-2-Clause | sha256 from ruby-lang.org |
| `php` | PHP | 8.6.1 | php.net/distributions | BSD-3-Clause | sha256 and a release manager's GPG signature |
| `julia` | Julia | 1.13.5 | julialang-s3.julialang.org | MIT; LLVM, OpenBLAS and other parts in its `THIRDPARTY.md` | sha256 and the Julia release key's GPG signature |
| `llvm` (for `c-clang`, `cpp-clang`) | LLVM, clang, lld | 23.1.8 | github.com/llvm/llvm-project | Apache-2.0 WITH LLVM-exception | sha256 and the build attestation of LLVM's release workflow (sigstore) |
| `llvm21` (builds the JIT of `cpython-jit`) | LLVM, clang | 21.1.8 | github.com/llvm/llvm-project | Apache-2.0 WITH LLVM-exception | sha256 and the build attestation of LLVM's release workflow (sigstore) |
| `gcc` (for `c-gcc`, `cpp-gcc`) | GCC | the machine's own | the machine's package | GPL-3.0-or-later WITH GCC-exception-3.1 | not fetched; an official source is ftp.gnu.org/gnu/gcc with its GPG signature |
| `rust` | Rust | 1.101.0 | static.rust-lang.org | MIT OR Apache-2.0; LLVM and other parts in its `COPYRIGHT` | sha256 and the Rust release key's GPG signature |
| `go` | Go | 1.27.5 | dl.google.com/go | BSD-3-Clause | sha256 and Google's GPG signature |
| `zig` | Zig | 0.17.1 | ziglang.org/download | MIT; LLVM and the C libraries it carries under their own | sha256 and the Zig Software Foundation's minisign signature |
| `java` | OpenJDK HotSpot, the Eclipse Temurin build | 27.0.1.1+4 | github.com/adoptium/temurin27-binaries | GPL-2.0-only WITH Classpath-exception-2.0 | sha256 and the Adoptium key's GPG signature |
| `csharp` | .NET SDK | 11.0.101 (.NET 11.0.1) | builds.dotnet.microsoft.com | MIT; other parts in its `ThirdPartyNotices.txt` | Microsoft's sha512, and the sha256 of the file that matched it |
| `cosign` | cosign, the field's own tool for sigstore signatures | 3.1.7 | github.com/sigstore/cosign | Apache-2.0 | sha256 from the release's list of sums |

A program that one of these compilers builds links that language's runtime library (libgcc and
libstdc++ under the GCC exception, Rust's and Go's and Zig's standard libraries under their own
licences). Those programs stay in the field's folder too.

## Programs (ported by hand; these lie in this repository)

From **Are We Fast Yet**, https://github.com/smarr/are-we-fast-yet at commit
`18be3568b637d26f84fb6b2d2aa108436cd7cfb9` (S. Marr, B. Daloze and H. Mössenböck, "Cross-language
compiler benchmarking: are we fast yet?", DLS 2016). Each file under `programs/awfy/` in `cig/`,
`cigar/`, `go/`, `zig/`, `php/`, `julia/` and `rust/` is a port of the suite's Java or JavaScript to
another language, keeps the license it came with, and carries that license's notice in its head.

| programs | holders | license |
|---|---|---|
| `bounce`, `list`, `permute`, `queens`, `sieve`, `storage`, `towers`, the library `som`, the harness | Stefan Marr | MIT |
| `json` | Stefan Marr; EclipseSource | MIT |
| `havlak` | Google Inc. (the loop finder); Stefan Marr | Apache-2.0 AND MIT |
| `cd` | Purdue University, Apple Inc.; Stefan Marr | BSD-3-Clause AND MIT |
| `mandelbrot` | Brent Fulgham (the Computer Language Benchmarks Game) | BSD-3-Clause |
| `nbody` | Isaac Gouy (the Computer Language Benchmarks Game) | BSD-3-Clause |

The suite's own versions in C++, C#, Java, JavaScript, Lua, Python and Ruby are fetched at that
commit, held to a sha256 and not copied. `programs/awfy/wrap/` loads them and is the project's own.

**Not here:** the suite's Richards and DeltaBlue. It points to an old page for their license, and
that page states none. `field.py --programs DIR` takes ports of them from a folder of their own.
