#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""The field of issue #388: every competing language fetched, checked,
installed as a normal user, started, measured and put on the board by one command.

    field.py [--field DIR] [--ours DIR] [--programs DIR]... COMMAND [LANGUAGE...]

    list      every language of versions.toml and where it stands
    fetch     download into get/ by sha256 (resumes; runs nothing), and the suites' own sources
    verify    check the sum, and the signature where the project signs
    build     verify, then install into lang/<language>-<version>/
    modes     print every side with its command and start a hello of each
    sizes     what each install weighs on disk
    clean     remove what builds and runs left behind (--archives LANGUAGE...: their archives too)
    check     every program of every side against the output its suite expects (measure.py)
    measure   the passes: both clocks, memory, counters, energy; rows into run/rows/ (measure.py)
    board     board.csv, BOARD.md and GAPS.md from the rows, then held to check_board.py byte for byte
    again     one program of some sides once more, and whether it says what a board's rows say:
              field.py again awfy/Bounce "node jit" python --rows FOLDER
    programs  the names of the programs (--json: as a list)
    holdout   the hold-out draw of holdout.toml made again and compared; --draw adds new programs,
              --spent WHY marks what is held out as worked on
    all       fetch, build, check, measure and board, in that order

Nothing is unpacked, built or started before its sum (and its signature,
where there is one) has been checked. Everything lies in the field's folder
(--field, CIG_FIELD, or $XDG_CACHE_HOME/cig-field), never in the repository.
cig's own sides are ours.toml's and come from --ours (CIG_FIELD_OURS).
SPEC.md says how every number is made. Standard library only; python 3.11 or newer.
"""

import argparse
import base64
import datetime
import hashlib
import json
import os
import platform
import random
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import tomllib
import urllib.error
import urllib.request
import zipfile

sys.modules.setdefault("field", sys.modules[__name__])   # measure.py imports this file by that name
HERE = os.path.dirname(os.path.abspath(__file__))
AGENT = "field-fetch"           # a plain client name: no address, no account
JOBS_MOST = 8
MARK = ".field-ok"
ARCHES = {"x86_64": "x86_64", "amd64": "x86_64", "aarch64": "aarch64", "arm64": "aarch64"}

# The hello of every source language: written into run/hello/ by `modes`.
HELLO = {
    "lua": ("hello.lua", 'print("hello")\n'),
    "javascript": ("hello.js", 'console.log("hello");\n'),
    "python": ("hello.py", 'print("hello")\n'),
    "ruby": ("hello.rb", 'puts "hello"\n'),
    "php": ("hello.php", '<?php\necho "hello\\n";\n'),
    "julia": ("hello.jl", 'println("hello")\n'),
    "c": ("hello.c", '#include <stdio.h>\n\nint main(void) {\n    puts("hello");\n    return 0;\n}\n'),
    "cpp": ("hello.cpp", '#include <iostream>\n\nint main() {\n    std::cout << "hello\\n";\n    return 0;\n}\n'),
    "rust": ("hello.rs", 'fn main() {\n    println!("hello");\n}\n'),
    "go": ("hello.go", 'package main\n\nimport "fmt"\n\nfunc main() {\n\tfmt.Println("hello")\n}\n'),
    "zig": ("hello.zig", 'const std = @import("std");\n\npub fn main(init: std.process.Init) !void {\n'
                         '    try std.Io.File.stdout().writeStreamingAll(init.io, "hello\\n");\n}\n'),
    "java": ("Main.java", 'public class Main {\n    public static void main(String[] args) {\n'
                          '        System.out.println("hello");\n    }\n}\n'),
    "csharp": ("Main.cs", 'System.Console.WriteLine("hello");\n'),
    "cig": ("hello.cig", 'exhale "hello"\n'),
    "cigar": ("hello.cigar", 'exhale "hello"\n'),
}


class Refuse(Exception):
    """Something is not as versions.toml says: stop, and say what."""


def say(*words):
    print(*words, flush=True)


def machine_arch():
    arch = ARCHES.get(platform.machine().lower())
    if arch is None or platform.system() != "Linux":
        raise Refuse(f"the field is pinned for x86-64 and aarch64 Linux, not {platform.system()} {platform.machine()}")
    return arch


class Field:
    def __init__(self, root, versions, ours=None, ours_toml=None):
        self.root = os.path.abspath(root)
        self.arch = machine_arch()
        with open(versions, "rb") as f:
            doc = tomllib.load(f)
        self.looked_up = doc.pop("looked_up", None)
        self.tables = {k: v for k, v in doc.items() if isinstance(v, dict)}
        self.ours = os.path.abspath(ours) if ours else None
        if ours_toml and os.path.exists(ours_toml):     # cig's own sides: never fetched, taken from --ours
            with open(ours_toml, "rb") as f:
                for name, table in tomllib.load(f).items():
                    if name in self.tables:
                        raise Refuse(f"`{name}` is in versions.toml and in ours.toml")
                    self.tables[name] = table
        for sub in ("get", "lang", "src", "bin", "run"):
            os.makedirs(os.path.join(self.root, sub), exist_ok=True)
        self.tmp = os.path.join(self.root, "run", "tmp")
        os.makedirs(self.tmp, exist_ok=True)
        self.asked = {}         # a machine's compiler is asked for its version once

    # ---- what a table says ---------------------------------------------------

    def names(self, asked):
        if not asked:
            return list(self.tables)
        for name in asked:
            if name not in self.tables:
                raise Refuse(f"no language `{name}` in versions.toml (there are: {', '.join(self.tables)})")
        return list(asked)

    def owner(self, name):
        """The table whose install this one runs from (`uses`), else itself."""
        seen = [name]
        while "uses" in self.tables[name]:
            name = self.tables[name]["uses"]
            if name in seen or name not in self.tables:
                raise Refuse(f"`uses` of {seen[0]} leads nowhere ({name})")
            seen.append(name)
        return name

    def version(self, name):
        t = self.tables[self.owner(name)]
        if "ours" in t:
            key = (name, "ours")
            if key not in self.asked:
                self.asked[key] = None
                if self.left_out(name) is None:
                    places = self.places(name)
                    code, out, _ = start([fill(w, places) for w in t["version_of"]],
                                         self.child_env(name, places), places["home"], 60)
                    if code == 0 and out.strip():
                        self.asked[key] = out.strip().splitlines()[0].split()[-1] + self.commit(name)
            return self.asked[key]
        if "system" in t:
            key = tuple(t["system"])
            if key not in self.asked:
                self.asked[key] = None
                if shutil.which(key[0]) is not None:
                    got = subprocess.run(key, capture_output=True, text=True, timeout=30)
                    if got.returncode == 0 and got.stdout.strip():
                        self.asked[key] = got.stdout.strip().splitlines()[0]
            return self.asked[key]
        return t["version"]

    def commit(self, name):
        """`+` and the commit one of cig's own sides was built from, where the folder says it: a file
        `commits`, a line a side, `cig 40 hex digits`. Between two releases the version alone is no name."""
        try:
            with open(os.path.join(self.ours, "commits"), encoding="utf-8") as f:
                said = dict(line.split() for line in f if line.strip())
        except FileNotFoundError:
            return ""
        return f"+{said[name][:7]}" if name in said else ""

    def prefix(self, name):
        own = self.owner(name)
        t = self.tables[own]
        if "ours" in t:
            return self.ours
        if "system" in t:
            exe = shutil.which(t["system"][0])
            return os.path.dirname(os.path.dirname(exe)) if exe else None
        return os.path.join(self.root, "lang", f"{own}-{t['version']}")

    def get(self, name):
        """The release file of this machine's architecture, or None."""
        gets = self.tables[self.owner(name)].get("get", {})
        return gets.get(self.arch) or gets.get("any")

    def archive(self, name):
        g = self.get(name)
        return os.path.join(self.root, "get", g["sha256"], g["url"].rsplit("/", 1)[1].replace("%2B", "+"))

    def aux(self, name, url):
        own = self.owner(name)
        folder = os.path.join(self.root, "get", "aux", f"{own}-{self.tables[own]['version']}")
        return os.path.join(folder, url.rsplit("/", 1)[1].replace("%2B", "+"))

    def installed(self, name):
        own = self.owner(name)
        if "ours" in self.tables[own]:
            return self.left_out(own) is None
        if "system" in self.tables[own]:
            return self.version(own) is not None
        return os.path.exists(os.path.join(self.prefix(own), MARK))

    def unmet(self, name):
        """What this machine lacks for the build of `name`: a list of words."""
        t = self.tables[self.owner(name)]
        lacking = []
        for need in t.get("build", {}).get("needs", []):
            kind, _, what = need.partition(":")
            if not what:
                if shutil.which(need) is None:
                    lacking.append(f"`{need}` is not on PATH")
            elif kind == "header":
                if not has_header(what):
                    lacking.append(f"the header <{what}> is not on the machine")
            elif kind == "field":
                if what not in self.tables:
                    lacking.append(f"`{what}` is not in versions.toml")
                elif not self.installed(what):
                    why = self.left_out(what)
                    lacking.append(f"the field's `{what}` is not installed" + (f" ({why})" if why else f" (run `field.py build {what}` first)"))
            else:
                lacking.append(f"a need this file does not know: {need}")
        return lacking

    def left_out(self, name):
        """Why this language can't be had on this machine, or None."""
        own = self.owner(name)
        t = self.tables[own]
        if "ours" in t:
            if self.ours is None:
                return "cig's own sides need `--ours DIR` (CIG_FIELD_OURS), the folder that holds " + ", ".join(t["ours"])
            lacking = [leaf for leaf in t["ours"] if not os.access(os.path.join(self.ours, leaf), os.X_OK)]
            return f"`--ours` has no {', '.join(lacking)}" if lacking else None
        if "system" in t:
            if self.version(own) is None:
                return f"`{t['system'][0]}` is not on this machine, and the field installs nothing as root"
            return None
        if self.get(own) is None:
            return f"no release of {t.get('name', own)} {t['version']} for {self.arch} Linux in versions.toml"
        if self.installed(own):
            return None
        lacking = self.unmet(own)
        return "; ".join(lacking) if lacking else None

    def places(self, name, mode=None, program=None, suite=None, alone=None):
        """What the {words} of a command stand for, for one side and one program. `alone`: the one program that a
        build of a harness of many holds."""
        side = f"{name}-{mode}" if mode else name
        places = {"prefix": self.prefix(name) or "", "jobs": str(jobs()), "arch": self.arch, "ours": self.ours or ""}
        # What tells GCC and clang to write for this very processor: each names it its own way on ARM.
        places["native"] = "-mcpu=native" if self.arch == "aarch64" else "-march=native"
        places["home"] = os.path.join(self.root, "run", "home", side)
        if program:
            stem = os.path.splitext(os.path.basename(program))[0]
            places["program"] = program
            places["exe"] = os.path.join(self.root, "bin", *([suite] if suite else []), stem, *([alone] if alone else []), side)
        for other in self.tables:
            places[f"prefix:{other}"] = self.prefix(other) or ""
        return places

    def child_env(self, name, places, extra=None, path=()):
        """The environment of everything the field starts: a home of its own, no /tmp."""
        env = {
            "PATH": os.pathsep.join([*path, os.environ.get("PATH", "/usr/bin:/bin")]),
            "HOME": places["home"],
            "TMPDIR": self.tmp,
            "LANG": "C.UTF-8",
            "LC_ALL": "C.UTF-8",
        }
        for table in (self.tables[self.owner(name)].get("env", {}), self.tables[name].get("env", {}), extra or {}):
            for key, value in table.items():
                env[key] = fill(value, places)
        self.home(name, places)
        return env

    def typed(self, name, mode):
        """What starts a side, in the words of its tables, its places still in braces: the board prints it."""
        env = {}
        for table in (self.tables[self.owner(name)], self.tables[name], mode):
            env.update(table.get("env", {}))
        return {"build": mode.get("build"), "run": mode["run"], "env": env}

    def home(self, name, places, fresh=False):
        """The side's home: private, with the files its table asks for (`files`). `fresh` empties it first:
        a home that has never seen a program."""
        home = places["home"]
        if fresh:
            shutil.rmtree(home, ignore_errors=True)
        if not os.path.isdir(home):
            os.makedirs(home, mode=0o700)
            for path, text in self.tables[name].get("files", {}).items():
                path = fill(path, places)
                os.makedirs(os.path.dirname(path), exist_ok=True)
                with open(path, "w", encoding="utf-8") as f:
                    f.write(text)
        return home


