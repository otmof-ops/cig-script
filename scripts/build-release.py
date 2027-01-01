#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Build cig as a release is built: from a profile of what cig runs (decision 0014).

    python3 scripts/build-release.py TARGET

It leaves target/TARGET/release/cig, where `cargo build --release --target TARGET`
leaves its own. In between it

1. builds a cig that counts what it runs, in target/counting;
2. trains it: that cig runs the repository's scripts, each on every machine the VM
   has, and starts many times;
3. builds cig from those counts, on Linux with what a start runs in front of the rest
   (scripts/start_first.py), and what the training never ran apart from it;
4. holds the result to the expected output of every program of bench/compute;
5. there, packs the names of cig's functions, and has it crash to see that it names the
   one it crashed in.

CIG_COMPILER is a cigcompile that makes programs for this very cig. With one the scripts train
it as programs of machine code too, and what those run lies right behind a start's. A release
has one. Without it, what only machine code calls is compiled as in a plain build.

TARGET has to be one this machine can run. It needs the toolchain's `llvm-tools`
component, and adds it with rustup where it is missing. A target that cannot be built from
a profile (PLAIN) is built without one, and held to the same output.
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time

import pack_cold
import pack_names
import start_first

ROOT = pathlib.Path(__file__).resolve().parent.parent

# The machines a script runs on beside the one a run picks (`CIG_COUNT_ON`, src/vm/mod.rs).
MACHINES = ["bodied", "late", "late-plain"]
STARTS = 60

# What only native code reaches, by a part of its mangled name. There is no compiler
# here to train it with, and "never ran" is not what is true of it: with no counts at
# all it is compiled as in a plain build. (With counts of zero, a compiled program that
# goes back and forth between its machine code and the VM took 1.17 of the time.)
UNTRAINED = (
    "8BodyHost|8LateHost|11call_native|host_[a-z]+_c|6native6Native|10cig_native6loader|11nativecache"
    # A builtin's calls of a function that has a body (`src/vm/again.rs`).
    "|2vm5again.*6Bodied"
)


# Where there is one (above), what only native code calls is trained too, but for what reads the
# tin's own.
COMPILER = os.environ.get("CIG_COMPILER")
UNTRAINED_BY_PROGRAMS = "11nativecache"

# Targets rustc links at a fixed address, though their code may lie anywhere:
# scripts/static-pie.sh links these (decision 0026). Try each without it when
# rust-toolchain.toml moves.
FIXED = ["aarch64-unknown-linux-musl"]

# Targets whose linker is told what a start runs: scripts/start_first.py looks at it, which takes
# Linux and a machine that can run the target.
ORDERED = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"]

# And there what the training never ran is split off each function, into a section of its own. Without
# the second flag LLVM goes by a percentile of all counts: what each start runs once is nothing
# beside the VM's loop, so it was split off and ran all the same.
SPLIT = ["-Cllvm-args=-enable-split-machine-functions", "-Cllvm-args=-mfs-psi-cutoff=0"]

# Built without a profile, and why. Try each again when rust-toolchain.toml moves.
PLAIN = {
    "aarch64-pc-windows-msvc": "llvm-profdata refuses what a cig counts there: the linker puts zeros "
    "before the names of the functions, and it reads them as a name that is empty (Rust 1.99.1)",
}


def say(text):
    print(f"build-release: {text}", flush=True)


def fail(text):
    sys.exit(f"build-release: {text}")


