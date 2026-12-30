#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""The power goes at every point of a run, and cig is asked for the run back (decision 0049).

    python3 scripts/power-cut.py target/release/cig [--only NAME,...] [--by-lot SEED:COUNT] [--most N]

A run is recorded with strace: every call that changes a file or a folder, with the bytes it wrote, and every call that has the
disk confirm something. From that, the state of the disk after a power cut is made for each point of the run: what was confirmed is
there, and of what wasn't, nothing, everything, everything but one, one alone, and some parts by lot. In each of those states cig is asked:

- does `cig runs` list the run, with the state the documents promise for that point, and the runs before it as they were?
- does `cig runs --verify --deep` find nothing that was edited?
- does `cig unburn` put every file back that the run had changed (or say E703 and leave the file alone)?
- does the script run again?

With `-undone` behind a name, the run is over, and it is its `cig unburn` that the power cuts short. Another `cig unburn` has to end it,
without `--force`.

`strict` believes the disk nothing that wasn't confirmed: neither a file's bytes nor a folder's names, in any order. `usual` is what
file systems with a journal do: names and folders reach the disk in the order they were made, and any confirmation takes along all of
them that came before it.

The check needs Linux, strace and sudo without a password: each state is made on a file system in memory of its own, in a mount
space of its own. cig itself runs as you.
"""
import argparse
import collections
import contextlib
import hashlib
import io
import json
import multiprocessing
import os
import pwd
import random
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time

ROOT = LIVE = HOME = WORK = CIG = ''
UID, GID = (int(n) for n in os.environ.get('POWER_AS', f'{os.getuid()}:{os.getgid()}').split(':'))
CALLS = ('open,openat,creat,close,dup,dup2,dup3,fcntl,write,writev,pwrite64,pwritev,pwritev2,ftruncate,truncate,fallocate,'
         'rename,renameat,renameat2,link,linkat,symlink,symlinkat,unlink,unlinkat,mkdir,mkdirat,rmdir,fsync,fdatasync,'
         'sync_file_range,sync,syncfs,copy_file_range,sendfile,splice,ioctl,lseek,chdir,fchdir,chmod,fchmod,fchmodat,utimensat')


def settle(root):
    """Where this process does its work."""
    global ROOT, LIVE, HOME, WORK
    ROOT, LIVE, HOME, WORK = root, root + '/live', root + '/live/home', root + '/live/work'


def env():
    return {'HOME': HOME, 'CIGSCRIPT_HOME': HOME + '/c', 'CIG_SEAL_KEY': 'file', 'CIG_WARM': 'off', 'PATH': '/usr/bin:/bin',
            'DBUS_SESSION_BUS_ADDRESS': 'unix:path=/nonexistent/bus', 'CIG_REPORTS': 'never'}


def cig(*args, seconds=20):
    p = subprocess.run([CIG, *args], cwd=WORK, env=env(), stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                       stderr=subprocess.PIPE, timeout=seconds, user=UID, group=GID, extra_groups=[])
    return p.returncode, p.stdout.decode('utf-8', 'replace'), p.stderr.decode('utf-8', 'replace')


# ---- what is on the disk ---------------------------------------------------------------------------------------------------------
class Tree:
    """Folders, files and links by number, as a file system has them."""

    def __init__(self):
        self.kind, self.data, self.names, self.mode, self.mtime, self.number = {}, {}, {}, {}, {}, {}
        self.next = 1

    def new(self, kind, mode, mtime, data=None):
        n = self.next
        self.next += 1
        self.kind[n], self.mode[n], self.mtime[n] = kind, mode, mtime
        if kind == 'dir':
            self.names[n] = {}
        else:
            self.data[n] = bytearray(data or b'')
        return n

    def copy(self):
        t = Tree.__new__(Tree)
        t.kind, t.mode, t.mtime, t.next, t.number = dict(self.kind), dict(self.mode), dict(self.mtime), self.next, self.number
        t.data = {k: bytearray(v) for k, v in self.data.items()}
        t.names = {k: dict(v) for k, v in self.names.items()}
        return t

    def paths(self, root):
        """Every path below `root`: (kind, mode, mtime, bytes)."""
        out = {}

        def walk(n, at):
            for name, m in self.names[n].items():
                p = at + '/' + name
                out[p] = (self.kind[m], self.mode[m], self.mtime[m], bytes(self.data[m]) if self.kind[m] != 'dir' else None)
                if self.kind[m] == 'dir':
                    walk(m, p)
        out[''] = ('dir', self.mode[root], self.mtime[root], None)
        walk(root, '')
        return out


def read_tree(path):
    t = Tree()

    def one(p):
        s = os.lstat(p)
        if stat.S_ISDIR(s.st_mode):
            n = t.new('dir', stat.S_IMODE(s.st_mode), s.st_mtime_ns)
            for name in sorted(os.listdir(p)):
                t.names[n][name] = one(p + '/' + name)
        elif stat.S_ISLNK(s.st_mode):
            n = t.new('link', 0o777, s.st_mtime_ns, os.fsencode(os.readlink(p)))
        else:
            n = t.new('file', stat.S_IMODE(s.st_mode), s.st_mtime_ns, open(p, 'rb').read())
        t.number[n] = s.st_ino
        return n
    return t, one(path)


class Disk:
    """A file system in memory of its own, in a mount space of its own: nobody else sees it. A fresh one numbers its files one after
    the other, so what was there before a run can be made again with the numbers it had: cig goes by them where a file was moved."""

    def __init__(self):
        os.makedirs(LIVE, exist_ok=True)
        self.up = False

    def fresh(self):
        self.close()
        run('mount', '-t', 'tmpfs', '-o', f'size=64m,mode=755,uid={UID},gid={GID}', 'tmpfs', LIVE)
        self.up = True

    def close(self):
        for wait in (0, 0.01, 0.05, 0.2, 1, 2) if self.up else ():
            time.sleep(wait)
            if subprocess.run(['umount', LIVE], stderr=subprocess.DEVNULL).returncode == 0:
                self.up = False
                return
        if self.up:
            raise SystemExit(f'{LIVE} is still in use: {run("fuser", "-vm", LIVE, check=False)}')


def run(*args, check=True):
    p = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if check and p.returncode:
        raise SystemExit(f'{" ".join(args)}: {p.stderr.strip()}')
    return p.stdout


def assemble(disk, rec, t):
    """Makes `t` on a fresh file system. What was there before the run has the number it had."""
    disk.fresh()
    held = {number: m for m, number in rec.tree.number.items() if m != rec.root}
    for number in range(2, max(held) + 1):
        m, at = held.get(number), f'{LIVE}/.{number}'
        kind = rec.tree.kind[m] if m else 'file'
        if kind == 'dir':
            os.mkdir(at)
        elif kind == 'link':
            os.symlink(b'x', os.fsencode(at))
        else:
            os.close(os.open(at, os.O_CREAT | os.O_WRONLY, 0o600))
        assert os.lstat(at).st_ino == number, (os.lstat(at).st_ino, number)
        if m is None:
            os.unlink(at)
    left = {m: f'{LIVE}/.{number}' for number, m in held.items()}

    def build(n, at):
        for name, m in t.names[n].items():
            p, old = at + '/' + name, left.pop(m, None)
            kind, data = t.kind[m], None if t.kind[m] == 'dir' else bytes(t.data[m])
            if kind == 'link':
                if old:
                    os.unlink(old)
                os.symlink(data, os.fsencode(p))
            elif old:
                os.rename(old, p)
            elif kind == 'dir':
                os.mkdir(p)
            if kind == 'dir':
                build(m, p)
            elif kind == 'file':
                fd = os.open(p, os.O_RDWR | os.O_CREAT, 0o600)
                os.pwrite(fd, data, 0)
                os.close(fd)
            os.chown(p, UID, GID, follow_symlinks=False)
            if kind != 'link':
                os.chmod(p, t.mode[m])
            os.utime(p, ns=(t.mtime[m], t.mtime[m]), follow_symlinks=False)
    build(rec.root, LIVE)
    for m, at in left.items():
        (os.rmdir if rec.tree.kind[m] == 'dir' else os.unlink)(at)


# ---- the recording ---------------------------------------------------------------------------------------------------------------
Op = collections.namedtuple('Op', 'at what kind node args')      # at: seconds; what: words for people
HEX = re.compile(r'"((?:\\x[0-9a-f]{2})*)"')


def text_of(s):
    return bytes.fromhex(s.replace('\\x', ''))


def split(args):
    out, depth, at = [], 0, 0
    for i, c in enumerate(args):
        if c in '[{(':
            depth += 1
        elif c in ']})':
            depth -= 1
        elif c == ',' and depth == 0:
            out.append(args[at:i].strip())
            at = i + 1
    out.append(args[at:].strip())
    return out


class Recording:
    """The calls of one run, as changes of numbered files and folders."""

    def __init__(self, tree, root, lines):
        self.tree, self.root, self.ops, self.confirms, self.odd = tree, root, [], [], []
        self.model = tree.copy()
        self.fds, self.cwd = {}, {}
        self.pending = {}
        for line in lines:
            m = re.match(r'(\d+) +([\d.]+) (.*)', line)
            if not m:
                continue
            pid, at, rest = int(m[1]), float(m[2]), m[3]
            if rest.startswith(('---', '+++')):
                continue
            if rest.endswith('<unfinished ...>'):
                self.pending[pid] = (rest[:-len('<unfinished ...>')], len(self.ops))
                continue
            began = len(self.ops)
            m = re.match(r'<\.\.\. (\w+) resumed>(.*)', rest)
            if m:
                head, began = self.pending.pop(pid, ('', began))
                rest = head + m[2]
            m = re.match(r'(\w+)\((.*)\) += (-?\d+|\?|0x[0-9a-f]+)', rest)
            if m and m[3] not in ('?',) and not m[3].startswith('-'):
                self.call(pid, at, m[1], split(m[2]), int(m[3], 0), began)

    # a path as (folder, name), and what is there now
    def place(self, pid, dirfd, path):
        if path.startswith(b'/'):
            full = os.fsdecode(path)
        else:
            base = self.cwd.get(pid, WORK) if dirfd is None else self.fds.get(dirfd, (None, None, None))[2]
            if base is None:
                return None, None
            full = base + '/' + os.fsdecode(path)
        full = os.path.normpath(full)
        if not (full + '/').startswith(LIVE + '/'):
            return None, None
        parts = [p for p in full[len(LIVE):].split('/') if p]
        n = self.root
        for p in parts[:-1]:
            n = self.model.names.get(n, {}).get(p)
            if n is None:
                return None, None
        return n, (parts[-1] if parts else None)

    def node(self, folder, name):
        if folder is None:
            return None
        return self.root if name is None else self.model.names[folder].get(name)

    def do(self, at, what, kind, node, *args):
        op = Op(at, what, kind, node, args)
        apply(self.model, op)
        self.ops.append(op)

    def name(self, n):
        def walk(m, p):
            if m == n:
                return p or '/'
            for name, k in self.model.names.get(m, {}).items():
                if (r := walk(k, p + '/' + name)) is not None:
                    return r
        return walk(self.root, '') or f'(no name, {n})'

    def write(self, at, fd, data, offset=None):
        f = self.fds.get(fd)
        if f is None or f[0] is None or self.model.kind[f[0]] != 'file':
            return
        n = f[0]
        if offset is None:
            offset = len(self.model.data[n]) if f[1]['append'] else f[1]['at']
            f[1]['at'] = offset + len(data)
        self.do(at, f'write {len(data)} at {offset} of {self.name(n)}', 'write', n, offset, bytes(data))

    def call(self, pid, at, name, a, ret, began):
        def fd(s):
            return None if s == 'AT_FDCWD' else int(s)

        def s(i):
            return text_of(HEX.search(a[i])[1])
        if name in ('open', 'openat', 'creat'):
            if name == 'openat':
                where, path, flags = fd(a[0]), s(1), a[2]
                mode = a[3] if len(a) > 3 else '0'
            else:
                where, path, flags = None, s(0), a[1] if name == 'open' else 'O_CREAT|O_WRONLY|O_TRUNC'
                mode = a[-1]
            folder, leaf = self.place(pid, where, path)
            n = self.node(folder, leaf)
            if folder is not None and n is None and 'O_CREAT' in flags:
                n = self.model.next
                self.do(at, f'make {os.fsdecode(path)[-60:]}', 'make', n, folder, leaf, 'file', int(mode, 8) & ~0o022, b'')
            elif n is not None and 'O_TRUNC' in flags and self.model.data.get(n):
                self.do(at, f'empty {self.name(n)}', 'size', n, 0)
            full = None
            if folder is not None:
                full = os.path.normpath((os.fsdecode(path) if path.startswith(b'/') else
                                         (self.cwd.get(pid, WORK) if where is None else self.fds[where][2]) + '/' + os.fsdecode(path)))
            self.fds[ret] = (n, {'append': 'O_APPEND' in flags, 'at': 0}, full)
        elif name == 'close':
            self.fds.pop(int(a[0]), None)
        elif name in ('dup', 'dup2', 'dup3') or name == 'fcntl' and a[1].startswith('F_DUPFD'):
            if int(a[0]) in self.fds:
                self.fds[ret] = self.fds[int(a[0])]
        elif name == 'fcntl':
            pass
        elif name == 'write':
            self.write(at, int(a[0]), s(1)[:ret])
        elif name == 'pwrite64':
            self.write(at, int(a[0]), s(1)[:ret], int(a[3]))
        elif name in ('writev', 'pwritev', 'pwritev2'):
            data = b''.join(text_of(m) for m in HEX.findall(a[1]))[:ret]
            self.write(at, int(a[0]), data, int(a[3]) if name != 'writev' else None)
        elif name == 'copy_file_range':
            src, dst = self.fds.get(int(a[0])), self.fds.get(int(a[2]))
            if dst and dst[0]:
                if not src or not src[0]:
                    self.odd.append('copied from outside')
                    return
                begin = src[1]['at'] if a[1] == 'NULL' else int(a[1].strip('[]'))
                data = bytes(self.model.data[src[0]][begin:begin + ret])
                src[1]['at'] += ret if a[1] == 'NULL' else 0
                self.write(at, int(a[2]), data, None if a[3] == 'NULL' else int(a[3].strip('[]')))
        elif name == 'sendfile':
            src = self.fds.get(int(a[1]))
            if self.fds.get(int(a[0]), (None,))[0]:
                begin = src[1]['at'] if a[2] == 'NULL' else int(a[2].strip('[]'))
                src[1]['at'] += ret if a[2] == 'NULL' else 0
                self.write(at, int(a[0]), bytes(self.model.data[src[0]][begin:begin + ret]))
        elif name == 'splice':
            if self.fds.get(int(a[2]), (None,))[0]:
                self.odd.append('splice into a file')
        elif name == 'ioctl':
            if 'FICLONE' in a[1]:
                self.odd.append('a clone')
        elif name == 'lseek':
            f = self.fds.get(int(a[0]))
            if f:
                f[1]['at'] = ret
        elif name in ('ftruncate', 'truncate'):
            n = self.fds.get(int(a[0]), (None,))[0] if name == 'ftruncate' else self.node(*self.place(pid, None, s(0)))
            if n is not None:
                self.do(at, f'size {a[1]} of {self.name(n)}', 'size', n, int(a[1]))
        elif name == 'fallocate':
            n = self.fds.get(int(a[0]), (None,))[0]
            if n is not None and 'KEEP_SIZE' not in a[1] and int(a[2]) + int(a[3]) > len(self.model.data[n]):
                self.do(at, f'room for {self.name(n)}', 'size', n, int(a[2]) + int(a[3]))
        elif name in ('mkdir', 'mkdirat'):
            where, i = (None, 0) if name == 'mkdir' else (fd(a[0]), 1)
            folder, leaf = self.place(pid, where, s(i))
            if folder is not None:
                self.do(at, f'folder {os.fsdecode(s(i))[-60:]}', 'make', self.model.next, folder, leaf, 'dir',
                        int(a[i + 1], 8) & ~0o022, None)
        elif name in ('symlink', 'symlinkat'):
            folder, leaf = self.place(pid, None if name == 'symlink' else fd(a[1]), s(len(a) - 1))
            if folder is not None:
                self.do(at, f'link {leaf}', 'make', self.model.next, folder, leaf, 'link', 0o777, s(0))
        elif name in ('link', 'linkat'):
            i, j = (0, 1) if name == 'link' else (1, 3)
            n = self.node(*self.place(pid, None if name == 'link' else fd(a[0]), s(i)))
            if name == 'linkat' and n is None and 'AT_SYMLINK_FOLLOW' in a[4]:
                m = re.search(rb'/proc/self/fd/(\d+)', s(i))
                n = self.fds[int(m[1])][0] if m else None
            folder, leaf = self.place(pid, None if name == 'link' else fd(a[2]), s(j))
            if folder is not None:
                self.do(at, f'second name {leaf}', 'name', n, folder, leaf)
        elif name in ('unlink', 'unlinkat', 'rmdir'):
            where, i = (None, 0) if name != 'unlinkat' else (fd(a[0]), 1)
            folder, leaf = self.place(pid, where, s(i))
            if folder is not None:
                self.do(at, f'remove {leaf}', 'gone', self.node(folder, leaf), folder, leaf)
        elif name in ('rename', 'renameat', 'renameat2'):
            f1, i, f2, j = (None, 0, None, 1) if name == 'rename' else (fd(a[0]), 1, fd(a[2]), 3)
            old, new = self.place(pid, f1, s(i)), self.place(pid, f2, s(j))
            if old[0] is not None and new[0] is not None:
                if 'EXCHANGE' in a[-1]:
                    self.do(at, f'swap {old[1]} and {new[1]}', 'swap', self.node(*old), *old, *new)
                else:
                    self.do(at, f'rename {old[1]} to {new[1]}', 'move', self.node(*old), *old, *new)
        elif name in ('chmod', 'fchmod', 'fchmodat'):
            if name == 'fchmod':
                n, mode = self.fds.get(int(a[0]), (None,))[0], a[1]
            else:
                i = 0 if name == 'chmod' else 1
                n, mode = self.node(*self.place(pid, None if name == 'chmod' else fd(a[0]), s(i))), a[i + 1]
            if n is not None:
                self.do(at, f'mode {mode} of {self.name(n)}', 'mode', n, int(mode, 8))
        elif name in ('fsync', 'fdatasync'):
            n = self.fds.get(int(a[0]), (None,))[0]
            if n is not None:
                self.confirms.append((began, len(self.ops), n, name, self.name(n)))
        elif name in ('sync', 'syncfs'):
            self.confirms.append((began, len(self.ops), None, name, 'everything'))
        elif name in ('chdir',):
            self.cwd[pid] = os.fsdecode(s(0))


def apply(t, op):
    k, n, a = op.kind, op.node, op.args
    if k == 'write':
        d, (offset, data) = t.data[n], a
        if len(d) < offset:
            d.extend(bytes(offset - len(d)))
        d[offset:offset + len(data)] = data
    elif k == 'size':
        d = t.data[n]
        if a[0] <= len(d):
            del d[a[0]:]
        else:
            d.extend(bytes(a[0] - len(d)))
    elif k == 'mode':
        t.mode[n] = a[0]
        return
    elif k == 'make':
        folder, leaf, kind, mode, data = a
        t.kind[n], t.mode[n], t.mtime[n] = kind, mode, 0
        if kind == 'dir':
            t.names.setdefault(n, {})
        else:
            t.data[n] = bytearray(data)
        t.next = max(t.next, n + 1)
        t.names[folder][leaf] = n
        t.mtime[folder] = int(op.at * 1e9)
    elif k == 'name':
        t.names[a[0]][a[1]] = n
        t.mtime[a[0]] = int(op.at * 1e9)
        return
    elif k == 'gone':
        t.names[a[0]].pop(a[1], None)
        t.mtime[a[0]] = int(op.at * 1e9)
        return
    elif k == 'move':
        t.names[a[0]].pop(a[1], None)
        t.names[a[2]][a[3]] = n
        t.mtime[a[0]] = t.mtime[a[2]] = int(op.at * 1e9)
        return
    elif k == 'swap':
        x, y = t.names[a[0]].get(a[1]), t.names[a[2]].get(a[3])
        t.names[a[0]][a[1]], t.names[a[2]][a[3]] = y, x
        return
    t.mtime[n] = int(op.at * 1e9)


def bare(t, op):
    """What stays of an operation whose name never reached its folder: a new file or folder is there, and nothing names it."""
    if op.kind == 'make':
        folder, leaf, kind, mode, data = op.args
        t.kind[op.node], t.mode[op.node], t.mtime[op.node] = kind, mode, 0
        if kind == 'dir':
            t.names.setdefault(op.node, {})
        else:
            t.data[op.node] = bytearray(data)
        t.next = max(t.next, op.node + 1)


# ---- what a power cut leaves -----------------------------------------------------------------------------------------------------
FOLDERS = {'make': (0,), 'name': (0,), 'gone': (0,), 'move': (0, 2), 'swap': (0, 2)}


def sure(rec, t, model):
    """The numbers of the operations before `t` that the disk has confirmed."""
    done = set()
    for began, ended, node, call, _ in rec.confirms:
        if ended > t:
            continue
        for i in range(began):
            op = rec.ops[i]
            if node is None:
                done.add(i)
            elif op.kind in FOLDERS:
                if any(op.args[j] == node for j in FOLDERS[op.kind]) or model == 'usual':
                    done.add(i)
            elif op.kind == 'mode' and model == 'usual' or op.node == node:
                done.add(i)
    return done


def cuts(rec, t, model, dice, by_lot):
    """The sets of operations that may be on the disk when the power goes after the first `t`."""
    firm = sure(rec, t, model)
    loose = [i for i in range(t) if i not in firm]
    out = [frozenset(firm), frozenset(range(t))]
    if model == 'usual':
        # Names and folders in their order; the bytes of a file as far as they came.
        meta = [i for i in loose if rec.ops[i].kind not in ('write', 'size')]
        files = collections.defaultdict(list)
        for i in loose:
            if rec.ops[i].kind in ('write', 'size'):
                files[rec.ops[i].node].append(i)
        for m in range(len(meta) + 1):
            base = firm | set(meta[:m])
            out.append(frozenset(base))
            out.append(frozenset(base | {i for f in files.values() for i in f}))
            for f in files.values():
                for k in range(1, len(f) + 1):
                    out.append(frozenset(base | set(f[:k])))
        for _ in range(by_lot):
            s = firm | set(meta[:dice.randint(0, len(meta))])
            for f in files.values():
                s |= set(f[:dice.randint(0, len(f))])
            out.append(frozenset(s))
    else:
        for i in loose:
            out.append(frozenset(firm | {i}))
            out.append(frozenset(set(range(t)) - {i}))
        for _ in range(by_lot):
            out.append(frozenset(firm | {i for i in loose if dice.random() < 0.5}))
    return out


def state(rec, chosen, times, folder_times):
    t = rec.tree.copy()
    for i, op in enumerate(rec.ops):
        if i in chosen:
            apply(t, op)
            if (op.kind, op.node) in times:
                t.mtime[op.node] = times[(op.kind, op.node)]
        else:
            bare(t, op)
    for n, (last, at) in folder_times.items():
        if last in chosen and n in t.mtime:
            t.mtime[n] = at
    return t


# ---- the runs --------------------------------------------------------------------------------------------------------------------
BEFORE = {'old.txt': b'as it was\n', 'more.txt': b'line one\n', 'gone.txt': b'to be removed\n', 'from.txt': b'moves\n',
          'folder/a.txt': b'a\n', 'folder/deep/b.txt': b'b\n', 'big.bin': b'0123456789abcdef' * 6000}
SCENES = {
    'write-two': ('burn { fs.write_text("new.txt", "one\\n") }\nburn { fs.write_text("old.txt", "changed\\n") }\nexhale "done"\n', 0),
    'write-one': ('burn { fs.write_text("old.txt", "changed\\n") }\nexhale "done"\n', 0),
    'every-kind': ('burn { fs.write_text("old.txt", "changed\\n") }\nburn { fs.append_text("more.txt", "line two\\n") }\n'
                   'burn { fs.rm("gone.txt") }\nburn { fs.mv("from.txt", "to.txt") }\nburn { fs.rm("folder") }\n'
                   'burn { fs.write_text("big.bin", "small now") }\nburn { fs.mkdir("made/here") }\n'
                   'burn { fs.cp("more.txt", "made/here/copy.txt") }\nexhale "done"\n', 0),
    'folders': ('burn { fs.mkdir("a/b/c") }\nburn { fs.write_text("a/b/c/1.txt", "1") }\nburn { fs.write_text("a/2.txt", "2") }\n'
                'burn { fs.rm("folder") }\nburn { fs.write_text("folder", "a file now") }\nburn { fs.rm("folder") }\n'
                'burn { fs.mkdir("folder/other") }\nburn { fs.write_text("folder/a.txt", "another a") }\n'
                'burn { fs.mv("folder", "elsewhere") }\nburn { fs.cp("elsewhere", "a/copy") }\nexhale "done"\n', 0),
    'swap': ('burn { fs.write_text("next/a.txt", "a new a") }\nburn { fs.write_text("next/c.txt", "c") }\n'
             'burn { fs.mv("folder", "folder.old") }\nburn { fs.mv("next", "folder") }\nburn { fs.rm("folder.old") }\n'
             'burn { fs.mv("old.txt", "old.txt.bak") }\nburn { fs.write_text("old.txt.new", "new") }\n'
             'burn { fs.mv("old.txt.new", "old.txt") }\nexhale "done"\n', 0),
    'fails': ('burn { fs.write_text("new.txt", "one\\n") }\nburn { fs.write_text("old.txt", "changed\\n") }\ncough "no"\n', 1),
    'one-block': ('burn {\n  fs.write_text("new.txt", "one\\n")\n  fs.write_text("old.txt", "changed\\n")\n'
                  '  fs.write_text("new.txt", "two\\n")\n}\nexhale "done"\n', 0),
}


def script_by_lot(seed):
    """A script of six to fourteen effects over a few names, each of which can be done."""
    dice = random.Random(seed)
    files, folders = {p: 1 for p in BEFORE}, {'folder', 'folder/deep'}
    lines = []

    def under(d):
        return [p for p in files if p.startswith(d + '/')], [f for f in folders if f == d or f.startswith(d + '/')]

    def new_place():
        base = dice.choice(sorted(folders) + ['', '', 'n'])
        return (base + '/' if base else '') + dice.choice(['x', 'y', 'z', 'old.txt', 'folder', 'a.txt'])

    def free(p):
        parts = p.split('/')
        return p not in files and p not in folders and not any('/'.join(parts[:i]) in files for i in range(1, len(parts)))

    def grow(p):
        parts = p.split('/')
        folders.update('/'.join(parts[:i]) for i in range(1, len(parts)))
    while len(lines) < dice.randint(6, 14):
        what = dice.choice(['write', 'write', 'over', 'append', 'rm', 'rmdir', 'mv', 'mv', 'mvdir', 'mvdir', 'cp', 'cpdir', 'mkdir'])
        f = dice.choice(sorted(files)) if files else None
        d = dice.choice(sorted(folders)) if folders else None
        to = new_place()
        if what == 'write' and free(to):
            lines.append(f'fs.write_text("{to}", "{dice.randint(1, 99)}")')
            grow(to)
            files[to] = 1
        elif what == 'over' and f:
            lines.append(f'fs.write_text("{f}", "{dice.randint(100, 999)}")')
        elif what == 'append' and f:
            lines.append(f'fs.append_text("{f}", "+")')
        elif what == 'rm' and f:
            lines.append(f'fs.rm("{f}")')
            del files[f]
        elif what == 'mkdir' and free(to):
            lines.append(f'fs.mkdir("{to}")')
            grow(to + '/x')
        elif what in ('mv', 'cp') and f and free(to):
            lines.append(f'fs.{what}("{f}", "{to}")')
            grow(to)
            files[to] = 1
            if what == 'mv':
                del files[f]
        elif what in ('rmdir', 'mvdir', 'cpdir') and d and (what == 'rmdir' or free(to) and not (to + '/').startswith(d + '/')):
            fs, ds = under(d)
            lines.append(f'fs.rm("{d}")' if what == 'rmdir' else f'fs.{what[:2]}("{d}", "{to}")')
            if what != 'rmdir':
                grow(to)
                files.update({to + p[len(d):]: 1 for p in fs})
            if what != 'cpdir':
                for p in fs:
                    del files[p]
                folders.difference_update(ds)
            if what != 'rmdir':
                folders.update(to + p[len(d):] for p in ds)
    out, at = [], 0
    while at < len(lines):
        n = dice.choice([1, 1, 1, 2, 3])
        out.append('burn {\n' + ''.join(f'  {x}\n' for x in lines[at:at + n]) + '}\n')
        at += n
    return ''.join(out) + 'exhale "done"\n'


def files_of(path):
    out = {}
    for at, _, files in os.walk(path):
        for f in files:
            p = at + '/' + f
            out[p[len(path) + 1:]] = os.fsencode(os.readlink(p)) if os.path.islink(p) else open(p, 'rb').read()
    return out


def record(disk, name, script, code, first, args):
    disk.fresh()
    os.makedirs(HOME)
    os.makedirs(WORK)
    for p, data in BEFORE.items():
        os.makedirs(os.path.dirname(WORK + '/' + p), exist_ok=True)
        open(WORK + '/' + p, 'wb').write(data)
    open(WORK + '/before.cig', 'w').write('burn { fs.write_text("earlier.txt", "x") }\nexhale 1\n')
    open(WORK + '/it.cig', 'w').write(script)
    for at, folders, files in os.walk(LIVE):
        for p in folders + files:
            os.chown(at + '/' + p, UID, GID)
    if not first:
        for _ in range(2):
            assert cig('run', 'before.cig')[0] == 0
    earlier = json.loads(cig('--json', 'runs')[1])
    undo = None
    if args == 'unburn':
        c, out, err = cig('run', 'it.cig')
        assert c == code, (c, out, err)
        undo = [r for r in json.loads(cig('--json', 'runs')[1]) if r['id'] not in [e['id'] for e in earlier]][0]['id']
    tree, root = read_tree(LIVE)
    log = ROOT + '/trace.txt'
    if os.path.exists(log):
        os.unlink(log)
    what = ['run', 'it.cig'] if undo is None else ['unburn', undo]
    p = subprocess.run(['strace', '-u', pwd.getpwuid(UID).pw_name, '-f', '-ttt', '-xx', '-s', '100000000', '-e', 'signal=none', '-e', 'trace=' + CALLS, '-o', log, '/usr/bin/env',
                        '-i', *[f'{k}={v}' for k, v in env().items()], CIG, *what], cwd=WORK, stdin=subprocess.DEVNULL,
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    want = code if undo is None else 0
    assert p.returncode == want, (p.returncode, p.stdout, p.stderr)
    rec = Recording(tree, root, open(log, errors='replace'))
    # The model has to come to what is really there.
    real, rroot = read_tree(LIVE)
    a, b = rec.model.paths(root), real.paths(rroot)
    wrong = [p for p in sorted(set(a) | set(b)) if (a.get(p) or (0,) * 4)[0] != (b.get(p) or (0,) * 4)[0]
             or (a.get(p) or (0,) * 4)[3] != (b.get(p) or (0,) * 4)[3]]
    assert not wrong, f'the model of {name} is not what is there: {wrong[:5]} {rec.odd}'
    return rec, b, earlier, undo


def judge(rec, t, want, wild, earlier, undo, original, facts):
    """What cig says of a state, against what is promised. Gives back the complaints and what was seen."""
    bad, seen = [], []
    c, out, err = cig('--json', 'runs')
    try:
        runs = {r['id']: r for r in json.loads(out)}
    except ValueError:
        return [f'`cig runs` gave no list: exit {c}, {err.strip()[:200]}'], ['no list']
    for e in earlier:
        r = runs.get(e['id'])
        if r is None or r['status'] != e['status'] or r['burns'] != e['burns']:
            bad.append(f"an earlier run is listed as {r and r['status']}")
    ours = runs.get(undo) if undo else next((r for r in runs.values() if r['id'] not in [e['id'] for e in earlier]), None)
    changed = {p: d for p, (k, _, _, d) in want.items() if p.startswith('/work/') and k != 'dir'}
    before = {'/work/' + p: d for p, d in original.items()}
    touched = changed != before
    over = t == len(rec.ops)
    seen.append(ours['status'] if ours else 'not listed')
    if undo is None:
        if touched and not ours:
            bad.append('files are changed and no run is listed')
        if facts['burned'] <= t and not ours:
            bad.append('the run had burned, and is not listed')
        if ours and ours['status'] == 'damaged':
            bad.append('listed as damaged' + (' though it had burned' if facts['burned'] <= t else ', and it had burned nothing'))
        if over and (not ours or ours['status'] != facts['status'] or ours['burns'] != facts['burns']):
            bad.append(f"the run had ended as {facts['status']} with {facts['burns']} burns, and is listed as "
                       f"{ours and (ours['status'], ours['burns'])}")
    elif not ours or ours['status'] == 'damaged' or over and ours['status'] != 'unburned':
        bad.append(f"the undone run is listed as {ours and ours['status']}")
    c, out, err = cig('runs', '--verify', '--deep')
    if c != 0:
        seen.append('verify: ' + re.sub(r'\d{8}T\d{6}-[0-9a-f]+', 'ID', (out + err).strip().replace('\n', ' / '))[:160])
        window = 'found before touching anything' in out + err and not kept_sure(rec, t)
        if not window and not re.search(r'ends mid-line|cut short|no line in the ledger|torn|unburn of this run was cut', out + err):
            bad.append(f'verify: {(out + err).strip()[:200]}')
    if ours:
        def now():
            return {'/work/' + p: d for p, d in files_of(WORK).items()}

        def other(a, b):
            return sorted(p for p in set(a) | set(b) if a.get(p) != b.get(p))
        c, out, err = cig('unburn', ours['id'])
        said, how = out + err, '`cig unburn`'
        if 'E704' in said and other(now(), before):
            # A file isn't what the run left: its bytes never reached the disk. That is for the user to say.
            seen.append('E704 (the file is not what the run left)')
            if undo:
                # Where a script by lot moves folders into each other, the journal can't explain every state on the way back.
                what = re.search(r'^  - (.*)', said, re.M)[1]
                (seen if wild else bad).append('an unburn that was cut short asks for --force' + ('' if wild else ': ' + what))
            c, out, err = cig('unburn', ours['id'], '--force')
            said, how = out + err, '`cig unburn --force`'
        left = other(now(), before)
        stray = [p for p in left if '.cig-restore-' in p]
        left = [p for p in left if p not in stray]
        if stray:
            seen.append('a file of a restore that was cut short is left')
            if 'E703' not in said and not wild:
                bad.append('a file of a restore that was cut short is left behind')
        if left and 'E703' in said and all(now().get(p) == changed.get(p) for p in left):
            seen.append('E703, and the file left alone')
            if kept_sure(rec, t):
                bad.append('E703, though the kept state was confirmed')
        elif left:
            bad.append(f'after {how} (exit {c}) not as before: {left[:4]}: ' + re.sub(r'\d{8}T\d{6}-[0-9a-f]+', 'ID', said.strip()[-160:]))
    c, out, err = cig('run', 'before.cig')
    if c != 0:
        bad.append(f'the next run ends with {c}: {err.strip()[:200]}')
    return bad, seen


def kept_sure(rec, t):
    """Were the kept states of all entries written before `t` confirmed? The documents leave a window of 64 entries or 10 ms."""
    firm = sure(rec, t, 'strict')
    return not any(i not in firm for i in range(t) if '/tin/' in rec.ops[i].what and 'modules' not in rec.ops[i].what
                   and rec.ops[i].kind in ('write', 'make', 'move'))


def try_one(job):
    """One script, and every state that a power cut can leave of it. Gives back what to print, and whether all was as promised."""
    name, script, code, first, how, o = job
    settle(f'{o.root}/{name}')
    out = io.StringIO()
    disk = Disk()
    try:
        with contextlib.redirect_stdout(out):
            fine = go_through(disk, name, script, code, first, how, o)
    finally:
        disk.close()
    return out.getvalue(), fine


def go_through(disk, name, script, code, first, how, o):
    began = time.time()
    rec, final, earlier, undo = record(disk, name, script, code, first, how)
    with open(WORK + '/before.cig', 'rb') as f:
        original = {**BEFORE, 'it.cig': script.encode(), 'before.cig': f.read()}
    if not first:
        original['earlier.txt'] = b'x'
    if o.calls:
        print_calls(rec)
    ended = json.loads(cig('--json', 'runs')[1])
    ours = [r for r in ended if r['id'] not in [e['id'] for e in earlier]] if undo is None else []
    names = {n: rec.name(n) for n in rec.model.kind}
    inside = {n for n, at in names.items() if at.startswith('/work')}
    burned = next((i for i, op in enumerate(rec.ops) if op.kind in FOLDERS and any(op.args[j] in inside for j in FOLDERS[op.kind])
                   or op.node in inside), len(rec.ops)) + 1
    facts = {'burned': burned, 'status': ours[0]['status'] if ours else None, 'burns': ours[0]['burns'] if ours else None}
    # The run index holds each record to its time, and the runs folder to its own.
    times, folder_times = {}, {}
    for n, at in names.items():
        if at not in final:
            continue
        if final[at][0] == 'file':
            last = [op.kind for op in rec.ops if op.node == n and op.kind in ('write', 'size', 'make')]
            if last:
                times[(last[-1], n)] = final[at][2]
        elif rec.model.kind[n] == 'dir':
            last = [i for i, op in enumerate(rec.ops) if op.kind in FOLDERS and any(op.args[j] == n for j in FOLDERS[op.kind])]
            if last:
                folder_times[n] = last[-1], final[at][2]
    dice = random.Random(f'{o.seed} {name} {o.model}')
    states = {}
    for t in range(len(rec.ops) + 1):
        for chosen in cuts(rec, t, o.model, dice, o.extra):
            # The same bytes promise more the later the power goes.
            states[chosen] = max(states.get(chosen, 0), t)
    todo = sorted(states.items(), key=lambda x: (x[1], sorted(x[0])))
    if o.most and len(todo) > o.most:
        todo = [todo[i * len(todo) // o.most] for i in range(o.most)]
    found, sights, done = collections.defaultdict(list), collections.Counter(), set()
    for chosen, t in todo:
        tree = state(rec, chosen, times, folder_times)
        want = tree.paths(rec.root)
        bytes_of_it = repr(sorted((p, kind, data) for p, (kind, _, _, data) in want.items())).encode()
        key = hashlib.sha256(bytes_of_it).digest(), t >= burned, t == len(rec.ops)
        if key in done:
            continue
        done.add(key)
        assemble(disk, rec, tree)
        bad, seen = judge(rec, t, want, name.startswith('by-lot'), earlier, undo, original, facts)
        sights.update(seen)
        for b in bad:
            found[b].append((t, chosen))
    print(f"{name}: {len(rec.ops)} changes, {len(rec.confirms)} waits for the disk, {len(todo)} cuts, {len(done)} different states, "
          f"{time.time() - began:.0f} s: "
          f"{'every one as promised' if not found else str(sum(map(len, found.values()))) + ' COMPLAINTS'}")
    if o.verbose or found:
        print('    ' + script.rstrip().replace('\n', '\n    '))
        for what, n in sights.most_common(12):
            print(f'    {n:5}  {what}')
    for b, where in sorted(found.items(), key=lambda x: -len(x[1]))[:12]:
        t, chosen = where[0]
        print(f'  !! {len(where)} times: {b}')
        missing = [i for i in range(t) if i not in chosen]
        print(f"     first after {t} ({rec.ops[t - 1].what if t else 'nothing'}); not on the disk: "
              + ('; '.join(f'{i} {rec.ops[i].what}' for i in missing[:6]) or 'nothing') + (' ...' if len(missing) > 6 else ''))
        if o.keep:
            put_to = f"{os.path.abspath(o.keep)}/{name}-{hashlib.sha256(b.encode()).hexdigest()[:8]}"
            shutil.rmtree(put_to, ignore_errors=True)
            assemble(disk, rec, state(rec, chosen, times, folder_times))
            shutil.copytree(LIVE, put_to, symlinks=True)
    return not found


def print_calls(rec):
    waits = iter(rec.confirms + [(0, len(rec.ops) + 1, None, '', '')])
    wait = next(waits)
    for k in range(len(rec.ops) + 1):
        while wait[1] <= k:
            print(f'      {wait[3]:9} {wait[4]}')
            wait = next(waits)
        if k < len(rec.ops):
            print(f'{k:4}  {rec.ops[k].what}')


def main():
    global CIG
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument('cig')
    a.add_argument('--only', default='', help='these scripts alone, by name')
    a.add_argument('--by-lot', default='', metavar='SEED:COUNT', help='and scripts by lot, each run and undone')
    a.add_argument('--model', default='usual', choices=('usual', 'strict'), help='what is believed of a disk')
    a.add_argument('--extra', type=int, default=3, help='states by lot at each point')
    a.add_argument('--most', type=int, default=0, help='at the most so many states a script, spread evenly')
    a.add_argument('--seed', type=int, default=1)
    a.add_argument('--jobs', type=int, default=os.cpu_count())
    a.add_argument('--calls', action='store_true', help='print the calls of each script')
    a.add_argument('--verbose', action='store_true', help='say what cig said in each kind of state')
    a.add_argument('--keep', default='', help='a folder for one state of each complaint')
    a.add_argument('--root', default='', help=argparse.SUPPRESS)
    o = a.parse_args()
    if os.geteuid():
        root = tempfile.mkdtemp(prefix='power-cut-', dir='/dev/shm' if os.path.isdir('/dev/shm') else None)
        os.execvp('sudo', ['sudo', '-n', 'unshare', '--mount', 'env', f'POWER_AS={UID}:{GID}', sys.executable, os.path.abspath(__file__),
                           *sys.argv[1:], '--root', root])
    CIG = os.path.abspath(o.cig)
    jobs = [(name, script, code, False, None) for name, (script, code) in SCENES.items()]
    jobs += [('write-two-first', *SCENES['write-two'], True, None)]
    jobs += [(name + '-undone', *SCENES[name], False, 'unburn') for name in ('one-block', 'every-kind', 'swap', 'folders')]
    if o.by_lot:
        seed, count = map(int, o.by_lot.split(':'))
        jobs += [(f'by-lot-{n}{undone}', script_by_lot(n), 0, False, undone and 'unburn') for n in range(seed, seed + count)
                 for undone in ('', '-undone')]
    jobs = [(*j, o) for j in jobs if not o.only or j[0] in o.only.split(',')]
    fine = True
    try:
        with multiprocessing.get_context('fork').Pool(o.jobs, maxtasksperchild=1) as pool:
            for said, as_promised in pool.imap(try_one, jobs, chunksize=1):
                print(said, end='', flush=True)
                fine &= as_promised
    finally:
        shutil.rmtree(o.root, ignore_errors=True)
    print('Every state was as promised.' if fine else 'Not every state was as promised.')
    sys.exit(not fine)


if __name__ == '__main__':
    main()
