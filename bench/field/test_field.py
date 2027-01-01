#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""test_field.py: the tests of the field's harness. No network (one server on 127.0.0.1), under a minute.

    python3 field/test_field.py

field.py's refusals: a wrong sum, a wrong signature, a key that is not the pinned one, a missing need, an
unknown language, a download taken up again. The hold-out draw. The board's arithmetic: medians, settled
rounds, the rank test held to a count of every order, verdicts on rows written here, and the two board
scripts held to each other with faults planted in each. The launcher's memory reading against a known
amount, and one whole session of a field made of shell scripts.
"""

import contextlib
import csv
import hashlib
import http.server
import io
import itertools
import glob
import json
import os
import random
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import types
import unittest
import unittest.mock

HERE = os.path.dirname(os.path.abspath(__file__))
from fractions import Fraction  # noqa: E402

sys.path.insert(0, HERE)

import board  # noqa: E402
import check_board  # noqa: E402
import field  # noqa: E402
import limits  # noqa: E402
import measure  # noqa: E402
import settled  # noqa: E402

UNDER = field.under()       # the ceiling every start of a program goes under, where the machine asks for one


def run_field(*argv):
    """field.py's status and what it printed."""
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        status = field.main(list(argv))
    return status, out.getvalue()


class Served(http.server.BaseHTTPRequestHandler):
    files, asked = {}, []

    def do_GET(self):
        Served.asked.append((self.path, self.headers.get("Range"), self.headers.get("User-Agent")))
        blob = Served.files.get(self.path)
        if blob is None:
            self.send_error(404)
            return
        start = 0
        if self.headers.get("Range"):
            start = int(self.headers["Range"].split("=")[1].rstrip("-"))
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {start}-{len(blob) - 1}/{len(blob)}")
        else:
            self.send_response(200)
        self.send_header("Content-Length", str(len(blob) - start))
        self.end_headers()
        self.wfile.write(blob[start:])

    def log_message(self, *_):
        pass


class Case(unittest.TestCase):
    made = 0

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="test-field-", dir=os.environ.get("TMPDIR"))
        cls.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Served)
        cls.url = f"http://127.0.0.1:{cls.server.server_address[1]}"
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()

    @classmethod
    def tearDownClass(cls):
        cls.server.shutdown()
        cls.server.server_close()
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def folder(self, name):
        Case.made += 1
        path = os.path.join(self.tmp, f"{Case.made:03d}-{type(self).__name__}-{name}")
        os.makedirs(path)
        return path

    def write(self, path, text):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        return path


# ---- field.py's refusals --------------------------------------------------------

class Refusals(Case):
    def versions(self, name, blob, extra="", sha256=None, tier="dynamic"):
        Served.files[f"/{name}.tar.gz"] = blob
        return self.write(os.path.join(self.folder("v"), "versions.toml"), f"""
[{name}]
name = "{name}"
tier = "{tier}"
version = "1.0"
[{name}.get.any]
url = "{self.url}/{name}.tar.gz"
sha256 = "{sha256 or hashlib.sha256(blob).hexdigest()}"
{extra}
""")

    def test_a_wrong_sum_is_refused_and_the_file_set_aside(self):
        versions = self.versions("wrongsum", b"the release", sha256="0" * 64)
        root = self.folder("field")
        status, said = run_field("--field", root, "--versions", versions, "fetch", "wrongsum")
        self.assertEqual(status, 1)
        self.assertIn("REFUSED", said)
        self.assertIn("sha256 is " + hashlib.sha256(b"the release").hexdigest(), said)
        self.assertTrue(os.path.exists(os.path.join(root, "get", "0" * 64, "wrongsum.tar.gz.bad")))
        self.assertFalse(os.path.exists(os.path.join(root, "get", "0" * 64, "wrongsum.tar.gz")))
        status, said = run_field("--field", root, "--versions", versions, "build", "wrongsum")
        self.assertEqual(status, 1, said)
        self.assertFalse(os.path.exists(os.path.join(root, "lang", "wrongsum-1.0")), "nothing is unpacked before its sum is right")

    def test_a_file_changed_after_its_fetch_is_refused(self):
        versions = self.versions("changed", b"as released")
        root = self.folder("field")
        self.assertEqual(run_field("--field", root, "--versions", versions, "fetch", "changed")[0], 0)
        archive = os.path.join(root, "get", hashlib.sha256(b"as released").hexdigest(), "changed.tar.gz")
        with open(archive, "ab") as f:
            f.write(b"!")
        status, said = run_field("--field", root, "--versions", versions, "verify", "changed")
        self.assertEqual(status, 1)
        self.assertIn("versions.toml says", said)

    def test_an_unknown_language_is_refused(self):
        versions = self.versions("known", b"x")
        status, said = run_field("--field", self.folder("field"), "--versions", versions, "list", "nope")
        self.assertEqual(status, 2)
        self.assertIn("no language `nope`", said)

    def test_a_missing_need_leaves_the_language_out_with_the_reason(self):
        versions = self.versions("needy", b"x", '[needy.build]\nneeds = ["no-such-tool-of-the-field", "header:no/such/header.h"]\nsteps = ["true"]\n')
        root = self.folder("field")
        status, said = run_field("--field", root, "--versions", versions, "build", "needy")
        self.assertEqual(status, 1)
        self.assertIn("LEFT OUT: `no-such-tool-of-the-field` is not on PATH", said)
        self.assertIn("the header <no/such/header.h> is not on the machine", said)
        self.assertEqual(Served.asked.count(("/needy.tar.gz", None, field.AGENT)), 0, "nothing is fetched for a language that is left out")

    def test_a_download_is_taken_up_where_it_stopped(self):
        blob = bytes(random.Random(1).randrange(256) for _ in range(50000))
        versions = self.versions("resumed", blob)
        root = self.folder("field")
        folder = os.path.join(root, "get", hashlib.sha256(blob).hexdigest())
        os.makedirs(folder)
        with open(os.path.join(folder, "resumed.tar.gz.part"), "wb") as f:
            f.write(blob[:20000])
        status, said = run_field("--field", root, "--versions", versions, "fetch", "resumed")
        self.assertEqual(status, 0, said)
        self.assertIn(("/resumed.tar.gz", "bytes=20000-", field.AGENT), Served.asked)
        with open(os.path.join(folder, "resumed.tar.gz"), "rb") as f:
            self.assertEqual(f.read(), blob)
        # a part that is not the release's start gives a wrong sum, and is refused
        blob2 = b"B" * 30000
        versions = self.versions("resumedbad", blob2)
        folder = os.path.join(root, "get", hashlib.sha256(blob2).hexdigest())
        os.makedirs(folder)
        with open(os.path.join(folder, "resumedbad.tar.gz.part"), "wb") as f:
            f.write(b"A" * 100)
        status, said = run_field("--field", root, "--versions", versions, "fetch", "resumedbad")
        self.assertEqual(status, 1)
        self.assertIn("sha256 is", said)


@unittest.skipUnless(shutil.which("gpg"), "the signature tests need gpg")
class Signatures(Case):
    @classmethod
    def setUpClass(cls):
        super().setUpClass()
        cls.home = os.path.join(cls.tmp, "gnupg")
        os.makedirs(cls.home, mode=0o700)
        cls.env = dict(os.environ, GNUPGHOME=cls.home)
        cls.prints = {}
        for who in ("pinned", "other"):
            cls.gpg("--quick-generate-key", f"{who} <{who}@field.invalid>", "ed25519", "sign", "never")
            listed = cls.gpg("--with-colons", "--list-keys", f"{who}@field.invalid").decode()
            cls.prints[who] = next(line.split(":")[9] for line in listed.splitlines() if line.startswith("fpr"))

    @classmethod
    def gpg(cls, *words, data=None):
        got = subprocess.run(["gpg", "--batch", "--quiet", "--pinentry-mode", "loopback", "--passphrase", "", *words],
                             env=cls.env, input=data, capture_output=True)
        if got.returncode != 0:
            raise AssertionError(got.stderr.decode())
        return got.stdout

    def release(self, name, signer, keys, pinned="pinned", signed=None):
        blob = f"the release of {name}".encode()
        Served.files[f"/{name}.tar.gz"] = blob
        Served.files[f"/{name}.tar.gz.sig"] = self.gpg("--local-user", self.prints[signer], "--detach-sign", "--output", "-",
                                                       data=blob if signed is None else signed)
        Served.files[f"/{name}.tar.gz.key"] = self.gpg("--export", *[self.prints[k] for k in keys])
        versions = self.write(os.path.join(self.folder("v"), "versions.toml"), f"""
[{name}]
name = "{name}"
tier = "dynamic"
version = "1.0"
[{name}.get.any]
url = "{self.url}/{name}.tar.gz"
sha256 = "{hashlib.sha256(blob).hexdigest()}"
[{name}.verify]
kind = "gpg"
sig = "{{url}}.sig"
key = "{{url}}.key"
fingerprint = "{self.prints[pinned]}"
""")
        root = self.folder("field")
        self.assertEqual(run_field("--field", root, "--versions", versions, "fetch", name)[0], 0)
        return run_field("--field", root, "--versions", versions, "verify", name)

    def test_a_good_signature_by_the_pinned_key_passes(self):       # the control: the refusals below are not gpg failing
        status, said = self.release("signed", "pinned", ["pinned"])
        self.assertEqual(status, 0, said)
        self.assertIn("GPG signature good, key " + self.prints["pinned"], said)

    def test_a_wrong_signature_is_refused(self):
        status, said = self.release("badsig", "pinned", ["pinned"], signed=b"another file")
        self.assertEqual(status, 1)
        self.assertIn("no good signature", said)

    def test_a_signature_by_a_key_that_is_not_the_pinned_one_is_refused(self):
        status, said = self.release("otherkey", "other", ["pinned", "other"])
        self.assertEqual(status, 1)
        self.assertIn("not by the key " + self.prints["pinned"], said)

    def test_a_key_file_without_the_pinned_key_is_refused(self):
        status, said = self.release("nokey", "other", ["other"])
        self.assertEqual(status, 1)
        self.assertIn("does not hold the key " + self.prints["pinned"], said)


# ---- a further folder of programs -----------------------------------------------

class Further(Case):
    def test_a_further_folders_own_program_is_found_and_built_apart(self):
        suite = 'name = "t"\nkind = "same-code"\n[[program]]\nname = "{0}"\nsmall = ["{0}", "1"]\nfull = ["{0}", "2"]\n' \
                '[program.where]\nmade = "ours:all.sh"\nread = "fetched:{0}.x"\n'
        first, more = self.folder("first"), self.folder("more")
        self.write(os.path.join(first, "suite.toml"), suite.format("one") + '[side.made]\nenv = { AT = "{suite}" }\n'
                   '[side.read]\nwrapper = "wrap.sh"\n')
        self.write(os.path.join(more, "suite.toml"), suite.format("two"))
        versions = self.write(os.path.join(self.folder("v"), "versions.toml"), "".join(
            f'[{t}]\nname = "{t}"\ntier = "dynamic"\nversion = "1"\n[[{t}.mode]]\nname = "m"\n'
            'build = ["cp", "{program}", "{exe}"]\nrun = ["{exe}"]\n' for t in ("made", "read")))
        f = field.Field(self.folder("f"), versions)
        joined = field.Suite(first)
        joined.add(more, extra=True)
        mode = f.tables["made"]["mode"][0]
        one, two = (field.side_commands(f, joined, p, "made", mode, "small") for p in ("one", "two"))
        self.assertEqual(one["program"], os.path.join(first, "all.sh"))
        self.assertEqual(two["program"], os.path.join(more, "all.sh"))
        self.assertEqual((one["env"]["AT"], two["env"]["AT"]), (first, more), "each has its own folder")
        self.assertNotEqual(one["run"][0], two["run"][0], "two files of one name are two builds")
        # A fetched program is started by the suite's one wrapper, whoever named it: that is one build.
        one, two = (field.side_commands(f, joined, p, "read", f.tables["read"]["mode"][0], "small") for p in ("one", "two"))
        self.assertEqual(one["program"], os.path.join(first, "wrap.sh"))
        self.assertEqual((one["program"], one["run"][0]), (two["program"], two["run"][0]))


    def test_programs_are_named_and_a_name_that_is_none_is_refused(self):
        status, said = run_field("programs", "--json", "--only", "awfy/nbody,sieve")
        self.assertEqual((status, json.loads(said)), (0, ["awfy/sieve", "awfy/nbody"]))
        status, said = run_field("programs", "--only", "nbdy")
        self.assertEqual(status, 2)
        self.assertIn("no program `nbdy`", said)

    def test_a_side_of_cigs_own_says_the_commit_it_was_built_from(self):
        ours, versions = self.folder("ours"), os.path.join(self.folder("v"), "versions.toml")
        self.write(os.path.join(ours, "it"), "#!/bin/sh\necho it 1.2.3\n")
        os.chmod(os.path.join(ours, "it"), 0o755)
        self.write(versions, '[it]\nname = "It"\ntier = "ours"\nours = ["it"]\nversion_of = ["{ours}/it"]\n')
        self.assertEqual(field.Field(self.folder("f"), versions, ours).version("it"), "1.2.3")
        self.write(os.path.join(ours, "commits"), "it " + "0123456789" * 4 + "\n")
        self.assertEqual(field.Field(self.folder("f"), versions, ours).version("it"), "1.2.3+0123456")