def jobs():
    return max(1, min(JOBS_MOST, os.cpu_count() or 1))


def fill(text, places):
    for key, value in places.items():
        text = text.replace("{" + key + "}", value)
    return text


def has_header(name):
    cc = shutil.which("cc") or shutil.which("gcc")
    if cc is None:
        return False
    got = subprocess.run([cc, "-E", "-x", "c", "-"], input=f"#include <{name}>\n", capture_output=True, text=True)
    return got.returncode == 0


# ---- fetch -------------------------------------------------------------------

def sum_of(path, algo="sha256"):
    h = hashlib.new(algo)
    with open(path, "rb") as f:
        while chunk := f.read(1 << 20):
            h.update(chunk)
    return h.hexdigest()


def download(url, dest, sha256=None, tries=6):
    """Fetch `url` to `dest`, resuming a part left behind. With a sha256 the
    file only takes its name once the sum is right."""
    if os.path.exists(dest):
        return False
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    part = dest + ".part"
    last = None
    for attempt in range(tries):
        have = os.path.getsize(part) if os.path.exists(part) else 0
        headers = {"User-Agent": AGENT}
        if have:
            headers["Range"] = f"bytes={have}-"
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=60) as reply:
                resumed = have and reply.status == 206
                with open(part, "ab" if resumed else "wb") as out:
                    while chunk := reply.read(1 << 20):
                        out.write(chunk)
            last = None
            break
        except urllib.error.HTTPError as e:
            if e.code == 416 and have:      # the part is already the whole file
                last = None
                break
            last = e
            if e.code in (401, 403, 404, 410):
                break
        except (urllib.error.URLError, OSError, ValueError) as e:
            last = e
        time.sleep(min(30, 2 ** attempt))
    if last is not None:
        raise Refuse(f"could not fetch {url}: {last}")
    if sha256 is not None:
        got = sum_of(part)
        if got != sha256:
            os.replace(part, dest + ".bad")
            raise Refuse(f"{url}\n  sha256 is {got}\n  versions.toml says {sha256}\n  kept as {dest}.bad, not used")
    os.replace(part, dest)
    return True


def aux_urls(field, name):
    """The small files a signature check needs: sums, signature, key."""
    v = field.tables[field.owner(name)].get("verify", {})
    g = field.get(name)
    urls = {}
    for key in ("sums", "sig", "key", "bundle"):
        if v.get(key, "").startswith(("https://", "{url}")):      # a minisign key is written out, not fetched
            urls[key] = v[key].replace("{url}", g["url"])
    return urls


def fetch(field, name):
    own = field.owner(name)
    t = field.tables[own]
    if "ours" in t:
        say(f"{name}: cig's own, from --ours, nothing to fetch")
        return
    if "system" in t:
        say(f"{name}: the machine's own {t['system'][0]}, nothing to fetch")
        return
    g = field.get(own)
    if g is None:
        raise Refuse(field.left_out(own))
    dest = field.archive(own)
    new = download(g["url"], dest, g["sha256"])
    say(f"{name}: {'fetched' if new else 'have'} {os.path.basename(dest)} ({os.path.getsize(dest):,} bytes)")
    for key, url in aux_urls(field, own).items():
        download(url, field.aux(own, url))


# ---- verify ------------------------------------------------------------------

def run_quiet(cmd, env=None, data=None):
    return subprocess.run(cmd, env=env, input=data, capture_output=True, timeout=600)


