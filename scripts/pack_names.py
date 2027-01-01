#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Packs the names of a program's functions, for its crash reports (decision 0014).

    python3 scripts/pack_names.py PROGRAM

A linker leaves them in a table of 2.5 MB, a seventh of cig. Packed they are 0.2 MB, in the section
`.cig.names` of the program's file, which is never loaded, and `src/crash/names.rs` reads them when
cig has crashed. Nothing that is loaded changes. The program with the linker's table stays beside
it as PROGRAM.symbols, for a profiler.

It's more than a matter of size. What a release's training never ran is split off each function
(scripts/build-release.py), and each panic is there. The linker's table has that half by a name that
std doesn't take for a function's: a report would leave out the very function that it happened in.

The programs are `cig`'s, and cig-compile's release takes this from the cig it pins. It needs the
toolchain's `llvm-tools` component, and adds it with rustup where it is missing.
"""

import os
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import zlib

SECTION = ".cig.names"


def fail(text):
    sys.exit(f"pack_names: {text}")


def tool(name, root="."):
    """One of LLVM's tools, of the very toolchain that builds in `root`: it reads what that writes."""

    def rustc(*args):
        return subprocess.run(["rustc", *args], cwd=root, check=True, capture_output=True, text=True).stdout

    host = re.search(r"^host: (\S+)$", rustc("-vV"), re.M).group(1)
    folder = pathlib.Path(rustc("--print", "sysroot").strip(), "lib", "rustlib", host, "bin")
    for _ in range(2):
        found = shutil.which(name, path=str(folder))
        if found:
            return found
        subprocess.run(["rustup", "component", "add", "llvm-tools"], cwd=root, check=True)
    fail(f"no {name} in {folder}")


def loaded(path):
    """What the system takes of the program at `path` into memory, and where it puts it."""
    data = path.read_bytes()
    entry, at = struct.unpack_from("<QQ", data, 24)
    size, count = struct.unpack_from("<HH", data, 54)
    parts = [struct.unpack_from("<IIQQQQQQ", data, at + n * size) for n in range(count)]
    # The first 64 bytes say where the sections are, which nobody in there asks.
    return entry, parts, [data[max(64, p[2]) : p[2] + p[5]] for p in parts if p[0] == 1]


def end_of_code(path):
    """Where the last section that can be run ends: behind it nothing is a function."""
    data = path.read_bytes()
    at, (size, count) = struct.unpack_from("<Q", data, 40)[0], struct.unpack_from("<HH", data, 58)
    sections = [struct.unpack_from("<IIQQQQIIQQ", data, at + n * size) for n in range(count)]
    return max(s[3] + s[5] for s in sections if s[2] & 4)


def pack(program, root="."):
    """Packs the names in `program`, and says what came of it."""
    program = pathlib.Path(program)
    full, names, packed = (program.with_name(f"{program.name}.{what}") for what in ("symbols", "names", "packed"))
    os.replace(program, full)
    listed = [tool("llvm-nm", root), "--demangle", "--defined-only", "--numeric-sort", str(full)]
    listed = subprocess.run(listed, check=True, capture_output=True, encoding="utf-8").stdout
    table, last = [], 0
    for line in listed.splitlines():
        place, kind, name = line.split(" ", 2)
        place = int(place, 16)
        if kind in "tTwW" and place > last:
            table.append(f"{place - last:x} {name}\n")
            last = place
    if len(table) < 1000:
        fail(f"{program} has {len(table)} functions with a name: it was stripped before")
    table.append(f"{end_of_code(full) - last:x} \n")
    names.write_bytes(zlib.compress("".join(table).encode(), 9))
    add = [tool("llvm-objcopy", root), "--strip-all", f"--add-section={SECTION}={names}", str(full), str(packed)]
    subprocess.run(add, check=True)
    if loaded(packed) != loaded(full):
        fail(f"with its names packed {program} is another program")
    os.replace(packed, program)
    after, before, own = (f.stat().st_size for f in (program, full, names))
    names.unlink()
    return f"{len(table) - 1} names of functions in {own // 1000} KB: {after / 1e6:.1f} MB, {before / 1e6:.1f} before"


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    print(pack(sys.argv[1]))
