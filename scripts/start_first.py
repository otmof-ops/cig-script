#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Links cig to see what a start of it runs, and again with that in front.

    start_first.py ARGUMENT...

It stands between rustc and the C compiler that links, as static-pie.sh does: START_FIRST_CC
names that one (`cc`). `build-release.py` puts it there (decision 0014).

A system brings a program into memory by pieces of 64 KB around what it touches. What a start of
cig runs is 670 KB of its 11 MB, and lay in 48 pieces. So the first link is run: a breakpoint is
planted on every function and taken out when it is met, which tells every function a start comes
to, the C library's and the standard library's too, in 0.2 seconds and without a tool. The second
link has those functions side by side, and the constants they refer to. The linker is told so by a
script that adds to its own: what the script names and is not there costs nothing.

Behind those of a start lie the ones that programs of machine code come to, where there is a
compiler for them (START_FIRST_COMPILER), and then those of scripts that run for longer. Each time
those come first that most of them do.

Then the second program is run in the same ways. The pages of its constants are closed until
somebody reads one, and the third link has those that were read in front of the others.

Linux, on x86-64 and 64-bit ARM, with GNU's linker or LLVM's.
"""

import bisect
import collections
import contextlib
import ctypes
import errno
import hashlib
import json
import mmap
import os
import pathlib
import platform
import re
import shutil
import signal
import struct
import subprocess
import sys
import tempfile

import pack_cold

# In how many pieces of 64 KB the code of a start may lie in the end, that of a compiled program of
# bench/compute, and the constants that one of them reads. They are 6, 19 and 4. Far above that the
# linker did not take the order.
PIECES = 12
PROGRAM_PIECES = 30
CONSTANT_PIECES = 10

ROOT = pathlib.Path(__file__).resolve().parent.parent

# What a release is trained on (build-release.py), and what tells which functions runs come to:
# every script of these folders that changes nothing, and those of OWN, which are there for this. What is not run here is compiled for size
# and moved out of the way, an arm of the VM's loop too: trained without a loop over floats, cig
# ran one 15% slower than a plain build. So an instruction, or a kind of value it works on, that
# no script here has needs one. And a function that none comes to lies somewhere by itself, and
# brings its 64 KB in where it's needed.
TRAINING = [
    "bench/compute",
    "bench/micro",
    "docs/research/data/calls/programs",
    "scripts/training",
    "tests/corpus",
    "tests/scripts",
    "tests/steps",
    "tests/walker",
]
OWN = "scripts/training"
CHANGES = re.compile(r"\b(burn|shell|fs\.(write|append|mkdir|rm|cp|mv)|net|http|cmd)\b")

# What people ask cig beside that, and how it ends. SCRIPT stands for one.
SCRIPT = object()
COMMANDS = [
    (["--version"], 0),
    (["check", SCRIPT], 0),
    (["runs"], 0),
    (["--help"], 0),
    (["explain", "E502"], 0),
    (["unburn", "--last", "1"], 0),
    (["rum", SCRIPT], 3),
]

# What a program is given in every other run: arguments, and as many steps as it wants. People do
# that, and the scripts here ask for neither.
GIVEN = ("7", "two words")
SET = {"CIG_MAX_STEPS": "0"}


def settings(text):
    """[`SET`] for the script `text`, and nothing for one with a loop that has no end of its own: some
    of those are there to show what the limit of steps does."""
    return {} if "while true" in text else SET



# A script of the everyday kind, for what a start runs beyond a greeting's.
EVERYDAY = """\
stick began = time.mono_ns()
stick names = ["ann", "bob", "cid"]
pull greet(name, times) {
  roll said = ""
  for i in 0..times {
    said = said + "hello ${name} "
  }
  snuff said
}
roll seen = {}
for name in names {
  seen[name] = len(name)
  exhale greet(name, 2)
}
roll total = 0
for name in seen.keys() {
  total += seen[name]
}
if total > 5 and not (total == 7) {
  exhale "total ${total}"
}
try {
  cough "out"
} ashtray e {
  exhale e.message
}
exhale names.map(pack(x) => x + "!").filter(pack(x) => len(x) > 3)
exhale json.stringify(seen)
exhale args.len(), time.mono_ns() >= began
"""

# One that changes things, in the folder that it's started in, and leaves nothing there. Scripts of
# the folders above that do are left out, since nobody knows where.
CHANGING = """\
stick rows = [{name: "ann", n: 3}, {name: "bob", n: 12}, {name: "cid", n: 7}]
burn {
  fs.mkdir("notes/old")
  fs.write_text("notes/a.txt", "one\\ntwo\\n")
  fs.append_text("notes/a.txt", "three\\n")
  fs.cp("notes/a.txt", "notes/b.txt")
  fs.mv("notes/b.txt", "notes/old/b.txt")
  csv.write("notes/rows.csv", rows, {header: true})
  json.save("notes/rows.json", {rows: rows, when: time.now_iso()})
}
stick read = csv.read("notes/rows.csv", {header: true})
exhale fs.read_lines("notes/a.txt").len(), read.map(pack(r) => int(r.n)).sum(), fs.list("notes").len()
exhale json.load("notes/rows.json").rows.len(), fs.size("notes/a.txt"), hash.sha256_file("notes/old/b.txt")
burn {
  if cig.os() == "windows" {
    exhale proc.text("cmd", ["/c", "echo done"]).trim()
  } else {
    exhale proc.text("echo", ["done"]).trim()
  }
  fs.rm("notes")
}
"""

# What `ptrace` is asked for, and the events it is told to stop at (linux/ptrace.h).
TRACEME, CONT, STEP, GETREGS, SETREGS, CALLS = 0, 7, 9, 12, 13, 24
SETOPTIONS, SIGINFO, GETREGSET, SETREGSET, CALL_INFO = 0x4200, 0x4202, 0x4204, 0x4205, 0x420E
TELL_CALLS, FORK, VFORK, CLONE, EXEC, EXITKILL = 1, 1, 2, 3, 4, 1 << 20
WALL = 0x40000000  # `waitpid` for threads too
ARM = platform.machine() == "aarch64"
STOP = b"\x00\x00\x20\xd4" if ARM else b"\xcc"  # `brk #0`, `int3`
CALL = b"\x01\x00\x00\xd4" if ARM else b"\x0f\x05"  # `svc #0`, `syscall`
# Where the registers as the system gives them have the place a thread is at, the number of a system
# call, what it's given, and what it comes back with.
AT, NUMBER, GIVEN, CAME = (32, 8, (0, 1, 2), 0) if ARM else (16, 10, (14, 13, 12), 10)
MPROTECT, CLOSED, OPEN = 226 if ARM else 10, 0, 1
PRCTL, SET_DUMPABLE = 167 if ARM else 157, 4
PAGE = mmap.PAGESIZE


# How many seconds a start may take, with a stop at every function it comes to for the first
# time. One takes a fifth of a second.
LIMIT = 120


def fail(text):
    sys.exit(f"start_first: {text}")


def ptrace(what, pid, at=0, data=0):
    libc = ctypes.CDLL(None, use_errno=True)
    libc.ptrace.restype = ctypes.c_long
    libc.ptrace.argtypes = [ctypes.c_long, ctypes.c_long, ctypes.c_void_p, ctypes.c_void_p]
    if libc.ptrace(what, pid, at, data) == -1:
        error = ctypes.get_errno()
        raise OSError(error, f"ptrace {what} of process {pid}: {os.strerror(error)}")


def places_of(instruction, code):
    """Where `instruction` stands in `code`."""
    n = code.find(instruction)
    while n >= 0:
        if not ARM or n % 4 == 0:
            yield n
        n = code.find(instruction, n + 1)


def registers(pid, new=None):
    """The registers of the thread `pid`, which stands. With `new` it gets those."""
    own = new if new is not None else (ctypes.c_uint64 * 34)()
    if ARM:
        whole = (ctypes.c_uint64 * 2)(ctypes.addressof(own), ctypes.sizeof(own))
        ptrace(SETREGSET if new is not None else GETREGSET, pid, 1, ctypes.addressof(whole))
    else:
        ptrace(SETREGS if new is not None else GETREGS, pid, 0, ctypes.addressof(own))
    return own


class Elf:
    """A 64-bit ELF file: its sections and the table of its symbols."""

    def __init__(self, path):
        self.path = os.path.realpath(path)
        with open(path, "rb") as f:
            self.data = data = f.read()
        if data[:6] != b"\x7fELF\x02\x01":
            fail(f"{path} is no 64-bit little-endian ELF file")
        at, (size, count, names) = struct.unpack_from("<Q", data, 40)[0], struct.unpack_from("<HHH", data, 58)
        header = lambda n: struct.unpack_from("<IIQQQQIIQQ", data, at + n * size)
        # An object may have more sections than the header has room to say: the first one says it.
        count, names = count or header(0)[5], header(0)[6] if names == 0xFFFF else names
        self.sections = [header(n) for n in range(count)]
        self.section_name = [self.text(self.sections[names][4] + s[0]) for s in self.sections]
        # Name (its place), type, section, value, size of each symbol.
        self.symbols = []
        table = next((s for s in self.sections if s[1] == 2), None)
        more = next((s for s in self.sections if s[1] == 18), None)
        if table:
            strings = self.sections[table[6]][4]
            for n, (name, info, _, section, value, length) in enumerate(
                struct.iter_unpack("<IBBHQQ", data[table[4] : table[4] + table[5]])
            ):
                if section == 0xFFFF and more:
                    section = struct.unpack_from("<I", data, more[4] + n * 4)[0]
                self.symbols.append((strings + name, info & 15, section, value, length))

    def text(self, at):
        return self.data[at : self.data.index(b"\0", at)].decode()


class Program(Elf):
    """A program: every name and the length of each function by its address, and its code."""

    def __init__(self, path):
        super().__init__(path)
        # The sections that hold code (flag 4): address, place in the file, length.
        self.code = [s[3:6] for s in self.sections if s[1] == 1 and s[2] & 4]
        self.names, self.length = {}, {}
        for name, kind, section, address, length in self.symbols:
            if kind in (0, 2) and 0 < section < len(self.sections) and self.sections[section][2] & 4:
                name = self.text(name)
                # LLVM gives the symbol of what it splits off no type.
                if kind == 2 or name.endswith(".cold"):
                    self.names.setdefault(address, []).append(name)
                    self.length[address] = max(length, self.length.get(address, 0))
        # What a compiler has split off a function, since its profile says that it isn't run. It's
        # jumped into, and at any place.
        self.cold = sorted(f for f, names in self.names.items() if any(n.endswith(".cold") for n in names))
        # Its constants: the whole pages of them, and which ones each run that was watched has read.
        named = zip(self.section_name, self.sections)
        parts = [s[3:6] for name, s in named if name in (".rodata", ".rodata.start")]
        first = -(-min((at for at, _, _ in parts), default=0) // PAGE) * PAGE
        self.constants = (first, max((at + length for at, _, length in parts), default=0) // PAGE * PAGE)
        self.reads, self.read = [], set()
        # A place in it that makes a system call, and has no breakpoint over it: for calls of ours.
        self.door = next((at + n for at, code in self.planted() for n in places_of(CALL, code)), None)

    def planted(self):
        """The code with a breakpoint on each function, and over the whole of what is split off one:
        address and bytes of each section."""
        cold = set(self.cold)
        for start, at, length in self.code:
            code = bytearray(self.data[at : at + length])
            for f in self.names:
                if start <= f < start + length:
                    stops = STOP * max(1, self.length[f] // len(STOP) if f in cold else 1)
                    code[f - start : f - start + len(stops)] = stops
            yield start, bytes(code)

    def stood_at(self, address):
        """The function that the breakpoint at `address` is for, and how many bytes of it there are
        to put back. `None` if there is none."""
        if address in self.names and address not in self.cold:
            return address, len(STOP)
        n = bisect.bisect_right(self.cold, address)
        f = self.cold[n - 1] if n else address
        return (f, max(len(STOP), self.length[f])) if n and address < f + max(1, self.length[f]) else None

    def first_come(self, args, cwd, env, by=None):
        """The addresses of the functions that a run with `args` comes to, in the order it first
        does, and its exit code. The threads and processes it starts are followed, and those that
        run this program are planted too. With `by` it's that program that is run, and this one
        is watched wherever it's started."""

        order = {}

        def late(*_):
            last = self.names.get(next(reversed(order), None), ["none"])[0]
            fail(f"{' '.join(map(str, [self.path, *args]))} did not end in {LIMIT} seconds: {last} came last")

        # What is followed ends with this process (EXITKILL).
        before = signal.signal(signal.SIGALRM, late)
        signal.alarm(LIMIT)
        try:
            return self.followed(args, cwd, env, str(by or self.path), order)
        finally:
            signal.alarm(0)
            signal.signal(signal.SIGALRM, before)

    def followed(self, args, cwd, env, by, order):
        first = os.fork()
        if first == 0:
            try:
                nothing = os.open(os.devnull, os.O_RDWR)
                for stream in range(3):
                    os.dup2(nothing, stream)
                os.chdir(cwd)
                ptrace(TRACEME, 0)
                os.execve(by, [by, *map(str, args)], env)
            finally:
                os._exit(127)
        os.waitpid(first, 0)
        events = sum(1 << event for event in (FORK, VFORK, CLONE, EXEC))
        ptrace(SETOPTIONS, first, 0, EXITKILL | TELL_CALLS | events)
        processes, code = {first: Process(first, self)}, None
        self.read = set()
        ptrace(CALLS, first)
        while True:
            try:
                pid, how = os.waitpid(-1, WALL)
            except ChildProcessError:
                for one in processes.values():
                    one.leaves()
                self.reads.append(self.read)
                return list(order), code
            if not os.WIFSTOPPED(how):
                if pid == first:
                    code = os.waitstatus_to_exitcode(how)
                continue
            event, sent = how >> 16, os.WSTOPSIG(how)
            with whoever_is_gone(pid):
                if pid not in processes:
                    # A new one. Who made it may have ended by now and can't be asked. A thread has
                    # its process's memory. A process has a copy of its maker's, or the very same
                    # until it runs something else, and is planted anew.
                    of = thread_of(pid)
                    if of in processes:
                        processes[pid] = processes[of]
                    else:
                        missed = shows_itself(pid)
                        processes[pid] = Process(pid, self)
                        processes[pid].missed[pid] = missed
                elif event == EXEC:
                    processes[pid].leaves()
                    processes[pid] = Process(pid, self)
                elif sent == signal.SIGTRAP and not event:
                    order.setdefault(processes[pid].met(pid, self))
                elif sent == signal.SIGTRAP | 0x80:
                    processes[pid].called(pid, self)
                elif sent == signal.SIGSEGV and processes[pid].wants(pid, self):
                    sent = 0
            with contextlib.suppress(ProcessLookupError):
                # A new one begins with a stop that is no signal of the program's.
                if sent in (signal.SIGTRAP, signal.SIGTRAP | 0x80, signal.SIGSTOP):
                    sent = 0
                # One that came while it did something for us is given to it now.
                if not sent and pid in processes:
                    sent = processes[pid].missed.pop(pid, 0)
                ptrace(CALLS, pid, 0, sent)