# ---- the look -------------------------------------------------------------------

class Look(unittest.TestCase):
    TIERS = {"cig": "ours", "cigar": "ours", "quick": "dynamic", "near": "dynamic", "slow": "dynamic", "lean": "dynamic", "gcc": "compiled", "java": "reference"}

    HELD = {"cig": {"bar": "dynamic"}, "cigar": {"bar": "compiled", "beside": "reference"}}

    def going(self, table, readings, look=3):
        """`readings`: table -> dimension -> the values of passes 1, 2, 3, ..."""
        session = object.__new__(measure.Session)
        session.a = types.SimpleNamespace(look=look)
        session.field = types.SimpleNamespace(tables={t: {"tier": tier, **self.HELD.get(t, {})} for t, tier in self.TIERS.items()})
        session.got = {("s", "p", t, "m"): {dim: dict(enumerate(values, 1)) for dim, values in dims.items()}
                       for t, dims in readings.items()}
        return session.going_on(("s", "p", table, {"name": "m"}))

    READ = {"cig": {"first": [900, 900, 900], "peak": [900] * 3, "warmed": [900] * 3},
            "cigar": {"first": [9] * 3, "peak": [9] * 3, "warmed": [9] * 3},
            "quick": {"first": [100, 110, 120], "peak": [50] * 3, "warmed": [10, 11, 12]},
            "near": {"first": [230, 239, 400], "peak": [300] * 3, "warmed": [25, 25, 25]},
            "slow": {"first": [241, 242, 243], "peak": [101] * 3, "warmed": [25, 30, 40]},
            "lean": {"first": [900] * 3, "peak": [40, 40, 40], "warmed": [900] * 3},
            "gcc": {"first": [1, 1, 1], "peak": [1] * 3, "warmed": [1] * 3},
            "java": {"first": [100] * 3, "peak": [40] * 3, "warmed": [10] * 3}}

    def test_who_goes_on_after_the_look(self):
        self.assertEqual(self.going("cig", self.READ), {"first", "short", "piped", "rounds"}, "cig's own side, however slow")
        self.assertEqual(self.going("quick", self.READ), {"first", "rounds"})
        # 230 is within twice quick's largest first run, 120. 25 is over twice its largest round, 12.
        self.assertEqual(self.going("near", self.READ), {"first"})
        self.assertEqual(self.going("lean", self.READ), {"first"}, "the best in memory, and in nothing else")
        # 241 > 240, 101 > 80 (lean's memory), 25 > 24: out of all of them.
        self.assertEqual(self.going("slow", self.READ), set())
        self.assertEqual(self.going("gcc", self.READ), {"first", "rounds"}, "another tier is another race")
        self.assertEqual(self.going("java", self.READ), {"first", "rounds"}, "cigar is held against it, beside its bar")

    def test_a_short_job_is_a_race_of_its_own(self):
        read = {t: dict(dims, short=[60] * 3 if t in ("quick", "java") else [900] * 3) for t, dims in self.READ.items()}
        read["slow"]["short"] = [90, 100, 110]
        read["near"]["short"] = [121] * 3
        self.assertEqual(self.going("slow", read), {"short"}, "out of all else, and within twice the best here")
        self.assertEqual(self.going("near", read), {"first"}, "121 is over twice 60")

    def test_a_tier_nobody_is_held_against_ends_with_the_look(self):
        with unittest.mock.patch.dict(self.HELD, {"cigar": {"bar": "compiled"}}):
            self.assertEqual(self.going("java", self.READ), set())
            self.assertEqual(self.going("gcc", self.READ), {"first", "rounds"})

    def test_only_the_looks_passes_count(self):
        later = {t: {d: list(v) for d, v in dims.items()} for t, dims in self.READ.items()}
        later["slow"]["warmed"] += [1, 1, 1]
        self.assertEqual(self.going("slow", later), set())
        self.assertEqual(self.going("slow", later, look=6), {"rounds"})


# ---- the hold-out draw ----------------------------------------------------------

