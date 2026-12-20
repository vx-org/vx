import json, subprocess, hashlib

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit("gh failed: %s\n%s" % (args, r.stderr[:1500]))
    return r.stdout

RECORDED = "6be19888513a29f43988bfd259f4b1f9e20250d589921381f439af4419da6561"
BASE = "3bcef20521ac4836e5e56da55c09af90f320c564"
HEAD = "b9dd8fedbd9c2ae920d10a5741d56791da8fa829"

def files_for_pr(n):
    files, page = [], 1
    while True:
        batch = json.loads(gh(["api", "repos/loonghao/vx/pulls/%d/files" % n,
                               "-X", "GET", "-f", "per_page=100", "-f", "page=%d" % page]))
        files.extend(batch)
        if len(batch) < 100:
            break
        page += 1
    return files

def variants(parts, label):
    entry = hashlib.sha256("\n".join(sorted(parts)).encode("utf-8")).hexdigest()
    lines = [ln for p in parts for ln in p.split("\n") if ln]
    line = hashlib.sha256("\n".join(sorted(lines)).encode("utf-8")).hexdigest()
    line_nl = hashlib.sha256(("\n".join(sorted(lines)) + "\n").encode("utf-8")).hexdigest()
    print("-- %s (entries=%d lines=%d)" % (label, len(parts), len(lines)))
    for name, v in (("entry", entry), ("line", line), ("line+nl", line_nl)):
        print("   %-8s %s %s" % (name, v, "<== MATCHES recorded" if v == RECORDED else ""))

f = files_for_pr(1165)
tot_a = sum(x.get("additions") or 0 for x in f)
tot_d = sum(x.get("deletions") or 0 for x in f)
print("== pulls/1165/files  files=%d additions=%d deletions=%d" % (len(f), tot_a, tot_d))
pf = [x["filename"] + "\t" + (x.get("patch") or "") for x in f]
variants(pf, "pulls/1165/files @ b9dd8fed")

print()
print("== compare three-dot base...head ==")
out = gh(["api", "repos/loonghao/vx/compare/%s...%s" % (BASE, HEAD), "--paginate",
          "-q", '.files[] | .filename + "\t" + (.patch // "")'])
variants([ln for ln in out.split("\n") if ln], "compare %s...%s" % (BASE[:8], HEAD[:8]))

print()
print("== compare two-dot base..head ==")
out2 = gh(["api", "repos/loonghao/vx/compare/%s..%s" % (BASE, HEAD), "--paginate",
           "-q", '.files[] | .filename + "\t" + (.patch // "")'])
variants([ln for ln in out2.split("\n") if ln], "compare %s..%s" % (BASE[:8], HEAD[:8]))

print()
print("== pr-level additions/deletions as GitHub reports ==")
m = json.loads(gh(["pr", "view", "1165", "--repo", "loonghao/vx",
                   "--json", "additions,deletions,changedFiles"]))
print("   %s" % m)
