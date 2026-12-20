import json, os, re, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
prev = json.load(open(os.path.join(OUT, "scan_runs2.json"), encoding="utf-8"))

def api(args, raw=False):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return None, r.stderr.strip()[:200]
    return (r.stdout, None) if raw else (json.loads(r.stdout), None)

STRIP = re.compile(r"\x1b\[[0-9;]*m")

def cnt(stripped, name):
    p = len(re.findall(r"PASS \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::" + name, stripped))
    f = len(re.findall(r"FAIL \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::" + name, stripped))
    t = len(re.findall(r"TRY \d+ FAIL \[[^\]]*\][^\n]*go::" + name, stripped))
    return p, f, t

rows = []
for f in prev:
    log, err = api([f"repos/loonghao/vx/actions/jobs/{f['job_id']}/logs"], raw=True)
    rec = {k: f[k] for k in ("created", "branch", "sha", "conclusion", "job_id", "run_id", "url")}
    if err or not log or "BlobNotFound" in log[:200]:
        rec["state"] = "unavailable"; rows.append(rec); print(rec["created"], "unavailable"); continue
    s = STRIP.sub("", log)
    rec["vet"] = cnt(s, "test_go_vet")
    rec["syn"] = cnt(s, "test_go_run_syntax_error")
    rec["hello"] = cnt(s, "test_go_run_hello")
    rec["gorun_hello_pass"] = len(re.findall(r"PASS \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::test_go_run_hello", s))
    rec["notool"] = len(re.findall(r"no such tool", s))
    # any go version string in log
    gv = sorted(set(re.findall(r"go version go([\d.]+)", s)))
    rec["go_versions_seen"] = gv[:6]
    rows.append(rec)
    print(f"{rec['created']} {rec['sha']} {rec['conclusion']:8s} vet(P,F,T)={rec['vet']} syn(P,F,T)={rec['syn']} "
          f"hello={rec['hello']} notool={rec['notool']} gv={rec['go_versions_seen']}")

json.dump(rows, open(os.path.join(OUT, "scan_runs4.json"), "w", encoding="utf-8"), indent=1)
print("done")
