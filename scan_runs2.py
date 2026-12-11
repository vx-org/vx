import json, os, re, subprocess, sys

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
TARGET_JOB = "Test (Linux-x86_64) - Targeted"
MAX_LOGS = 12
SINCE = "2026-09-21"

def api(args, raw=False):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return None, r.stderr.strip()[:300]
    if raw:
        return r.stdout, None
    try:
        return json.loads(r.stdout), None
    except Exception as e:
        return None, f"json {e}"

runs = []
for page in range(1, 5):
    d, err = api([f"repos/loonghao/vx/actions/runs?per_page=100&page={page}"
                  f"&created=%3E{SINCE}"])
    if err:
        print("ERR page", page, err); break
    wr = d.get("workflow_runs", [])
    if not wr:
        break
    runs.extend(wr)
    if len(wr) < 100:
        break

print("total runs fetched:", len(runs))
ci = [r for r in runs if r["name"] == "CI"]
print("CI runs:", len(ci))

found = []
for r in ci:
    if len(found) >= MAX_LOGS:
        break
    jd, err = api([f"repos/loonghao/vx/actions/runs/{r['id']}/jobs?per_page=100"])
    if err:
        print("ERR jobs", r["id"], err); continue
    for j in jd.get("jobs", []):
        if j["name"] == TARGET_JOB and j["status"] == "completed":
            found.append({"run_id": r["id"], "job_id": j["id"],
                          "created": r["created_at"], "branch": r["head_branch"],
                          "sha": r["head_sha"][:12], "conclusion": j["conclusion"],
                          "url": r["html_url"]})
            break

print("candidate jobs:", len(found))
results = []
for f in found:
    log, err = api([f"repos/loonghao/vx/actions/jobs/{f['job_id']}/logs"], raw=True)
    rec = dict(f)
    if err:
        rec["log_state"] = "err: " + err[:200]
    elif len(log.splitlines()) <= 5 or "BlobNotFound" in log[:200]:
        rec["log_state"] = "unavailable"
    else:
        rec["log_state"] = "ok"
        rec["bytes"] = len(log)
        for k, p in {"synFAIL": r"test_go_run_syntax_error \.\.\. FAILED",
                     "synOK": r"test_go_run_syntax_error \.\.\. ok",
                     "vetFAIL": r"test_go_vet \.\.\. FAILED",
                     "vetOK": r"test_go_vet \.\.\. ok",
                     "noTool": r"no such tool"}.items():
            rec[k] = len(re.findall(p, log))
        m = re.search(r"^.*no such tool.*$", log, re.M)
        rec["sample"] = m.group(0)[-200:] if m else ""
        # any go version evidence
        ms = re.findall(r"go version go[\d.]+[^\n]{0,60}", log)
        rec["goversion_hits"] = sorted(set(ms))[:5]
        mg = re.findall(r"GOROOT[= ][^\n]{0,80}", log)
        rec["goroot_hits"] = sorted(set(mg))[:5]
    results.append(rec)
    print(rec["created"], rec["branch"][:40], rec["sha"], rec["conclusion"],
          rec["log_state"], "synFAIL", rec.get("synFAIL"), "vetFAIL", rec.get("vetFAIL"),
          "synOK", rec.get("synOK"), "vetOK", rec.get("vetOK"))
    if rec.get("goroot_hits"):
        print("   GOROOT:", rec["goroot_hits"])

with open(os.path.join(OUT, "scan_runs2.json"), "w", encoding="utf-8") as fh:
    json.dump(results, fh, indent=1)
print("done")
