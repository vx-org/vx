import json, os, re, subprocess, sys

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
TARGET_JOB = "Test (Linux-x86_64) - Targeted"
MAX_LOGS = 10

def api(args, raw=False):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return None, r.stderr.strip()[:400]
    if raw:
        return r.stdout, None
    try:
        return json.loads(r.stdout), None
    except Exception as e:
        return None, f"json err {e}: {r.stdout[:200]}"

# 1. recent completed runs (all branches)
d, err = api(["repos/loonghao/vx/actions/runs?per_page=100&status=completed"])
if err:
    print("ERR runs", err); sys.exit(1)

runs = d.get("workflow_runs", [])
runs = [r for r in runs if r["name"] == "CI"]
print(f"CI runs fetched: {len(runs)}")

cands = []
for r in runs:
    cands.append({"run_id": r["id"], "created": r["created_at"],
                  "conclusion": r["conclusion"], "branch": r["head_branch"],
                  "sha": r["head_sha"][:12], "url": r["html_url"]})

# 2. for each run, find the target job (completed, not skipped)
found = []
for c in cands:
    if len(found) >= MAX_LOGS:
        break
    jd, err = api([f"repos/loonghao/vx/actions/runs/{c['run_id']}/jobs?per_page=100"])
    if err:
        print("ERR jobs", c["run_id"], err); continue
    for j in jd.get("jobs", []):
        if j["name"] == TARGET_JOB and j["status"] == "completed":
            found.append({**c, "job_id": j["id"], "job_conclusion": j["conclusion"]})
            break

print(f"candidate jobs with {TARGET_JOB} completed: {len(found)}")

# 3. download logs, grep go tests + goroot hints
results = []
for f in found:
    log, err = api([f"repos/loonghao/vx/actions/jobs/{f['job_id']}/logs"], raw=True)
    rec = dict(f)
    if err:
        rec["log_err"] = err; results.append(rec); continue
    if len(log.splitlines()) <= 5 or "BlobNotFound" in log[:200]:
        rec["log_state"] = "unavailable"
    else:
        rec["log_state"] = "ok"
        rec["log_bytes"] = len(log)
        pats = {
            "syntax_error_FAIL": r"go::test_go_run_syntax_error \.\.\. FAILED",
            "syntax_error_PASS": r"go::test_go_run_syntax_error \.\.\. ok",
            "vet_FAIL": r"go::test_go_vet \.\.\. FAILED",
            "vet_PASS": r"go::test_go_vet \.\.\. ok",
            "no_such_tool": r"no such tool",
        }
        for k, p in pats.items():
            rec[k] = len(re.findall(p, log))
        # capture a no-such-tool context line
        m = re.search(r"^.*no such tool.*$", log, re.M)
        rec["sample"] = m.group(0)[:220] if m else ""
        # look for go version / install evidence
        m2 = re.search(r"^.*(go version go[0-9.]+|GOROOT=|Installing go|vx install go).*$", log, re.M)
        rec["goctx"] = m2.group(0)[:220] if m2 else ""
    results.append(rec)
    print(rec["created"], rec["branch"], rec["sha"][:12], rec["job_conclusion"],
          rec["log_state"], "| vetFAIL", rec.get("vet_FAIL"), "| synFAIL", rec.get("syntax_error_FAIL"),
          "| vetPASS", rec.get("vet_PASS"), "| synPASS", rec.get("syntax_error_PASS"))

with open(os.path.join(OUT, "scan_runs.json"), "w", encoding="utf-8") as fh:
    json.dump(results, fh, indent=1)
print("written scan_runs.json")