def gpg_check(field, keyfile, fingerprint, sig, data=None, out=None):
    """A good signature by the pinned key. `fingerprint` is the primary key's;
    a signature by one of its subkeys counts. Returns what gpg said."""
    gpg = shutil.which("gpg")
    if gpg is None:
        raise Refuse("the signature needs `gpg`, which is not on PATH")
    want = fingerprint.replace(" ", "").upper()
    home = tempfile.mkdtemp(prefix="gnupg-", dir=field.tmp)
    try:
        os.chmod(home, 0o700)
        env = dict(os.environ, GNUPGHOME=home)
        shown = run_quiet([gpg, "--batch", "--with-colons", "--show-keys", keyfile], env)
        primaries, after_pub = [], False
        for line in shown.stdout.decode(errors="replace").splitlines():
            rec = line.split(":")
            if rec[0] == "pub":
                after_pub = True
            elif rec[0] == "fpr" and after_pub:
                primaries.append(rec[9])
                after_pub = False
            elif rec[0] in ("sub", "sec", "ssb"):
                after_pub = False
        if want not in primaries:
            raise Refuse(f"the key file {os.path.basename(keyfile)} does not hold the key {want} that versions.toml names")
        got = run_quiet([gpg, "--batch", "--quiet", "--import", keyfile], env)
        if got.returncode != 0:
            raise Refuse(f"gpg could not read {keyfile}: {got.stderr.decode(errors='replace').strip()}")
        cmd = [gpg, "--batch", "--status-fd", "1"]
        if out is not None:       # a signed list of sums: the text that was signed goes to `out`
            cmd += ["--yes", "--output", out, "--decrypt", sig]
        else:
            cmd += ["--verify", sig, data]
        got = run_quiet(cmd, env)
        status = [l.split() for l in got.stdout.decode(errors="replace").splitlines() if l.startswith("[GNUPG:]")]
        good = any(l[1] == "GOODSIG" for l in status if len(l) > 1)
        valid = [l for l in status if len(l) > 2 and l[1] == "VALIDSIG"]
        if not good or not valid:
            words = " ".join(l[1] for l in status if len(l) > 1) or got.stderr.decode(errors="replace").strip()
            raise Refuse(f"no good signature on {os.path.basename(sig)} (gpg: {words})")
        if valid[0][-1].upper() != want:
            raise Refuse(f"{os.path.basename(sig)} is signed by {valid[0][-1]}, not by the key {want} that versions.toml names")
        return f"GPG signature good, key {want}"
    finally:
        shutil.rmtree(home, ignore_errors=True)


def ed25519_ok(field, key32, message, signature):
    """Ed25519 by the machine's openssl (python has none in its library)."""
    openssl = shutil.which("openssl")
    if openssl is None:
        raise Refuse("a minisign signature needs `minisign` or `openssl`, and neither is on PATH")
    work = tempfile.mkdtemp(prefix="ed-", dir=field.tmp)
    try:
        der = bytes.fromhex("302a300506032b6570032100") + key32
        pem = b"-----BEGIN PUBLIC KEY-----\n" + base64.encodebytes(der) + b"-----END PUBLIC KEY-----\n"
        for leaf, blob in (("pub.pem", pem), ("msg", message), ("sig", signature)):
            with open(os.path.join(work, leaf), "wb") as f:
                f.write(blob)
        got = run_quiet([openssl, "pkeyutl", "-verify", "-pubin", "-inkey", os.path.join(work, "pub.pem"),
                         "-rawin", "-in", os.path.join(work, "msg"), "-sigfile", os.path.join(work, "sig")])
        return got.returncode == 0
    finally:
        shutil.rmtree(work, ignore_errors=True)


def minisign_check(field, pubkey, sigfile, path):
    """minisign's format, checked here: https://jedisct1.github.io/minisign/#signature-format"""
    key = base64.b64decode(pubkey)
    if len(key) != 42 or key[:2] != b"Ed":
        raise Refuse("the minisign key in versions.toml is not a minisign public key")
    with open(sigfile, encoding="utf-8") as f:
        lines = f.read().splitlines()
    if len(lines) < 4 or not lines[2].startswith("trusted comment: "):
        raise Refuse(f"{os.path.basename(sigfile)} is not a minisign signature")
    sig = base64.b64decode(lines[1])
    comment = lines[2][len("trusted comment: "):]
    overall = base64.b64decode(lines[3])
    if len(sig) != 74 or sig[2:10] != key[2:10]:
        raise Refuse(f"{os.path.basename(sigfile)} is not signed by the key that versions.toml names")
    if sig[:2] == b"ED":
        h = hashlib.blake2b(digest_size=64)
        with open(path, "rb") as f:
            while chunk := f.read(1 << 20):
                h.update(chunk)
        message = h.digest()
    elif sig[:2] == b"Ed":
        with open(path, "rb") as f:
            message = f.read()
    else:
        raise Refuse(f"{os.path.basename(sigfile)}: a signature kind this file does not know")
    if not ed25519_ok(field, key[10:], message, sig[10:]):
        raise Refuse(f"the minisign signature of {os.path.basename(path)} is wrong")
    if not ed25519_ok(field, key[10:], sig[10:] + comment.encode(), overall):
        raise Refuse(f"the minisign signature's own comment is not signed ({os.path.basename(sigfile)})")
    named = [w[5:] for w in comment.split("\t") if w.startswith("file:")]
    if named and named[0] != os.path.basename(path):
        raise Refuse(f"the minisign signature is for {named[0]}, not {os.path.basename(path)}")
    return f"minisign signature good, key {pubkey}"


def cosign_of(field):
    if "cosign" in field.tables and field.installed("cosign"):
        return os.path.join(field.prefix("cosign"), "bin", "cosign")
    return shutil.which("cosign")


def cosign_check(field, v, bundle, path, sha256):
    """A sigstore bundle, by cosign: who signed is an identity and its issuer, not a key.
    `sha256` is the file's sum as this run has just taken it."""
    cosign = cosign_of(field)
    if cosign is None:
        raise Refuse("a sigstore signature needs cosign: run `field.py build cosign` first (it is pinned in versions.toml)")
    places = field.places("cosign")
    env = dict(os.environ, HOME=places["home"], TUF_ROOT=os.path.join(places["home"], "tuf"), TMPDIR=field.tmp)
    os.makedirs(places["home"], exist_ok=True)
    one = bundle
    work = None
    if v["kind"] == "attestation":      # GitHub's .jsonl: a bundle a line
        work = tempfile.mkdtemp(prefix="att-", dir=field.tmp)
        one = os.path.join(work, "bundle.json")
        with open(bundle, encoding="utf-8") as f, open(one, "w", encoding="utf-8") as o:
            o.write(f.readline())
        # by the sum, not the file: cosign reads no attested file over 128 MB
        cmd = [cosign, "verify-blob-attestation", "--bundle", one, "--type", v.get("type", "slsaprovenance1"),
               "--digest", sha256, "--digestAlg", "sha256"]
        what = []
    else:
        cmd = [cosign, "verify-blob", "--bundle", one]
        what = [path]
    cmd += ["--certificate-identity", v["identity"], "--certificate-oidc-issuer", v["issuer"], *what]
    try:
        got = run_quiet(cmd, env)
    finally:
        if work:
            shutil.rmtree(work, ignore_errors=True)
    if got.returncode != 0:
        raise Refuse(f"cosign does not accept {os.path.basename(bundle)}: {got.stderr.decode(errors='replace').strip()[-600:]}")
    return f"sigstore signature good, by {v['identity']} ({v['issuer']})"


def verify(field, name, quiet=False):
    """The sum, then the signature. Returns the words for the table; raises Refuse."""
    own = field.owner(name)
    t = field.tables[own]
    if "ours" in t or "system" in t:
        what = "cig's own, from --ours:" if "ours" in t else f"the machine's own {t['system'][0]}"
        words = f"{what} {field.version(own) or '(absent)'}, nothing fetched"
        if not quiet:
            say(f"{name}: {words}")
        return words
    g = field.get(own)
    if g is None:
        raise Refuse(field.left_out(own))
    path = field.archive(own)
    if not os.path.exists(path):
        mark = os.path.join(field.prefix(own), MARK)
        if os.path.exists(mark):        # installed, and its archive dropped since (`clean --archives`)
            with open(mark, encoding="utf-8") as f:
                was = json.load(f)
            if was.get("sha256") == g["sha256"]:
                words = f"the archive is no longer kept; it was checked when this was installed ({was.get('built')}): {was.get('checked')}"
                if not quiet:
                    say(f"{name}: {words}")
                return words
        raise Refuse(f"{own} is not fetched yet: run `field.py fetch {own}`")
    got = sum_of(path)
    if got != g["sha256"]:
        raise Refuse(f"{path}\n  sha256 is {got}\n  versions.toml says {g['sha256']}")
    words = ["sha256 right"]
    if "sha512" in g:
        got = sum_of(path, "sha512")
        if got != g["sha512"]:
            raise Refuse(f"{path}\n  sha512 is {got}\n  versions.toml says {g['sha512']}")
        words.append("sha512 right")
    v = t.get("verify", {"kind": "none"})
    urls = aux_urls(field, own)
    files = {key: field.aux(own, url) for key, url in urls.items()}
    for key, f in files.items():
        if not os.path.exists(f):
            raise Refuse(f"{own}: {os.path.basename(f)} is not fetched yet: run `field.py fetch {own}`")
    kind = v["kind"]
    if kind == "none":
        words.append("not signed by the project")
    elif kind == "gpg":
        words.append(gpg_check(field, files["key"], v["fingerprint"], files["sig"], path))
    elif kind == "gpg-sums":
        # the project signs a list of sums: the list is checked, then our line in it
        if "sums" in files:
            words.append(gpg_check(field, files["key"], v["fingerprint"], files["sig"], files["sums"]))
            with open(files["sums"], encoding="utf-8") as f:
                listed = f.read()
        else:
            out = os.path.join(field.tmp, f"signed-sums-{own}.txt")
            words.append(gpg_check(field, files["key"], v["fingerprint"], files["sig"], out=out))
            with open(out, encoding="utf-8") as f:
                listed = f.read()
            os.remove(out)
        leaf = os.path.basename(path)
        if not any(l.split() == [g["sha256"], leaf] or l.split() == [g["sha256"], "*" + leaf] for l in listed.splitlines()):
            raise Refuse(f"the signed list of sums has no line `{g['sha256']}  {leaf}`")
        words.append("our sum is in the signed list")
    elif kind == "minisign":
        words.append(minisign_check(field, v["key"], files["sig"], path))
    elif kind in ("sigstore", "attestation"):
        words.append(cosign_check(field, v, files["bundle"], path, g["sha256"]))
    else:
        raise Refuse(f"{own}: a kind of signature this file does not know: {kind}")
    if not quiet:
        say(f"{name}: " + "; ".join(words))
    return "; ".join(words)


