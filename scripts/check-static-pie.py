#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Hold a Linux release of cig to what decision 0026 says of it.

    python3 scripts/check-static-pie.py FILE...

Each is one program with nothing beside it, that is loaded at another address each time: a
static PIE. That it says so is read in its own bytes, on any machine.
"""

import struct
import sys

LOAD, DYNAMIC, INTERP = 1, 2, 3
NEEDED, TEXTREL, FLAGS, FLAGS_1 = 1, 22, 30, 0x6FFFFFFB
IN_TEXT, PIE = 4, 0x08000000


def said_wrong(data):
    """What is not so of the program in `data`, or None."""
    if data[:4] != b"\x7fELF" or data[5] != 1:
        return "it is no little-endian ELF file"
    wide = data[4] == 2
    kind = struct.unpack_from("<H", data, 16)[0]
    if wide:
        at, size, count = struct.unpack_from("<Q", data, 32)[0], *struct.unpack_from("<HH", data, 54)
    else:
        at, size, count = struct.unpack_from("<I", data, 28)[0], *struct.unpack_from("<HH", data, 42)
    parts = []
    for n in range(count):
        here = at + n * size
        if wide:
            what, _, offset, _, _, length = struct.unpack_from("<IIQQQQ", data, here)
        else:
            what, offset, _, _, length = struct.unpack_from("<IIIII", data, here)
        parts.append((what, offset, length))
    if kind != 3:
        return "it lies at a fixed address (its type is EXEC and not DYN)"
    if any(what == INTERP for what, *_ in parts):
        return "it asks for a dynamic linker"
    table = [(offset, length) for what, offset, length in parts if what == DYNAMIC]
    if len(table) != 1:
        return "it has no table of what moves"
    (offset, length), entry = table[0], "<qQ" if wide else "<iI"
    says = {}
    for here in range(offset, offset + length, struct.calcsize(entry)):
        tag, value = struct.unpack_from(entry, data, here)
        if tag == 0:
            break
        says[tag] = value
    if NEEDED in says:
        return "it needs another library"
    if TEXTREL in says or says.get(FLAGS, 0) & IN_TEXT:
        return "its code is written to when it is loaded"
    if not says.get(FLAGS_1, 0) & PIE:
        return "it does not say that it is a program that may lie anywhere (PIE)"
    return None


def main(paths):
    if not paths:
        sys.exit(__doc__)
    wrong = 0
    for path in paths:
        with open(path, "rb") as f:
            why = said_wrong(f.read())
        print(f"{path}: {'a static PIE' if why is None else why}")
        wrong += why is not None
    sys.exit(1 if wrong else 0)


if __name__ == "__main__":
    main(sys.argv[1:])
