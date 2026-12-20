import json
import subprocess

REPO = "vx-org/vx"


def gh(argv):
    r = subprocess.run(["gh"] + argv, capture_output=True, text=True, encoding="utf-8")
    if r.returncode != 0:
        return None, r.stderr[:300]
    return json.loads(r.stdout), None


print("### ruleset 5995588 ###")
d, err = gh(["api", f"repos/{REPO}/rulesets/5995588"])
if err:
    print("  ERR", err)
else:
    print("  name=%r enforcement=%s target=%s" % (d.get("name"), d.get("enforcement"), d.get("target")))
    print("  rules:", json.dumps(d.get("rules"), indent=1)[:2000])

print()
print("### release-please run 38384652208 failing job steps ###")
d, err = gh(["api", f"repos/{REPO}/actions/runs/38384652208/jobs", "--paginate"])
if err:
    print("  ERR", err)
else:
    for j in d["jobs"]:
        if j["conclusion"] != "success":
            print("  job: %s -> %s (%s)" % (j["name"], j["conclusion"], j["html_url"]))
            for s in j.get("steps", []):
                print("     step %-40s %s" % (s["name"], s["conclusion"]))