# ---- build -------------------------------------------------------------------

def unpack(archive, into, strip=1, only=()):
    os.makedirs(into, exist_ok=True)
    if archive.endswith(".zip"):
        with zipfile.ZipFile(archive) as z:
            for info in z.infolist():
                parts = info.filename.split("/")[strip:]
                if not parts or not parts[-1] or ".." in parts or info.filename.startswith("/"):
                    continue
                dest = os.path.join(into, *parts)
                os.makedirs(os.path.dirname(dest), exist_ok=True)
                with z.open(info) as src, open(dest, "wb") as out:
                    shutil.copyfileobj(src, out)
                mode = (info.external_attr >> 16) & 0o777
                if mode:
                    os.chmod(dest, mode)
        return
    cmd = ["tar", "-xf", archive, "-C", into, f"--strip-components={strip}", "--no-same-owner"]
    if archive.endswith(".zst"):        # LLVM packs with a window larger than zstd reads by default
        cmd += ["--use-compress-program", "zstd -d --long=31"]
    if only:
        cmd += ["--wildcards", *only]
    got = subprocess.run(cmd, capture_output=True, text=True)
    if got.returncode != 0:
        raise Refuse(f"tar could not unpack {os.path.basename(archive)}: {got.stderr.strip()[-400:]}")


