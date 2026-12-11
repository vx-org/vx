import json, subprocess, hashlib, io, sys

PR = sys.argv[1] if len(sys.argv) > 1 else "1175"

r = subprocess.run(["gh", "api", "repos/loonghao/vx/pulls/%s/files?per_page=100" % PR],
                   capture_output=True, check=True)
files = json.loads(r.stdout.decode("utf-8"))
print("total_files:", len(files))

entry_parts = [f["filename"] + "\t" + (f.get("patch") or "") for f in files]
entry_fp = hashlib.sha256("\n".join(sorted(entry_parts)).encode("utf-8")).hexdigest()

lines = []
for p in entry_parts:
    for ln in p.split("\n"):
        if ln:
            lines.append(ln)
line_fp = hashlib.sha256("\n".join(sorted(lines)).encode("utf-8")).hexdigest()

print("entry_fp=%s" % entry_fp)
print("line_fp =%s" % line_fp)
for f in files:
    print("  %-58s %s +%d/-%d" % (f["filename"], f["status"], f["additions"], f["deletions"]))

with io.open(r"P:\monica\issues\i-01a0e9172ed1\agents\a-32ae990e957f\workdir\patches_1175.txt",
             "w", encoding="utf-8", newline="") as fh:
    for f in files:
        fh.write("=" * 78 + "\n")
        fh.write("FILE: %s (%s +%d/-%d)\n" % (f["filename"], f["status"], f["additions"], f["deletions"]))
        fh.write("=" * 78 + "\n")
        fh.write((f.get("patch") or "") + "\n")
print("wrote patches_1175.txt")