def build(target, folder, flags, ordered=False, idle=None):
    """cig for `target` with rustc's `flags` beside the ones of .cargo/config.toml, and with what a
    start runs in front, where it is `ordered`, and apart from it what the file `idle` names."""
    env = {k: v for k, v in os.environ.items() if k not in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS")}
    # The C in it (zstd) neither counts nor is built from the counts. Where the C compiler is
    # a clang, its build hands it rustc's profile flags. That clang is another one than rustc's
    # own: Apple's counts in an older layout, and two layouts in one binary end in a crash.
    if "msvc" not in target:
        name = f"CFLAGS_{target.replace('-', '_')}"
        env[name] = f"{env.get(name, '')} -fno-profile-generate -fno-profile-use".strip()
    name = f"CARGO_TARGET_{target.replace('-', '_').upper()}_LINKER"
    if target in FIXED:
        env.setdefault("CIG_STATIC_PIE_CC", env.get(name, "cc"))
        env[name] = str(ROOT / "scripts" / "static-pie.sh")
    if ordered:
        if COMPILER:
            env["START_FIRST_COMPILER"] = COMPILER
        if idle:
            env["START_FIRST_IDLE"] = str(idle)
        env["START_FIRST_CC"] = env.get(name, "cc")
        env[name] = str(ROOT / "scripts" / "start_first.py")
    start = time.time()
    subprocess.run(
        ["cargo", "build", "--release", "--locked", "--bin", "cig", "--target", target]
        + ["--target-dir", str(folder)]
        + ["--config", f"target.{target}.rustflags={json.dumps(flags)}"],
        cwd=ROOT,
        env=env,
        check=True,
    )
    name = "cig.exe" if "windows" in target else "cig"
    say(f"built in {time.time() - start:.0f} s: {folder / target / 'release' / name}")
    return folder / target / "release" / name


class Home:
    """A home of its own for the runs of `cig`, gone when they are done."""

    def __init__(self, cig, more=()):
        self.cig, self.dir = str(cig), tempfile.mkdtemp(prefix="cig-build-")
        # What a build machine has and nobody at home does would train the wrong ways: cig looks for
        # its folders where XDG_CONFIG_HOME says, and asks nobody anything where CI is set.
        others = ("CIG", "LLVM_PROFILE", "XDG_", "CI", "GITHUB_", "RUNNER_", "ACTIONS_")
        kept = {k: v for k, v in os.environ.items() if not k.startswith(others)}
        own = dict.fromkeys(("HOME", "USERPROFILE", "TMPDIR"), self.dir)
        # No native code and no other process: each script runs as this cig runs it.
        cig_env = {"CIG_SEAL_KEY": "file", "CIG_DOCTOR": "0", "CIG_WARM": "off"}
        self.env = {**kept, **own, **cig_env, "NO_COLOR": "1", **dict(more)}

    def __enter__(self):
        return self

    def __exit__(self, *_):
        shutil.rmtree(self.dir, ignore_errors=True)

    def run(self, *args, **env):
        """The run, or None where it does not end within two minutes."""
        try:
            return subprocess.run(
                [self.cig, *map(str, args)],
                cwd=self.dir,
                env={**self.env, **env},
                stdin=subprocess.DEVNULL,
                capture_output=True,
                timeout=120,
            )
        except subprocess.TimeoutExpired:
            return None


class Counts:
    """What the training counted: a file for each run, gathered into one profile.

    A file each, because cig is loaded at another address each time, and what is known of
    a call through a pointer is the address it went to. The runtime that counts can add a
    run to the file of the one before, but it adds those addresses as they are: one call in
    four kept the name of what it called. llvm-profdata reads each file by its own.

    What people do now and then is counted apart (`seldom`): it says what may not be packed, and the
    compiler doesn't hear of it. Told that a burn is as common as a loop it made that faster, and some
    of it grew into what every start runs: each held 2% more and took 1% longer.
    """

    AT_ONCE = 64

    def __init__(self, tool, folder, seldom=True):
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir(parents=True)
        self.tool, self.folder, self.whole = tool, folder, folder / "whole.profdata"
        self.runs, self.files, self.programs = 0, [], 0
        self.seldom = Counts(tool, folder / "seldom", False) if seldom else None

    def of(self, home, *args, **env):
        """One run of the counting cig in `home`: it comes to an end, and leaves its counts."""
        own = self.folder / f"{self.runs}.profraw"
        run = home.run(*args, LLVM_PROFILE_FILE=str(own), **env)
        what = " ".join([pathlib.Path(str(a)).name for a in args] + [f"{k}={v}" for k, v in env.items()])
        if run is None:
            fail(f"cig {what} did not end within two minutes")
        # An error of the script's is an end like another; a signal, or a fault, is not.
        if not 0 <= run.returncode < 64:
            said = run.stderr.decode(errors="replace").strip()[-600:]
            fail(f"cig {what} ended with {run.returncode} ({run.returncode & 0xFFFFFFFF:#x}): {said}")
        if not own.exists():
            fail(f"cig {what} left no counts")
        self.runs += 1
        self.files.append(own)
        if len(self.files) == self.AT_ONCE:
            self.gather()

    def gather(self):
        """The runs so far, in one file: a run's own takes megabytes."""
        if self.files:
            before, after = [self.whole] if self.whole.exists() else [], self.folder / "next.profdata"
            subprocess.run([self.tool, "merge", "-o", after, *before, *self.files], check=True)
            os.replace(after, self.whole)
            for own in self.files:
                own.unlink()
            self.files = []

    def profile(self):
        """What cig is built from: the counts, but for what the training cannot reach."""
        self.gather()
        profile = self.folder / "cig.profdata"
        never = UNTRAINED_BY_PROGRAMS if self.programs else UNTRAINED
        subprocess.run([self.tool, "merge", f"--no-function={never}", "-o", profile, self.whole], check=True)
        # And what may be packed: what was counted and never ran, now and then neither, but for those.
        self.seldom.gather()
        every, self.idle = self.folder / "every.profdata", self.folder / "idle.txt"
        subprocess.run([self.tool, "merge", "-o", every, self.whole, self.seldom.whole], check=True)
        self.idle.write_text("\n".join(pack_cold.idle(self.tool, every, never)) + "\n", encoding="utf-8")
        return profile


def train(cig, counts):
    start, ran = time.time(), 0
    with Home(cig) as home:
        for path, text in start_first.training():
            script = pathlib.Path(home.dir, path.name)
            script.write_text(text, encoding="utf-8", newline="\n")
            where = counts.seldom if start_first.is_own(path) else counts
            # The second is from the module the first kept.
            where.of(home, "run", script)
            where.of(home, "run", script, "--", *start_first.GIVEN, **start_first.settings(text))
            for machine in MACHINES:
                where.of(home, "run", "--engine", "vm", script, CIG_COUNT_ON=machine)
            where.of(home, "run", "--engine", "tree", script)
            where.of(home, "check", script)
            ran += 1
        hello = pathlib.Path(home.dir, "hello.cig")
        hello.write_text('exhale "hello"\n', encoding="utf-8", newline="\n")
        for _ in range(STARTS):
            counts.of(home, "run", hello)
        for args in (["--version"], ["--help"], ["run", "--help"], ["runs"]):
            counts.of(home, *args)
        for args, _ in start_first.COMMANDS:
            counts.seldom.of(home, *(hello if a is start_first.SCRIPT else a for a in args))
    if COMPILER and os.environ.get("CIG_COMPILER_FOR") != "order":
        programs(cig, counts)
    runs = f"{counts.runs} runs and {counts.seldom.runs} of what's seldom, {counts.programs} of them programs"
    say(f"trained on {ran} scripts, {runs}, in {time.time() - start:.0f} s")


def programs(cig, counts):
    """Scripts as programs of machine code, over the cig that counts. One that the compiler doesn't take is left out."""
    with Home(cig) as home:
        made = pathlib.Path(home.dir, "made")
        for path, text in start_first.training():
            script = pathlib.Path(home.dir, path.name)
            script.write_text(text, encoding="utf-8", newline="\n")
            args = [COMPILER, "build", str(script), "-o", str(made), "--runtime", home.cig]
            if subprocess.run(args, cwd=home.dir, env=home.env, capture_output=True, timeout=300).returncode:
                continue
            where = counts.seldom if start_first.is_own(path) else counts
            with Home(made) as alone:
                where.of(alone)
                where.of(alone, *start_first.GIVEN, **start_first.settings(text))
                counts.programs += 2
    if counts.programs < 100:
        fail(f"{counts.programs} runs of programs: {COMPILER} makes none for this cig")


def check(cig):
    """Every program of bench/compute says what it should, on its first run and from its kept module."""
    held = 0
    with Home(cig) as home:
        for expect in sorted((ROOT / "bench/compute").glob("*.expect")):
            script = expect.with_suffix(".cig")
            for _ in range(2):
                run = home.run("run", script)
                if run is None or run.returncode != 0:
                    fail(f"{script.name} failed on the new cig: {run and run.stderr.decode(errors='replace')}")
                if run.stdout.replace(b"\r\n", b"\n") != expect.read_bytes().replace(b"\r\n", b"\n"):
                    fail(f"{script.name} says something else on the new cig")
            held += 1
    say(f"{held} programs of bench/compute say what they should")


def together(cig):
    """What a start of `cig` runs lies side by side."""
    what = [("a start", start_first.PIECES, lambda: start_first.together(cig))]
    if COMPILER:
        programs = lambda: start_first.programs_together(cig, COMPILER)
        what.append(("a compiled program", start_first.PROGRAM_PIECES, programs))
    for who, most, lie in what:
        (pieces, functions, size), (constants, read) = lie()
        say(f"{who} runs {functions} functions, {size // 1024} KB, in {pieces} pieces of 64 KB")
        say(f"{who} reads {read // 1024} KB of constants, in {constants} pieces")
        if pieces > most or constants > start_first.CONSTANT_PIECES:
            most = f"{most} for functions and {start_first.CONSTANT_PIECES} for constants"
            fail(f"that is more than {most}: the linker did not take the order of scripts/start_first.py")


# The ways to have cig crash (`CIG_INTERNAL_PANIC`): with which engine, and a part of the name of the
# function that it happens in.
CRASHES = {
    "1": ("vm", "cigscript::cli::enter"),
    "eval": ("tree", "::run_program"),
    "after-burn": ("vm", "::effect"),
    "lower": ("vm", "cigscript::lower::"),
}

# The third comes behind the second burn.
BURNS = 'burn { fs.write_text("a.txt", "1") }\nburn { fs.write_text("b.txt", "2") }\n'


def crashes(cig):
    """A cig that crashes says so itself and nobody else says a word, and its report begins with the
    function that it happened in."""
    for way, (engine, where) in CRASHES.items():
        with Home(cig) as home:
            script = pathlib.Path(home.dir, "crash.cig")
            script.write_text(BURNS, encoding="utf-8", newline="\n")
            run = home.run("run", "--engine", engine, script, CIG_INTERNAL_PANIC=way)
            said = run.stderr.decode(errors="replace") if run else "nothing in two minutes"
            if said.count("error[E901 internal]: cig crashed: deliberate test panic") != 1 or "libunwind" in said:
                fail(f"a crash ({way}) says {said}")
            reports = [json.loads(p.read_text("utf-8")) for p in pathlib.Path(home.dir).rglob("ashtray/*.json")]
            frames = [report["backtrace"] for report in reports]
            if len(frames) != 1 or not frames[0] or where not in frames[0][0]:
                fail(f"a crash ({way}) in a function with {where} in its name is reported as {frames}")
    say(f"{len(CRASHES)} crashes name the function they happened in")


def main():
    if len(sys.argv) != 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    target, folder = sys.argv[1], pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    if target in PLAIN:
        say(f"no profile for {target}: {PLAIN[target]}")
        return check(build(target, folder, []))
    counts = Counts(pack_names.tool("llvm-profdata", ROOT), folder / "counting" / "counts")
    # Each run is told where its counts go. The folder is for one that is not.
    generate = f"-Cprofile-generate={counts.folder.as_posix()}"
    train(build(target, folder / "counting", [generate, "--cfg=cig_counts_itself"]), counts)
    ordered = target in ORDERED
    flags = [f"-Cprofile-use={counts.profile().as_posix()}", *(SPLIT if ordered else [])]
    cig = build(target, folder, flags, ordered=ordered, idle=counts.idle)
    check(cig)
    if ordered:
        together(cig)
        say(pack_names.pack(cig, ROOT))
        say(pack_cold.pack(cig))
        check(cig)
        crashes(cig)


if __name__ == "__main__":
    main()
