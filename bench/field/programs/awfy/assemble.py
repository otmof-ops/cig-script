#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Jay Taylor (https://github.com/otmof-ops/cig-script)
# SPDX-License-Identifier: FSL-1.1-ALv2
"""Keep the copies of the suite's library and harness inside the programs equal to their sources.

CigScript has no imports, so a program that uses the suite's library or its harness carries a copy of that
file's body between two marker lines:

    # >>> som.cig ...
    (the body of cig/som.cig: everything after its head comment)
    # <<< som.cig

CigarScript has modules, and harness.cigar and som.cigar are modules (`use harness`). But a record that a module
declares cannot be the type of a field in the program that uses it, so a CigarScript program that keeps a Vector,
a set or a dictionary in a record carries a copy of som.cigar's body too (what follows its `strength` line, with
`pub` taken off), between `# >>> som.cigar ...` and `# <<< som.cigar`.

    assemble.py           write every copy again from its source
    assemble.py --check   change nothing; exit 1 and name each copy that differs from its source
"""
import sys
from pathlib import Path

# folder, the parts a program of that folder may carry
FOLDERS = (("cig", ("som.cig", "harness.cig")), ("cigar", ("som.cigar",)))


def body(part: Path) -> list[str]:
    """A part's lines after its head: for CigScript the head comment, which ends at the first blank line;
    for CigarScript everything up to and with the `strength` line, and no `pub`."""
    lines = part.read_text(encoding="utf-8").split("\n")
    if part.suffix == ".cigar":
        start = next(i for i, line in enumerate(lines) if line.startswith("strength "))
        rest = [line[4:] if line.startswith("pub ") else line for line in lines[start + 1:]]
        while rest and rest[0] == "":
            rest.pop(0)
    else:
        rest = lines[lines.index("") + 1:]
    while rest and rest[-1] == "":
        rest.pop()
    return rest


def assemble(program: Path, bodies: dict[str, list[str]]) -> tuple[str, list[str]]:
    """The program's text with every copy written again, and the parts whose copy differed."""
    lines = program.read_text(encoding="utf-8").split("\n")
    out: list[str] = []
    differed: list[str] = []
    i = 0
    while i < len(lines):
        line = lines[i]
        out.append(line)
        i += 1
        for part, part_body in bodies.items():
            if line.startswith(f"# >>> {part}:"):
                close = f"# <<< {part}"
                try:
                    end = lines.index(close, i)
                except ValueError:
                    sys.exit(f"{program}: `{line}` has no `{close}` after it")
                if lines[i:end] != part_body:
                    differed.append(part)
                out.extend(part_body)
                i = end
    return "\n".join(out), differed


def main() -> int:
    check = sys.argv[1:] == ["--check"]
    if sys.argv[1:] and not check:
        sys.exit(__doc__)
    stale = 0
    for name, parts in FOLDERS:
        folder = Path(__file__).resolve().parent / name
        bodies = {part: body(folder / part) for part in parts}
        for program in sorted(folder.glob(f"*.{name}")):
            if program.name in parts or program.name == f"harness.{name}":
                continue
            text, differed = assemble(program, bodies)
            for part in differed:
                stale += 1
                print(f"{name}/{program.name}: its copy of {part} {'differs' if check else 'is written again'}")
            if differed and not check:
                program.write_text(text, encoding="utf-8")
    if check and stale:
        return 1
    print(f"{'checked' if check else 'assembled'}: every copy equals its source")
    return 0


if __name__ == "__main__":
    sys.exit(main())