@contextlib.contextmanager
def whoever_is_gone(pid):
    """One that stands can be killed all the same, and is gone when it's asked. Nobody may read its
    memory then, and that is no error. It is one if `pid` still stands."""
    with contextlib.suppress(ProcessLookupError, FileNotFoundError):
        try:
            yield
        except PermissionError:
            registers(pid)
            raise


def asks(pid, door, number, *given):
    """Has `pid` make a system call for us at `door`, a place in its code that makes one, and go on
    from where it stood. Returns the signal that came for it meanwhile, or 0."""
    own = registers(pid)
    new = type(own)(*own)
    for register, value in zip(GIVEN, given):
        new[register] = value
    new[NUMBER], new[AT] = number, door
    if not ARM:
        new[15] = 2**64 - 1  # It's in no system call that could have to be made again.
    registers(pid, new)
    missed = sent = 0
    while sent != signal.SIGTRAP:
        ptrace(STEP, pid)
        _, how = os.waitpid(pid, WALL)
        if not os.WIFSTOPPED(how):
            raise ProcessLookupError(f"process {pid} ended in a system call of ours")
        sent = os.WSTOPSIG(how)
        if sent != signal.SIGTRAP:
            missed = sent
    came = registers(pid)
    if came[CAME]:
        fail(f"system call {number} of process {pid} came back with {came[CAME]:#x}")
    goes_on(pid, own, came)
    return missed


