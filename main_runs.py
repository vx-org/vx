import json, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"

def api(args):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    return r.returncode, r.stdout, r.stderr

code, out, err = api(["repos/loonghao/vx/actions/runs?branch=main&per_page=15&status=completed"])
if code != 0:
    print("ERR", err[:500])
    raise SystemExit(1)

d = json.loads(out)
rows = []
for r in d.get("workflow_runs", []):
    rows.append({
        "id": r["id"], "created_at": r["created_at"], "conclusion": r["conclusion"],
        "head_sha": r["head_sha"][:12], "name": r["name"],
        "url": r["html_url"],
    })
with open(OUT + r"\main_runs.json", "w", encoding="utf-8") as f:
    json.dump(rows, f, indent=1)
for x in rows:
    print(x["created_at"], x["conclusion"], x["head_sha"], x["name"], x["url"])
