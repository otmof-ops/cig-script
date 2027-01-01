#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Packs what no run of a release's training came to (decision 0059).

    python3 scripts/pack_cold.py PROGRAM

The linker has put that into a place of its own (`for_packing`, which start_first.py adds to what it
tells the linker): the code in the section `.text.cold`, and the tables that the unwinder reads
behind `.cig.tables`. Here both leave the file. Their addresses stay the program's, as parts of it
that nobody may read, write or run, so that the system puts nothing else there. What was in them
comes back packed, in blocks of 64 KB, as a last part that can be read, and the handler of
`crates/cig-cold` gets to know where everything is. All else of the program is what it was, and the
program is held to that here: each block is unpacked again and compared.

The program as it was stays beside it as PROGRAM.unpacked.

Linux, 64-bit x86 and ARM, a static program of GNU's linker or LLVM's that has `cig_cold::take!()`. It
needs the tool `zstd`.
"""

import os
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile

BLOCK = 64 * 1024
# The handler counts who comes to each block, and has room for so many (crates/cig-cold/src/lib.rs).
BLOCKS = 1024
# What the handler's table begins with (`MARK` in crates/cig-cold/src/lib.rs).
MARK = struct.pack("<2Q", 0x31444C4F43474943, 0x9E3779B97F4A7C15)
LOAD, TABLES, NOBITS = 1, 0x6474E550, 8
READ, RUN = 4, 1

COLD, UNWINDS, HEADERS = ".text.cold", ".cig.tables", ".cig.headers"
# What may lie behind `.cig.tables`: nobody but the unwinder reads it. Constants can't be packed: the
# system gets an error where a program would fault.
TABLES_ARE = {UNWINDS, ".eh_frame_hdr", ".eh_frame", ".gcc_except_table"}

# What the handler needs, by the file it comes from: the unpacker, and the C library, the heap and the
# unwinder whole. Some of theirs runs with all signals held back, where a fault ends the process.
KEPT = [
    "*libc.a:*",
    "*libunwind.a:*",
    "*libcompiler_builtins*:*",
    "*libcig_copy*:*",
    "*liblibmimalloc*:*",
    "*crt*.o",
    *(f"*libzstd_sys*:*{part}*" for part in ("zstd_decompress", "huf_decompress", "zstd_ddict", "zstd_common")),
    *(f"*libzstd_sys*:*{part}*" for part in ("entropy_common", "fse_decompress", "error_private", "xxhash")),
]
# The handler itself, by a part of its functions' names.
HANDLER = "8cig_cold"


def fail(text):
    sys.exit(f"pack_cold: {text}")


def idle(profdata, profile, but):
    """The names of the functions that were counted for `profile` and never ran, as `profdata` shows
    them, but for those with `but` in their names (what the training can't reach). One that has no
    record isn't among them: Rust's own library came compiled, and nobody counted that."""
    show = [profdata, "show", "--all-functions", "--counts", str(profile)]
    found, name = [], ""
    for line in subprocess.run(show, check=True, capture_output=True, text=True).stdout.splitlines():
        if re.fullmatch(r"  \S.*:", line):
            # A function that only its own unit knows has that one's name in front.
            name = line.strip().removesuffix(":").rsplit(";", 1)[-1]
        counts = re.search(r"Block counts: \[(.*)\]", line)
        if counts and not re.search(r"[1-9]", counts.group(1)) and not (but and re.search(but, name)):
            found.append(name)
    if len(found) < 1000:
        fail(f"{len(found)} functions never ran by {profile}")
    return found


def for_packing(may_run=(), cold="*(.text .stub .text.* .gnu.linkonce.t.*)"):
    """What a linker is told beside its own script, so that a program can be packed: `cold` says which
    of its code may be, of what was not placed before. The functions with a name in `may_run` may not."""
    page = f"ALIGN({BLOCK:#x})"
    kept = "".join(f"    {which}(.text .text.*)\n" for which in KEPT)
    for name in may_run:
        # (The half that the compiler has split off one of them has another name: that never ran.)
        kept += f"    *(.text.{name} .text.unlikely.{name} .text.hot.{name} .text.startup.{name})\n"
    return f"""
SECTIONS
{{
  {HEADERS} : ALIGN(8) {{ QUAD(0) . = . + 1016; }}
}}
INSERT AFTER .dynstr;
SECTIONS
{{
  .text.kept :
  {{
{kept}    *(.text*{HANDLER}*)
    KEEP (*(SORT_NONE(.fini)))
  }}
  {COLD} {page} :
  {{
    {cold}
    . = {page};
  }}
}}
INSERT BEFORE .text;
SECTIONS
{{
  {UNWINDS} {page} : {{ QUAD(0) }}
}}
INSERT BEFORE .eh_frame_hdr;
"""


class Program:
    """A linked program: its parts, its sections, and its bytes."""

    def __init__(self, path):
        self.data = pathlib.Path(path).read_bytes()
        if self.data[:6] != b"\x7fELF\x02\x01":
            fail(f"{path} is no 64-bit program for Linux")
        self.headers, self.table = struct.unpack_from("<QQ", self.data, 32)
        size, count, _, sections, named = struct.unpack_from("<5H", self.data, 54)
        if size != 56:
            fail(f"{path} has headers of {size} bytes")
        # Kind, rights, place in the file, address, address, bytes in the file, bytes, alignment.
        self.parts = [list(struct.unpack_from("<IIQQQQQQ", self.data, self.headers + n * 56)) for n in range(count)]
        # Name, kind, flags, address, place in the file, bytes, and four more.
        self.sections = [list(struct.unpack_from("<IIQQQQIIQQ", self.data, self.table + n * 64)) for n in range(sections)]
        names = self.bytes_of(self.sections[named])
        self.names = [names[s[0] : names.index(b"\0", s[0])].decode() for s in self.sections]

    def bytes_of(self, section):
        return b"" if section[1] == NOBITS else self.data[section[4] : section[4] + section[5]]

    def section(self, name):
        if name not in self.names:
            fail(f"the program has no section {name}: the linker wasn't told what to put where (start_first.py)")
        return self.sections[self.names.index(name)]

    def loaded(self):
        return [p for p in self.parts if p[0] == LOAD]

    def at(self, address, size):
        """`size` bytes of the program at `address`, zeros where the file has none."""
        for _, _, place, start, _, filled, whole, _ in self.loaded():
            if start <= address and address + size <= start + whole:
                found = self.data[place + address - start : place + min(filled, address - start + size)]
                return found + bytes(size - len(found))
        fail(f"nothing of the program lies at {address:#x}")


def squeeze(blocks):
    """Each of `blocks` packed by itself, as the handler unpacks it, and unpacked again to see."""
    if not shutil.which("zstd"):
        fail("there is no zstd here (apt install zstd)")
    with tempfile.TemporaryDirectory(prefix="cig-cold-") as folder:
        files = [pathlib.Path(folder, f"{n:05}") for n in range(len(blocks))]
        for file, block in zip(files, blocks):
            file.write_bytes(block)
        subprocess.run(["zstd", "--ultra", "-22", "--check", "-q", "-T0", *files], check=True)
        packed = [file.with_name(f"{file.name}.zst") for file in files]
        for file in files:
            file.unlink()
        subprocess.run(["zstd", "-d", "-q", *packed], check=True)
        if [file.read_bytes() for file in files] != blocks:
            fail("what was packed comes out as something else")
        return [file.read_bytes() for file in packed]


def congruent(place, address, step):
    """The first place in the file from `place` on that lies in its page as `address` does."""
    return place + (address - place) % step


def pack(path):
    """Packs the cold parts of the program at `path`, and says what came of it."""
    path = pathlib.Path(path)
    program = Program(path)
    code, unwinds, room = (program.section(name) for name in (COLD, UNWINDS, HEADERS))
    loaded = program.loaded()
    if code[1] == NOBITS:
        fail(f"{path} is packed already")

    def within(address):
        return next(p for p in loaded if p[3] <= address < p[3] + p[6])

    # The two parts that go, each from a page on: where it begins, its bytes, and whether they run.
    tables = within(unwinds[3])
    behind = {n for n, s in zip(program.names, program.sections) if s[2] & 2 and tables[3] + tables[6] > s[3] >= unwinds[3]}
    if behind - TABLES_ARE:
        fail(f"{sorted(behind - TABLES_ARE)} lie behind the unwinder's tables, and others read those")
    goes = [(code[3], code[5], 1), (unwinds[3], tables[3] + tables[6] - unwinds[3], 0)]
    for start, size, _ in goes:
        if start % BLOCK or not size:
            fail(f"what is to be packed begins at {start:#x} and has {size} bytes")

    # The handler's table: 2 words of mark, where it lies itself, the size of a block, where the packed
    # ones lie, how many they are, and for both parts where it lies, its bytes, if it runs, its first block.
    if program.data.count(MARK) != 1:
        fail(f"the program has {program.data.count(MARK)} tables of a handler: it takes cig_cold::take!() once")
    place = program.data.index(MARK)
    own = next(p for p in loaded if p[2] <= place < p[2] + p[5])
    own_address = own[3] + place - own[2]

    blocks, parts = [], []
    for start, size, runs in goes:
        parts += [start, size, runs, len(blocks)]
        bytes_ = program.at(start, size)
        blocks += [bytes_[n : n + BLOCK] for n in range(0, size, BLOCK)]
    if len(blocks) > BLOCKS:
        fail(f"{len(blocks)} blocks are more than {BLOCKS}")
    packed = squeeze(blocks)
    ends = [0]
    for block in packed:
        ends.append(ends[-1] + len(block))
    whole = struct.pack(f"<{len(ends)}I", *ends) + b"".join(packed)

    # The parts that stay, cut where one goes: rights, address, bytes in the file, bytes, alignment.
    stays, closed = [], []
    for _, rights, place_, start, _, filled, size, step in loaded:
        cuts = sorted((s, s + n) for s, n, _ in goes if start <= s < start + size)
        for begin, end in [*cuts, (start + size, None)]:
            stop = begin
            if end is not None:
                stop = max([s[3] + s[5] for s in program.sections if s[2] & 2 and start <= s[3] < begin], default=start)
            if stop > start:
                have = max(0, min(filled, stop - start))
                stays.append([rights, start, program.data[place_ : place_ + have], stop - start, step])
            if end is None:
                break
            closed.append((begin, end))
            place_, filled, size, start = place_ + end - start, filled - (end - start), size - (end - start), end
    # What goes begins at a block. Between that and what stays in front lies nothing, and it's closed as
    # well: the system may put something of its own into a hole.
    step = max(s[4] for s in stays)
    before = lambda begin: max(start + size for _, start, _, size, _ in stays if start + size <= begin)
    closed = [(begin, end, (before(begin) + step - 1) // step * step) for begin, end in closed]
    closed = [(page, end - page) for _, end, page in closed]
    last = max(start + size for _, start, _, size, _ in stays)
    last = (last + BLOCK - 1) // BLOCK * BLOCK
    stays.append([READ, last, whole, len(whole), step])
    table = struct.pack("<12Q", own_address, BLOCK, last, len(blocks), *parts)

    # The new file: the parts one behind the other, each at the place in a page that its address has.
    out, headers, where = bytearray(), [], []
    for rights, start, bytes_, size, step_ in stays:
        place = congruent(len(out), start, step_)
        out += bytes(place - len(out)) + bytes_
        headers.append([LOAD, rights, place, start, start, len(bytes_), size, step_])
        where.append((start, len(bytes_), place))

    def moved(address):
        return next((place + address - start for start, size, place in where if start <= address <= start + size), 0)

    place = moved(own_address)
    out[place + len(MARK) : place + len(MARK) + len(table)] = table
    for start, size in closed:
        # No rights at all. It names a place in the file that isn't the beginning: the system looks for
        # the program's headers in every part that says it has theirs.
        headers.append([LOAD, 0, congruent(BLOCK, start, step), start, start, size, size, step])
    headers.sort(key=lambda h: h[3])
    for part in program.parts:
        if part[0] != LOAD:
            headers.append([*part[:2], part[2] and moved(part[3]), *part[3:]])
    # In the order that they had: what is no part of memory stands behind those that are.
    if len(headers) * 56 > room[5]:
        fail(f"{len(headers)} headers don't go into {room[5]} bytes")
    at = moved(room[3])
    if at != room[3] or any(out[at : at + room[5]]):
        fail("the room for the headers isn't where the program begins")
    for n, header in enumerate(headers):
        struct.pack_into("<IIQQQQQQ", out, at + n * 56, *header)
    # The sections: for who reads the file, and for the names of the functions, which cig reads there.
    sections = []
    for name, section in zip(program.names, program.sections):
        section = section[:]
        if any(start <= section[3] < start + size for start, size in closed) and section[2] & 2:
            section[1], section[4] = NOBITS, moved(section[3])
        elif section[2] & 2:
            section[4] = moved(section[3])
        elif section[1] not in (0, NOBITS):
            bytes_ = program.bytes_of(section)
            out += bytes(-len(out) % max(1, section[8]))
            section[4] = len(out)
            out += bytes_
        sections.append(section)
    out += bytes(-len(out) % 8)
    struct.pack_into("<QQ", out, 32, at, len(out))
    struct.pack_into("<H", out, 56, len(headers))
    for section in sections:
        out += struct.pack("<IIQQQQIIQQ", *section)

    full = path.with_name(f"{path.name}.unpacked")
    new = path.with_name(f"{path.name}.packed")
    new.write_bytes(out)
    shutil.copymode(path, new)
    held_to(program, Program(new), stays[:-1], closed, own_address, table)
    os.replace(path, full)
    os.replace(new, path)
    before, after = (f.stat().st_size for f in (full, path))
    sizes = " and ".join(f"{size / 1e6:.2f} MB of {what}" for (_, size, _), what in zip(goes, ("code", "the unwinder's tables")))
    return f"{sizes} in {len(blocks)} blocks, packed {len(whole) / 1e6:.2f} MB: {after / 1e6:.1f} MB, {before / 1e6:.1f} before"


def held_to(before, after, stays, closed, own, table):
    """What stays of the program `before` is what it was in `after`, with its rights, but for the
    handler's table and the program's own headers. And nothing of it is in neither."""
    room = before.section(HEADERS)
    for rights, start, _, size, _ in stays:
        old, new = before.at(start, size), after.at(start, size)
        if start <= own < start + size:
            place = own - start + len(MARK)
            old = old[:place] + table + old[place + len(table) :]
        if start <= room[3] < start + size:
            place = room[3] - start
            old, new = (x[:place] + x[place + room[5] :] for x in (old, new))
        if start == 0:
            # Where the headers and the table of sections lie, and how many there are of the first.
            old, new = (x[:32] + x[48:56] + x[58:] for x in (old, new))
        if old != new:
            fail(f"what lies at {start:#x} is something else now")
        if not any(p[1] == rights and p[3] == start and p[6] == size for p in after.loaded()):
            fail(f"what lies at {start:#x} has other rights now")
    parts = [(start, size) for _, start, _, size, _ in stays] + closed
    for name, section in zip(before.names, before.sections):
        # A thread's own zeros have an address and no place.
        if section[2] & 2 and not section[2] & 0x400:
            if not any(start <= section[3] and section[3] + section[5] <= start + size for start, size in parts):
                fail(f"{name} is in no part of the program any more")


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    print(pack(sys.argv[1]))
