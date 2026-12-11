"""Compare display widths of ASCII/box-drawing lines before and after the rename.

Verifies claim (3): renaming vx-core -> vx-runtime-core was accompanied by
whitespace realignment so every box line keeps its original display width.
CJK glyphs count as width 2 (terminal display width), not 1 byte.
"""
import subprocess
import sys
import unicodedata

FILES = [
    "docs/advanced/architecture.md",
    "docs/zh/advanced/architecture.md",
    "docs/zh/advanced/contributing.md",
    "docs/advanced/plugin-development.md",
    "docs/zh/advanced/plugin-development.md",
    "docs/architecture/OVERVIEW.md",
]

BOX_CHARS = set("│├┤─┌┐└┘┬┴┼╭╮╰╯")


def show(rev, path):
    out = subprocess.run(
        ["git", "show", f"{rev}:{path}"], capture_output=True
    )
    if out.returncode != 0:
        return None
    return out.stdout.decode("utf-8", errors="replace").splitlines()


def width(line):
    total = 0
    for ch in line:
        if unicodedata.east_asian_width(ch) in ("W", "F"):
            total += 2
        else:
            total += 1
    return total


def box_lines(lines):
    return [ln for ln in lines if any(c in BOX_CHARS for c in ln)]


problems = 0
checked = 0
for path in FILES:
    before = box_lines(show("origin/main", path) or [])
    after = box_lines(show("FETCH_HEAD", path) or [])
    if len(before) != len(after):
        print(f"[COUNT] {path}: box lines {len(before)} -> {len(after)}")
        problems += 1
        continue
    for i, (b, a) in enumerate(zip(before, after)):
        checked += 1
        wb, wa = width(b), width(a)
        if wb != wa:
            print(f"[WIDTH] {path}:{i} {wb} -> {wa}")
            print(f"   - {b!r}")
            print(f"   + {a!r}")
            problems += 1

print(f"\nchecked {checked} box lines across {len(FILES)} files; problems={problems}")
sys.exit(1 if problems else 0)