def build(field, name, force=False, keep=False):
    own = field.owner(name)
    t = field.tables[own]
    if "ours" in t or "system" in t:
        why = field.left_out(own)
        what = "cig's own, from --ours:" if "ours" in t else f"the machine's own {t['system'][0]}"
        say(f"{name}: " + (f"LEFT OUT: {why}" if why else f"{what} {field.version(own)}"))
        return why is None
    prefix = field.prefix(own)
    if field.installed(own) and not force:
        say(f"{name}: {t['version']} is installed ({prefix})")
        return True
    why = field.left_out(own)
    if why:
        say(f"{name}: LEFT OUT: {why}")
        return False
    fetch(field, own)
    how = verify(field, own)            # nothing below runs unless this passed
    b = t.get("build", {})
    places = field.places(own)
    places["home"] = os.path.join(field.root, "run", "home", f"build-{own}")
    work = os.path.join(field.root, "run", "build", f"{own}-{t['version']}")
    log_path = os.path.join(field.root, "run", "log", f"{own}-{t['version']}.build.log")
    os.makedirs(os.path.dirname(log_path), exist_ok=True)
    old = prefix + ".old"
    shutil.rmtree(old, ignore_errors=True)
    if os.path.exists(prefix):          # a forced rebuild keeps the good install until the new one is checked
        if os.path.exists(os.path.join(prefix, MARK)):
            os.replace(prefix, old)
        else:
            shutil.rmtree(prefix)
    shutil.rmtree(work, ignore_errors=True)
    started = time.monotonic()
    archive = field.archive(own)
    u = t.get("unpack", {})
    try:
        with open(log_path, "w", encoding="utf-8") as log:
            if "as" in u:               # the release is one file, not an archive
                dest = os.path.join(prefix, u["as"])
                os.makedirs(os.path.dirname(dest), exist_ok=True)
                shutil.copyfile(archive, dest)
                os.chmod(dest, 0o755)
            elif "steps" not in b:      # the release runs as it comes
                unpack(archive, prefix, u.get("strip", 1), u.get("only", ()))
            else:
                unpack(archive, work, u.get("strip", 1), u.get("only", ()))
                os.makedirs(prefix, exist_ok=True)
                path = [fill(p, places) for p in b.get("path", [])]
                env = field.child_env(own, places, b.get("env"), path)
                for step in b["steps"]:
                    line = fill(step, places)
                    log.write(f"\n$ {line}\n")
                    log.flush()
                    say(f"{name}: $ {line}")
                    got = subprocess.run(["nice", "-n", "10", "sh", "-c", line], cwd=work, env=env,
                                         stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
                    if got.returncode != 0:
                        raise Refuse(f"step failed with status {got.returncode}: {line}")
        for must in t.get("has", []):
            if not os.path.exists(os.path.join(prefix, must)):
                raise Refuse(f"the install has no {must}")
    except (Refuse, OSError) as e:
        shutil.rmtree(prefix, ignore_errors=True)
        if os.path.exists(old):
            os.replace(old, prefix)
        say(f"{name}: BUILD FAILED: {e}")
        if os.path.exists(log_path):
            with open(log_path, encoding="utf-8", errors="replace") as log:
                tail = log.read().splitlines()[-25:]
            say(f"  the log's end ({log_path}):")
            for line in tail:
                say("  | " + line)
        say(f"  the build folder is kept for a look: {work}" if os.path.exists(work) else "")
        return False
    minutes = (time.monotonic() - started) / 60
    with open(os.path.join(prefix, MARK), "w", encoding="utf-8") as f:
        json.dump({"language": own, "version": t["version"], "sha256": field.get(own)["sha256"], "checked": how,
                   "arch": field.arch, "build_minutes": round(minutes, 1),
                   "built": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")}, f, indent=1)
    shutil.rmtree(old, ignore_errors=True)
    if not keep:
        shutil.rmtree(work, ignore_errors=True)
    shutil.rmtree(places["home"], ignore_errors=True)
    say(f"{name}: installed {t['version']} into {prefix}")
    return True


# ---- modes -------------------------------------------------------------------

def mode_commands(field, name, mode, program, args=()):
    """The build command (or None), the run command, the environment and the places
    of one side for one program. `args` go where the mode writes {args}, else at the end."""
    places = field.places(name, mode["name"], program)
    cmd_build = [fill(w, places) for w in mode["build"] if w != "{only}"] if "build" in mode else None
    cmd_run = []
    for word in mode["run"]:
        cmd_run += list(args) if word == "{args}" else [fill(word, places)]
    if "{args}" not in mode["run"]:
        cmd_run += list(args)
    env = field.child_env(name, places, mode.get("env"))
    return cmd_build, cmd_run, env, places


def under():
    """A launcher every program is started under (CIG_FIELD_UNDER), e.g. a memory ceiling."""
    return shlex.split(os.environ.get("CIG_FIELD_UNDER", ""))


def start(cmd, env, cwd, seconds):
    launcher = under()
    if launcher:        # the launcher keeps this session's environment; the program gets only its own
        cmd = [*launcher, "env", "-i", *[f"{k}={v}" for k, v in env.items()], *cmd]
        env = None
    try:
        got = subprocess.run(cmd, env=env, cwd=cwd, stdin=subprocess.DEVNULL,
                             capture_output=True, timeout=seconds)
        return got.returncode, got.stdout.decode(errors="replace"), got.stderr.decode(errors="replace")
    except subprocess.TimeoutExpired:
        return None, "", f"no end after {seconds} s"
    except OSError as e:
        return None, "", str(e)


def modes(field, names, run=True, as_json=False):
    rows, bad = [], 0
    for name in names:
        t = field.tables[name]
        if "mode" not in t:
            continue
        why = field.left_out(name)
        if why is None and not field.installed(name):
            why = f"not installed yet: run `field.py build {field.owner(name)}`"
        source = t.get("source", name)
        for mode in t["mode"]:
            row = {"language": name, "name": t.get("name", name), "tier": t.get("tier"), "source": source,
                   "version": field.version(name), "mode": mode["name"], "fastest": bool(mode.get("fastest")),
                   "doc": mode.get("doc"), "hello": "left out" if why else "not run", "why": why}
            rows.append(row)
            if why:
                continue
            leaf, text = HELLO[source]
            folder = os.path.join(field.root, "run", "hello", source)
            os.makedirs(folder, exist_ok=True)
            program = os.path.join(folder, leaf)
            with open(program, "w", encoding="utf-8") as f:
                f.write(text)
            cmd_build, cmd_run, env, places = mode_commands(field, name, mode, program)
            row["build"], row["run"] = cmd_build, cmd_run
            row["env"] = {k: v for k, v in env.items() if k not in ("PATH", "LANG", "LC_ALL")}
            if not run:
                continue
            os.makedirs(os.path.dirname(places["exe"]), exist_ok=True)
            if cmd_build:
                code, out, err = start(cmd_build, env, places["home"], 600)
                if code != 0:
                    row["hello"], row["why"] = "FAILED", f"build: status {code}: {(err or out).strip()[-500:]}"
                    bad += 1
                    continue
            code, out, err = start(cmd_run, env, places["home"], 120)
            if code == 0 and out == "hello\n":
                row["hello"] = "ok"
            else:
                row["hello"], row["why"] = "FAILED", f"status {code}, printed {out[-200:]!r} {err.strip()[-400:]}"
                bad += 1
    if as_json:
        json.dump(rows, sys.stdout, indent=1)
        say()
    else:
        for row in rows:
            star = " (fastest by its documents)" if row["fastest"] else ""
            say(f"{row['language']} {row['version'] or '?'} [{row['tier']}] {row['mode']}{star}: {row['hello']}")
            if row.get("build"):
                say("    build: " + shlex.join(row["build"]))
            if row.get("run"):
                say("    run:   " + shlex.join(row["run"]))
            if row.get("why"):
                say("    why:   " + row["why"])
            if row.get("doc"):
                say("    doc:   " + row["doc"])
    if run:
        with open(os.path.join(field.root, "run", "modes.json"), "w", encoding="utf-8") as f:
            json.dump(rows, f, indent=1)
    out_names = sorted({r["language"] for r in rows if r["hello"] == "left out"})
    if out_names and not as_json:
        say("left out: " + ", ".join(out_names))
    return bad == 0


# ---- sizes and list ----------------------------------------------------------

def weigh(folder):
    """Bytes on disk and files of a tree; a file linked twice counts once."""
    seen, total, files = set(), 0, 0
    for base, dirs, leaves in os.walk(folder):
        for leaf in [*dirs, *leaves]:
            st = os.lstat(os.path.join(base, leaf))
            if (st.st_dev, st.st_ino) in seen:
                continue
            seen.add((st.st_dev, st.st_ino))
            total += st.st_blocks * 512
            files += not stat.S_ISDIR(st.st_mode)
    return total, files


def sizes(field, names, as_json=False):
    rows = []
    for name in names:
        t = field.tables[name]
        if "uses" in t or "system" in t or "ours" in t or not field.installed(name):
            continue
        prefix = field.prefix(name)
        total, files = weigh(prefix)
        row = {"language": name, "version": t["version"], "install_bytes": total, "files": files,
               "download_bytes": os.path.getsize(field.archive(name)) if os.path.exists(field.archive(name)) else None}
        if "runtime" in t:       # the files a program needs to run, where they can be named
            core = 0
            for leaf in t["runtime"]:
                p = os.path.realpath(os.path.join(prefix, leaf))
                core += weigh(p)[0] if os.path.isdir(p) else os.lstat(p).st_blocks * 512
            row["runtime_bytes"] = core
        rows.append(row)
    if as_json:
        json.dump(rows, sys.stdout, indent=1)
        say()
        return True
    say(f"{'language':14} {'version':12} {'installed MB':>12} {'runtime MB':>11} {'download MB':>12} {'files':>7}")
    for r in rows:
        rt = f"{r['runtime_bytes'] / 1e6:11.1f}" if "runtime_bytes" in r else f"{'':>11}"
        dl = f"{r['download_bytes'] / 1e6:12.1f}" if r["download_bytes"] else f"{'':>12}"
        say(f"{r['language']:14} {r['version']:12} {r['install_bytes'] / 1e6:12.1f} {rt} {dl} {r['files']:7}")
    say(f"{'all':14} {'':12} {sum(r['install_bytes'] for r in rows) / 1e6:12.1f}")
    return True


def clean(field, names, archives=False):
    """Remove what a build or a run left behind; with `archives`, also the archives of the
    named languages that are installed (they can be fetched again by their sha256)."""
    freed = 0
    for leaf in ("build", "home", "tmp"):
        folder = os.path.join(field.root, "run", leaf)
        if os.path.isdir(folder):
            freed += weigh(folder)[0]
            shutil.rmtree(folder, ignore_errors=True)
    os.makedirs(field.tmp, exist_ok=True)
    if archives:
        for name in names:
            own = field.owner(name)
            if "system" in field.tables[own] or "ours" in field.tables[own] or field.get(own) is None:
                continue
            folder = os.path.dirname(field.archive(own))
            if not os.path.isdir(folder):
                continue
            if not field.installed(own):
                say(f"{name}: not installed, so its archive stays")
                continue
            freed += weigh(folder)[0]
            shutil.rmtree(folder)
            say(f"{name}: archive removed ({os.path.basename(field.archive(own))})")
    say(f"clean: {freed / 1e6:.0f} MB freed")
    return True


def listing(field, names):
    for name in names:
        t = field.tables[name]
        own = field.owner(name)
        why = field.left_out(name)
        if why:
            state = "LEFT OUT: " + why
        elif field.installed(name):
            state = "installed"
        elif "system" not in field.tables[own] and "ours" not in field.tables[own] and os.path.exists(field.archive(own)):
            state = "fetched"
        else:
            state = "not fetched"
        via = f" (by {own})" if own != name else ""
        say(f"{name:14} {t.get('tier', ''):10} {field.version(name) or '?':14} {state}{via}")
    return True


# ---- suites ------------------------------------------------------------------

KINDS = ("same-code", "best-each", "startup", "whole")
WHOLE = ("startup", "whole")            # judged on whole runs, the first and the second: no rounds inside a process


class Suite:
    """One suite.toml, with the programs and sides that further folders (--programs) add to it.
    A program's `where` holds, by source language, (kind, path, folder): "ours" lies in the folder
    it was named in, "fetched" in the suite's fetched source."""

    def __init__(self, folder):
        self.name, self.kind, self.source, self.folder, self.seen = None, None, None, folder, None
        self.made = None
        self.programs, self.sides = {}, {}
        self.add(folder, extra=False)

    def add(self, folder, extra):
        path = os.path.join(folder, "suite.toml")
        try:
            with open(path, "rb") as f:
                doc = tomllib.load(f)
        except (OSError, tomllib.TOMLDecodeError) as e:
            raise Refuse(f"{path}: {e}")
        if self.name is None:
            self.name, self.kind, self.source = doc["name"], doc.get("kind", "same-code"), doc.get("source")
            self.seen = doc.get("seen")         # why none of its programs can be held out (SPEC.md B7)
            self.made = doc.get("made")         # the script that makes the files its programs read (SPEC.md A2)
            if self.kind not in KINDS:
                raise Refuse(f"{path}: `{self.kind}` is no kind of suite (there are: {', '.join(KINDS)})")
        elif doc.get("source") and self.source and doc["source"] != self.source:
            raise Refuse(f"{path} names another source than the suite `{self.name}` it joins")
        for source, side in doc.get("side", {}).items():
            self.sides.setdefault(source, dict(side, folder=folder))
        for prog in doc.get("program", []):
            mine = self.programs.get(prog["name"])
            if mine is None:
                mine = self.programs[prog["name"]] = {k: v for k, v in prog.items() if k != "where"}
                mine.update(where={}, extra=extra)
            for source, place in prog.get("where", {}).items():
                kind, _, rel = place.partition(":")
                if kind not in ("ours", "fetched") or not rel:
                    raise Refuse(f"{path}: `{place}` is neither ours:PATH nor fetched:PATH")
                mine["where"].setdefault(source, (kind, rel, folder))

    def expect(self, prog, size, files=None):
        """The whole standard output of a right run. A program whose output is the job has it in a file, among
        those that were made for the session (`files`)."""
        p = self.programs[prog]
        if "expect_file" in p:
            with open(os.path.join(files, "expect", p["expect_file"]), encoding="utf-8", newline="") as f:
                return f.read()
        if f"expect_{size}" in p:
            return p[f"expect_{size}"]
        return p.get("expect", "{} {}: ok\n".format(*p[size][:2]))

    def src(self, field):
        return os.path.join(field.root, "src", self.name)


def load_suites(more=()):
    """Every suite of programs/, joined by the folders given as --programs."""
    suites = {}
    base = os.path.join(HERE, "programs")
    for leaf in sorted(os.listdir(base)) if os.path.isdir(base) else []:
        if os.path.exists(os.path.join(base, leaf, "suite.toml")):
            suite = Suite(os.path.join(base, leaf))
            suites[suite.name] = suite
    for folder in more:
        folder = os.path.abspath(folder)
        if not os.path.exists(os.path.join(folder, "suite.toml")):
            raise Refuse(f"--programs {folder}: no suite.toml there")
        with open(os.path.join(folder, "suite.toml"), "rb") as f:
            name = tomllib.load(f).get("name")
        if name in suites:
            suites[name].add(folder, extra=True)
        else:
            suites[name] = Suite(folder)
            for prog in suites[name].programs.values():
                prog["extra"] = True
    return suites


def named(suites, only):
    """The programs of every suite as (suite, program), or those `only` names (`nbody` or `awfy/nbody`,
    with commas). A name that is no program's is refused: it would leave one out and say nothing."""
    every = [(s, p) for s in sorted(suites) for p in suites[s].programs]
    if not only:
        return every
    asked = [w for w in only.split(",") if w]
    for w in asked:
        if not any(w in (p, f"{s}/{p}") for s, p in every):
            raise Refuse(f"no program `{w}` (there are: {', '.join(p for _, p in every)})")
    return [(s, p) for s, p in every if p in asked or f"{s}/{p}" in asked]


def suite_source(field, suite, fetch=True):
    """The suite's fetched source, unpacked in src/<suite>/ once its archive's sum is right.
    The archive is get/<sha256>.tar.gz: GitHub's archive of the pinned commit."""
    if not suite.source:
        return None
    want, folder = suite.source["sha256"], suite.src(field)
    mark = os.path.join(folder, MARK)
    if os.path.exists(mark):
        with open(mark, encoding="utf-8") as f:
            if json.load(f).get("sha256") == want:
                return folder
    archive = os.path.join(field.root, "get", want + ".tar.gz")
    if not os.path.exists(archive):
        if not fetch:
            raise Refuse(f"the source of `{suite.name}` is not fetched yet: run `field.py fetch`")
        download(f"{suite.source['repo']}/archive/{suite.source['commit']}.tar.gz", archive, want)
    got = sum_of(archive)
    if got != want:
        raise Refuse(f"{archive}\n  sha256 is {got}\n  suite.toml of `{suite.name}` says {want}")
    shutil.rmtree(folder, ignore_errors=True)
    unpack(archive, folder)
    with open(mark, "w", encoding="utf-8") as f:
        json.dump({"suite": suite.name, "commit": suite.source["commit"], "sha256": want}, f)
    return folder


def side_commands(field, suite, prog, name, mode, size, rounds=None, at=None, source_at=None, files=None):
    """One side's commands for one program of a suite, or None where the side's language has no such
    program: {"program", "build", "run", "env", "places", "args"}. For a fetched program the suite's
    wrapper of that language is what is started (`[side.SOURCE]`), with {src} and {suite} as places."""
    table = field.tables[name]
    source = table.get("source", name)
    where = suite.programs[prog]["where"].get(source)
    if where is None:
        return None
    kind, rel, folder = where
    side = suite.sides.get(source, {})
    if kind == "ours":
        program = os.path.join(folder, rel)
    elif "wrapper" in side:
        program = os.path.join(side["folder"], side["wrapper"])
    else:
        program = os.path.join(suite.src(field), rel)
    # `args` is said by a program that isn't started as NAME SIZE: {files} is where the session's files lie.
    said = suite.programs[prog].get("args")
    args = [fill(w, {"files": files or "{files}"}) for w in said] if said else [*suite.programs[prog][size]]
    args += [str(rounds)] if rounds else []
    # A further folder's own program may have the name of one of the suite's (a harness of all its
    # programs), so what is built of it lies apart, and {suite} is the folder it lies in.
    apart = "+" if kind == "ours" and folder != suite.folder else ""
    # What is built of one program alone lies by the program's name. Its file's name won't do: a harness has all the
    # programs in one file, and C# has a folder for each with a `Main.cs` in it, so ten programs once ran as the first.
    shared = kind != "ours" or sum(p["where"].get(source) == where for p in suite.programs.values()) > 1
    alone = prog if not shared or "{only}" in mode.get("build", []) and side.get("only") else None
    places = field.places(name, mode["name"], program, suite.name + apart, alone)
    places.update(src=suite.src(field), suite=folder if kind == "ours" else side.get("folder", folder))
    env = field.child_env(name, dict(places, **(source_at or {})), {**side.get("env", {}), **mode.get("env", {})})
    words = {"stem": prog, "class": suite.programs[prog]["full"][0], "file": os.path.basename(rel)}
    cmd_build = None
    if "build" in mode:
        cmd_build, there = [], dict(places, **(source_at or {}))    # a build may be of a copy of the source (measure.py)
        for word in mode["build"]:
            cmd_build += [fill(w, words) for w in side.get("only", [])] if word == "{only}" else [fill(word, there)]
    there = dict(places, **(at or {}))      # a run may be of a copy in another place (measure.py)
    cmd_run = []
    for word in mode["run"]:
        cmd_run += args if word == "{args}" else [fill(word, there)]
    if "{args}" not in mode["run"]:
        cmd_run += args
    edited = fill(side["edit"], words) if "edit" in side else None
    return {"program": program, "build": cmd_build, "run": cmd_run, "env": env, "places": places, "args": args,
            "alone": alone is not None, "edit": edited, "comment": side.get("comment", "//")}


# ---- the hold-out set ----------------------------------------------------------

def draw_held(seed, number, names, drawn_before, held_before):
    """The names of one draw that are held out (SPEC.md B7). Only random() is used: Python keeps its
    sequence the same in every version."""
    rng = random.Random(f"{seed}:{number}")
    numbered = sorted((rng.random(), name) for name in sorted(names))
    count = (drawn_before + len(names) + 2) // 4 - held_before
    return sorted(name for _, name in numbered[:max(0, min(count, len(names)))])


def holdout(path, suites, draw=False, seed=None, spent=None):
    """Makes every draw of holdout.toml again and refuses a file that does not agree; with `spent`, a
    reason, marks what is held out as worked on; with `draw` adds a draw for the programs that are in
    none yet (and writes the file where there is none)."""
    doc = {"draw": []}
    if os.path.exists(path):
        with open(path, "rb") as f:
            doc = tomllib.load(f)
    elif not draw:
        raise Refuse(f"{path} is not there: `field.py holdout --draw --seed N` makes the first draw")
    seed = doc.get("seed", seed)
    if seed is None:
        raise Refuse("the first draw needs its seed: --seed N")
    draws, marks = doc.get("draw", []), [m["after"] for m in doc.get("spent", [])]
    if marks != sorted(set(marks)) or marks and not 1 <= marks[0] <= marks[-1] <= len(draws):
        raise Refuse(f"{path}: a set is spent once, after a draw that is there: the file was changed by hand")

    def held_when(number):
        """What was held out when draw `number` was made: nothing of a set that was spent by then."""
        last = max((after for after in marks if after < number), default=0)
        return [name for d in draws[last:number - 1] for name in d["held"]]

    drawn = []
    for at, d in enumerate(draws, 1):
        again = draw_held(seed, d["number"], d["names"], len(drawn), len(held_when(at)))
        if d["number"] != at or d["names"] != sorted(d["names"]) or again != d["held"] or set(d["names"]) & set(drawn):
            raise Refuse(f"{path}: draw {at} is not what its seed and names give ({', '.join(again) or 'nothing'}): the file was changed by hand")
        drawn += d["names"]
    held = held_when(len(draws) + 1)
    if spent:
        if not held:
            raise Refuse("nothing is held out, so there is nothing to spend")
        with open(path, "a", encoding="utf-8") as f:
            f.write(f"\n[[spent]]\nafter = {len(draws)}\ndate = {datetime.date.today().isoformat()}\nwhy = {json.dumps(spent)}\n")
        say(f"holdout: spent: {', '.join(held)} are in the tuning set from now on")
        held = []
    every = sorted(f"{s}/{p}" for s in suites if not suites[s].seen for p in suites[s].programs)
    for suite in sorted(s for s in suites if suites[s].seen and any(n.startswith(s + "/") for n in drawn)):
        raise Refuse(f"{path}: programs of `{suite}` are in a draw, and its suite.toml says they were seen: {suites[suite].seen}")
    new = [name for name in every if name not in drawn]
    if draw and new:
        number = len(draws) + 1
        mine = draw_held(seed, number, new, len(drawn), len(held))
        lines = []
        if number == 1:
            lines += ["# The hold-out sets of issue #388: a quarter of all programs, drawn to tune nothing on them.",
                      "# Drawn before anything was measured, by `field.py holdout --draw` (SPEC.md B7):",
                      "#   rng = random.Random(f\"{seed}:{number}\"); each name of the draw, in sorted order, gets rng.random();",
                      "#   the (every name drawn so far + 2) // 4 - (names held out before) smallest are held out.",
                      "# A program added later is drawn by the same rule and seed, in a new draw over the new names",
                      "# alone, so adding one never moves another. `field.py holdout` makes every draw again and",
                      "# refuses a file that does not agree. Nothing here is edited by hand.",
                      "# Where a held-out program was worked on after all, `field.py holdout --spent WHY` says so: all that",
                      "# was held out by then is in the tuning set, and the next draw starts from none.", "",
                      f"seed = {seed}"]
        lines += ["", "[[draw]]", f"number = {number}", f"date = {datetime.date.today().isoformat()}",
                  "names = [" + ", ".join(json.dumps(n) for n in new) + "]",
                  "held = [" + ", ".join(json.dumps(n) for n in mine) + "]"]
        with open(path, "a", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")
        say(f"holdout: draw {number} over {len(new)} programs holds out {', '.join(mine) or 'none'}")
        drawn += new
        held += mine
        new = []
    say(f"holdout: seed {seed}; {len(held)} of {len(drawn)} programs held out: {', '.join(held) or 'none'}")
    if new:
        say(f"holdout: in no draw yet: {', '.join(new)} (`field.py holdout --draw`)")
        return False
    return True


# ---- the command -------------------------------------------------------------

def board_files(a, field):
    """board.py's three files, then check_board.py's in a folder of their own, held byte for byte."""
    import board
    rows = a.rows or [os.path.join(field.root, "run", "rows")]
    out = os.path.abspath(a.out or os.path.join(HERE, "..", ".."))
    if a.about:                             # beside the makers' own, never in its place
        out = os.path.join(out, "about", "-".join(name.replace(" ", "-") for name in a.about))
    made = board.make(rows, out, a.holdout, a.gaps, a.least, a.about, a.objections)
    again = tempfile.mkdtemp(prefix="check-board-", dir=field.tmp)
    try:
        cmd = [sys.executable, os.path.join(HERE, "check_board.py"), "--out", again, "--holdout", a.holdout,
               "--gaps", a.gaps, "--objections", a.objections, *(["--least", str(a.least)] if a.least else []), *(f"--about={name}" for name in a.about), "--rows", *rows]
        got = subprocess.run(cmd, capture_output=True, text=True)
        if got.returncode != 0:
            raise Refuse(f"check_board.py did not make the board: {got.stderr.strip()[-600:]}")
        differ = []
        for path in made:
            with open(path, "rb") as f, open(os.path.join(again, os.path.relpath(path, out)), "rb") as g:
                mine, theirs = f.read(), g.read()
            if mine != theirs:
                line = next((n for n, (x, y) in enumerate(zip(mine.splitlines(), theirs.splitlines()), 1) if x != y),
                            min(len(mine.splitlines()), len(theirs.splitlines())) + 1)
                differ.append(f"{os.path.relpath(path, out)} (first at line {line})")
        for path in made:
            say(f"board: {path}")
        if differ:
            say("board: check_board.py makes other bytes for " + ", ".join(differ) + ": the board is not to be believed")
            return False
        say("board: check_board.py makes the same three files, byte for byte")
        return True
    finally:
        shutil.rmtree(again, ignore_errors=True)


def beside(rows, sides, suite, program):
    """What some rows say about one program: (machine class, side, other side, dimension) -> (its ratio, the ends of the interval)
    of the first side over each other one, by the board's own rules. A side is a language, with a mode or with all of them."""
    import board
    b = board.Board(rows, (set(), []), {}, None)
    found, out = {}, {}
    for (machine, s, p, language, mode, dim), values in b.values.items():
        if (s, p) == (suite, program) and board.RULE[dim] in ("gate", "startup", "builds", "exact"):
            found[(machine, language, mode, dim)] = values
    whose = [sorted({k[1:3] for k in found if side in (k[1], f"{k[1]} {k[2]}")}) for side in sides]
    for machine in sorted({k[0] for k in found}):
        for own in whose[0]:
            for other in (o for those in whose[1:] for o in those if o != own):
                for dim in board.ORDER:
                    mine, theirs = found.get((machine, *own, dim)), found.get((machine, *other, dim))
                    if mine and theirs and board.median(theirs) > 0:
                        ratio = board.thousandths(board.median(mine), board.median(theirs))
                        low = high = ratio                      # a size is what it is
                        if board.RULE[dim] != "exact":
                            _, low, high = board.judge(mine, theirs, "gate", b.least)
                        out[(machine, " ".join(own), " ".join(other), dim)] = (ratio, low, high, len(mine), len(theirs))
    return out


def told_again(old, new, suite, program):
    """The two beside each other, as text, and how many readings don't agree: whose intervals don't touch."""
    import board
    lines, apart, both = [], 0, 0
    text = lambda x: "-" if x is None else x[0] + (f" ({x[1]} to {x[2]})" if x[1] else f" (too few values: {x[3]} and {x[4]})")
    machines = sorted({k[0] for k in old})
    for machine, own, other in dict.fromkeys(k[:3] for k in new):
        there = machine if machine in machines else machines[0] if len(machines) == 1 else None
        lines += ["", f"{suite}/{program}, {own} over {other} on {machine}: under 1.000 {own} is the smaller",
                  f"  {'':34} {'the board' + (f' ({there})' if there and there != machine else ''):28} now"]
        for dim in board.ORDER:
            now, then = new.get((machine, own, other, dim)), old.get((there, own, other, dim))
            if now is None:
                continue
            word = ""
            if then and then[1] and now[1]:
                both += 1
                touch = float(then[1]) <= float(now[2]) and float(now[1]) <= float(then[2])
                apart += not touch
                word = "" if touch else "   they don't agree"
            lines.append(f"  {board.TITLE[dim]:34} {text(then):28} {text(now)}{word}".rstrip())
    lines += ["", f"{both} readings can be held against the board's, and {apart} of them don't agree." if both else
              "No reading of the board's can be held against these: its rows don't have this program of these sides, or too few values."]
    return "\n".join(lines).strip("\n"), apart


def again(field, suites, a):
    """One program of some sides measured once more, by whoever doubts what a board says of it."""
    import board
    import measure
    found = named(suites, a.program)
    if len(found) != 1:
        raise Refuse(f"`{a.program}` is {len(found)} programs: name one, such as awfy/Bounce")
    suite, program = found[0]
    sides, a.language = a.language, list(dict.fromkeys(side.partition(" ")[0] for side in a.language))
    if len(sides) < 2:
        raise Refuse("name two sides or more: what a board says is one side over another")
    for name in field.names(a.language):
        if not field.installed(name) and not build(field, field.owner(name)):
            raise Refuse(f"{name} can't be had on this machine")
    suite_source(field, suites[suite])
    # Every side goes through every pass: nobody is out of the running where two are held against each other.
    a.only, a.rows_in, a.size, a.look = f"{suite}/{program}", "again", "full", 0
    a.session = a.session or f"{program.lower()}-{datetime.datetime.now(datetime.timezone.utc):%Y%m%dT%H%M%SZ}"
    status = measure.run(field, suites, a, ["check", "measure"])
    path = os.path.join(field.root, "run", a.rows_in, a.session + ".jsonl")
    new = beside(board.load([path]), sides, suite, program)
    if status or not new:
        say(f"again: there is nothing to hold against the board (see above); the rows are {path}")
        return status or 1
    rows = a.rows or [r for r in [os.path.join(field.root, "run", "rows")] if os.path.isdir(r)]
    text, apart = told_again(beside(board.load(rows), sides, suite, program) if rows else {}, new, suite, program)
    say(f"{text}\nThe rows: {path}")
    if apart:
        say("If the board is wrong there, say so: README.md, \"If something here is wrong\".")
    return 0


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    cache = os.environ.get("XDG_CACHE_HOME") or os.path.join(os.path.expanduser("~"), ".cache")
    ap.add_argument("--field", default=os.environ.get("CIG_FIELD") or os.path.join(cache, "cig-field"),
                    help="the field's folder (CIG_FIELD, or $XDG_CACHE_HOME/cig-field)")
    ap.add_argument("--versions", default=os.path.join(HERE, "versions.toml"))
    ap.add_argument("--ours", default=os.environ.get("CIG_FIELD_OURS"),
                    help="the folder that holds cig, cig-cherry, cigcompile and cigar (CIG_FIELD_OURS)")
    ap.add_argument("--ours-toml", default=os.path.join(HERE, "ours.toml"), help=argparse.SUPPRESS)
    ap.add_argument("--programs", action="append", default=[], metavar="DIR",
                    help="a further folder with a suite.toml; its programs join the suite of the same name (repeatable)")
    sub = ap.add_subparsers(dest="command", required=True)
    for word in ("list", "fetch", "verify", "build", "modes", "sizes", "clean", "check", "measure", "limits", "board", "programs", "holdout", "all", "again"):
        p = sub.add_parser(word)
        if word == "again":
            p.add_argument("program", help="one program, by name or suite/name")
            p.add_argument("--rows", nargs="+", help="the board's rows, files or folders (default: <field>/run/rows)")
        if word not in ("board", "programs", "holdout"):
            p.add_argument("language", nargs="*" if word != "again" else "+", metavar="SIDE" if word == "again" else "LANGUAGE")
        if word in ("build", "all"):
            p.add_argument("--force", action="store_true", help="build again; the old install comes back if it fails")
            p.add_argument("--keep", action="store_true", help="keep the build folder")
        if word == "modes":
            p.add_argument("--print", action="store_true", help="only print the commands, start nothing")
        if word in ("modes", "sizes", "programs"):
            p.add_argument("--json", action="store_true")
        if word == "programs":
            p.add_argument("--only", help="programs, by name or suite/name, with commas")
        if word == "clean":
            p.add_argument("--archives", action="store_true",
                           help="also remove the archives of the named languages that are installed")
        if word in ("check", "measure", "limits", "all"):
            p.add_argument("--only", help="programs, by name or suite/name, with commas")
            p.add_argument("--size", choices=("small", "full"), default="small" if word == "check" else "full")
        if word in ("check", "measure", "limits", "all", "again"):
            p.add_argument("--machine", default=os.environ.get("CIG_FIELD_MACHINE"),
                           help="the machine's class, such as `x86-64 laptop`: never its name (CIG_FIELD_MACHINE)")
            p.add_argument("--session", help="the rows' file name; an old name goes on after its last pass")
            p.add_argument("--passes", type=int, default=5 if word == "limits" else 11,
                           help="at least 5 (SPEC.md B9)" if word == "limits" else "at least 11 (SPEC.md B1)")
            p.add_argument("--rounds", type=int, default=30, help="rounds inside one process, at least 20")
            p.add_argument("--rounds-most", type=int, default=120, help="for a start that never settles")
            p.add_argument("--budget", type=int, default=20, help="seconds a rounds start may take before it gets fewer rounds")
            p.add_argument("--look", type=int, default=3,
                           help="passes after which a side that can't be the best goes on no more (0: every side in every pass)")
            p.add_argument("--limits", default="16,32,64,128,256,512" if word == "limits" else None,
                           help="megabytes, with commas, that a program and everything it starts gets (`limits` alone)")
            p.add_argument("--builds", type=int, default=7 if word not in ("check", "limits") else 1,
                           help="builds of each built program from nothing, and as many after an edit (7 are the fewest a verdict takes)")
            p.add_argument("--seed", default="388", help="of the passes' order and the paths' lengths")
            p.add_argument("--no-twice", dest="twice", action="store_false",
                           help="leave out what's measured twice to show the session's own noise (a side of each tier)")
            p.add_argument("--cores", default="fast",
                           help="what every program runs on: `fast` (all of the machine's performance cores), `one` of them, "
                                "or a list such as 0-3,8. All but `fast` is a machine class of its own on the board")
            p.add_argument("--seconds", type=int, default=900, help="the longest one start or build may take")
            p.add_argument("--wait-most", type=int, default=3600, help="seconds to wait for a quiet machine")
            p.add_argument("--dry", action="store_true",
                           help="measure although the machine is busy or saving power, with fewer passes: every row is marked")
            p.add_argument("--no-network", action="store_true", help="the whole session in one network namespace")
            p.add_argument("--print", action="store_true", help="with --no-network: only print the command that would start")
            p.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)   # set by --no-network's second start
        if word in ("board", "all"):
            p.add_argument("--rows", nargs="+", help="files or folders of rows (default: <field>/run/rows)")
            p.add_argument("--out", help="where data/field and docs/field are written (default: the repository)")
            p.add_argument("--gaps", default=os.path.join(HERE, "gaps.toml"))
            p.add_argument("--objections", default=os.path.join(HERE, "objections.toml"))
            p.add_argument("--least", type=int, help="values a side a verdict needs (11; 5 in a dry run)")
            p.add_argument("--about", action="append", default=[], metavar="SIDE",
                           help="a board about this side (`node`, or `\"node jit\"`; several times for several) and not about the makers' own: "
                                "in <out>/about/SIDE")
        if word in ("board", "holdout", "measure", "limits", "all"):
            p.add_argument("--holdout", default=os.path.join(HERE, "holdout.toml"))
        if word == "holdout":
            p.add_argument("--draw", action="store_true", help="add a draw for the programs that are in none")
            p.add_argument("--seed", type=int, help="of the first draw; later draws take the file's")
            p.add_argument("--spent", metavar="WHY", help="what is held out has been worked on: it is in the tuning set from now on")
    args = ap.parse_args(argv)
    try:
        field = Field(args.field, args.versions, args.ours, args.ours_toml)
        if args.command == "holdout":
            return 0 if holdout(args.holdout, load_suites(args.programs), args.draw, args.seed, args.spent) else 1
        if args.command == "board":
            return 0 if board_files(args, field) else 1
        if args.command == "programs":
            found = [f"{s}/{p}" for s, p in named(load_suites(args.programs), args.only)]
            say(json.dumps(found) if args.json else "\n".join(found))
            return 0
        if args.command == "again":
            return again(field, load_suites(args.programs), args)
        names = field.names(args.language)
        if args.command == "list":
            return 0 if listing(field, names) else 1
        if args.command == "modes":
            return 0 if modes(field, names, run=not args.print, as_json=args.json) else 1
        if args.command == "sizes":
            return 0 if sizes(field, names, as_json=args.json) else 1
        if args.command == "clean":
            if args.archives and not args.language:
                raise Refuse("clean --archives wants the languages named")
            return 0 if clean(field, names, archives=args.archives) else 1
        suites = load_suites(args.programs)
        if args.command in ("check", "measure", "limits", "all"):
            import measure
            if args.command == "all" and args.no_network:
                raise Refuse("`all` fetches, and --no-network forbids that: run `field.py build`, then `field.py measure --no-network`, then `field.py board`")
        failed = []
        if args.command in ("fetch", "verify", "build", "all"):
            for name in names:
                try:
                    if args.command == "fetch":
                        fetch(field, name)
                    elif args.command == "verify":
                        verify(field, name)
                    elif not build(field, name, force=args.force, keep=args.keep):   # one language at a time
                        failed.append(name)
                except Refuse as e:
                    say(f"{name}: REFUSED: {e}")
                    failed.append(name)
            if args.command != "verify":        # and the suites' own sources: without them no program is checked
                for suite in suites.values():
                    if suite_source(field, suite):
                        say(f"{suite.name}: source at {suite.source['commit'][:12]}, sha256 right")
        if args.command in ("check", "measure", "limits", "all"):
            if args.command != "check" and not holdout(args.holdout, suites):
                raise Refuse("a program is in no draw of holdout.toml: nothing is measured before it is drawn")
            parts = {"check": ["check"], "limits": ["check", "limits"]}.get(args.command, ["check", "measure"])
            status = measure.run(field, suites, args, parts)
            if args.command != "all" or status == 3:
                return status
            if not board_files(args, field):
                return 1
            if status:
                failed.append("some programs (see `check:` above)")
        if failed:
            say(f"{args.command}: not done for " + ", ".join(failed))
            return 1
        return 0
    except Refuse as e:
        say(f"field.py: {e}")
        return 2


if __name__ == "__main__":
    sys.exit(main())
