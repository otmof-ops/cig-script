# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Builds cig from its training profile once for each layout of the code.

    LAYOUTS='{"plain": [], "n32": ["-Cllvm-args=..."]}' python3 layouts.py TARGET FOLDER

Run in a tree of cig-script. It does what scripts/build-release.py there does, with one training for all, and gives the
flags of a layout to the last build alone. FOLDER/LAYOUT/cig are what it leaves.
"""

import importlib.util
import json
import os
import pathlib
import shutil
import sys

scripts = pathlib.Path("scripts").resolve()
sys.path.insert(0, str(scripts))
spec = importlib.util.spec_from_file_location("release", scripts / "build-release.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)

target, out = sys.argv[1], pathlib.Path(sys.argv[2]).resolve()
folder = release.ROOT / "target"
# (Where a tree finds LLVM's tools has moved once.)
profdata = release.profdata() if hasattr(release, "profdata") else release.pack_names.tool("llvm-profdata", release.ROOT)
counts = release.Counts(profdata, folder / "counting" / "counts")
generate = f"-Cprofile-generate={counts.folder.as_posix()}"
release.train(release.build(target, folder / "counting", [generate, "--cfg=cig_counts_itself"]), counts)
use = [f"-Cprofile-use={counts.profile().as_posix()}", *(getattr(release, "SPLIT", []) if target in release.ORDERED else [])]
for name, flags in json.loads(os.environ["LAYOUTS"]).items():
    cig = release.build(target, folder, [*use, *flags], ordered=target in release.ORDERED)
    release.check(cig)
    if target in release.ORDERED:
        release.together(cig)
    (out / name).mkdir(parents=True)
    shutil.copy2(cig, out / name / "cig")
    release.say(f"{name}: {' '.join(flags) or 'no flags of its own'}")
