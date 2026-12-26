# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
#
# Are We Fast Yet, the suite's own Python, as one process doing one job (CPython and PyPy).
#
#   awfy.py NAME SIZE [ROUNDS]
#
# Loads the suite's class for NAME from the fetched sources (AWFY_SRC is the suite's root), runs its inner
# loop with SIZE, and prints `NAME SIZE: ok`. A wrong result prints what it got and ends with status 1.
# With ROUNDS the work is done that many times on one instance, each round timed by `time.perf_counter_ns`
# (monotonic, nanoseconds), and the times go to standard error when the last round is done.
#
# The fetched sources are loaded as they are, and no compiled copy is written beside them. Nothing of the
# suite is copied into this file.
import os
import sys
from time import perf_counter_ns

NAMES = [
    "Bounce", "CD", "DeltaBlue", "Havlak", "Json", "List", "Mandelbrot",
    "NBody", "Permute", "Queens", "Richards", "Sieve", "Storage", "Towers",
]


def refuse(why):
    sys.stderr.write(
        why + "\nusage: awfy.py NAME SIZE [ROUNDS]\n  NAME is one of: " + " ".join(NAMES) + "\n"
    )
    sys.exit(2)


def count(text, what):
    if not (text.isascii() and text.isdigit()) or int(text) < 1:
        refuse(what + " is not a whole number above 0: " + text)
    return int(text)


def main(args):
    if len(args) < 2 or len(args) > 3:
        refuse("two or three words are needed")
    name = args[0]
    if name not in NAMES:
        refuse("no program of the suite is named " + name)
    size = count(args[1], "SIZE")
    timed = len(args) == 3
    rounds = count(args[2], "ROUNDS") if timed else 1
    src = os.environ.get("AWFY_SRC")
    if not src:
        refuse("AWFY_SRC is not set: it names the folder the suite was fetched into")

    # The suite's folder goes first on the path: its `json.py` and `list.py` are the modules meant here.
    sys.dont_write_bytecode = True
    sys.path.insert(0, os.path.join(src, "benchmarks", "Python"))
    bench = getattr(__import__(name.lower()), name)()

    # What a failed run got: the class is asked once more, outside every timed round. A class that has its
    # own inner loop does not answer here; it has said what it got itself.
    def wrong(error=None):
        got = "(its own loop does not give it back)"
        if error is not None:
            got = "(" + str(error) + ")"
        else:
            try:
                answer = bench.benchmark()
                if answer is not None:
                    got = str(answer)
            except Exception:  # pylint: disable=broad-except
                pass
        sys.stdout.write(name + " " + str(size) + ": wrong result " + got + "\n")
        sys.stdout.flush()
        sys.exit(1)

    times = []
    for _ in range(rounds):
        failure = None
        ok = False
        start = perf_counter_ns()
        try:
            ok = bench.inner_benchmark_loop(size)
        except Exception as error:  # pylint: disable=broad-except
            failure = error
        times.append(perf_counter_ns() - start)
        if failure is not None:
            wrong(failure)
        if not ok:
            wrong()

    sys.stdout.write(name + " " + str(size) + ": ok\n")
    sys.stdout.flush()
    if timed:
        sys.stderr.write("".join("round %d %d\n" % (i + 1, t) for i, t in enumerate(times)))


main(sys.argv[1:])
