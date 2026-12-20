import subprocess, os, io, hashlib, glob, unicodedata

TEMP = os.environ.get("TEMP", r"C:\Users\hallong\AppData\Local\Temp")
WT = os.path.join(TEMP, "pr1175")
WB = os.path.join(TEMP, "pr1175base")
OUTF = r"P:\monica\issues\i-01a0e9172ed1\agents\a-32ae990e957f\workdir\bash1175.out.txt"
out = io.open(OUTF, "w", encoding="utf-8", newline="")
def p(*a):
    out.write(" ".join(str(x) for x in a) + "\n")

def width(s):
    return sum(2 if unicodedata.east_asian_width(ch) in ("W", "F") else 1 for ch in s)

bash = None
for cand in [r"C:\Program Files\Git\bin\bash.exe", r"C:\Program Files\Git\usr\bin\bash.exe",
             r"C:\Program Files (x86)\Git\bin\bash.exe"]:
    if os.path.exists(cand):
        bash = cand
        break
p("bash:", bash)

if bash:
    res = {}
    for tag, wd in [("BASE", WB), ("HEAD", WT)]:
        r = subprocess.run([bash, "-lc", "bash scripts/check-architecture.sh"],
                           cwd=wd, capture_output=True)
        txt = r.stdout.decode("utf-8", "replace")
        res[tag] = (r.returncode, txt, r.stderr.decode("utf-8", "replace"))
        p("\n== %s check-architecture.sh rc=%d" % (tag, r.returncode))
        p(txt)
        if r.stderr:
            p("STDERR:", r.stderr.decode("utf-8", "replace")[:500])
    p("\n== byte-identical stdout BASE vs HEAD: %s" % (res["BASE"][1] == res["HEAD"][1]))
    p("   rc BASE=%s HEAD=%s" % (res["BASE"][0], res["HEAD"][0]))
    p("   sha256 BASE=%s" % hashlib.sha256(res["BASE"][1].encode("utf-8")).hexdigest())
    p("   sha256 HEAD=%s" % hashlib.sha256(res["HEAD"][1].encode("utf-8")).hexdigest())

p("\n== does any workflow run check-architecture.sh? (HEAD)")
for wf in glob.glob(os.path.join(WT, ".github", "workflows", "*.y*ml")):
    with io.open(wf, encoding="utf-8") as fh:
        txt = fh.read()
    hits = [(i, l.strip()) for i, l in enumerate(txt.split("\n"), 1) if "check-architecture" in l]
    if hits:
        p("  %s" % os.path.basename(wf))
        for i, l in hits:
            p("    %d: %s" % (i, l))

p("\n== 'Script Unit Tests' job definition (HEAD)")
for wf in glob.glob(os.path.join(WT, ".github", "workflows", "*.y*ml")):
    with io.open(wf, encoding="utf-8") as fh:
        txt = fh.read()
    if "Script Unit Tests" in txt:
        p("  --- %s ---" % os.path.basename(wf))
        lines = txt.split("\n")
        for i, l in enumerate(lines):
            if "Script Unit Tests" in l:
                for j in range(max(0, i - 3), min(len(lines), i + 22)):
                    p("    %d: %s" % (j + 1, lines[j]))
                p("    ...")

p("\n== bordered-box line widths, HEAD vs BASE, for the 2 architecture.md files")
for rel, idxs in [("docs/advanced/architecture.md", range(14, 40)),
                  ("docs/zh/advanced/architecture.md", range(14, 40))]:
    p("  --- %s ---" % rel)
    for tag, wd in [("BASE", WB), ("HEAD", WT)]:
        with io.open(os.path.join(wd, rel), encoding="utf-8") as fh:
            lines = fh.read().split("\n")
        for i in idxs:
            if i - 1 < len(lines) and ("│" in lines[i - 1] or "┌" in lines[i - 1]
                                       or "└" in lines[i - 1] or "├" in lines[i - 1]):
                p("   %s %3d w=%-3d |%s|" % (tag, i, width(lines[i - 1]), lines[i - 1]))

out.close()
print("done")
