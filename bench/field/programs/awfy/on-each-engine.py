#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""The suite's CigScript programs on each engine of one cig, held to what the suite expects.

    python3 bench/field/programs/awfy/on-each-engine.py path/to/cig

They are real programs of up to 1,200 lines, so CI runs them on every change of cig (ci.yml). Each is
started at its small size on the tree-walker and on the VM, and once more with two rounds, whose times
have to come as two lines on standard error. Nothing is measured.
"""

import os
import re
import subprocess
import sys
import tempfile
import tomllib

HERE = os.path.dirname(os.path.abspath(__file__))


def main(cig):
    with open(os.path.join(HERE, "suite.toml"), "rb") as f:
        programs = [p for p in tomllib.load(f)["program"] if p["where"].get("cig", "").startswith("ours:")]
    wrong = 0
    with tempfile.TemporaryDirectory() as home:
        env = {"PATH": os.environ.get("PATH", ""), "HOME": home, "CIGSCRIPT_HOME": os.path.join(home, "cig"),
               "CIG_SEAL_KEY": "file", "CIG_MAX_STEPS": "0", "CIG_WARM": "off", "CIG_REPORTS": "never"}
        for program in programs:
            path = os.path.join(HERE, program["where"]["cig"].removeprefix("ours:"))
            for engine in ("tree", "vm"):
                for rounds in ([], ["2"]):
                    got = subprocess.run([cig, "run", "--engine", engine, path, "--", *program["small"], *rounds],
                                         env=env, capture_output=True, text=True, timeout=300)
                    lines = got.stderr.splitlines()
                    timed = [l for l in lines if re.fullmatch(r"info: round \d+ \d+", l)]
                    if (got.returncode, got.stdout, len(timed), len(lines)) == (0, program["expect_small"], 2 * len(rounds), 2 * len(rounds)):
                        continue
                    wrong += 1
                    print(f"{program['name']} on {engine} {' '.join(rounds)}: status {got.returncode}\n{got.stdout}{got.stderr}")
    print(f"{len(programs)} programs on two engines: {'every one is right' if not wrong else f'{wrong} runs are wrong'}")
    return 1 if wrong else 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.exit(main(os.path.abspath(sys.argv[1])))
