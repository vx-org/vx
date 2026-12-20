import json
import subprocess

REPO = "vx-org/vx"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"
MERGE = "327d8068e8a830f540266077f0ffc667b7cf6db4"
W = r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"


def gh(argv):
    r = subprocess.run(["gh"] + argv, capture_output=True, text=True, encoding="utf-8")
    if r.returncode != 0:
        return None, r.stderr[:300]
    return json.loads(r.stdout), None


def runs(ref, label):
    data, err = gh(["api", f"repos/{REPO}/commits/{ref}/check-runs", "--paginate"])
    print("=" * 20, label, ref[:8], "=" * 20)
    if err:
        print("  ERR", err)
        return
    cr = data["check_runs"]
    print("  total check-runs:", data["total_count"], "fetched:", len(cr))
    print("  distinct head_sha:", sorted({c["head_sha"] for c in cr}))
    from collections import Counter
    print("  conclusions:", dict(Counter(c["conclusion"] for c in cr)))
    print("  statuses   :", dict(Counter(c["status"] for c in cr)))
    hit = [c for c in cr if "installer" in c["name"].lower()]
    print("  --- installer-extended-formats lanes (%d) ---" % len(hit))
    for c in sorted(hit, key=lambda x: x["name"]):
        print("   %-58s %-10s %-9s %s" % (c["name"], c["status"], c["conclusion"],
                                          c["completed_at"]))
    ci = [c for c in cr if c["name"] in ("CI Success", "ci-success", "PR Title")]
    print("  --- gate rollup lanes (%d) ---" % len(ci))
    for c in ci:
        print("   %-58s %-10s %-9s" % (c["name"], c["status"], c["conclusion"]))
    print()


runs(HEAD, "PR head")
runs(MERGE, "merged main")

print("=" * 20, "branch protection: main", "=" * 20)
d, err = gh(["api", f"repos/{REPO}/branches/main"])
if err:
    print("  ERR", err)
else:
    p = d.get("protection") or {}
    print("  enabled:", p.get("enabled"))
    print("  required_status_checks:", json.dumps(p.get("required_status_checks"))[:400])

print()
print("=" * 20, "rulesets for main", "=" * 20)
d, err = gh(["api", f"repos/{REPO}/rules/branches/main"])
if err:
    print("  ERR", err)
else:
    for r in d:
        print("  ruleset id=%s name=%s enforcement=%s" % (r.get("id"), r.get("name"),
                                                          r.get("enforcement")))
        for rule in r.get("rules", []):
            if rule.get("type") == "required_status_checks":
                print("    required contexts:", json.dumps(rule.get("parameters"))[:500])
