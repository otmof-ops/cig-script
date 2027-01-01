#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Tests of scripts/start_first.py, over a small program in C: what it sees of a program that runs,
and how it has one linked.

    python3 scripts/test-release-scripts.py

Only a release is built by that script, an hour at a time, and what it gets wrong is seen late or
never: once it left its breakpoints in the children of a program that had closed its memory, and the
release was trained on a script that failed. So the program here does what is hard to follow. It has
threads that take signals all the time, children by `fork` and by `posix_spawn`, and has the system
read its constants, rightly and wrongly.

Linux, on x86-64 and 64-bit ARM, with a C compiler and its static libraries.
"""

import pathlib
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import start_first

PROGRAM = r"""
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <spawn.h>
#include <stdlib.h>
#include <string.h>
#include <sys/prctl.h>
#include <sys/time.h>
#include <sys/uio.h>
#include <sys/wait.h>
#include <unistd.h>

/* 256 KB in which each word says where it is. */
#define A(n) n, n + 1, n + 2, n + 3, n + 4, n + 5, n + 6, n + 7
#define B(n) A(n), A(n + 8), A(n + 16), A(n + 24), A(n + 32), A(n + 40), A(n + 48), A(n + 56)
#define C(n) B(n), B(n + 64), B(n + 128), B(n + 192), B(n + 256), B(n + 320), B(n + 384), B(n + 448)
#define D(n) C(n), C(n + 512), C(n + 1024), C(n + 1536), C(n + 2048), C(n + 2560), C(n + 3072), C(n + 3584)
#define E(n) D(n), D(n + 4096), D(n + 8192), D(n + 12288), D(n + 16384), D(n + 20480), D(n + 24576), D(n + 28672)
#define N 65536
const int table[N] = {E(0), E(32768)};
/* One that nobody reads, and one of a page that is read at one place. */
const int untouched[4096] = {D(0)};
const int touched[4096] = {D(0)};

extern char **environ;
static volatile long ticks, bad;
static void tick(int s) { (void)s; ticks++; }

__attribute__((noinline)) void nobody_calls_this(void) { bad += untouched[getpid() & 4095]; }

__attribute__((noinline)) void *reads(void *seed) {
  unsigned at = (unsigned)(long)seed * 7919;
  int p[2], got[200];
  if (pipe(p)) exit(3);
  for (int i = 0; i < 100; i++) {
    at = (at * 1103515245u + 12345u) % (N - 200);
    unsigned two = (at * 31 + 7) % (N - 200);
    if (table[at] != (int)at) bad++;
    /* The system reads them itself, and a list of them. */
    struct iovec v[2] = {{(void *)&table[two], 400}, {(void *)&table[at], 400}};
    ssize_t w;
    while ((w = writev(p[1], v, 2)) < 0 && errno == EINTR) {}
    if (w == 400) { ssize_t x = write(p[1], &table[at], 400); if (x > 0) w += x; }
    if (w != 800) { bad++; continue; }
    for (size_t have = 0; have < 800;) {
      ssize_t r = read(p[0], (char *)got + have, 800 - have);
      if (r > 0) have += r; else if (errno != EINTR) { bad++; break; }
    }
    for (int k = 0; k < 100; k++) if (got[k] != (int)two + k || got[100 + k] != (int)at + k) { bad++; break; }
  }
  return 0;
}

__attribute__((noinline)) int child(int i) {
  long b = 0;
  for (int k = i * 1000; k < N; k += 5001) b += table[k] != k;
  return b ? 9 : 40;
}

