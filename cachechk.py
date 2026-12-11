import re

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
STRIP = re.compile(r"\x1b\[[0-9;]*m")

msgs = []
for tag in ("PASS-0927", "FAIL-0928"):
    lines = [STRIP.sub("", l) for l in
             open(f"{OUT}/log_{tag}.log", encoding="utf-8", errors="replace").read().splitlines()]
    msgs.append(f"\n===== {tag} =====")
    for i, l in enumerate(lines):
        if re.search(r"[Cc]ache", l) and re.search(r"(Restore|Save|hit|miss|not found|found|key|Restored|saved|upload)", l, re.I):
            msgs.append(f"{i:5d}| {l.strip()[:190]}")
    # tool inventory / installed counts
    for i, l in enumerate(lines):
        if re.search(r"installed_count|^\s*total:\s*\d+", l):
            msgs.append(f"{i:5d}| INV {l.strip()[:120]}")

open(f"{OUT}/cachechk.out", "w", encoding="utf-8").write("\n".join(msgs))
print("\n".join(msgs))
