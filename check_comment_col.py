"""Check the aligned-comment column in the repo directory tree block.

Tree lines like '│   ├── vx-cli/   # comment' have no right-hand border, so total
line width is meaningless; what must line up is the column of the '#' comment.
Reports the '#' display column per line, before and after.
"""
import subprocess
import unicodedata

PATH = "docs/zh/advanced/contributing.md"


def show(rev):
    out = subprocess.run(["git", "show", f"{rev}:{PATH}"], capture_output=True)
    return out.stdout.decode("utf-8", errors="replace").splitlines()


def width(s):
    return sum(2 if unicodedata.east_asian_width(c) in ("W", "F") else 1 for c in s)


def report(label, rev):
    print(f"\n=== {label} ({rev}) ===")
    for ln in show(rev):
        if "├──" in ln or "└──" in ln:
            if "#" not in ln:
                continue
            head, _, _tail = ln.partition("#")
            print(f"  '#' col = {width(head):>3}   {ln.strip()}")


report("BEFORE", "origin/main")
report("AFTER ", "FETCH_HEAD")
