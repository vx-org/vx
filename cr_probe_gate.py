import json
import subprocess

REPO = "vx-org/vx"
MERGE = "327d8068e8a830f540266077f0ffc667b7cf6db4"


def gh(argv):
    r = subprocess.run(["gh"] + argv, capture_output=True, text=True, encoding="utf-8")
    if r.returncode != 0:
        return None, r.stderr[:300]
    return json.loads(r.stdout), None


print("### merged main: non-success lanes ###")
d, err = gh(["api", f"repos/{REPO}/commits/{MERGE}/check-runs", "--paginate"])
for c in sorted(d["check_runs"], key=lambda x: x["name"]):
    if c["conclusion"] != "success":
        print("   %-58s %-10s %-9s started=%s" % (
            c["name"], c["status"], c["conclusion"], c.get("started_at")))
        print("      url:", c.get("html_url"))

print()
print("### rulesets (raw shape) ###")
d, err = gh(["api", f"repos/{REPO}/rules/branches/main"])
print("  type:", type(d).__name__, "len:", len(d) if isinstance(d, list) else "-")
print("  first keys:", list(d[0].keys()) if isinstance(d, list) and d else None)
for r in (d if isinstance(d, list) else []):
    print("   id=%s name=%r enforcement=%s" % (r.get("id"), r.get("name"), r.get("enforcement")))
    for rule in r.get("rules", []) or []:
        print("     rule type=%s params=%s" % (rule.get("type"), json.dumps(rule.get("parameters"))[:300]))
    cond = r.get("conditions") or {}
    print("     conditions ref:", json.dumps(cond.get("ref_name"))[:200])

print()
print("### repo rulesets (all) ###")
d2, err2 = gh(["api", f"repos/{REPO}/rulesets"])
if err2:
    print("  ERR", err2)
else:
    for r in d2:
        print("   id=%s name=%r enforcement=%s target=%s" % (
            r.get("id"), r.get("name"), r.get("enforcement"), r.get("target")))
        for rule in r.get("rules", []) or []:
            print("     rule type=%s params=%s" % (
                rule.get("type"), json.dumps(rule.get("parameters", {}).get("required_status_checks"))[:300]))
