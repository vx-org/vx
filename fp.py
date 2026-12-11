import json, subprocess, hashlib

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit("gh failed: %s\n%s" % (args, r.stderr[:2000]))
    return r.stdout

# pull files, paginate manually with per_page=100
files = []
page = 1
while True:
    out = gh(["api", "repos/loonghao/vx/pulls/1165/files",
              "--paginate", "-X", "GET",
              "-f", "per_page=100", "-f", "page=%d" % page])
    batch = json.loads(out)
    if not isinstance(batch, list):
        raise SystemExit("unexpected: %r" % type(batch))
    files.extend(batch)
    if len(batch) < 100:
        break
    page += 1

parts = [f["filename"] + "\t" + (f.get("patch") or "") for f in files]
entry_fp = hashlib.sha256("\n".join(sorted(parts)).encode("utf-8")).hexdigest()

# line-level recipe from contract: split each entry into lines, drop empties, sort
lines = []
for p in parts:
    for ln in p.split("\n"):
        if ln:
            lines.append(ln)
line_fp = hashlib.sha256("\n".join(sorted(lines)).encode("utf-8")).hexdigest()

print("files=%d" % len(files))
for f in sorted(files, key=lambda x: -((x.get("additions") or 0) + (x.get("deletions") or 0))):
    print("  %-55s +%s/-%s" % (f["filename"], f.get("additions"), f.get("deletions")))
print("entry_fp=%s" % entry_fp)
print("line_fp =%s" % line_fp)
