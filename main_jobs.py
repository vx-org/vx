import json, subprocess, os

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
RUN = "36438513851"

def api(args):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if r.returncode != 0:
        raise SystemExit("API ERR " + r.stderr[:600])
    return json.loads(r.stdout)

d = api([f"repos/loonghao/vx/actions/runs/{RUN}/jobs?per_page=100"])
jobs = []
for j in d.get("jobs", []):
    jobs.append({"id": j["id"], "name": j["name"], "conclusion": j["conclusion"],
                 "status": j["status"], "started_at": j.get("started_at"),
                 "html_url": j.get("html_url")})
with open(OUT + r"\main_jobs.json", "w", encoding="utf-8") as f:
    json.dump(jobs, f, indent=1)
for j in jobs:
    print(j["status"], j["conclusion"], j["id"], j["name"])
