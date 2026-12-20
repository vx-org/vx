import json, os, re, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
prev = json.load(open(os.path.join(OUT, "scan_runs2.json"), encoding="utf-8"))

def api(args, raw=False):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return None, r.stderr.strip()[:200]
    return (r.stdout, None) if raw else (json.loads(r.stdout), None)

rows = []
for f in prev:
    log, err = api([f"repos/loonghao/vx/actions/jobs/{f['job_id']}/logs"], raw=True)
    rec = {k: f[k] for k in ("created", "branch", "sha", "conclusion", "job_id", "run_id", "url")}
    if err or not log or "BlobNotFound" in log[:200]:
        rec["log_state"] = "unavailable"
        rows.append(rec); print(rec["created"], "unavailable"); continue

    def cnt(name):
        p = len(re.findall(r"PASS \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::" + name, log))
        fl = len(re.findall(r"FAIL \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::" + name, log))
        tr = len(re.findall(r"TRY \d+ FAIL[^\)]*\)\s+vx-cli::tool_e2e_tests go::" + name, log))
        return p, fl, tr

    rec["vet"] = cnt("test_go_vet")
    rec["syn"] = cnt("test_go_run_syntax_error")
    rec["hello"] = cnt("test_go_run_hello")
    rec["flaky"] = len(re.findall(r"FLAKY", log))
    # ~/.vx cache state
    miss = re.search(r"Cache not found for input keys: (Linux-vx-tools-test-[^\n]*)", log)
    hit = re.search(r"Cache restored from key: (Linux-vx-tools-test-[^\n]*)", log)
    rec["vx_cache"] = ("MISS " + miss.group(1)[:60]) if miss else (("HIT " + hit.group(1)[:60]) if hit else "unknown")
    rec["no_such_tool"] = len(re.findall(r"no such tool", log))
    rows.append(rec)
    print(f"{rec['created']} {rec['sha']} {rec['conclusion']:8s} vet(P,F,T)={rec['vet']} "
          f"syn(P,F,T)={rec['syn']} hello={rec['hello']} FLAKY={rec['flaky']} "
          f"notool={rec['no_such_tool']} {rec['vx_cache']}")

json.dump(rows, open(os.path.join(OUT, "scan_runs3.json"), "w", encoding="utf-8"), indent=1)
print("done")