class HoldOut(Case):
    def suite(self, names):
        folder = self.folder("suite" + str(len(names)))
        self.write(os.path.join(folder, "suite.toml"), 'name = "t"\nkind = "same-code"\n' + "".join(
            f'[[program]]\nname = "{n}"\nsmall = ["{n}", "1"]\nfull = ["{n}", "2"]\n' for n in names))
        return field.Suite(folder)

    def held(self, path):
        with open(path, "rb") as f:
            return [d["held"] for d in field.tomllib.load(f)["draw"]]

    def test_what_was_seen_cannot_be_held_out(self):
        path = os.path.join(self.folder("h"), "holdout.toml")
        fresh, seen = self.suite([f"p{i}" for i in range(8)]), self.suite(["q1", "q2"])
        seen.name, seen.seen = "u", "looked into the same day"
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertTrue(field.holdout(path, {"t": fresh, "u": seen}, draw=True, seed=7))
            self.assertTrue(field.holdout(path, {"t": fresh, "u": seen}), "nothing of it waits for a draw")
            with open(path, encoding="utf-8") as f:
                self.assertNotIn("u/", f.read())
            fresh.seen = "somebody worked on it, and nobody said so in holdout.toml"
            with self.assertRaisesRegex(field.Refuse, "they were seen"):
                field.holdout(path, {"t": fresh, "u": seen})

    def test_a_quarter_is_drawn_and_a_later_program_moves_no_other(self):
        path = os.path.join(self.folder("h"), "holdout.toml")
        first = [f"p{i:02d}" for i in range(14)]
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertTrue(field.holdout(path, {"t": self.suite(first)}, draw=True, seed=7))
            one = self.held(path)
            self.assertEqual(len(one[0]), 4)                    # (14 + 2) // 4
            self.assertFalse(field.holdout(path, {"t": self.suite(first + ["q1", "q2"])}))   # two are in no draw
            self.assertTrue(field.holdout(path, {"t": self.suite(first + ["q1", "q2"])}, draw=True))
            two = self.held(path)
            self.assertEqual(two[0], one[0], "the first draw stands as it was")
            self.assertEqual(len(two[0]) + len(two[1]), (16 + 2) // 4)
            self.assertTrue(set(two[1]) <= {"t/q1", "t/q2"})
            self.assertTrue(field.holdout(path, {"t": self.suite(first + ["q1", "q2"])}))
        self.assertEqual(field.draw_held(7, 1, [f"t/{n}" for n in first], 0, 0), one[0], "the same seed gives the same draw")
        self.assertNotEqual(field.draw_held(8, 1, [f"t/{n}" for n in first], 0, 0), one[0])

    def test_a_file_changed_by_hand_is_refused(self):
        path = os.path.join(self.folder("h"), "holdout.toml")
        names = [f"p{i:02d}" for i in range(8)]
        with contextlib.redirect_stdout(io.StringIO()):
            field.holdout(path, {"t": self.suite(names)}, draw=True, seed=7)
            held = self.held(path)[0]
            swap = next(f"t/{n}" for n in names if f"t/{n}" not in held)
            with open(path, encoding="utf-8") as f:
                text = f.read()
            self.write(path, text.replace(f'held = ["{held[0]}"', f'held = ["{swap}"'))
            with self.assertRaises(field.Refuse):
                field.holdout(path, {"t": self.suite(names)})

    def test_a_set_that_was_worked_on_is_spent_and_the_next_draw_starts_from_none(self):
        path = os.path.join(self.folder("h"), "holdout.toml")
        first, later = [f"p{i:02d}" for i in range(14)], [f"q{i}" for i in range(4)]
        with contextlib.redirect_stdout(io.StringIO()) as said:
            field.holdout(path, {"t": self.suite(first)}, draw=True, seed=7)
            was = self.held(path)[0]
            self.assertEqual(board.held_out(path), (set(was), []))
            self.assertTrue(field.holdout(path, {"t": self.suite(first)}, spent="p03 was worked on."))
            now, spent = board.held_out(path)
            self.assertEqual((now, [(names, why) for _, names, why in spent]), (set(), [(was, "p03 was worked on.")]))
            self.assertEqual(check_board.held_now(path), set())
            with self.assertRaises(field.Refuse):                   # there is nothing left to spend
                field.holdout(path, {"t": self.suite(first)}, spent="Again.")
            # Without the mark a quarter of 18 would be one more name: with it, all four are held out.
            self.assertTrue(field.holdout(path, {"t": self.suite(first + later)}, draw=True))
            self.assertEqual(self.held(path), [was, [f"t/{n}" for n in later]])
            self.assertEqual(len(field.draw_held(7, 2, [f"t/{n}" for n in later], 14, 4)), 1)
            self.assertEqual(board.held_out(path)[0], {f"t/{n}" for n in later})
            self.assertEqual(check_board.held_now(path), {f"t/{n}" for n in later})
            self.assertTrue(field.holdout(path, {"t": self.suite(first + later)}))      # and the file is still its seed's
        self.assertIn("0 of 14 programs held out: none", said.getvalue())
        with open(path, encoding="utf-8") as f:
            text = f.read()
        for wrong in ("after = 0", "after = 3"):
            self.write(path, text.replace("after = 1", wrong))
            with self.assertRaises(field.Refuse):
                field.holdout(path, {"t": self.suite(first + later)})
        self.write(path, text[:text.rindex("[[draw]]")].replace("after = 1", "after = 2"))
        with self.assertRaises(field.Refuse):                       # nor is a draw spent that is still to come
            field.holdout(path, {"t": self.suite(first)})
        self.write(path, text.split("[[spent]]")[0] + "[[draw]]" + text.split("[[draw]]")[-1])
        with self.assertRaises(field.Refuse):                       # a mark taken out by hand shows in the next draw
            field.holdout(path, {"t": self.suite(first + later)})

    def test_a_draw_is_made_again_as_it_was_before_its_set_was_spent(self):
        path = os.path.join(self.folder("h"), "holdout.toml")
        names = [f"p{i:02d}" for i in range(14)]
        with contextlib.redirect_stdout(io.StringIO()):
            for some in (names, names + ["q1", "q2"]):
                self.assertTrue(field.holdout(path, {"t": self.suite(some)}, draw=True, seed=7))
            self.assertEqual([len(held) for held in self.held(path)], [4, 0])   # a quarter of 16 is there already
            self.assertTrue(field.holdout(path, {"t": self.suite(names + ["q1", "q2"])}, spent="All of it."))
            self.assertTrue(field.holdout(path, {"t": self.suite(names + ["q1", "q2"])}))

    def test_the_repository_file_is_what_its_seed_gives(self):
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertTrue(field.holdout(os.path.join(HERE, "holdout.toml"), field.load_suites()))


# ---- the board's arithmetic -----------------------------------------------------

def every_order(n, m):
    """How many of the C(n+m, n) orders have each count of pairs, counted one by one."""
    counts = [0] * (n * m + 1)
    for firsts in itertools.combinations(range(n + m), n):
        seconds = [p for p in range(n + m) if p not in firsts]
        counts[sum(1 for a in firsts for b in seconds if b > a)] += 1
    return counts


class Arithmetic(unittest.TestCase):
    def test_the_rank_counts_are_those_of_every_order(self):
        for n, m in ((1, 1), (2, 3), (3, 3), (4, 5), (5, 5), (6, 4)):
            by_hand = every_order(n, m)
            self.assertEqual(board.orders(n, m), by_hand, (n, m))
            self.assertEqual(check_board.gaussian(n, m), by_hand, (n, m))
        self.assertEqual(board.orders(11, 11), check_board.gaussian(11, 11))
        self.assertEqual(sum(board.orders(11, 11)), 705432)        # C(22, 11)

    def test_a_clock_is_read_from_starts_that_are_long_enough(self):
        self.assertEqual(measure.clock(180_000_000, 50_000), 3600)
        self.assertEqual(measure.clock(5_000_000_000, 1_400_000), 3571)
        for cycles, user_us in ((8_900_303, 1015), (179_000_000, 49_999), (-1, 900_000), (0, 900_000)):
            self.assertIsNone(measure.clock(cycles, user_us))

    def test_the_interval_is_the_textbooks(self):
        # One more than the critical values of the rank test's published tables, 0.1% a side.
        for n, m, critical in ((7, 7, 1), (8, 8, 4), (11, 11, 15), (15, 15, 40), (20, 20, 88)):
            self.assertEqual(board.reach(n, m), critical + 1, (n, m))
        self.assertEqual([board.reach(n, n) for n in (1, 5, 6)], [0, 0, 0])      # 1 in 924 is more than 1 in 1,000
        ours, best = [100, 102, 104, 106, 108, 110, 112], [100] * 7
        # 49 ratios, each seven times: the second from either end.
        self.assertEqual(board.interval(ours, best), (Fraction(1), Fraction(112, 100)))
        self.assertEqual(check_board.ends_of(ours, best), ((100, 100), (112, 100)))
        for ends in (board.interval, check_board.ends_of):
            self.assertIsNone(ends(ours[:6], best[:6]))
            self.assertIsNone(ends(ours, [0] * 7))

    def test_the_two_scripts_find_the_same_interval(self):
        rng = random.Random(3)
        for _ in range(120):
            n, m, wide = rng.choice((7, 9, 11)), rng.choice((7, 11, 13)), rng.choice((3, 40, 900))
            ours, best = [rng.randrange(1000, 1000 + wide) for _ in range(n)], [rng.randrange(1000, 1000 + wide) for _ in range(m)]
            low, high = board.interval(ours, best)
            self.assertEqual((low, high), tuple(Fraction(*end) for end in check_board.ends_of(ours, best)))
            self.assertEqual(board.judge(ours, best, "gate", 7), check_board.verdict_of(ours, best, False, 7))
            self.assertLessEqual(low, high)

    def test_nobody_wins_against_a_copy_and_doubt_is_no_draw(self):
        rng = random.Random(7)

        def drawn(true, noise, n=11):
            return [max(1, round(1000000 * true * (1 + rng.gauss(0, noise)))) for _ in range(n)]

        for noise in (0.002, 0.01, 0.05, 0.2):
            got = [board.judge(drawn(1, noise), drawn(1, noise), "gate", 7)[0] for _ in range(150)]
            self.assertFalse({"ahead", "behind"} & set(got), noise)
            self.assertEqual(set(got), {"level"} if noise == 0.002 else {"not decided"} if noise > 0.01 else set(got))
        for noise in (0.01, 0.05, 0.2):         # 5% slower: found or left open, and never called level
            got = [board.judge(drawn(1.05, noise), drawn(1, noise), "gate", 7)[0] for _ in range(150)]
            self.assertFalse({"ahead", "level"} & set(got), noise)
        # The margin is the same both ways: whoever is on top.
        for true, word in ((1.03, "behind"), (1 / 1.03, "ahead"), (1.005, "level"), (1 / 1.005, "level")):
            self.assertEqual(board.judge(drawn(true, 0.001), drawn(1, 0.001), "gate", 7)[0], word, true)

    def test_medians_and_p95(self):
        for values in ([5], [1, 2], [1, 2, 4], [9, 1, 4, 2], list(range(100, 0, -1)), [3, 3, 3, 8]):
            self.assertEqual(board.median(values), check_board.mid(values))
            self.assertEqual(board.p95(values), check_board.high(values))
        self.assertEqual(board.median([1, 2]), 1)                  # the mean of the middle two, rounded down
        self.assertEqual(board.median([9, 1, 4, 2]), 3)
        self.assertEqual(board.p95(list(range(1, 21))), 19)
        self.assertEqual(board.p95(list(range(1, 12))), 11)        # of 11 values the largest
        self.assertEqual(board.thousandths(1, 3), "0.333")
        self.assertEqual(board.thousandths(1, 2000), "0.001")      # a half is rounded up
        self.assertEqual(check_board.places(1, 2000, 3), "0.001")

    def test_the_mean_of_ratios_is_exact_and_the_same_in_both_scripts(self):
        self.assertEqual(board.mean_ratio([(2, 1), (1, 2)]), "1.000")       # half and double cancel out
        self.assertEqual(board.mean_ratio([(1, 4), (1, 1)]), "0.500")
        self.assertEqual(board.mean_ratio([(20005, 20000)]), "1.000")       # 1.00025
        self.assertEqual(board.mean_ratio([(20010, 20000)]), "1.001")       # exactly between two: up, as thousandths does
        self.assertEqual(board.mean_ratio([(1, 10 ** 6)] * 3), "0.000")
        rng = random.Random(20261230)
        for _ in range(400):
            pairs = [(rng.randint(0, 10 ** rng.randint(1, 12)), rng.randint(1, 10 ** rng.randint(1, 12))) for _ in range(rng.randint(1, 14))]
            text = board.mean_ratio(pairs)
            self.assertEqual(text, check_board.middle_ratio(*zip(*pairs)), pairs)
            product = Fraction(1)
            for c, b in pairs:
                product *= Fraction(c, b)
            t = Fraction(text)                                              # to its three places it is the root
            self.assertTrue((t + Fraction(1, 2000)) ** len(pairs) > product, pairs)
            self.assertTrue(t == 0 or (t - Fraction(1, 2000)) ** len(pairs) <= product, pairs)

    def test_a_long_start_says_what_a_board_missed(self):
        flat = [1000, 1002, 998, 1001] * 500
        later = [1100, 1101, 1099, 1100] * 75 + [1000, 1001, 999, 1000] * 425      # quicker from round 301 on
        self.assertEqual(settled.as_a_board(flat, 30, 120), 1000)
        self.assertEqual(settled.needs(flat, 1000, 30), 30)
        self.assertEqual(settled.as_a_board(later, 30, 120), 1100)
        self.assertEqual(settled.needs(later, 1000, 30), 480)          # of 240 rounds none is quick yet, of 480 the last 180 are
        self.assertIsNone(settled.needs([1100] * 1500 + [1000] * 500, 1000, 30))
        row = dict(part="time", reading="rounds", status="ok", machine="m", tier="dynamic", mode="jit", program="p")
        rows = [dict(row, name="Late", rounds_ns=later), dict(row, name="Flat", rounds_ns=[2 * v for v in flat]),
                dict(row, name="Short", rounds_ns=flat[:100])]          # a board's own start says nothing here
        page = settled.page(rows)
        self.assertIn("2 sides and programs, 2 long starts of 2000 rounds and more. A board has 1 of them slower", page)
        self.assertIn("| dynamic | Late jit | p | 1.10 | 480 | 0 of 1 |", page)
        self.assertIn("| p | 480 | Late jit |", page)
        self.assertNotIn("Short", page)
        self.assertIn("No start here has 200 rounds.", settled.page(rows[2:]))
        # A side that's far behind the best of its tier asks for nothing.
        rows = [dict(row, name="Best", rounds_ns=flat), dict(row, name="Late", rounds_ns=[3 * v for v in later])]
        self.assertIn("| p | 30 | nobody needs more |", settled.page(rows))

    def test_settled_rounds(self):
        ms = 1000000
        cases = {
            "flat": [10 * ms + 37 * (i % 5) for i in range(30)],
            "warm-up": [30 * ms + 1, 22 * ms, 15 * ms] + [10 * ms + 11 * (i % 3) for i in range(27)],
            "slowdown": [10 * ms + 1] * 12 + [12 * ms + 3] * 18,
            "never settled": [10 * ms + 7] * 26 + [10 * ms, 13 * ms, 10 * ms, 13 * ms],
        }
        for want, rounds in cases.items():
            self.assertEqual(board.settle(rounds)[0], want)
            self.assertEqual(check_board.settled(rounds)[0], want)
        cls, k, value, step = board.settle(cases["warm-up"])
        self.assertEqual((k, step), (4, 1))
        self.assertEqual(value, board.median(cases["warm-up"][3:]))
        self.assertEqual(board.settle(cases["never settled"])[2], board.median(cases["never settled"][15:]))
        spike = [10 * ms + i for i in range(30)]
        spike[14] = 90 * ms                                         # one slow round is not a change
        self.assertEqual(board.settle(spike)[0], "flat")
        coarse = [m * ms for m in (12, 13, 12, 12, 13, 12, 12, 12, 13, 12) * 2]     # a clock of whole milliseconds
        self.assertEqual(board.settle(coarse)[3], ms)
        self.assertEqual(check_board.settled(coarse), ("flat", 12 * ms, True))      # 12 ms on a 1 ms clock: coarse
        self.assertFalse(check_board.settled([m * 20 for m in coarse])[2])          # 240 ms on it: not coarse

    def test_the_two_scripts_settle_alike_on_drawn_rounds(self):
        rng = random.Random(388)
        for _ in range(400):
            count = rng.choice((10, 20, 30, 47, 120))
            base = rng.choice((900, 50000, 3000000, 250000000))
            unit = rng.choice((1, 1, 1000, 1000000))
            shape = rng.choice(("flat", "warm", "slow", "saw", "drift"))
            rounds = []
            for i in range(count):
                v = base + rng.randrange(max(1, base // rng.choice((20, 200, 2000))))
                if shape == "warm" and i < count // 5:
                    v *= 3
                if shape == "slow" and i > count // 2:
                    v = v * 5 // 4
                if shape == "saw" and i % 2:
                    v = v * 11 // 10
                if shape == "drift":
                    v += i * base // 100
                rounds.append(v // unit * unit)
            cls, _, value, step = board.settle(rounds)
            self.assertEqual((cls, value, value == 0 or 100 * step > value), check_board.settled(rounds), rounds)


# ---- rows written here, and the board made from them ------------------------------

BESIDE = {"cigar": "reference"}
TYPED = {
    ("cig", "run"): {"build": None, "run": ["{ours}/cig", "run", "{program}", "--", "{args}"], "env": {"CIG_MAX_STEPS": "0", "A": "x y"}},
    ("c-gcc", "O2"): {"build": ["gcc", "-O2", "a|b", "it's", "", "two words", "{program}"], "run": ["{exe}"], "env": {}},
}
SIDES = {   # (language, mode): tier, bar, judged
    ("cig", "run"): ("ours", "dynamic", "all"), ("cig", "compiled"): ("ours", "dynamic", ["warmed"]),
    ("cigar", "compiled"): ("ours", "compiled", "all"), ("luajit", "jit"): ("dynamic", None, None),
    ("lua", "default"): ("dynamic", None, None), ("c-gcc", "O2"): ("compiled", None, None),
    ("java", "default"): ("reference", None, None),
}


def made_rows(machine="x86-64 test", session="s1", passes=11, dry=False, slower=None, energy=False, at="2026-12-26T01:00:00Z", absent=None,
              cores=None, twice=None, alike=True, short=False, piped=False):
    """Rows as measure.py writes them, with values chosen for their verdicts (see Verdicts below)."""
    rows, cores = [], cores or {"cores": "0-3"}
    beside = {language: {"beside": tier} for language, tier in BESIDE.items()} if "cores" in cores else {}

    def row(part, **more):
        rows.append({"part": part, "at": at, "session": session, "machine": machine, "profile": "balanced", "load": 0.25,
                     "busy": 0.0, **cores, "core_kind": "all cores alike", "clocksource": "tsc", "network": "none",
                     "dry": dry, **({"why_dry": "asked for with --dry"} if dry else {}), **more})

    row("conditions", cpu="A processor", kernel="7.0", rounds=30, size="full", aslr="2", **({} if absent is None else {"absent": absent}))
    for _ in range(3):
        row("floor", status="ok", wall_ns=900000, peak_kb=600)
    first = {   # program -> side -> the first run's time in pass p
        "alpha": {("cig", "run"): lambda p: 1000 + p, ("luajit", "jit"): lambda p: 2000 + p, ("lua", "default"): lambda p: 9000 + p},
        "beta": {("cig", "run"): lambda p: 100500 + p, ("luajit", "jit"): lambda p: 100000 + p, ("lua", "default"): lambda p: 300000 + p},
        "gamma": {("cig", "run"): lambda p: 103000 + p, ("luajit", "jit"): lambda p: 100000 + p, ("lua", "default"): lambda p: 300000 + p},
    }
    if slower:
        first[slower][("cig", "run")] = lambda p: 500000 + p
    for program in first:
        for (language, mode), (tier, bar, judged) in SIDES.items():
            unit = {"suite": "t", "kind": "same-code", "program": program, "language": language, "name": language.title(),
                    "mode": mode, "tier": tier, "bar": bar, "judged": judged, **beside.get(language, {}), "version": "1.0", "size": "full",
                    "extra": program == "gamma"}
            row("check", status="ok", why=None, **unit)
            if mode in ("compiled", "O2"):
                for n in range(1, 9 if alike else 7):         # an even number, two apart: a median that takes either middle value shows
                    for reading in ({"reading": "cold", "alone": True}, {"reading": "again", "alone": True}) if alike else ({},):
                        slow = (3000 if language == "c-gcc" else 1000) // (1 if reading.get("reading") != "again" else 2)
                        row("build", status="ok", build=n, wall_ns=slow + 2 * n, peak_kb=5000,
                            bytes=4096 if language == "c-gcc" else 9000, **reading, **unit)
            few = 3 if (program, language) == ("beta", "lua") else passes
            for p in range(1, few + 1):
                time = first[program].get((language, mode), lambda p: (50 if tier == "reference" else 70000) + p)(p)
                counted = {"instructions": None, "cycles": None, "cache_misses": None, "branch_misses": None,
                           "counters": "not readable", "energy": "read" if energy else "not readable",
                           "energy_uj": time * 3 if energy else None, "minor_faults": 100, "major_faults": 0,
                           "user_us": 1, "sys_us": 1}
                if "cores" in cores:        # rows of before 30 December 2026 name one core, and no other process
                    counted |= {"cpu_us": time // 1000 + (900 if language == "cig" else 0), "after_ns": 5000 + p if language == "cig" else 0}
                row("time", reading="first", status="ok", why=None, wall_ns=time, peak_kb=4000, **unit, **counted, **{"pass": p})
                if short and program != "gamma":        # cig, ahead at the full size of alpha, is behind at the short one
                    row("time", reading="short", status="ok", why=None, wall_ns={"cig": 800, "luajit": 500}.get(language, 900) + p,
                        peak_kb=4000, args=[program.title(), "10"], **unit, **counted, **{"pass": p})
                if piped and program == "beta":        # and behind where somebody reads what it writes
                    row("time", reading="piped", status="ok", why=None, wall_ns={"cig": 900, "luajit": 600}.get(language, 1000) + p,
                        peak_kb=4000, **unit, **counted, **{"pass": p})
                row("time", reading="second", status="ok", why=None, wall_ns=time - 1, peak_kb=4000,
                    home_bytes=4096 if tier == "ours" else 0, **unit, **counted, **{"pass": p})
                rounds = [2000000 + 3 * ((i * 7 + p) % 5) for i in range(30)]
                if language == "cig" and mode == "run":
                    rounds = [1000000 + 3 * ((i * 7 + p) % 5) for i in range(30)]      # ahead of every dynamic side
                    if program == "beta" and p == 2:
                        rounds = rounds[:26] + [1000000, 1400000, 1000000, 1400000]    # one start never settles
                if language == "cig" and mode == "compiled":
                    rounds = [3000000] * 30                                             # a millisecond clock at 3 ms: coarse
                if language == "cigar" and program == "alpha":
                    rounds = [2000000 + i % 3 for i in range(12)] + [2600000 + i % 3 for i in range(18)]   # slows down
                if language == "cigar" and program == "gamma":
                    rounds = [2000000 + 3 * ((i * 7 + p) % 5) for i in range(30)]      # the same numbers as c-gcc's: level
                row("time", reading="rounds", status="ok", why=None, wall_ns=time * 30, peak_kb=4100, attempt=1,
                    rounds_asked=30, rounds_ns=rounds, settled=None, **unit, **counted, **{"pass": p})
                if twice and (language, mode) == ("luajit", "jit"):         # once more, `twice` percent apart
                    more = dict(unit, again=True)
                    row("time", reading="first", status="ok", why=None, wall_ns=time * (100 + twice[0]) // 100, peak_kb=4000,
                        mhz=4000 + p, heat_c=50 + p, **more, **counted, **{"pass": p})
                    row("time", reading="rounds", status="ok", why=None, wall_ns=time * 30, peak_kb=4100, attempt=1,
                        rounds_asked=30, rounds_ns=[r * (100 + twice[1]) // 100 for r in rounds], settled=None, **more, **counted, **{"pass": p})
    for (language, mode), (tier, bar, judged) in SIDES.items():
        row("size", language=language, name=language.title(), mode=mode, tier=tier, bar=bar, judged=judged, version="1.0",
            **beside.get(language, {}),
            runtime_bytes={"cig": 600000, "luajit": 600000, "lua": 700000}.get(language),
            install_bytes={"cig": 9000000, "luajit": 2000000, "lua": 1000000, "cigar": 100, "c-gcc": None}.get(language, 5),
            **({"typed": TYPED.get((language, mode), {"build": None, "run": [language, "{program}"], "env": {}})} if "cores" in cores else {}))
    return rows


class Boards(Case):
    def files(self, rows, name="rows", gaps=None, least=None, spent="", about=(), objected=None):
        folder = self.folder(name)
        path = self.write(os.path.join(folder, "rows", "made.jsonl"), "".join(json.dumps(r, sort_keys=True) + "\n" for r in rows))
        holdout = self.write(os.path.join(folder, "holdout.toml"), 'seed = 1\n[[draw]]\nnumber = 1\nnames = ["t/alpha", "t/beta"]\nheld = ["t/beta"]\n' + spent)
        gaps = self.write(os.path.join(folder, "gaps.toml"), gaps) if gaps else os.path.join(folder, "none.toml")
        objected = self.write(os.path.join(folder, "objections.toml"), objected) if objected else os.path.join(folder, "none.toml")
        made = board.make([os.path.dirname(path)], os.path.join(folder, "out"), holdout, gaps, least, about, objected)
        mine = {}
        for full in made:
            with open(full, encoding="utf-8", newline="") as f:
                mine[os.path.relpath(full, os.path.join(folder, "out"))] = f.read()
        theirs = check_board.three([os.path.dirname(path)], holdout, gaps, least, about, objected)
        return mine, theirs

    def cells(self, text):
        return {(r["machine"], r["program"], r["language"], r["mode"], r["dimension"]): r for r in csv.DictReader(io.StringIO(text))}

    def test_the_verdicts_on_rows_made_for_them(self):
        mine, theirs = self.files(made_rows() + made_rows("aarch64 test", "s2", slower="alpha"),
                                  gaps='[[gap]]\ncell = "cig run/t/gamma/first"\nnote = "see the teardown"\nedge = true\n')
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        x = "x86-64 test"
        ahead = c[(x, "alpha", "cig", "run", "first")]
        self.assertEqual((ahead["verdict"], ahead["best_language"], ahead["ratio"], ahead["ratio_low"], ahead["ratio_high"], ahead["n"]),
                         ("ahead", "luajit", "0.501", "0.499", "0.504", "11"))
        self.assertEqual(c[(x, "beta", "cig", "run", "first")]["verdict"], "level")      # 0.5% slower: inside the margin of 1%
        self.assertEqual(c[(x, "beta", "cig", "run", "first")]["ratio"], "1.005")
        self.assertEqual(c[(x, "gamma", "cig", "run", "first")]["verdict"], "behind")    # 3% slower, every value
        self.assertEqual(c[(x, "gamma", "cig", "run", "first")]["ratio_low"], "1.030")
        self.assertEqual(c[(x, "alpha", "cig", "run", "first")]["best_mode"], "jit")     # java is faster and is never the best
        self.assertEqual(c[(x, "alpha", "cig", "run", "peak")]["verdict"], "level")      # equal values
        self.assertEqual(c[(x, "alpha", "cig", "run", "warmed")]["verdict"], "ahead")
        self.assertEqual(c[(x, "alpha", "cig", "compiled", "warmed")]["verdict"], "coarse clock")
        self.assertEqual(c[(x, "alpha", "cig", "compiled", "first")]["verdict"], "shown")     # judged on "time, compiled" alone
        self.assertEqual(c[(x, "alpha", "cig", "run", "second")]["verdict"], "shown")
        self.assertEqual(c[(x, "alpha", "cig", "run", "energy")]["verdict"], "not readable")
        self.assertIn("energy: measured privately, on a machine that lets us read it.", mine["docs/field/BOARD.md"])
        self.assertEqual(c[(x, "alpha", "cig", "run", "instructions")]["verdict"], "not readable")
        self.assertEqual((c[(x, "alpha", "cig", "run", "build_time")]["verdict"], c[(x, "alpha", "cig", "run", "build_time")]["judged"]),
                         ("no reading", "no"), "nobody builds a script, so nobody is judged on it")
        self.assertEqual(c[(x, "alpha", "cig", "run", "size_left")]["verdict"], "behind")     # 4096 bytes against 0: not larger fails
        self.assertEqual(c[(x, "-", "cig", "run", "size_runtime")]["verdict"], "level")       # equal sizes
        self.assertEqual(c[(x, "-", "cig", "run", "size_install")]["verdict"], "behind")
        self.assertEqual(c[(x, "-", "cig", "run", "size_install")]["best_language"], "lua")
        self.assertEqual(c[(x, "-", "cigar", "compiled", "size_install")]["verdict"], "alone")   # the machine's gcc has no install to weigh
        self.assertEqual(c[(x, "alpha", "cigar", "compiled", "build_time")]["verdict"], "ahead")  # 8 builds a side are enough
        self.assertEqual(c[(x, "alpha", "cigar", "compiled", "build_time")]["median"], "1009")    # (1008 + 1010) // 2
        self.assertEqual(c[(x, "alpha", "cigar", "compiled", "build_again")]["median"], "509")
        self.assertEqual(c[(x, "alpha", "cigar", "compiled", "build_again")]["ratio"], "0.337")
        self.assertEqual(c[(x, "gamma", "cigar", "compiled", "warmed")]["verdict"], "level")
        self.assertEqual(c[(x, "alpha", "cigar", "compiled", "warmed")]["classes"], "11 slowdown")
        self.assertEqual(c[(x, "beta", "cig", "run", "warmed")]["classes"], "10 flat, 1 never settled")
        self.assertEqual((c[(x, "beta", "cig", "run", "first")]["set"], c[(x, "alpha", "cig", "run", "first")]["set"]), ("holdout", "tuning"))
        self.assertEqual((c[(x, "gamma", "cig", "run", "first")]["where"], c[(x, "alpha", "cig", "run", "first")]["where"]), ("extra", "repository"))
        self.assertEqual(c[("aarch64 test", "alpha", "cig", "run", "first")]["verdict"], "behind")
        page = mine["docs/field/BOARD.md"]
        self.assertTrue(page.startswith("# The board\n"))
        self.assertIn("| cig run | t/alpha | time, first run | behind | ahead | no |", page)     # closed needs every machine
        self.assertIn("| cig run | t/beta (h) | time, first run | level | level | yes |", page)
        self.assertIn("| t/gamma + | ", page)
        self.assertIn("time, compiled (`cig compiled`)", page)
        beta = next(line for line in page.splitlines() if line.startswith("| t/beta (h) |") and "luajit" in line)
        self.assertIn(" lua default too few ~ |", beta)       # the start that never settled; the tier's best side has 3 values
        gaps = mine["docs/field/GAPS.md"]
        self.assertIn("**at the edge** see the teardown", gaps)
        self.assertIn("| x86-64 test | cig run | t/beta (h) | 10 flat, 1 never settled |", gaps)
        first_gap = gaps.split("|---|---|---|---|---|---|---|---|---|\n")[1].split("\n")[0]
        self.assertIn("| 1 | aarch64 test | cig run | t/alpha | time, first run | 249.", first_gap)   # the largest ratio leads
        self.assertIn("| 249.255 | 248.759 to 249.754 | luajit jit |", first_gap)

    def test_an_objection_marks_its_cells_until_it_is_settled(self):
        one = ('[[objection]]\nabout = "luajit jit/t/alpha"\ndimension = "first"\nby = "A | B"\non = 2027-01-15\n'
               'says = """it isn\'t\n  given its flag"""\nwhere = "https://example.org/12"\n')
        two = '[[objection]]\nabout = "cig run/t/gamma"\nby = "C"\non = "2027-01-16"\nsays = "the port sorts twice"\n'
        mine, theirs = self.files(made_rows(), objected=one + two)
        self.assertEqual(mine, theirs)
        page, gaps = mine["docs/field/BOARD.md"], mine["docs/field/GAPS.md"]
        table = self.table_with(page, "`cig run`")
        marked = {(program, side) for program, cells in table.items() for side, text in cells.items() if text.endswith(" ?")}
        self.assertEqual({side for program, side in marked if program == "t/alpha"}, {"time, first run (`cig run`)"},
                         "the side that this cell is held against, in this dimension alone")
        self.assertEqual({side for program, side in marked if program == "t/gamma +"},
                         {side for side, text in table["t/gamma +"].items() if "`cig run`" in side and text}, "every cell of this side")
        self.assertEqual({program for program, _ in marked}, {"t/alpha", "t/gamma +"})
        self.assertIn("| t/gamma + | time, first run ? | 1.030", gaps)
        self.assertIn("**Somebody objects.** 2 of the objections at the end of this page are not settled.", page)
        self.assertIn("| 1 | 2027-01-15 | luajit jit/t/alpha, time, first run | A \\| B | it isn't given its flag ([more](https://example.org/12)) | open |  |", page)
        settled = one + 'settled = 2027-01-20\noutcome = "right: it has the flag now"\n'
        mine, theirs = self.files(made_rows(), "settled", objected=settled)
        self.assertEqual(mine, theirs)
        page = mine["docs/field/BOARD.md"]
        self.assertNotIn(" ? |", page + mine["docs/field/GAPS.md"])
        self.assertNotIn("Somebody objects", page)
        self.assertIn("| 2027-01-20 | right: it has the flag now |", page)
        self.assertIn("Nobody has objected to anything yet.", self.files(made_rows(), "nobody")[0]["docs/field/BOARD.md"])
        # A whole language, whatever the program: its cells and those that it's the best rival of, sizes too.
        mine, theirs = self.files(made_rows(), "language", about=["luajit"], objected='[[objection]]\nabout = "lua"\nby = "D"\non = "2027-01-17"\nsays = "an old release"\n')
        self.assertEqual(mine, theirs)
        self.assertIn("lua default: 1000000 | 2.000 | behind ? |", mine["docs/field/BOARD.md"])
        with self.assertRaisesRegex(SystemExit, "objection 1 has no says"):
            self.files(made_rows(), "silent", objected='[[objection]]\nabout = "lua"\nby = "D"\non = "2027-01-17"\n')
        with self.assertRaisesRegex(SystemExit, "objection 1 has no outcome"):
            self.files(made_rows(), "unsaid", objected=two + 'settled = "2027-01-18"\n')
        with self.assertRaisesRegex(SystemExit, "no such dimension"):
            self.files(made_rows(), "unknown", objected=two + 'dimension = "speed"\n')

    def table_with(self, page, column):
        """The first table with such a column: program -> column -> text."""
        lines = page.splitlines()
        at = next(n for n, line in enumerate(lines) if line.startswith("| program | ") and column in line)
        split = lambda line: [text.strip() for text in line.strip("|").split("|")]
        heads, rows = split(lines[at])[1:], itertools.takewhile(lambda line: line.startswith("| "), lines[at + 2:])
        return {name: dict(zip(heads, texts)) for name, *texts in map(split, rows)}

    def test_one_program_measured_again_is_held_against_the_boards_rows(self):
        sides = ["cig run", "luajit"]
        old = field.beside(made_rows(), sides, "t", "alpha")
        self.assertEqual(old[("x86-64 test", "cig run", "luajit jit", "first")], ("0.501", "0.499", "0.504", 11, 11))
        self.assertNotIn(("x86-64 test", "cig run", "luajit jit", "size_runtime"), old, "a program alone")
        text, apart = field.told_again(old, field.beside(made_rows(session="s2"), sides, "t", "alpha"), "t", "alpha")
        self.assertEqual(apart, 0, text)
        self.assertNotIn("don't agree\n", text)
        self.assertIn("t/alpha, cig run over luajit jit on x86-64 test: under 1.000 cig run is the smaller", text)
        slow = field.beside(made_rows(session="s2", slower="alpha"), sides, "t", "alpha")
        text, apart = field.told_again(old, slow, "t", "alpha")
        self.assertEqual(apart, 2, text)                        # the first run and the second one
        first = next(line for line in text.splitlines() if "time, first run " in line)
        self.assertRegex(first, r"0\.501 \(0\.499 to 0\.504\) +249\.\d+ \(.*\)   they don't agree$")
        # Another class of machine: said, and held against the board's only one.
        text, _ = field.told_again(old, field.beside(made_rows("laptop", "s3"), sides, "t", "alpha"), "t", "alpha")
        self.assertIn("the board (x86-64 test)", text)
        text, apart = field.told_again({}, slow, "t", "alpha")
        self.assertIn("No reading of the board's can be held against these", text)
        # Seven values aren't enough for a verdict, so they agree with nothing and differ from nothing.
        text, apart = field.told_again(old, field.beside(made_rows(session="s4", passes=5), sides, "t", "alpha"), "t", "alpha")
        self.assertIn("too few values: 5 and 5", text)

    def test_a_board_is_about_any_side(self):
        rows, x, csv_file, page = made_rows(), "x86-64 test", "data/field/board.csv", "docs/field/BOARD.md"
        usual = self.files(rows, "about-us")[0]
        mine, theirs = self.files(rows, "about-them", about=["luajit jit"])
        self.assertEqual(mine, theirs)
        ours, c = self.cells(usual[csv_file]), self.cells(mine[csv_file])
        # Who was the best of the tier beside cig is looked at now, and cig is one of its rivals. One ratio is the other's inverse.
        there, here = ours[(x, "alpha", "cig", "run", "first")], c[(x, "alpha", "luajit", "jit", "first")]
        self.assertEqual((there["verdict"], there["best_language"]), ("ahead", "luajit"))
        self.assertEqual((here["verdict"], here["best_language"], here["best_mode"]), ("behind", "cig", "run"))
        self.assertAlmostEqual(float(there["ratio"]) * float(here["ratio"]), 1, delta=0.002)
        self.assertEqual({key[2:4] for key, cell in c.items() if cell["verdict"]}, {("luajit", "jit")}, "cells for who is looked at alone")
        self.assertEqual({key[2:4] for key, cell in ours.items() if cell["verdict"]} & {("luajit", "jit")}, set())
        # Not a number that was measured is another one.
        what = ("n", "median", "p95", "classes", "version", "set")
        read = {key: [cell[name] for name in what] for key, cell in ours.items() if cell["n"] != "0"}
        self.assertEqual(read, {key: [cell[name] for name in what] for key, cell in c.items() if cell["n"] != "0"})
        self.assertIn("**This board is about Luajit.** The makers of this tool make Cig and Cigar. ", mine[page])
        self.assertIn("**This board is about Cig and Cigar.** The makers of this tool make Cig and Cigar. ", usual[page])
        self.assertIn("### Luajit against the dynamic tier", mine[page])
        self.assertNotIn("beside the reference sides", mine[page])
        # A language alone names all its modes, a side of the makers can be asked for like any other, and one that isn't there can't.
        self.assertEqual(self.files(rows, "about-java", about=["java"])[0][page].count("### Java against the reference tier"), 1)
        mine, theirs = self.files(rows, "about-one-of-us", about=["cig run"])
        self.assertEqual(mine, theirs)
        self.assertEqual(self.cells(mine[csv_file])[(x, "gamma", "cig", "run", "first")]["verdict"], "behind")
        with self.assertRaisesRegex(SystemExit, "no side of the rows is called luajit off; there are .*luajit jit"):
            self.files(rows, "about-nobody", about=["luajit off"])

    def test_a_short_job_has_a_cell_of_its_own(self):
        rows = made_rows(short=True)
        mine, theirs = self.files(rows, "short")
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        x = "x86-64 test"
        self.assertEqual([c[(x, "alpha", "cig", "run", dim)]["verdict"] for dim in ("first", "short")], ["ahead", "behind"])
        self.assertEqual(c[(x, "alpha", "cig", "run", "short")]["ratio"], "1.593")       # 806 over 506, the medians of 11 passes
        self.assertEqual(c[(x, "alpha", "cig", "run", "peak")]["n"], "11", "the short job's memory is in no cell")
        self.assertEqual({key[1] for key, cell in c.items() if key[4] == "short" and cell["n"] not in ("", "0")}, {"alpha", "beta"})
        page = mine["docs/field/BOARD.md"]
        self.assertIn("a verdict needs 11 values a side. Short jobs, each a tenth of the full one or the nearest size that its "
                      "program can check: alpha 10, beta 10. Power profile:", page)
        self.assertIn("| cig run | t/alpha | time, first run of a short job | behind |", page)
        self.assertNotIn("Short jobs", self.files(made_rows(), "none")[0]["docs/field/BOARD.md"])

    def test_output_into_a_pipe_has_a_cell_of_its_own(self):
        mine, theirs = self.files(made_rows(piped=True), "piped")
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        x = "x86-64 test"
        self.assertEqual(c[(x, "beta", "cig", "run", "piped")]["ratio"], "1.495")        # 906 over 606
        self.assertEqual(c[(x, "beta", "cig", "run", "piped")]["verdict"], "behind")
        self.assertEqual(c[(x, "beta", "cig", "run", "peak")]["n"], "11", "its memory is in no cell")
        self.assertEqual({key[1] for key, cell in c.items() if key[4] == "piped" and cell["n"] not in ("", "0")}, {"beta"})
        self.assertRegex(mine["docs/field/BOARD.md"], r"\| cig run \| t/beta \(h\) \| time, first run into a pipe \| behind \|")

    def test_each_other_side_stands_alone_with_all_its_dimensions(self):
        rows = [r for r in made_rows() if (r.get("language"), r.get("program")) != ("lua", "gamma")]
        mine, theirs = self.files(rows, "alone")
        self.assertEqual(mine, theirs)
        text = mine[os.path.join("docs", "field", "BOARD.md")]
        part = text[text.index("### Cig (`cig run`) and one other side at a time"):].split("\n\n")[1].split("\n")
        heads = [cell.strip() for cell in part[0].split("|")[1:-1]]
        self.assertEqual(heads, ["instead of", "tier", "time, warmed (3)", "time, first run (3)", "time, second run (3)", "peak memory (3)"])
        table = {line.split("|")[1].strip(): dict(zip(heads, [cell.strip() for cell in line.split("|")[1:-1]])) for line in part[2:]}
        self.assertEqual(sorted(table), ["lua default", "luajit jit"], "the sides of its bar, and no other")
        first = (1006 / 2006 * 100506 / 100006 * 103006 / 100006) ** (1 / 3)        # the medians of 11 passes
        self.assertEqual(table["luajit jit"]["time, first run (3)"], f"{first:.3f}")
        self.assertEqual(table["luajit jit"]["peak memory (3)"], "1.000")
        two = (1006 / 9006 * 100506 / 300002) ** (1 / 2)                            # beta has three passes of lua, gamma none
        self.assertEqual(table["lua default"]["time, first run (3)"], f"{two:.3f} (2)")
        part = text[text.index("### Cigar (`cigar compiled`) and one other side at a time"):].split("\n\n")[1].split("\n")
        self.assertEqual([line.split("|")[1:3] for line in part[2:]], [[" c-gcc O2 ", " compiled "], [" java default ", " reference "]])
        self.assertIn("compiling after an edit, time (3)", part[0])
        older = [r for r in made_rows(alike=False)]                                 # one build of all programs says nothing here
        mine, theirs = self.files(older, "alone-older")
        self.assertEqual(mine, theirs)
        text = mine[os.path.join("docs", "field", "BOARD.md")]
        self.assertNotIn("compiling", text[text.index("one other side at a time"):text.index("### Size on disk")])

    def test_a_board_says_what_started_each_side(self):
        mine, theirs = self.files(made_rows(), "typed")
        self.assertEqual(mine, theirs)
        text = mine[os.path.join("docs", "field", "BOARD.md")]
        self.assertIn("\n| cig run |  | `{ours}/cig run {program} -- {args}` | `A=x y CIG_MAX_STEPS=0` |\n", text)
        self.assertIn("\n| c-gcc O2 | `gcc -O2 a\\|b 'it'\"'\"'s' '' 'two words' {program}` | `{exe}` |  |\n", text)
        self.assertEqual(text.count("\n### What starts each side\n"), 1)
        mine, theirs = self.files([{k: v for k, v in r.items() if k != "typed"} for r in made_rows()], "typed-older")
        self.assertEqual(mine, theirs)
        self.assertNotIn("What starts each side", mine[os.path.join("docs", "field", "BOARD.md")])

    def test_a_board_says_that_its_hold_out_set_is_spent(self):
        mine, theirs = self.files(made_rows(), "spent", spent='[[spent]]\nafter = 1\ndate = 2026-12-30\nwhy = "It was worked on."\n')
        self.assertEqual(mine, theirs)
        text = mine[os.path.join("docs", "field", "BOARD.md")]
        self.assertIn("**A hold-out set is spent** (2026-12-30): t/beta count as tuning set. It was worked on.\n", text)
        self.assertIn("\nHold-out set: there is none.\n", text)
        self.assertNotIn("beta (h)", text)
        table = self.cells(mine[os.path.join("data", "field", "board.csv")])
        self.assertEqual({r["set"] for r in table.values() if r["program"] == "beta"}, {"tuning"})
        mine, _ = self.files(made_rows(), "kept")                       # and nothing of it where the set stands
        text = mine[os.path.join("docs", "field", "BOARD.md")]
        self.assertNotIn("is spent", text)
        self.assertNotIn("there is none", text)
        self.assertIn("beta (h)", text)

    def test_too_few_values_give_no_verdict(self):
        mine, theirs = self.files(made_rows(passes=4))
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        self.assertEqual(c[("x86-64 test", "alpha", "cig", "run", "first")]["verdict"], "too few")
        self.assertEqual(c[("x86-64 test", "alpha", "cig", "run", "size_left")]["verdict"], "behind")   # a size needs no count

    def test_a_dry_row_marks_the_board_in_its_first_line(self):
        mine, theirs = self.files(made_rows(passes=7, dry=True, energy=True))
        self.assertEqual(mine, theirs)
        for name in ("docs/field/BOARD.md", "docs/field/GAPS.md"):
            self.assertTrue(mine[name].startswith("**Dry run, times mean nothing:** asked for with --dry.\n"), mine[name][:80])
        c = self.cells(mine["data/field/board.csv"])
        self.assertEqual({r["dry"] for r in c.values()}, {"yes"})
        self.assertEqual(c[("x86-64 test", "alpha", "cig", "run", "first")]["verdict"], "ahead")     # 7 values a side are enough
        self.assertEqual(c[("x86-64 test", "alpha", "cig", "run", "energy")]["verdict"], "shown")   # it says what time says
        self.assertIn("energy: read.", mine["docs/field/BOARD.md"])

    def test_builds_are_judged_where_each_holds_one_program(self):
        # Rows of before 30 December 2026: a build says nothing of what it holds, and is shown.
        mine, theirs = self.files(made_rows(alike=False), "before")
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        self.assertEqual(c[("x86-64 test", "alpha", "cigar", "compiled", "build_time")]["verdict"], "shown")
        self.assertEqual(c[("x86-64 test", "alpha", "cigar", "compiled", "build_again")]["verdict"], "no reading")
        # A rival whose build holds all programs is none in this dimension.
        rows = made_rows()
        for r in rows:
            if r["part"] == "build" and r["language"] == "c-gcc":
                r["alone"], r["wall_ns"] = False, 1
        mine, theirs = self.files(rows, "all-in-one")
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        self.assertEqual(c[("x86-64 test", "alpha", "cigar", "compiled", "build_time")]["verdict"], "alone")

    def test_a_side_measured_twice_shows_the_sessions_noise_and_nothing_else(self):
        without, _ = self.files(made_rows(), "once")
        even, theirs = self.files(made_rows(twice=(0, 0)), "even")
        self.assertEqual(even, theirs)
        self.assertEqual(even["data/field/board.csv"], without["data/field/board.csv"], "it's in no cell")
        self.assertEqual(even["docs/field/GAPS.md"], without["docs/field/GAPS.md"])
        page = even["docs/field/BOARD.md"]
        self.assertIn("| t/alpha | luajit jit | 1.000 (1.000 to 1.000) | 1.000 (0.998 to 1.002) | 1.000 (1.000 to 1.000) |", page)
        self.assertIn("9 readings, 0 of them surely apart.\n", page)
        apart, theirs = self.files(made_rows(twice=(5, -4)), "apart")
        self.assertEqual(apart, theirs)
        page = apart["docs/field/BOARD.md"]
        self.assertIn("9 readings, 6 of them surely apart. **So this session finds differences where there are none", page)
        self.assertIn(" **apart** |", page)
        self.assertNotIn("### The same side twice", without["docs/field/BOARD.md"])

    def test_the_head_names_every_processor_and_says_how_fast_and_how_warm_it_was(self):
        rows = made_rows(session="s1") + made_rows(session="s2", at="2026-12-27T01:00:00Z")
        for r in rows:
            if r["part"] == "time":
                r["mhz"], r["heat_c"] = 3000 + r["pass"], 60 - r["pass"]
            if r["part"] == "build":                 # cigar's builds differ from each other, c-gcc's don't
                r["sha256"], r["program_file"] = str(r["build"] if r["language"] == "cigar" else 0), r["program"]
            if r["part"] == "conditions" and r["session"] == "s2":
                r["cpu"] = "Another one"
        # Each program has a runner of its own, as on GitHub: s2 has alpha alone, and it's the newer.
        rows = [r for r in rows if r["session"] == "s1" or r.get("program", "alpha") == "alpha"]
        mine, theirs = self.files(rows)
        self.assertEqual(mine, theirs)
        page = mine["docs/field/BOARD.md"]
        self.assertIn("Processors: A processor (2 programs), Another one (1 programs); kernel 7.0", page)
        self.assertIn("The processor ran at 3001 to 3011 MHz over a start, 3006 in the median. Its package was at 49 to 59 °C when", page)
        rows += [dict(r, again=True) for r in rows if r["part"] == "time" and r["language"] == "lua"]
        mine, theirs = self.files(rows, "twice")
        self.assertEqual(mine, theirs)
        self.assertIn("give other bytes each time, and the passes take their builds by turns: cigar compiled.", mine["docs/field/BOARD.md"])

    def test_a_loss_beside_the_bar_is_published_and_closes_nothing(self):
        mine, theirs = self.files(made_rows())
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        first = c[("x86-64 test", "alpha", "cigar", "compiled", "first")]       # as fast as c-gcc, and java takes 50 ns
        self.assertEqual((first["verdict"], first["best_language"]), ("level", "c-gcc"))
        self.assertEqual((first["beside_verdict"], first["beside_language"], first["beside_median"]), ("behind", "java", "56"))
        self.assertEqual(c[("x86-64 test", "alpha", "cig", "run", "first")]["beside_verdict"], "")       # CigScript has no such tier
        self.assertEqual(c[("x86-64 test", "alpha", "cigar", "compiled", "cpu")]["beside_verdict"], "")   # nor what isn't judged
        page, gaps = mine["docs/field/BOARD.md"], mine["docs/field/GAPS.md"]
        self.assertIn("### Cigar beside the reference sides\n\nJava. The same rules, and not part of the bar", page)
        self.assertIn("| cigar compiled | t/alpha | time, first run | level | yes |", page)              # closed without it
        bar, beside = gaps.split("## Behind a side beside the bar")
        self.assertNotIn("java", bar)
        self.assertIn("| cigar compiled | t/alpha | time, first run | 1250.107 |", beside.split("## Open")[0])
        # A side that names no such tier has no such table: rows of before 30 December 2026.
        mine, theirs = self.files(made_rows(cores={"core": 3}), "before")
        self.assertEqual(mine, theirs)
        self.assertNotIn(" beside the ", mine["docs/field/BOARD.md"] + mine["docs/field/GAPS.md"])

    def test_what_a_program_leaves_running_is_shown(self):
        mine, theirs = self.files(made_rows(energy=True))
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        cpu, after = (c[("x86-64 test", "alpha", "cig", "run", dim)] for dim in ("cpu", "after"))
        self.assertEqual((cpu["verdict"], cpu["median"], cpu["best_median"], cpu["ratio"]), ("shown", "901", "2", "450.500"))
        self.assertEqual((after["verdict"], after["median"], after["best_median"], after["ratio"]), ("shown", "5006", "0", ""))
        self.assertIn("every program on cores 0-3 (all cores alike)", mine["docs/field/BOARD.md"])
        self.assertIn("| still running after its end | 5006 | 5011 |", mine["docs/field/BOARD.md"])
        # Rows of before: they have neither, and the board says no more than they do.
        mine, theirs = self.files(made_rows(cores={"core": 3}), "before")
        self.assertEqual(mine, theirs)
        self.assertIn("pinned to core 3 (all cores alike)", mine["docs/field/BOARD.md"])
        self.assertNotIn("still running after its end", mine["docs/field/BOARD.md"])
        self.assertEqual(self.cells(mine["data/field/board.csv"])[("x86-64 test", "alpha", "cig", "run", "cpu")]["verdict"], "no reading")

    def test_who_is_missing_stands_in_the_head(self):
        for absent, says in ((None, "The rows don't say which sides of the field were left out."), ([], "Every side of the field is on this board."),
                             ([["bun", "Bun", "not asked for"], ["zig", "Zig", "not installed"]],
                              "**Not on this board,** and so unable to win a cell: Bun (`bun`: not asked for), Zig (`zig`: not installed).")):
            mine, theirs = self.files(made_rows(absent=absent), f"absent-{len(absent or [])}-{absent is None}")
            self.assertEqual(mine, theirs)
            self.assertIn(says, mine["docs/field/BOARD.md"].split("### ")[0])

    def test_a_session_names_everybody_it_leaves_out(self):
        class Two:
            tables = {"bun": {"name": "Bun", "mode": [1]}, "node": {"name": "Node.js", "mode": [1]}, "cig": {"ours": True, "mode": [1]},
                      "llvm": {"name": "LLVM"}, "zig": {"name": "Zig", "mode": [1]}}

            def left_out(self, name):
                return "needs a compiler" if name == "zig" else None

        self.assertEqual(measure.absent(Two(), {"node", "cig"}, None), [["bun", "Bun", "not installed"], ["zig", "Zig", "needs a compiler"]])
        self.assertEqual(measure.absent(Two(), {"node"}, ["node", "cig"]), [["bun", "Bun", "not asked for"], ["zig", "Zig", "not asked for"]])

    def test_the_newest_session_of_a_program_is_taken_whole(self):
        old = made_rows(session="s1", at="2026-12-25T01:00:00Z", slower="alpha")
        new = made_rows(session="s2", at="2026-12-26T01:00:00Z")
        mine, theirs = self.files(old + new)
        self.assertEqual(mine, theirs)
        c = self.cells(mine["data/field/board.csv"])
        self.assertEqual(c[("x86-64 test", "alpha", "cig", "run", "first")]["verdict"], "ahead")
        self.assertEqual(c[("x86-64 test", "alpha", "cig", "run", "first")]["n"], "11")             # not 22: the sessions are not mixed

    def test_a_fault_in_either_script_is_seen_by_the_other(self):
        rows = made_rows() + made_rows("aarch64 test", "s2", slower="alpha", passes=21)   # 21: the p95 is not the largest
        mine, theirs = self.files(rows, "control")
        self.assertEqual(mine, theirs)                                # the control: unfaulted, they agree

        def differs(name):
            mine, theirs = self.files(rows, name)
            return [n for n in mine if mine[n] != theirs[n]]

        faults = [
            (board, "MARGIN", Fraction(100, 100)),                    # no margin: beta's 0.5% becomes a loss
            (board, "CHANCE", 20),                                    # a wider cut: every interval is shorter
            (board, "reach", lambda n, m: 1),                         # the whole range of the ratios
            (check_board, "ends_of", lambda a, b: ((max(a), min(b)), (min(a), max(b)))),    # the ends mixed up
            (board, "median", lambda v: sorted(v)[len(v) // 2]),      # the upper of the two middle values
            (board, "p95", lambda v: max(v)),
            (board, "settle", lambda x: ("flat", 1, board.median(x), 1)),   # warm-up never looked for
            (board, "thousandths", lambda a, b: f"{a * 1000 // b // 1000}.{a * 1000 // b % 1000:03d}"),   # rounded down
            (check_board, "mid", lambda v: sorted(v)[(len(v) - 1) // 2]),
            (check_board, "gaussian", lambda n, m: [1] * (n * m + 1)),
            (check_board, "settled", lambda r: ("flat", check_board.mid(r), False)),
            (check_board, "which_set", lambda held, s, p: "tuning"),
        ]
        for module, name, wrong in faults:
            right = getattr(module, name)
            setattr(module, name, wrong)
            try:
                self.assertTrue(differs(f"{module.__name__}-{name}"), f"a wrong {module.__name__}.{name} went unseen")
            finally:
                setattr(module, name, right)
        self.assertEqual(*self.files(rows, "after"))                  # and they agree again


# ---- the runner -----------------------------------------------------------------

class Runner(Case):
    def test_rounds_are_read_from_standard_error_and_nothing_else_may_be_there(self):
        self.assertEqual(measure.parse_rounds("round 1 10\nround 2 12\n", 2), ([10, 12], None))
        self.assertEqual(measure.parse_rounds("info: round 1 5000000\ninfo: round 2 0\n", 2)[0], [5000000, 0])   # CigScript's log.info
        self.assertIn("is no round", measure.parse_rounds("round 1 10\nwarning: x\n", 2)[1])
        self.assertIn("round 3 where round 2 was due", measure.parse_rounds("round 1 10\nround 3 12\n", 2)[1])
        self.assertIn("1 rounds on standard error, 2 asked", measure.parse_rounds("round 1 10\n", 2)[1])
        self.assertIsNone(measure.wrong(0, "A 1: ok\n", "", "A 1: ok\n", None))
        self.assertIn("standard error is not empty", measure.wrong(0, "A 1: ok\n", "note\n", "A 1: ok\n", None))
        self.assertIn("status 1", measure.wrong(1, "A 1: wrong result 3\n", "", "A 1: ok\n", None))
        self.assertIn("printed", measure.wrong(0, "A 2: ok\n", "", "A 1: ok\n", None))

    def test_the_machine_is_read_from_files(self):
        root = self.folder("sys")
        named = os.path.join(root, "devices", "cpu_core", "cpus")
        self.write(named, "0-1\n")
        self.assertEqual(measure.performance_cores(root, [0, 1, 2, 3]), ([0, 1], "performance (cpu_core)"))
        self.assertEqual(measure.performance_cores(root, [1, 2, 3]), ([1], "performance (cpu_core)"))
        # A process that a cpuset keeps on the slow cores: that's no machine whose cores are all alike.
        self.assertEqual(measure.performance_cores(root, [2, 3]), ([2, 3], measure.SLOW))
        os.remove(named)
        for cpu in range(4):
            self.write(os.path.join(root, "devices", "system", "cpu", f"cpu{cpu}", "cpu_capacity"), "1024\n" if cpu == 3 else "512\n")
        self.assertEqual(measure.performance_cores(root, [0, 1, 2, 3]), ([3], "performance (largest cpu_capacity)"))
        self.assertEqual(measure.performance_cores(self.folder("none"), [0, 1]), ([0, 1], "all cores alike"))
        # Where somebody started this process on one processor, it still finds the others, and is back where it was.
        now = os.sched_getaffinity(0)
        every = measure.reachable()
        try:
            os.sched_setaffinity(0, {every[0]})
            self.assertEqual(measure.reachable(), every)
            self.assertEqual(os.sched_getaffinity(0), {every[0]})
        finally:
            os.sched_setaffinity(0, now)
        self.assertEqual(measure.cpu_list("0-2,7\n"), [0, 1, 2, 7])
        self.assertEqual([measure.cpu_text(c) for c in ([0, 1, 2, 7], [5], [1, 3, 4], [])], ["0-2,7", "5", "1,3-4", ""])
        fast = "performance (cpu_core)"
        self.assertEqual(measure.placed("fast", [0, 1, 2], fast), ([0, 1, 2], fast, ""))
        self.assertEqual(measure.placed("one", [0, 1, 2], fast), ([2], fast, ", one core"))
        self.assertEqual(measure.placed("one", [0], fast), ([0], fast, ""))             # a machine that has one is no view of its own
        self.assertEqual(measure.placed("0-1", [0, 1, 2], fast), ([0, 1], fast, ", cores 0-1"))
        self.assertEqual(measure.placed("2,6", [0, 1, 2], fast), ([2, 6], "chosen by --cores, not all of them fast", ", cores 2,6"))
        self.assertEqual(measure.placed("3", [0, 1], "all cores alike"), ([3], "all cores alike", ", one core"))
        for bad in ("quick", "", "1-", "a,b"):
            with self.assertRaises(field.Refuse):
                measure.placed(bad, [0, 1], fast)
        zone = os.path.join(root, "class", "thermal", "thermal_zone3")
        self.assertIsNone(measure.heat(root))
        self.write(os.path.join(zone, "type"), "x86_pkg_temp\n")
        self.write(os.path.join(zone, "temp"), "61500\n")
        self.assertEqual(measure.heat(root), 62)
        proc = self.folder("proc")
        self.write(os.path.join(proc, "net", "dev"), "Inter-|   Receive\n face |bytes\n    lo: 1 2\n")
        self.assertEqual(measure.interfaces(proc), ["lo"])
        self.write(os.path.join(proc, "net", "dev"), "Inter-|   Receive\n face |bytes\n    lo: 1 2\n  eth0: 3 4\n")
        self.assertEqual(measure.interfaces(proc), ["eth0", "lo"])

    def test_the_no_network_command_is_one_namespace_for_the_session(self):
        os.environ.pop("CIG_FIELD_NO_NETWORK", None)
        wrap = measure.network_wrap()
        self.assertEqual(wrap, ["unshare", "--user", f"--map-user={os.getuid()}", f"--map-group={os.getgid()}", "--net", "--"])
        os.environ["CIG_FIELD_NO_NETWORK"] = "sudo unshare --net --"
        try:
            self.assertEqual(measure.network_wrap(), ["sudo", "unshare", "--net", "--"])
        finally:
            del os.environ["CIG_FIELD_NO_NETWORK"]

    def a_field_of_shell_scripts(self):
        """A field with no language to fetch: two sides that are /bin/sh, two programs, one of them wrong."""
        root = self.folder("field")
        ours = self.folder("ours")
        self.write(os.path.join(ours, "cig"), '#!/bin/sh\nif [ "$1" = --version ]; then echo "cig 9.9.9"; exit 0; fi\nexec /bin/sh "$@"\n')
        os.chmod(os.path.join(ours, "cig"), 0o755)
        versions = self.write(os.path.join(root, "versions.toml"),
                              '[shell]\nname = "Shell"\ntier = "dynamic"\nsystem = ["sh", "-c", "echo 1.0"]\n'
                              '[[shell.mode]]\nname = "default"\nrun = ["/bin/sh", "{program}"]\n')
        ours_toml = self.write(os.path.join(root, "ours.toml"),
                               '[cig]\nname = "CigScript"\ntier = "ours"\nbar = "dynamic"\nsource = "cigsh"\nours = ["cig"]\n'
                               'version_of = ["{ours}/cig", "--version"]\nruntime = ["cig"]\n[cig.files]\n"{home}/made" = "yes\\n"\n'
                               '[[cig.mode]]\nname = "run"\njudged = "all"\nrun = ["{ours}/cig", "{program}", "{args}"]\n')
        suite = self.folder("suite")
        program = ('test -f "$HOME/made" || [ "$WANT_HOME" != yes ] || exit 9\n'
                   'i=0\nwhile [ "$i" -lt "${3:-0}" ]; do i=$((i + 1)); echo "round $i $((2000000 + i))" >&2; done\n'
                   'echo "$1 %s: ok"\n')
        self.write(os.path.join(suite, "sh", "good.sh"), program % "$2")
        self.write(os.path.join(suite, "sh", "bad.sh"), program % "0")
        self.write(os.path.join(suite, "cigsh", "good.sh"), "WANT_HOME=yes\n" + program % "$2")
        self.write(os.path.join(suite, "suite.toml"),
                   'name = "made"\nkind = "same-code"\n'
                   '[[program]]\nname = "good"\nsmall = ["Good", "1"]\nfull = ["Good", "2"]\nshort = ["Good", "3"]\npiped = true\n[program.where]\nshell = "ours:sh/good.sh"\ncigsh = "ours:cigsh/good.sh"\n'
                   '[[program]]\nname = "bad"\nsmall = ["Bad", "1"]\nfull = ["Bad", "2"]\n[program.where]\nshell = "ours:sh/bad.sh"\n')
        holdout = os.path.join(root, "holdout.toml")
        return ["--field", root, "--versions", versions, "--ours", ours, "--ours-toml", ours_toml, "--programs", suite], root, holdout

    @unittest.skipUnless(shutil.which("cc") or shutil.which("gcc"), "the launcher needs a C compiler")
    def test_a_side_that_is_not_what_its_table_says_is_not_measured(self):
        base, root, _ = self.a_field_of_shell_scripts()
        with open(base[3], "a", encoding="utf-8") as f:
            f.write('asked = ["/bin/sh", "-c", "echo $HOME; echo jit: off"]\nanswers = "jit: off$"\n'
                    '[[shell.mode]]\nname = "jit"\nrun = ["/bin/sh", "{program}"]\n'
                    'asked = ["/bin/sh", "-c", "echo jit: off >&2"]\nanswers = "jit: on$"\n')
        status, said = run_field(*base, "check", "shell", "--only", "made/good", "--machine", "test machine", "--session", "asked")
        self.assertEqual(status, 1, said)
        self.assertIn("check: made/good shell default at small: ok", said)
        self.assertIn("check: made/good shell jit at small: FAILED: it isn't what its table says: asked, it answers 'jit: off', and not 'jit: on$'", said)
        with open(os.path.join(root, "run", "rows", "asked.jsonl"), encoding="utf-8") as f:
            rows = list(map(json.loads, f))
        asked = [r for r in rows if r["part"] == "asked"]
        self.assertEqual([(r["mode"], r["status"]) for r in asked], [("default", "ok"), ("jit", "failed")], "each once, however many programs")
        self.assertIn("shell-default", asked[0]["answer"], "in a home of its own")
        absent = next(r["absent"] for r in rows if r["part"] == "conditions")
        self.assertEqual([(table, name) for table, name, _ in absent if table == "shell"], [("shell", "Shell jit")], "the board says who isn't on it")

    def test_what_is_built_of_one_program_is_nobody_elses(self):
        """Over every suite and side that there is: a build that holds one program lies where no other program's does.
        A program may print the name it's given, so nothing that it prints would say that it's another."""
        f = field.Field(self.folder("f"), os.path.join(HERE, "versions.toml"), None, os.path.join(HERE, "ours.toml"))
        places = {}
        for suite in field.load_suites().values():
            for prog in suite.programs:
                for name, table in f.tables.items():
                    for mode in table.get("mode", []):
                        c = field.side_commands(f, suite, prog, name, mode, "full") if "build" in mode else None
                        if c and c["alone"]:
                            places.setdefault(c["places"]["exe"], []).append(f"{suite.name}/{prog}")
        self.assertGreater(len(places), 100)
        self.assertEqual({place: programs for place, programs in places.items() if len(programs) > 1}, {})

    def test_every_side_with_a_jit_or_a_choice_of_engines_is_asked(self):
        f = field.Field(self.folder("f"), os.path.join(HERE, "versions.toml"), None, os.path.join(HERE, "ours.toml"))
        silent = {(n, m["name"]) for n, t in f.tables.items() for m in t.get("mode", []) if "asked" not in m and "{exe}" not in m["run"]}
        # Two interpreters with no choice; .NET and cigar have nothing to say, and that is written down where they are.
        self.assertEqual(silent, {("lua", "default"), ("lua54", "default"), ("csharp", "release"), ("cigar", "run")})
        for n, t in f.tables.items():
            for m in t.get("mode", []):
                self.assertEqual("asked" in m, "answers" in m, (n, m["name"]))

    @unittest.skipUnless(shutil.which("cc") or shutil.which("gcc"), "the launcher needs a C compiler")
    def test_one_whole_session_of_a_field_of_shell_scripts(self):
        base, root, holdout = self.a_field_of_shell_scripts()
        only = ["--only", "made/good,made/bad"]
        status, said = run_field(*base, "measure", "cig", "shell", *only, "--holdout", holdout, "--dry", "--passes", "2")
        self.assertEqual(status, 2, said)                              # nothing is measured before the draw
        self.assertIn("is not there", said)
        with contextlib.redirect_stdout(io.StringIO()):
            suites = {name: s for name, s in field.load_suites([base[-1]]).items() if name == "made"}
            field.holdout(holdout, suites, draw=True, seed=1)
            field.holdout(holdout, field.load_suites([base[-1]]), draw=True)
        status, said = run_field(*base, "measure", "cig", "shell", *only, "--holdout", holdout, "--passes", "10", "--machine", "test machine")
        self.assertEqual(status, 2)
        self.assertIn("at least 11 passes", said)
        status, said = run_field(*base, "check", "cig", "shell", *only, "--machine", "test machine", "--session", "checked")
        self.assertEqual(status, 1, said)
        self.assertIn("check: made/good cig run at small: ok", said)
        self.assertIn("check: made/good shell default at small: ok", said)
        self.assertIn("check: made/bad shell default at small: FAILED: printed 'Bad 0: ok\\n', not 'Bad 1: ok\\n'", said)
        self.assertNotIn("made/bad cig", said)                         # cig has no such program: no pair
        status, said = run_field(*base, "measure", "cig", "shell", *only, "--holdout", holdout, "--size", "full", "--dry",
                                 "--passes", "5", "--rounds", "6", "--machine", "test machine", "--session", "measured")
        self.assertEqual(status, 1, said)                              # the wrong program is said, and never measured
        with open(os.path.join(root, "run", "rows", "measured.jsonl"), encoding="utf-8") as f:
            rows = [json.loads(line) for line in f]
        timed = [r for r in rows if r["part"] == "time" and not r.get("again")]
        again = [r for r in rows if r.get("again")]
        self.assertEqual({(r["language"], r["program"]) for r in timed}, {("cig", "good"), ("shell", "good")})
        self.assertEqual({(r["part"], r["language"], r["program"], r["mode"]) for r in again}, {("time", "shell", "good", "default")})
        self.assertEqual(len(again), 3 * 5 + 2 * 4, "the first side of cig's tier has every start a second time")
        self.assertEqual(len(timed), 2 * (3 * 5 + 2 * 4), "five readings in each pass of the look, then no second run")
        self.assertEqual({tuple(r["args"]) for r in timed if r["reading"] == "short"}, {("Good", "3")})
        self.assertEqual({r["pass"] for r in timed if r["reading"] == "second"}, {1, 2, 3})
        looked = [r for r in rows if r["part"] == "look"]
        self.assertEqual([(r["program"], r["passes"]) for r in looked], [("good", 3), ("bad", 3)])
        self.assertIn("cig run", [side for sides in looked[0]["goes_on"].values() for side in sides])
        # Taken up again, the session goes on after its last pass and comes to the same from its rows.
        status, said = run_field(*base, "measure", "cig", "shell", *only, "--holdout", holdout, "--size", "full", "--dry",
                                 "--passes", "1", "--rounds", "6", "--machine", "test machine", "--session", "measured")
        self.assertEqual(status, 1, said)
        with open(os.path.join(root, "run", "rows", "measured.jsonl"), encoding="utf-8") as f:
            more = [json.loads(line) for line in f][len(rows):]
        self.assertEqual({r["pass"] for r in more if r["part"] == "time"}, {6})
        self.assertTrue(any(r.get("again") for r in more))
        self.assertEqual([r["goes_on"] for r in more if r["part"] == "look"], [r["goes_on"] for r in looked])
        self.assertTrue(all(r["dry"] and r["machine"] == "test machine" and measure.cpu_list(r["cores"]) and "profile" in r
                            and "load" in r and r["clocksource"] is not None and r["status"] == "ok" for r in timed))
        self.assertEqual({tuple(r["rounds_ns"]) for r in timed if r["reading"] == "rounds"}, {tuple(2000001 + i for i in range(6))})
        self.assertEqual({r["home_bytes"] for r in timed if r["reading"] == "second" and r["language"] == "cig"}, {4})   # the file of `files`
        known = [r for r in rows if r["part"] == "known"]
        self.assertEqual([(r["amount_kb"], r["processes"], r["status"]) for r in known], [(65536, 1, "ok"), (262144, 1, "ok"), (131072, 2, "ok")])
        self.assertGreater(known[2]["after_ns"], 99 * 10 ** 6)          # the second process, after the first one's end
        self.assertEqual({r["after_ns"] for r in timed}, {0})           # and the shell's programs leave nothing
        self.assertTrue(all(abs(r["peak_kb"] - r["floor_kb"] - r["amount_kb"]) * 100 <= 2 * r["amount_kb"] for r in known))
        orders = [[(r["language"]) for r in timed if r["pass"] == p and r["reading"] == "first"] for p in range(1, 6)]
        self.assertGreater(len({tuple(o) for o in orders}), 1, "the passes' orders are shuffled")
        self.assertGreater(len({r["pad"] for r in timed}), 3, "the path takes several lengths")
        out = self.folder("board")
        status, said = run_field(*base, "board", "--holdout", holdout, "--out", out)
        self.assertEqual(status, 0, said)
        self.assertIn("byte for byte", said)
        with open(os.path.join(out, "docs", "field", "BOARD.md"), encoding="utf-8") as f:
            page = f.read()
        self.assertTrue(page.startswith("**Dry run, times mean nothing:**"))
        self.assertIn("## test machine", page)
        self.assertIn("the nearest size that its program can check: good 3. ", page)
        with open(os.path.join(out, "docs", "field", "BOARD.md"), "a", encoding="utf-8") as f:
            f.write("a line by hand\n")
        got = subprocess.run([sys.executable, os.path.join(HERE, "check_board.py"), "--rows", os.path.join(root, "run", "rows"),
                              "--holdout", holdout, "--against", out], capture_output=True, text=True)
        self.assertEqual(got.returncode, 1)
        self.assertIn("BOARD.md is not what the rows give", got.stdout)

    @unittest.skipUnless(shutil.which("cc") or shutil.which("gcc"), "the launcher needs a C compiler")
    def test_anybody_can_run_one_cell_again(self):
        base, root, _ = self.a_field_of_shell_scripts()
        quick = ["--dry", "--passes", "7", "--rounds", "6", "--machine", "test machine"]
        status, said = run_field(*base, "again", "made/good", "cig run", "shell", *quick, "--session", "once")
        self.assertEqual(status, 0, said)
        self.assertIn("made/good, cig run over shell default on test machine: under 1.000 cig run is the smaller", said)
        self.assertIn("No reading of the board's can be held against these", said)
        with open(os.path.join(root, "run", "again", "once.jsonl"), encoding="utf-8") as f:
            rows = [json.loads(line) for line in f]
        firsts = [(r["language"], r["pass"]) for r in rows if r["part"] == "time" and r["reading"] == "first" and not r.get("again")]
        self.assertEqual(sorted(firsts), sorted((side, p) for side in ("cig", "shell") for p in range(1, 8)), "nobody is out after a look")
        self.assertFalse(os.path.exists(os.path.join(root, "run", "rows", "once.jsonl")), "a board isn't made of these")
        status, said = run_field(*base, "again", "good", "shell", "cig", *quick, "--session", "twice", "--rows", os.path.join(root, "run", "again", "once.jsonl"))
        self.assertEqual(status, 0, said)
        self.assertRegex(said, r"\d+ readings can be held against the board's, and \d+ of them don't agree\.")
        for words, why in ((["good", "cig run"], "two sides or more"), (["nothing", "cig", "shell"], "no program"), (["good", "cig", "cobol"], "no language `cobol`")):
            status, said = run_field(*base, "again", *words, *quick)
            self.assertEqual(status, 2, said)
            self.assertIn(why, said)

    @unittest.skipUnless(shutil.which("cc") or shutil.which("gcc"), "the launcher needs a C compiler")
    def test_a_side_that_is_wrong_at_the_short_job_alone_is_not_measured(self):
        base, root, _ = self.a_field_of_shell_scripts()
        program = os.path.join(base[-1], "sh", "good.sh")
        with open(program, encoding="utf-8") as f:
            text = f.read()
        self.write(program, '[ "$2" != 3 ] || set -- "$1" 4\n' + text)
        status, said = run_field(*base, "check", "shell", "--only", "made/good", "--machine", "test machine", "--session", "wrong")
        self.assertEqual(status, 1, said)
        self.assertIn("printed 'Good 4: ok\\n', not 'Good 3: ok\\n'", said)

    @unittest.skipUnless(shutil.which("cc") or shutil.which("gcc"), "the launcher needs a C compiler")
    def test_a_program_with_much_to_say_says_it_into_a_pipe_as_well(self):
        base, root, _ = self.a_field_of_shell_scripts()
        program, table = os.path.join(base[-1], "sh", "good.sh"), os.path.join(base[-1], "suite.toml")
        with open(program, encoding="utf-8") as f:
            text = f.read()
        # Wrong where its output is a pipe, and nowhere else.
        self.write(program, '[ ! -p /dev/stdout ] || set -- "$1" 7\n' + text)
        check = [*base, "check", "shell", "--only", "made/good", "--machine", "test machine"]
        status, said = run_field(*check, "--session", "piped")
        self.assertEqual(status, 1, said)
        self.assertIn("printed 'Good 7: ok\\n', not 'Good 1: ok\\n'", said)
        with open(table, encoding="utf-8") as f:
            text = f.read()
        self.write(table, text.replace("piped = true\n", ""))
        status, said = run_field(*check, "--session", "into-files")
        self.assertEqual(status, 0, said)

    def a_suite_that_touches_files(self, program):
        base, root, _ = self.a_field_of_shell_scripts()
        suite = base[-1]
        self.write(os.path.join(suite, "sh", "good.sh"), program)
        self.write(os.path.join(suite, "make.py"),
                   "import json, os, sys\nat = sys.argv[1]\nos.makedirs(at + '/expect')\n"
                   "open(at + '/lines', 'w').write('a\\nb\\nc\\n')\nopen(at + '/expect/said', 'w').write('3 lines\\n')\n"
                   "json.dump([1, {'x': 5.0}], open(at + '/expect/made.json', 'w'))\n")
        self.write(os.path.join(suite, "suite.toml"),
                   'name = "made"\nkind = "whole"\nmade = "make.py"\nseen = "a test"\n[[program]]\nname = "good"\nsmall = ["good", "1"]\nfull = ["good", "1"]\n'
                   'args = ["{files}"]\ngiven = "lines"\nexpect_file = "said"\nwrites = { "made.json" = "made.json" }\n'
                   '[program.where]\nshell = "ours:sh/good.sh"\n[side.shell.tells]\ngood = "wrote [0-9]+ bytes\\\\n"\n')
        base += ["check", "shell", "--only", "made/good", "--machine", "test machine", "--session", "touched"]
        status, said = run_field(*base)
        with open(os.path.join(root, "run", "rows", "touched.jsonl"), encoding="utf-8") as f:
            return status, said, [json.loads(line) for line in f]

    @unittest.skipUnless(shutil.which("cc") or shutil.which("gcc"), "the launcher needs a C compiler")
    def test_a_program_gets_its_files_and_its_input_and_is_held_to_what_it_writes(self):
        good = 'n=0; while read -r _; do n=$((n + 1)); done\n[ -z "$(ls "$1/out")" ] || exit 7\n%s\necho "$n lines"\n'
        writes = 'echo \'[1, {"x": 5}]\' > "$1/out/made.json"; echo "wrote 14 bytes" >&2'
        status, said, rows = self.a_suite_that_touches_files(good % writes)
        self.assertEqual(status, 0, said)
        files = [r for r in rows if r["part"] == "files"]
        self.assertEqual([(r["suite"], r["count"], r["bytes"]) for r in files], [("made", 3, 6 + 8 + 15)], "made once")
        self.assertEqual(len(files[0]["sha256"]), 64)
        for wrong, why in ((writes.replace("5}", "6}"), "made.json says something else than made.json"),
                           (writes.replace("{", ""), "made.json can't be read"), (":", "it wrote no made.json"),
                           (writes.replace("wrote 14 bytes", "a warning"), "standard error is not empty"),
                           (writes + "; n=4", "printed '4 lines"), (writes + '; mkdir "$1/out/more"', None)):
            status, said, _ = self.a_suite_that_touches_files(good % wrong)
            self.assertEqual(status, 0 if why is None else 1, said)
            if why:
                self.assertIn(why, said)
        self.assertFalse(glob.glob("/dev/shm/field-*"), "nothing stays behind")

    def test_a_suite_of_an_unknown_kind_is_refused(self):
        folder = self.folder("suite")
        self.write(os.path.join(folder, "suite.toml"), 'name = "made"\nkind = "hole"\n')
        with self.assertRaisesRegex(field.Refuse, "`hole` is no kind of suite"):
            field.Suite(folder)

    @unittest.skipUnless(shutil.which("cc") or shutil.which("gcc"), "the launcher needs a C compiler")
    def test_a_side_that_needs_more_than_the_limit_does_not_run(self):
        """A whole session under limits. The shell's own limit on a process's addresses stands in for a cgroup, so that
        the test runs everywhere."""
        base, root, holdout = self.a_field_of_shell_scripts()
        suite = base[-1]
        program = os.path.join(suite, "sh", "good.sh")
        with open(program, encoding="utf-8") as f:
            ends = f.read()
        # Some fifty megabytes while the shell reads it.
        self.write(program, 'x=$(head -c 24000000 /dev/zero | tr "\\0" x)\ntest ${#x} = 24000000 || exit 8\n' + ends)
        with contextlib.redirect_stdout(io.StringIO()):
            field.holdout(holdout, field.load_suites([suite]), draw=True, seed=1)
        only = ["--only", "made/good", "--holdout", holdout, "--size", "full", "--machine", "test machine"]
        os.environ["CIG_FIELD_LIMIT"] = "/bin/sh -c 'ulimit -v $(({mb} * 1024)) && exec \"$@\"' limit"
        try:
            status, said = run_field(*base, "limits", "cig", "shell", *only, "--passes", "4")
            self.assertEqual(status, 2, said)
            self.assertIn("at least 5 under each limit", said)
            status, said = run_field(*base, "limits", "cig", "shell", *only, "--passes", "2", "--dry", "--limits", "16,32,1024", "--session", "limits")
            self.assertEqual(status, 0, said)
            # A limit that doesn't hold is found before anything is measured.
            os.environ["CIG_FIELD_LIMIT"] = "/usr/bin/env THERE_IS={mb}"
            status, said = run_field(*base, "limits", "cig", "shell", *only, "--passes", "2", "--dry", "--limits", "32", "--session", "loose")
            self.assertEqual(status, 2, said)
            self.assertIn("the limit of 32 MB doesn't hold: a program that takes 40 MB ran under it", said)
        finally:
            del os.environ["CIG_FIELD_LIMIT"]
        path = os.path.join(root, "run", "rows", "limits.jsonl")
        rows = limits.load([path])
        self.assertEqual([(r["limit_mb"], r["ran"]) for r in rows if r["part"] == "limit-known"],
                         [(1024, True), (1024, False), (32, True), (32, False), (16, True), (16, False)])
        tried = {}
        for r in rows:
            if r["part"] == "limit":
                tried.setdefault((r["language"], r["limit_mb"]), []).append((r["pass"], r["attempt"], r["status"]))
        fine = [(1, 1, "ok"), (2, 1, "ok")]
        self.assertEqual(tried, {("cig", None): fine, ("cig", 1024): fine, ("cig", 32): fine, ("cig", 16): fine,
                                 ("shell", None): fine, ("shell", 1024): fine, ("shell", 32): [(1, 1, "failed"), (1, 2, "failed")]},
                         "what fails twice isn't asked again, nor under less")
        page = limits.page(rows)
        self.assertTrue(page.startswith("**Dry run, times mean nothing:**"))
        self.assertRegex(page, r"\| Shell default \| 0 of 1 \| 0 of 1 \| 1 of 1, \d+\.\d\d \|")
        self.assertRegex(page, r"\| 16 MB \| 1 of 1 \| 1 \|  \|  \|")
        self.assertRegex(page, r"\| 1024 MB \| 1 of 1 \| 0 \| \d+\.\d\d \| Shell default \(1\) \|")
        self.assertRegex(page, r"\| no limit \| 1 of 1 \| 0 \| \d+\.\d\d \| Shell default \(1\) \|")

    def test_the_page_of_the_limits_on_rows_made_for_it(self):
        def row(name, mode, tier, program, limit, times, **more):
            return [{"part": "limit", "name": name, "mode": mode, "tier": tier, "bar": more.get("bar"), "machine": "m", "session": "s",
                     "program": program, "limit_mb": limit, "pass": n, "attempt": 1, "status": "ok" if t else "failed", "wall_ns": t}
                    for n, t in enumerate(times, 1)]
        ours = {"bar": "dynamic"}
        rows = (row("Cig", "run", "ours", "a", None, [100, 300, 200], **ours) + row("Cig", "run", "ours", "a", 32, [400, 400, 100], **ours)
                + row("Cig", "run", "ours", "b", None, [100] * 3, **ours) + row("Cig", "run", "ours", "b", 32, [50] * 3, **ours)
                + row("X", "jit", "dynamic", "a", None, [100] * 3) + row("X", "jit", "dynamic", "a", 32, [None, 5, 5])
                + row("X", "jit", "dynamic", "b", None, [400] * 3) + row("X", "jit", "dynamic", "b", 32, [800] * 3)
                + row("Y", "jit", "dynamic", "b", None, [200] * 3) + row("Y", "jit", "dynamic", "b", 32, [100] * 3)
                + row("Z", "best", "compiled", "a", None, [1] * 3))
        page = limits.page(rows)
        self.assertIn("| Cig run | 2 of 2, 1.00 |", page)            # 400 over 200 and 50 over 100
        self.assertIn("| X jit | 1 of 2, 2.00 |", page)              # a pass that failed: `a` doesn't run under 32 MB
        self.assertIn("| Y jit | 1 of 1, 0.50 |", page)
        self.assertIn("| Z best | 0 of 1 |", page)                   # never asked under a limit
        self.assertIn("| 32 MB | 2 of 2 | 1 | 0.50 | Y jit (1) |", page)
        self.assertIn("| no limit | 2 of 2 | 0 | 1.00 | X jit (1) |", page)      # 200 over 100 and 100 over 200
        # A start that failed and then ran counts as one that ran.
        again = rows + [dict(r, attempt=2, status="ok", wall_ns=800) for r in rows if r["name"] == "X" and r["program"] == "a" and r["status"] == "failed"]
        self.assertIn("| X jit | 2 of 2, 0.32 |", limits.page(again))            # 5 over 100 and 800 over 400


if __name__ == "__main__":
    unittest.main(verbosity=1)
