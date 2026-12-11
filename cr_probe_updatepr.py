import json
import subprocess

REPO = "vx-org/vx"


def gh(argv):
    r = subprocess.run(["gh"] + argv, capture_output=True, text=True, encoding="utf-8")
    if r.returncode != 0:
        return None, r.stderr[:300]
    return json.loads(r.stdout), None


commits, err = gh(["api", f"repos/{REPO}/commits?sha=main&per_page=8"])
print("main tip:", commits[0]["sha"][:8])
print("### update-pr conclusion on recent main commits ###")
for c in commits:
    sha = c["sha"]
    subj = c["commit"]["message"].split("\n")[0][:60]
    d2, e2 = gh(["api", f"repos/{REPO}/commits/{sha}/check-runs", "--paginate"])
    if e2:
        print("  %s %-62s ERR %s" % (sha[:8], subj, e2[:80]))
        continue
    hits = [x for x in d2["check_runs"] if x["name"] == "update-pr"]
    if hits:
        print("  %s %-62s update-pr=%s" % (sha[:8], subj, hits[0]["conclusion"]))
    else:
        print("  %s %-62s update-pr=<none>" % (sha[:8], subj))