def goes_on(pid, own, now):
    """`pid`, which has the registers `now`, gets its `own` back."""
    if ARM:
        # Where a thread stands at a system call the system shows something else in this one.
        own[7] = now[7]
    registers(pid, own)


def shows_itself(pid):
    """Has the new process `pid` let us into its memory. Who has a key in there lets nobody in, and
    what it starts inherits that until it runs another program. A new one stands right behind the
    system call that made it, which can make one for us. Returns what [`asks`] does."""
    return asks(pid, registers(pid)[AT] - len(CALL), PRCTL, SET_DUMPABLE, 1)


def thread_of(pid):
    """The process that `pid` is a thread of: itself, if it's one."""
    with open(f"/proc/{pid}/status") as status:
        return next(int(line.split()[1]) for line in status if line.startswith("Tgid:"))


class Process:
    """A process that is followed: its memory, and where the program lies in it, if it runs that."""

    def __init__(self, pid, program):
        self.base = None
        with open(f"/proc/{pid}/maps") as maps:
            for line in maps:
                part = line.rstrip("\n").split(maxsplit=5)
                if len(part) == 6 and part[5] == program.path:
                    self.base = int(part[0].split("-")[0], 16) - int(part[2], 16)
                    break
        # By thread: the system call that it's in, how often that was made again, and a signal that
        # waits for it.
        self.calls, self.again, self.missed = {}, collections.Counter(), {}
        self.is_closed = False
        if self.base is not None:
            self.memory = open(f"/proc/{pid}/mem", "r+b", buffering=0)
            for address, code in program.planted():
                self.writes(code, address)

    def leaves(self):
        """It's over, or runs something else from here on."""
        if self.base is not None:
            self.memory.close()

    def writes(self, code, address):
        """Puts `code` at `address` of the program, whose code nobody else can write."""
        os.pwrite(self.memory.fileno(), code, self.base + address)

    def met(self, pid, program):
        """The function whose breakpoint `pid` stands at. It is taken out, and `pid` goes on there."""
        own = registers(pid)
        if not ARM:
            own[AT] -= 1  # A process that met an `int3` stands behind it.
        stood = program.stood_at(own[AT] - self.base) if self.base is not None else None
        if stood is None:
            fail(f"process {pid} stopped at {own[AT]:#x}, where no breakpoint was")
        address, length = stood
        start, place, _ = next(c for c in program.code if c[0] <= address < c[0] + c[2])
        there = place + address - start
        self.writes(program.data[there : there + length], address)
        registers(pid, own)
        if not self.is_closed:
            # Its constants are closed from the first function on, and who reads one is heard of.
            self.is_closed = True
            first, end = program.constants
            if first < end and program.door is not None:
                self.asks(pid, program, MPROTECT, self.base + first, end - first, CLOSED)
        return address

    def asks(self, pid, program, number, *given):
        """Has `pid` make a system call for us. A signal that comes meanwhile waits for it."""
        missed = asks(pid, self.base + program.door, number, *given)
        if missed:
            self.missed[pid] = missed

    def opens(self, pid, program, places):
        """Opens the pages of constants that hold `places`, which were read. False if none does."""
        first, end = program.constants
        pages = {(at - self.base) // PAGE * PAGE for at in places} if self.base is not None else ()
        pages = [page for page in pages if first <= page < end]
        for page in pages:
            program.read.add(page)
            self.asks(pid, program, MPROTECT, self.base + page, PAGE, OPEN)
        return bool(pages)

    def wants(self, pid, program):
        """Whether `pid` stands since it read a constant in a closed page. It's open now."""
        about = (ctypes.c_uint64 * 16)()
        ptrace(SIGINFO, pid, 0, ctypes.addressof(about))
        return self.opens(pid, program, [about[2]])

    def called(self, pid, program):
        """`pid` stands in front of a system call, or behind one. Where the system itself can't read
        a constant nobody is sent a signal, and the call fails. It's made again with the page open."""
        about = (ctypes.c_uint64 * 11)()
        ptrace(CALL_INFO, pid, ctypes.sizeof(about), ctypes.addressof(about))
        if about[0] & 0xFF == 1:
            self.calls[pid] = registers(pid), about[4:10]
            return
        before, given = self.calls.pop(pid, (None, ()))
        is_bad = before is not None and ctypes.c_int64(about[3]).value == -errno.EFAULT
        # An address that is really wrong stays so.
        if is_bad and self.again[pid] < 8 and self.opens(pid, program, self.named(given)):
            self.again[pid] += 1
            before[AT] -= len(CALL)
            if not ARM:
                before[NUMBER] = before[15]
            goes_on(pid, before, registers(pid))
        else:
            self.again.pop(pid, None)

    def named(self, given):
        """The places in memory that a system call was `given`, and those that stand in there: it may
        be a list of texts. Each may go on in the next page."""
        found = nearer = set(given)
        for _ in range(2):
            words = set()
            for at in nearer:
                with contextlib.suppress(OSError, OverflowError):
                    read = os.pread(self.memory.fileno(), 512, at)
                    words |= {word for (word,) in struct.iter_unpack("<Q", read[: len(read) // 8 * 8])}
            nearer = words - found
            found = found | words
        return found | {at + PAGE for at in found}


def compiled(cig, version, source, module):
    """A compiled program, as cigcompile makes one (src/program.rs, format 2, stage b): `cig` with a
    script and its module behind it. There is no compiler here, and the module cig keeps will do."""
    runtime = cig.read_bytes()
    sha256 = hashlib.sha256
    record = {"format": 2, "name": "start", "file": "start.cig", "sha256": sha256(source).hexdigest()}
    record |= {"cig": version, "compiler": "start_first", "stage": "b", "opt": "0"}
    record["target"] = f"{platform.machine()}-unknown-linux-musl"
    record["runtime_sha256"] = sha256(runtime).hexdigest()
    payload = record = json.dumps(record, separators=(",", ":")).encode()
    table = b""
    for name, body in ((b"source", source), (b"bytecode", module)):
        payload += bytes(-(len(runtime) + len(payload)) % 16)
        lengths = len(body), len(payload), len(body)
        table += struct.pack("<8sHBBIQQ32s", name, 1, 0, 1, *lengths, sha256(body).digest())
        payload += body
    payload += table
    head = sha256(record + table).digest()
    return runtime + payload + struct.pack("<8sQIHH32s", b"CIGPROG2", len(payload), len(record), 2, 0, head)


def training():
    """The training set: each script with its text."""
    for folder in TRAINING:
        found = sorted((ROOT / folder).glob("*.cig"))
        if not found:
            fail(f"{folder} has no script: say in this file where they are now")
        for path in found:
            text = path.read_text(encoding="utf-8")
            code = "\n".join(line for line in text.split("\n") if not line.lstrip().startswith("#"))
            if folder == OWN or not CHANGES.search(code):
                yield path, text
    for name, text in (("everyday.cig", EVERYDAY), ("changing.cig", CHANGING)):
        yield pathlib.Path(name), text


def is_own(path):
    """Whether the script of that [`training`] is one of [`OWN`]: what people do now and then."""
    return path.is_relative_to(ROOT / OWN)


def most_first(runs):
    """The functions that `runs` come to: first the ones that most of them do. Among those that as
    many do, the ones that the same runs come to lie together, in the order they come in."""
    who, place = collections.defaultdict(list), {}
    for run, met in enumerate(runs):
        for n, f in enumerate(met):
            who[f].append(run)
            place[f] = n
    return sorted(who, key=lambda f: (-len(who[f]), who[f], place[f]))


def halves(program, order):
    """What is split off the functions in `order`, in the same order. Where somebody was seen in such
    a half it's in `order` by itself. But another program comes to blocks that nobody was seen in, and
    most of those belong to what most programs call. Anywhere else each would bring a piece of its own."""
    half = {name: f for f in program.cold for name in program.names[f]}
    names = [f"{name}.cold" for f in dict.fromkeys(order) for name in program.names.get(f, ())]
    return [half[name] for name in names if name in half]


class Starts:
    """Starts of `cig` in a home of their own, and the functions they come to."""

    def __init__(self, cig):
        self.cig, self.dir = pathlib.Path(cig).resolve(), pathlib.Path(tempfile.mkdtemp(prefix="cig-start-"))
        self.program = Program(self.cig)
        if not self.program.names:
            fail(f"{cig} has no names of functions: something took its symbols")
        # As people start it, but for the desktop's keyring: what a setting turns off, a start of
        # theirs runs, and it would not be seen here.
        self.env = {"HOME": str(self.dir), "TMPDIR": str(self.dir), "CIG_SEAL_KEY": "file"}
        self.env["PATH"] = os.environ.get("PATH", "/usr/bin:/bin")

    def __enter__(self):
        return self

    def __exit__(self, *_):
        shutil.rmtree(self.dir, ignore_errors=True)

    def script(self, name, text):
        path = self.dir / f"{name}.cig"
        path.write_text(text, encoding="utf-8")
        return path

    def say(self, *args):
        """What `cig` prints, run as it is."""
        how = {"env": self.env, "cwd": self.dir, "check": True, "text": True, "timeout": 60}
        return subprocess.run([str(self.cig), *map(str, args)], stdout=subprocess.PIPE, **how).stdout

    def of(self, *args, program=None, code=0, **env):
        """The functions of one start, which has to end with `code`."""
        program = program or self.program
        met, ended = self.watched(program, args, env)
        if ended != code:
            fail(f"{os.path.basename(program.path)} {' '.join(map(str, args))} ended with {ended}, not {code}")
        return met

    def watched(self, program, args, env):
        """A run of `program`, which is cig or has it in it: its constants are cig's."""
        came = program.first_come(args, self.dir, self.env | env)
        if program is not self.program:
            self.program.reads += program.reads
            program.reads = []
        return came

    def plainest(self):
        """A script of one line that ran before."""
        hello = self.script("hello", 'exhale "hello"\n')
        for _ in range(3):
            self.say("run", hello)
        return hello, self.of("run", hello)

    def all(self):
        """The functions that starts come to: the plainest one's first. Behind them what compiled
        programs come to beyond that, then what the first runs of scripts do, and last what only
        other starts need."""
        hello, order = self.plainest()
        # The one module the tin has by now. Its own bytes come after what seals them.
        (kept,) = (self.dir / ".cigscript/tin/modules").glob("*/*")
        module, version = kept.read_bytes(), self.say("--version").split()[1]
        module = module[module.index(b"CIGB") :]
        (self.dir / "start").write_bytes(compiled(self.cig, version, hello.read_bytes(), module))
        (self.dir / "start").chmod(0o755)
        order += self.of(program=Program(self.dir / "start"))
        order += self.by_machine_code()
        order += halves(self.program, order) + self.first_runs()
        order += self.of("run", self.script("everyday", EVERYDAY))
        order += self.of("run", self.script("wrong", "exhale [1, 2][5]\n"), code=1)
        order += self.of("run", self.script("no-script", "roll = 3\n"), code=2)
        self.say("run", self.script("changing", CHANGING))
        for args, code in COMMANDS:
            order += self.of(*(hello if a is SCRIPT else a for a in args), code=code)
        shutil.rmtree(self.dir / ".cigscript")
        order += self.of("run", hello)
        return list(dict.fromkeys(order))

    def by_machine_code(self):
        """The functions that compiled programs come to, those first that most of them do. They lie
        right behind a start's: a program runs nothing of what a check or the tree-walker needs.
        START_FIRST_COMPILER is a cigcompile that makes programs for this cig. Without one there
        are none."""
        compiler = os.environ.get("START_FIRST_COMPILER")
        scripts = [(path, text) for path, text in training() if not is_own(path)]
        runs = [met for _, met in self.programs(compiler, scripts)] if compiler else []
        if compiler and len(runs) < 60:
            fail(f"{compiler} makes {len(runs)} programs for this cig")
        return most_first(runs)

    def programs(self, compiler, scripts):
        """Each of `scripts` that `compiler` takes as a program over this cig, and the functions that
        it comes to. Every other one is given something ([`GIVEN`])."""
        for n, (path, text) in enumerate(scripts):
            given, more = (GIVEN, settings(text)) if n % 2 else ((), {})
            script, made = self.script("program", text), self.dir / "made"
            args = [compiler, "build", script, "-o", made, "--runtime", self.cig]
            how = {"env": self.env, "cwd": self.dir, "capture_output": True, "timeout": 300}
            if subprocess.run([*map(str, args)], **how).returncode == 0:
                program = Program(made)
                yield program, self.ends(path.name, *given, program=program, **more)

    def first_runs(self):
        """The functions that the first runs of scripts come to, each in a home that never saw one,
        those first that most of them do."""
        runs = []
        for n, (path, text) in enumerate(training()):
            home = str(self.dir / "elsewhere" / str(n))
            runs.append(self.ends(path.name, "run", self.script("first", text), CIGSCRIPT_HOME=home))
            shutil.rmtree(home, ignore_errors=True)
        return most_first(runs)

    def ends(self, what, *args, program=None, **env):
        """The functions of a run that comes to an end, be it one with an error: it's the end that it
        comes to when nobody watches."""
        program = program or self.program
        met, ended = self.watched(program, args, env)
        how = {"env": self.env | env, "cwd": self.dir, "capture_output": True, "timeout": 60}
        alone = subprocess.run([program.path, *map(str, args)], stdin=subprocess.DEVNULL, **how).returncode
        if ended != alone or not 0 <= alone < 64:
            fail(f"{what} ended with {ended} when it was watched, and by itself with {alone}")
        return met


# The end of the name of a section whose entries a linker may merge: numbers, and texts of C.
MERGED = re.compile(r"\.(cst|str)\d[.\d]*$")


def constants(path, functions):
    """The sections of constants in the object `path` that the functions in `functions` refer to,
    and the ones that the tables they refer to point at, in the order of the functions."""
    elf = Elf(path)
    names = elf.section_name
    # What each section refers to, by the relocations in it.
    pointed = {}
    for s in elf.sections:
        if s[1] == 4:
            entries = struct.iter_unpack("<QQq", elf.data[s[4] : s[4] + s[5]])
            pointed[s[7]] = {elf.symbols[info >> 32][2] for _, info, _ in entries}

    def to(those, kind):
        there = {n for of in those for n in pointed.get(of, ()) if n < len(names)}
        return sorted(n for n in there if names[n].startswith(kind))

    plain = lambda name: re.sub(r"^\.text\.((unlikely|hot|startup)\.)?|\.\d+$", "", name)
    place = {name: n for n, name in enumerate(functions)}
    code = sorted((n for n in pointed if plain(names[n]) in place), key=lambda n: place[plain(names[n])])
    found = []
    for n in code:
        found += to([n], ".rodata.") + to(to([n], ".data.rel.ro."), ".rodata.")
    return [name for name in dict.fromkeys(names[n] for n in found) if not MERGED.search(name)]


def read_first(places, reads):
    """The constants in the pages that runs have read (`reads`: a set of pages for each), as a linker's
    script names them: those that at least half of the runs did, the ones that fewer did, and apart
    from both the ones that are longer than a page, which are read in a few places. First come those
    that most runs read. `places` is the map that GNU's linker writes of a program, and says where
    each object's sections lie. Of another linker's nothing is found. What that one merges, it lists
    at places where nothing of it is: [`merged`]."""
    many = collections.Counter(page for read in reads for page in read)
    line = re.compile(r"^ (\.rodata\S*)\s+0x([0-9a-f]+)\s+0x([0-9a-f]+)\s+(\S.*)$", re.M)
    often, seldom, long = {}, {}, {}
    for name, at, length, of in line.findall(places):
        if MERGED.search(name):
            continue
        at, length = int(at, 16), int(length, 16)
        pages = range(at // PAGE * PAGE, at + length, PAGE) if length else ()
        runs = max((many[page] for page in pages), default=0)
        if runs:
            found = long if length > PAGE else often if 2 * runs >= len(reads) else seldom
            found.setdefault(one_of(name, of), (-runs, at))
    return [sorted(found, key=found.get) for found in (often, seldom, long)]


def merged(places, functions):
    """What the linker merges, as a script names it: numbers, which each object has in one section for
    a size, and the texts of C, 14 KB, in which mimalloc has the names of its options. Those that
    Rust's `format!` writes from are ten times as much. The linker makes one block of all that one
    section gets, in the order of the files, so they have to stay where they are. `places` is its
    map, as for [`read_first`]: a compiler of C gives the texts of a function a section of its name."""
    place, found = {name: n for n, name in enumerate(functions)}, {}
    for name in re.findall(r"^ (\.rodata\.\S+)", places, re.M):
        of = MERGED.sub("", name).removeprefix(".rodata.")
        if MERGED.search(name) and of in place:
            found[name] = place[of]
    texts = [f"*({name})" for name in sorted(found, key=lambda name: (found[name], name))]
    return ["*(.rodata.cst*)", *texts, "*(EXCLUDE_FILE(*.rcgu.o) .rodata.str*)"]


def one_of(section, of):
    """What names one object's `section` to the linker, where `of` is the object as its map has it:
    `/lib/libc.a(vfprintf.lo)`. In the one object that is all of its Rust each has a name of its own."""
    member = re.fullmatch(r"(.*)\(([^()]*)\)", of)
    if of.endswith(".rcgu.o"):
        return f"*({section})"
    if member:
        return f"*{os.path.basename(member[1])}:{member[2]}({section})"
    return f"*{os.path.basename(of)}({section})"


def in_front(program, order, objects, places, reads):
    """What tells the linker to put the functions of `order` in front of the rest of the code, and in
    front of the other constants the ones that were read ([`read_first`] has `places` and `reads`),
    then what it merges, and then those of these functions."""
    # Copies of one function are told apart by a number, which may be another one the next time.
    plain = lambda name: re.sub(r"\.\d+$", "", name)
    several = {plain(n) for names in program.names.values() for n in names if plain(n) != n}
    functions = list(dict.fromkeys(plain(name) for f in order for name in program.names[f]))
    lines = []
    for name in functions:
        # A section has its function's name. One that is hot, cold or for the start says so first.
        sections = [f".text.{kind}{name}" for kind in ("", "unlikely.", "hot.", "startup.")]
        # The cold half of a function that was split has a name and a section of its own.
        if name.endswith(".cold"):
            sections = [f".text.split.{name.removesuffix('.cold')}"]
        copies = [f"{section}.[0-9]*" for section in sections if name in several]
        lines.append(f"*({' '.join(sections + copies)})")
    often, seldom, long = read_first(places, reads)
    texts = [*often, *merged(places, functions), *seldom, *long]
    texts += [f"*({name})" for path in objects for name in constants(path, functions)]
    script = ""
    # `.text` alone is assembly that nobody named: 3 KB in all. What sets the handler for what's packed
    # has a half that the training never ran, as nothing was packed then, and that each start runs. The
    # constants begin on a page of their own: without that they lie behind the code, and can be run as
    # it can.
    for output, page, inputs in (
        (".text", "", ["*(.text)", f"*(.text.split.*{pack_cold.HANDLER}*)", *lines]),
        (".rodata", "  . = ALIGN(CONSTANT (MAXPAGESIZE));\n", texts),
    ):
        inside = "".join(f"    {one}\n" for one in inputs)
        script += f"SECTIONS\n{{\n{page}  {output}.start :\n  {{\n{inside}  }}\n}}\nINSERT BEFORE {output};\n"
    return script


def may_run(program):
    """The names of Rust's functions in `program` that may not be packed: all but those that were
    counted while the release was trained and never ran. build-release.py has a file of these, one a
    line (START_FIRST_IDLE). What's watched here are a few hundred slow runs, and a function that one
    start in ten comes to would be missing."""
    path = os.environ.get("START_FIRST_IDLE")
    idle = set(pathlib.Path(path).read_text(encoding="utf-8").split()) if path else set()
    # Copies of one function are told apart by a number, and the next link may have others.
    every = {re.sub(r"\.\d+$", ".[0-9]*", name) for names in program.names.values() for name in names}
    return sorted(name for name in every if name.startswith("_R") and name.removesuffix(".[0-9]*") not in idle)


def runnable(path):
    """The sections of the program at `path` that are no code and lie in pages that can be run."""
    program, found = Elf(path), []
    at = struct.unpack_from("<Q", program.data, 32)[0]
    size, count = struct.unpack_from("<HH", program.data, 54)
    for n in range(count):
        kind, flags, _, start, _, _, length, _ = struct.unpack_from("<IIQQQQQQ", program.data, at + n * size)
        if kind != 1 or not flags & 1:
            continue
        start, end = start & -4096, start + length + 4095 & -4096
        for name, section in zip(program.section_name, program.sections):
            flags, address, length = section[2], section[3], section[5]
            loaded, code = flags & 2, flags & 4
            if loaded and not code and length and address < end and address + length > start:
                found.append(name)
    return found


def pieces(program, met):
    """In how many pieces of 64 KB the functions `met` of `program` lie, how many they are, and
    how large."""
    length = program.length
    there = {piece for f in met for piece in range(f >> 16, (f + max(length[f], 1) - 1 >> 16) + 1)}
    return len(there), len(met), sum(length[f] for f in met)


def read(pages):
    """In how many pieces of 64 KB the `pages` of constants lie, and how large they are."""
    return len({page >> 16 for page in pages}), len(pages) * PAGE


def together(cig):
    """In how many pieces of 64 KB the functions lie that the plainest start of `cig` runs, how
    many they are, and how large. And the same of the constants it reads ([`read`])."""
    with Starts(cig) as starts:
        _, met = starts.plainest()
        return pieces(starts.program, met), read(starts.program.reads[-1])


def programs_together(cig, compiler):
    """The same of compiled programs, made by `compiler` of bench/compute: of the one whose
    functions lie in the most pieces, and of the one whose constants do."""
    with Starts(cig) as starts:
        of_bench = [(path, text) for path, text in training() if path.parent.name == "compute"]
        code = max(pieces(program, met) for program, met in starts.programs(compiler, of_bench))
        return code, max(map(read, starts.program.reads))


def link_in_order(cc, args, watched):
    """Links by the C compiler `cc` as `args` say, and then with the functions in front that `watched`
    names of the program that came of it: it's given the program's path, and gives it back as a
    `Program` with their addresses, in order. And once more with the constants in front that are
    read then."""
    link = [cc, *args]
    out = pathlib.Path(args[args.index("-o") + 1])
    order, places = (out.with_name(f"{out.name}.{what}") for what in ("ld", "map"))
    subprocess.run(link, check=True)
    # GNU's linker keeps code in pages of its own on x86-64, and on ARM it does not.
    apart = not runnable(out)
    program, met = watched(out)
    # The one object that is all of its Rust.
    objects = [a for a in args if a.endswith(".rcgu.o")]
    kept = may_run(program)

    def links(lie, reads):
        told = in_front(program, met, objects, lie, reads) + pack_cold.for_packing(kept)
        order.write_text(told, encoding="utf-8")
        subprocess.run([*link, f"-Wl,-T,{order}", f"-Wl,-Map,{places}"], check=True)

    # In the first program a page that's read has some fifty constants, and one of them was wanted.
    # Once they lie by their functions those that are read lie on a third as many pages.
    links("", [])
    again, _ = watched(out)
    links(places.read_text(encoding="utf-8", errors="replace"), again.reads)
    if apart and runnable(out):
        fail(f"{runnable(out)[0]} of {out} lies in pages that can be run, and only code did before")


def starts_of(cig):
    with Starts(cig) as starts:
        return starts.program, starts.all()


def main(args):
    if "-o" not in args:
        sys.exit(__doc__)
    link_in_order(os.environ.get("START_FIRST_CC", "cc"), args, starts_of)


if __name__ == "__main__":
    main(sys.argv[1:])
