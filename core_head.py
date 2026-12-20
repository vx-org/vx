import json, subprocess

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    try:
        return json.loads(r.stdout)
    except Exception:
        return None

p = gh(["pr", "view", "2619", "--repo", "dcc-mcp/dcc-mcp-core",
        "--json", "headRefOid,baseRefOid,mergeable,mergeStateStatus,title,state"])
print(f"head={p['headRefOid']} base={p['baseRefOid']} {p['mergeStateStatus']} state={p['state']}")

cmp_ = gh(["api", f"repos/dcc-mcp/dcc-mcp-core/compare/{p['baseRefOid']}...{p['headRefOid']}"])
if cmp_:
    print(f"ahead_by={cmp_.get('ahead_by')} behind_by={cmp_.get('behind_by')} files={len(cmp_.get('files', []))}")
    for f in cmp_.get("files", []):
        print("   changed:", f["filename"], f.get("status"), f.get("additions"), f.get("deletions"))

d = gh(["pr", "view", "2619", "--repo", "dcc-mcp/dcc-mcp-core", "--json", "statusCheckRollup"])
roll = d.get("statusCheckRollup") or []
print(f"\n{len(roll)} checks")
for c in roll:
    if c.get("__typename") == "StatusContext":
        st, concl = c.get("state"), "n/a"
    else:
        st, concl = c.get("status"), c.get("conclusion")
    if st != "COMPLETED" or (concl not in ("SUCCESS", "SKIPPED", "NEUTRAL")):
        print(f"  !! {c.get('name')}  status={st} conclusion={concl}  {c.get('detailsUrl','')}")
counts = {}
for c in roll:
    k = c.get("conclusion") or ("StatusContext:" + str(c.get("state")))
    counts[k] = counts.get(k, 0) + 1
print("counts:", counts)

guard = [c for c in roll if "vx" in (c.get("name") or "").lower()]
for g in guard:
    print("GUARD:", g.get("name"), g.get("status"), g.get("conclusion"), g.get("detailsUrl", ""))