int main(int c, char **v) {
  /* Nobody else may look into its memory, as cig says when it has a key. */
  if (getenv("CLOSED")) prctl(PR_SET_DUMPABLE, 0);
  if (c > 1) return table[atoi(v[1])] % 50;
  if (getenv("PLAIN")) return *(volatile const int *)&touched[2048] == 2048 ? 23 : 1;
  struct sigaction a;
  memset(&a, 0, sizeof a);
  a.sa_handler = tick;
  a.sa_flags = SA_RESTART;
  sigaction(SIGPROF, &a, 0);
  sigaction(SIGCHLD, &a, 0);
  /* By the program's own time: by the clock a busy machine gives it the next one before it has gone on. */
  struct itimerval t = {{0, 1000}, {0, 1000}};
  setitimer(ITIMER_PROF, &t, 0);
  pthread_t th[3];
  for (long i = 0; i < 3; i++) pthread_create(&th[i], 0, reads, (void *)(i + 1));
  for (int i = 0; i < 4; i++) {
    int s;
    pid_t f = fork();
    if (!f) _exit(child(i));
    while (waitpid(f, &s, 0) < 0) {}
    if (!WIFEXITED(s) || WEXITSTATUS(s) != 40) bad++;
    char n[20];
    int at = i * 7001;
    n[0] = '0' + at / 10000; n[1] = '0' + at / 1000 % 10; n[2] = '0' + at / 100 % 10;
    n[3] = '0' + at / 10 % 10; n[4] = '0' + at % 10; n[5] = 0;
    char *args[] = {v[0], n, 0};
    pid_t q;
    if (posix_spawn(&q, v[0], 0, 0, args, environ)) { bad++; continue; }
    while (waitpid(q, &s, 0) < 0) {}
    if (!WIFEXITED(s) || WEXITSTATUS(s) != at % 50) bad++;
  }
  for (int i = 0; i < 3; i++) pthread_join(th[i], 0);
  /* Wrong for good: a read into constants, and a path that is nowhere. */
  int z = open("/dev/zero", O_RDONLY);
  errno = 0;
  if (read(z, (void *)&table[5], 64) != -1 || errno != EFAULT) bad++;
  errno = 0;
  if (open((char *)16, O_RDONLY) != -1 || errno != EFAULT) bad++;
  return bad || !ticks ? 1 : 23;
}
"""

FLAGS = ["-O2", "-fPIE", "-static-pie", "-pthread", "-ffunction-sections", "-fdata-sections"]
RIGHT = 23

# As GNU's linker writes its map: a name that is long has a line of its own.
MAP = """
 .rodata.often  0x0000000000001000      0x100 /tmp/a.o
 .rodata.a_name_that_is_long
                0x0000000000001100       0x80 /lib/libsmall.a(one.o)
 .rodata.seldom
                0x0000000000003000      0x200 /tmp/a.o
 .rodata.long   0x0000000000004000     0x3000 /tmp/a.o
 .rodata.unread
                0x0000000000009000      0x100 /tmp/a.o
 .rodata.cst16  0x0000000000001200       0x40 /tmp/a.o
 .rodata.second.str1.1
                0x0000000000001240       0x20 /lib/libsmall.a(one.o)
 .rodata.first.str1.8
                0x0000000000001240       0x20 /lib/libsmall.a(one.o)
 .rodata.nobody.str1.1
                0x0000000000001240       0x20 /lib/libsmall.a(one.o)
