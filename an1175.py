import subprocess, os, io, json, sys, unicodedata

WT = os.path.join(os.environ.get("TEMP", r"C:\Users\hallong\AppData\Local\Temp"), "pr1175")
BASE = "e9e934b48b6b95a224e354c451b6f4c29eff0414"

out = io.open(r"P:\monica\issues\i-01a0e9172ed1\agents\a-32ae990e957f\workdir\an1175.out.txt",
              "w", encoding="utf-8", newline="")
def p(*a):
    out.write(" ".join(str(x) for x in a) + "\n")

def run(args, cwd=None):
    r = subprocess.run(args, cwd=cwd, capture_output=True)
    return r.returncode, r.stdout.decode("utf-8", "replace"), r.stderr.decode("utf-8", "replace")

def read(rel, rev=None):
    if rev:
        rc, so, se = run(["git", "show", "%s:%s" % (rev, rel)], cwd=WT)
        return so if rc == 0 else None
    path = os.path.join(WT, rel.replace("/", os.sep))
    if not os.path.exists(path):
        return None
    with io.open(path, encoding="utf-8") as fh:
        return fh.read()

def width(s):
    w = 0
    for ch in s:
        w += 2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1
    return w

p("== worktree:", WT, "head =", run(["git", "rev-parse", "HEAD"], cwd=WT)[1].strip())

p("\n== [1] grep -rn 'vx-core' docs/ scripts/ (word-ish, excluding vx-runtime-core) at HEAD")
rc, so, se = run(["git", "grep", "-n", "vx-core", "--", "docs", "scripts"], cwd=WT)
p("rc=%d" % rc)
p(so or "(no hits)")

p("\n== [1b] per-touched-file count of 'vx-core' at HEAD")
for f in ["docs/advanced/architecture.md", "docs/advanced/plugin-development.md",
          "docs/architecture/OVERVIEW.md", "docs/zh/advanced/architecture.md",
          "docs/zh/advanced/contributing.md", "docs/zh/advanced/plugin-development.md",
          "scripts/check-architecture.sh"]:
    rc, so, se = run(["git", "grep", "-c", "vx-core", "HEAD", "--", f], cwd=WT)
    p("  %-50s rc=%d %s" % (f, rc, so.strip()))

p("\n== [1c] repo-wide 'vx-core' outside docs/scripts (HEAD)")
rc, so, se = run(["git", "grep", "-n", "vx-core", "HEAD", "--", ".",
                  ":(exclude)docs", ":(exclude)scripts"], cwd=WT)
p("rc=%d" % rc)
p(so[:4000] or "(no hits)")

p("\n== [2] crates/ exists? workspace dep name?")
for rel in ["crates/vx-runtime-core/Cargo.toml", "crates/vx-core/Cargo.toml", "Cargo.toml"]:
    p("  exists %-40s %s" % (rel, os.path.exists(os.path.join(WT, rel.replace("/", os.sep)))))
ct = read("Cargo.toml")
if ct:
    p("  root Cargo.toml workspace.dependencies lines mentioning vx-runtime-core:")
    for i, ln in enumerate(ct.split("\n"), 1):
        if "vx-runtime-core" in ln or "vx-core" in ln:
            p("    %d: %s" % (i, ln))
rcc = read("crates/vx-runtime-core/Cargo.toml")
if rcc:
    p("  crates/vx-runtime-core/Cargo.toml [dependencies]:")
    insec = False
    for ln in rcc.split("\n"):
        if ln.strip().startswith("["):
            insec = ln.strip() == "[dependencies]"
        if insec:
            p("    " + ln)

p("\n== [3] OVERVIEW.md layer tables at HEAD")
ov = read("docs/architecture/OVERVIEW.md")
if ov:
    lines = ov.split("\n")
    for i, ln in enumerate(lines[:90], 1):
        if "Layer" in ln or "vx-runtime-core" in ln or "|---" in ln or ln.startswith("|"):
            p("  %3d: %s" % (i, ln))

p("\n== [4] zh/advanced/contributing.md tree block + box line: HEAD vs BASE")
for rev, tag in [(BASE, "BASE"), (None, "HEAD")]:
    t = read("docs/zh/advanced/contributing.md", rev)
    p("  --- %s lines 150-175 (tree) ---" % tag)
    if t:
        for i, ln in enumerate(t.split("\n")[149:175], 150):
            p("   %3d|%s|  w=%d" % (i, ln, width(ln)))
    b = t.split("\n")[210:228] if t else []
    p("  --- %s lines 211-228 (box) ---" % tag)
    for i, ln in enumerate(b, 211):
        p("   %3d|%s|  w=%d" % (i, ln, width(ln)))

p("\n== [4b] '#'-comment column of tree rows, HEAD vs BASE")
for rev, tag in [(BASE, "BASE"), (None, "HEAD")]:
    t = read("docs/zh/advanced/contributing.md", rev)
    if not t:
        p("  %s: unreadable" % tag); continue
    for i, ln in enumerate(t.split("\n")[152:169], 153):
        if "#" in ln:
            p("  %s %3d col(#)=%d  %s" % (tag, i, width(ln.split("#")[0]), ln))

p("\n== [5] scripts/test.sh around vx-core")
ts = read("scripts/test.sh")
if ts:
    for i, ln in enumerate(ts.split("\n"), 1):
        if "vx-core" in ln:
            p("  %d: %s" % (i, ln))

p("\n== [6] check-architecture.sh Layer0 loop + any other vx-core usage (HEAD)")
ca = read("scripts/check-architecture.sh")
if ca:
    for i, ln in enumerate(ca.split("\n"), 1):
        if "vx-core" in ln or "CRATE_LAYER" in ln or "crates/vx-" in ln:
            p("  %d: %s" % (i, ln))

out.close()
print("done")
