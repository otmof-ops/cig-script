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
3. builds cig from those counts;
4. holds the result to the expected output of every program of bench/compute.

TARGET has to be one this machine can run. It needs the toolchain's `llvm-tools`
component, and adds it with rustup where it is missing.
"""

import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent

# What it is trained on: every script of these folders that changes nothing. What is
# not run here is compiled for size and moved out of the way, an arm of the VM's loop
# too: trained without a loop over floats, cig ran one 15% slower than a plain build.
# So an instruction, or a kind of value it works on, that no script here has needs one.
TRAINING = [
    "bench/compute",
    "bench/micro",
    "docs/research/data/calls/programs",
    "tests/corpus",
    "tests/scripts",
    "tests/steps",
    "tests/walker",
]
CHANGES = re.compile(r"\b(burn|shell|fs\.(write|append|mkdir|rm|cp|mv)|net|http|cmd)\b")

# The machines a script runs on beside the one a run picks (`CIG_COUNT_ON`, src/vm/mod.rs).
MACHINES = ["bodied", "late", "late-plain"]
STARTS = 60

# What only native code reaches, by a part of its mangled name. There is no compiler
# here to train it with, and "never ran" is not what is true of it: with no counts at
# all it is compiled as in a plain build. (With counts of zero, a compiled program that
# goes back and forth between its machine code and the VM took 1.17 of the time.)
UNTRAINED = "8BodyHost|8LateHost|11call_native|host_[a-z]+_c|6native6Native|10cig_native6loader|11nativecache"


def say(text):
    print(f"build-release: {text}", flush=True)


def fail(text):
    sys.exit(f"build-release: {text}")


def rustc(*args):
    return subprocess.run(["rustc", *args], cwd=ROOT, check=True, capture_output=True, text=True).stdout


def profdata():
    """The toolchain's own llvm-profdata: it reads what this rustc's build writes."""
    host = re.search(r"^host: (\S+)$", rustc("-vV"), re.M).group(1)
    folder = pathlib.Path(rustc("--print", "sysroot").strip(), "lib", "rustlib", host, "bin")
    for _ in range(2):
        found = shutil.which("llvm-profdata", path=str(folder))
        if found:
            return found
        subprocess.run(["rustup", "component", "add", "llvm-tools"], cwd=ROOT, check=True)
    fail(f"no llvm-profdata in {folder}")


def build(target, folder, flags):
    """cig for `target` with rustc's `flags` beside the ones of .cargo/config.toml."""
    env = {k: v for k, v in os.environ.items() if k not in ("RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS")}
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
        kept = {k: v for k, v in os.environ.items() if not k.startswith(("CIG", "LLVM_PROFILE"))}
        own = dict.fromkeys(("HOME", "USERPROFILE", "TMPDIR"), self.dir)
        # No native code and no other process: each script runs as this cig runs it.
        cig_env = {"CIG_SEAL_KEY": "file", "CIG_REPORTS": "never", "CIG_DOCTOR": "0", "CIG_WARM": "off"}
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


def scripts():
    """The training set: each script with its text."""
    for folder in TRAINING:
        found = sorted((ROOT / folder).glob("*.cig"))
        if not found:
            fail(f"{folder} has no script: say in this file where they are now")
        for path in found:
            text = path.read_text(encoding="utf-8")
            code = "\n".join(line for line in text.split("\n") if not line.lstrip().startswith("#"))
            if not CHANGES.search(code):
                yield path, text


def train(cig, counts):
    start, ran = time.time(), 0
    with Home(cig, {"LLVM_PROFILE_FILE": str(counts / "%4m.profraw")}) as home:
        for path, text in scripts():
            script = pathlib.Path(home.dir, path.name)
            script.write_text(text, encoding="utf-8", newline="\n")
            first = home.run("run", script)
            # An error of the script's is an end like another; a signal is not.
            if first is None or not 0 <= first.returncode < 64:
                fail(f"{path.relative_to(ROOT)} did not run to its end")
            # From the module the first run kept, then on each of the other machines.
            home.run("run", script)
            for machine in MACHINES:
                home.run("run", "--engine", "vm", script, CIG_COUNT_ON=machine)
            home.run("run", "--engine", "tree", script)
            home.run("check", script)
            ran += 1
        hello = pathlib.Path(home.dir, "hello.cig")
        hello.write_text('exhale "hello"\n', encoding="utf-8", newline="\n")
        for _ in range(STARTS):
            home.run("run", hello)
        for args in (["--version"], ["--help"], ["run", "--help"], ["fmt", "--check", hello], ["runs"]):
            home.run(*args)
    say(f"trained on {ran} scripts in {time.time() - start:.0f} s")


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


def main():
    if len(sys.argv) != 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    target, folder = sys.argv[1], pathlib.Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    tool, counts = profdata(), folder / "counting" / "counts"
    shutil.rmtree(counts, ignore_errors=True)
    counts.mkdir(parents=True)
    counting = build(target, folder / "counting", [f"-Cprofile-generate={counts.as_posix()}", "--cfg=cig_counts_itself"])
    train(counting, counts)
    raw = sorted(map(str, counts.glob("*.profraw")))
    if not raw:
        fail("the training left no counts")
    whole, profile = str(counts / "whole.profdata"), counts / "cig.profdata"
    subprocess.run([tool, "merge", "-o", whole, *raw], check=True)
    subprocess.run([tool, "merge", f"--no-function={UNTRAINED}", "-o", str(profile), whole], check=True)
    check(build(target, folder, [f"-Cprofile-use={profile.as_posix()}"]))


if __name__ == "__main__":
    main()