"""


class Watched(unittest.TestCase):
    """A program that is watched does what it does by itself, and the watcher sees all of it."""

    @classmethod
    def setUpClass(cls):
        cls.folder = tempfile.TemporaryDirectory(prefix="release-scripts-")
        cls.dir = pathlib.Path(cls.folder.name)
        (cls.dir / "program.c").write_text(PROGRAM, encoding="utf-8")
        subprocess.run(["cc", *FLAGS, "-c", "program.c", "-o", "program.o"], cwd=cls.dir, check=True)
        cls.link = [*FLAGS, str(cls.dir / "program.o"), "-o", str(cls.dir / "made")]
        subprocess.run(["cc", *cls.link], check=True)
        start_first.LIMIT = 60

    @classmethod
    def tearDownClass(cls):
        cls.folder.cleanup()

    def watch(self, **env):
        """What a run of the program comes to, by name, and the constants it reads."""
        program = start_first.Program(self.dir / "made")
        env = {"PATH": "/usr/bin:/bin", **env}
        met, code = program.first_come([], self.dir, env)
        alone = subprocess.run([program.path], cwd=self.dir, env=env, timeout=60).returncode
        self.assertEqual((code, alone), (RIGHT, RIGHT))
        return program, {name for f in met for name in program.names[f]}

    def test_threads_children_signals_and_calls_of_the_system(self):
        for _ in range(3):
            _, names = self.watch()
            self.assertLessEqual({"main", "reads", "child"}, names)
            self.assertNotIn("nobody_calls_this", names)

    def test_a_program_that_closes_its_memory_and_its_children(self):
        for _ in range(3):
            _, names = self.watch(CLOSED="1")
            self.assertLessEqual({"main", "reads", "child"}, names)

    def test_the_constants_that_were_read_and_no_others(self):
        program, _ = self.watch(PLAIN="1")
        place = {program.text(name): (value, length) for name, _, _, value, length in program.symbols}
        page = start_first.PAGE

        def inside(name):
            """The pages that have nothing else in them: the C library reads some of its own."""
            first, end = place[name][0], sum(place[name])
            return set(range(-(-first // page) * page, end // page * page, page))

        (read,) = program.reads
        middle = (place["touched"][0] + 4 * 2048) // page * page
        self.assertEqual(read & inside("touched"), {middle})
        self.assertEqual(read & (inside("untouched") | inside("table")), set())

    def test_what_runs_and_what_it_reads_is_linked_side_by_side(self):
        """Three links, and the program that comes of them is the same one in another order."""
        met = []

        def watched(path):
            program = start_first.Program(path)
            order = []
            for env in ({"PLAIN": "1"}, {}):
                came, code = program.first_come([], self.dir, {"PATH": "/usr/bin:/bin", **env})
                self.assertEqual(code, RIGHT)
                order += came
            met.append([program.names[f][0] for f in dict.fromkeys(order)])
            return program, list(dict.fromkeys(order))

        start_first.link_in_order("cc", self.link, watched)
        program, names = self.watch(PLAIN="1")
        place = {name: f for f, names in program.names.items() for name in names}
        ours = [place[name] for name in ("main", "reads", "child")]
        self.assertLess(max(ours) - min(ours), 1 << 16)
        before = {name for name, section in zip(program.section_name, program.sections) if section[1] == 1}
        self.assertLessEqual({".text.start", ".rodata.start"}, before)
        # What nobody reads lies behind what somebody does.
        value = {program.text(name): value for name, _, _, value, _ in program.symbols}
        self.assertLess(value["touched"], value["untouched"])
        self.assertEqual(len(met), 2)
        self.assertIn("main", names)


class Ordered(unittest.TestCase):
    """What the linker is told, from a map."""

    def test_what_most_runs_read_comes_first_and_what_is_long_last(self):
        reads = [{0x1000}, {0x1000}, {0x1000, 0x3000, 0x5000}]
        often, seldom, long = start_first.read_first(MAP, reads)
        self.assertEqual(often, ["*a.o(.rodata.often)", "*libsmall.a:one.o(.rodata.a_name_that_is_long)"])
        self.assertEqual(seldom, ["*a.o(.rodata.seldom)"])
        self.assertEqual(long, ["*a.o(.rodata.long)"])

    def test_what_the_linker_merges_is_told_by_functions(self):
        merged = start_first.merged(MAP, ["first", "second", "third"])
        texts = ["*(.rodata.first.str1.8)", "*(.rodata.second.str1.1)"]
        self.assertEqual(merged, ["*(.rodata.cst*)", *texts, "*(EXCLUDE_FILE(*.rcgu.o) .rodata.str*)"])
        self.assertFalse(any("str" in one or "cst" in one for some in start_first.read_first(MAP, [{0x1000}]) for one in some))


if __name__ == "__main__":
    unittest.main()
