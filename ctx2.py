import io, os

TEMP = os.environ.get("TEMP", r"C:\Users\hallong\AppData\Local\Temp")
WT = os.path.join(TEMP, "pr1175")
OUTF = r"P:\monica\issues\i-01a0e9172ed1\agents\a-32ae990e957f\workdir\ctx2.out.txt"
out = io.open(OUTF, "w", encoding="utf-8", newline="")
def p(*a):
    out.write(" ".join(str(x) for x in a) + "\n")

def show(rel, lo=None, hi=None, contains=None):
    p("\n===== %s =====" % rel)
    with io.open(os.path.join(WT, rel), encoding="utf-8") as fh:
        lines = fh.read().split("\n")
    for i, l in enumerate(lines, 1):
        if lo and not (lo <= i <= hi):
            continue
        if contains and contains not in l:
            continue
        p("  %4d: %s" % (i, l))

show("scripts/test.sh", contains="PACKAGE")
p("\n== test.sh: does -p reach cargo? ==")
with io.open(os.path.join(WT, "scripts/test.sh"), encoding="utf-8") as fh:
    t = fh.read()
for i, l in enumerate(t.split("\n"), 1):
    if "cargo" in l and ("-p" in l or "PACKAGE" in l):
        p("  %4d: %s" % (i, l))

show(".github/workflows/maintenance.yml", 1, 60)
p("\n== maintenance.yml continue-on-error / triggers ==")
show(".github/workflows/maintenance.yml", contains="continue-on-error")
show(".github/workflows/scripts-tests.yml", 44, 80)

out.close()
print("done")
