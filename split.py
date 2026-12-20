import json, subprocess, re
from pathlib import Path

OUT = Path(r"P:/monica/issues/i-01a0e3e6d434/agents/a-32ae990e957f/workdir/art")
REPO = "loonghao/vx"

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit("gh failed: %s\n%s" % (args, r.stderr[:1500]))
    return r.stdout

files, page = [], 1
while True:
    b = json.loads(gh(["api", "repos/%s/pulls/1165/files" % REPO, "-X", "GET",
                       "-f", "per_page=100", "-f", "page=%d" % page]))
    files.extend(b)
    if len(b) < 100:
        break
    page += 1

for f in files:
    name = f["filename"].replace("/", "__") + ".diff"
    (OUT / name).write_text(f.get("patch") or "", encoding="utf-8")
print("\n".join("%-60s %s" % (f["filename"], f.get("patch") and len(f["patch"].splitlines())) for f in files))
