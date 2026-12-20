import json, subprocess, base64, re
from pathlib import Path

OUT = Path(r"P:/monica/issues/i-01a0e3e6d434/agents/a-32ae990e957f/workdir/art")
HEAD = "b9dd8fedbd9c2ae920d10a5741d56791da8fa829"
REPO = "loonghao/vx"

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit("gh failed: %s\n%s" % (args, r.stderr[:1500]))
    return r.stdout

tree = json.loads(gh(["api", "repos/%s/git/trees/%s?recursive=1" % (REPO, HEAD),
                      "-X", "GET", "-q", ".tree"]))
skill_files = [t["path"] for t in tree if t["path"].startswith("skills/")
               and t["type"] == "blob"]
print("files under skills/ at head: %d" % len(skill_files))
for p in sorted(skill_files):
    print("  " + p)

# internal-surface markers to hunt for
PAT = re.compile(r"Monica|monica|ClawHub|clawhub|multica|Multica|PIP-\d+|loonghao/vx#|"
                 r"git\.woa|工蜂|内部", re.IGNORECASE)

hits = {}
for p in sorted(skill_files):
    raw = gh(["api", "repos/%s/contents/%s?ref=%s" % (REPO, p, HEAD), "-X", "GET", "-q", ".content"])
    txt = base64.b64decode(raw.replace("\n", "")).decode("utf-8", "replace")
    (OUT / (p.replace("/", "__"))).write_text(txt, encoding="utf-8")
    lines = []
    for i, ln in enumerate(txt.splitlines(), 1):
        if PAT.search(ln):
            lines.append("L%d: %s" % (i, ln.strip()))
    if lines:
        hits[p] = lines

print()
print("=== internal/branding marker hits in skills/ at head ===")
if not hits:
    print("(none)")
for p, ls in hits.items():
    print("-- %s (%d)" % (p, len(ls)))
    for l in ls:
        print("   " + l)
