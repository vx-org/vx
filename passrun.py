import json, re, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
STRIP = re.compile(r"\x1b\[[0-9;]*m")
TARGET = "Test (Linux-x86_64) - Targeted"

def api(args):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return None
    try:
        return json.loads(r.stdout)
    except Exception:
        return None

msgs = []
for sha, tag in [("b9dd8fedbd9c2ae920d10a5741d56791da8fa829", "PASS-0927"),
                 ("f7e3382840f34e048467fffed38d6c1b7f738292", "FAIL-0928")]:
    d = api([f"repos/loonghao/vx/actions/runs?head_sha={sha}&per_page=100"])
    runs = (d or {}).get("workflow_runs", [])
    msgs.append(f"\n########## {tag} {sha[:12]} runs={len(runs)}")
    for r in runs:
        msgs.append(f"   run {r['id']} {r['name']} {r.get('conclusion')} {r.get('created_at')}")

    jd = None
    for r in runs:
        jd = api([f"repos/loonghao/vx/actions/runs/{r['id']}/jobs?per_page=100"])
        if not jd:
            continue
        jobs = [j for j in jd.get("jobs", []) if j.get("name") == TARGET]
        if jobs:
            msgs.append(f"   -> using run {r['id']} job {jobs[0]['id']} {jobs[0].get('conclusion')}")
            break
        jd = None
    if not jd:
        msgs.append("   !! no Targeted job found")
        continue

    job = jobs[0]
    logf = f"{OUT}/log_{tag}.log"
    with open(logf, "w", encoding="utf-8", errors="replace") as f:
        rr = subprocess.run(["gh", "api", f"repos/loonghao/vx/actions/jobs/{job['id']}/logs"],
                            capture_output=True, text=True, encoding="utf-8", errors="replace")
        f.write(rr.stdout or "")
    lines = open(logf, encoding="utf-8", errors="replace").read().splitlines()
    msgs.append(f"   log lines={len(lines)}")
    if len(lines) < 50:
        continue

    txt = [STRIP.sub("", l) for l in lines]
    hits = {"store_go": r"\.vx/store/go", "notool": r"no such tool",
            "goroot": r"GOROOT", "hostedtool": r"hostedtoolcache"}
    for k, pat in hits.items():
        n = sum(1 for l in txt if re.search(pat, l))
        msgs.append(f"   {k:12s} = {n}")

    for i, l in enumerate(txt):
        if re.search(r"^\s*-\s*name:\s*go\s*$", l):
            for j in range(i, min(len(txt), i + 12)):
                msgs.append(f"   GO[{j}]| {txt[j][:120]}")
            break

    for pat, lab in [(r"go::test_go_vet", "vet"), (r"go::test_go_run_syntax_error", "syn"),
                     (r"go::test_go_version", "version")]:
        for l in txt:
            if re.search(r"(PASS|FAIL|TRY \d).*" + pat, l):
                msgs.append(f"   {lab}: {l.strip()[:130]}")
                break

open(f"{OUT}/passrun.out", "w", encoding="utf-8").write("\n".join(msgs))
print("\n".join(msgs))
