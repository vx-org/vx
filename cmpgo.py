import json, re, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
# passing job (b9dd8fed, 09-27 22:22) vs failing job (f7e33828, 09-28 14:17)
JOBS = [("b9dd8fed", 108791124655), ("f7e33828", 108973895736)]
STRIP = re.compile(r"\x1b\[[0-9;]*m")

def sh(args, out):
    with open(out, "w", encoding="utf-8", errors="replace") as f:
        r = subprocess.run(args, capture_output=True, text=True,
                           encoding="utf-8", errors="replace")
        f.write(r.stdout or "")
        return r.returncode

msgs = []
for tag, jid in JOBS:
    logf = f"{OUT}/loggo_{jid}.log"
    rc = sh(["gh", "api", f"repos/loonghao/vx/actions/jobs/{jid}/logs"], logf)
    lines = open(logf, encoding="utf-8", errors="replace").read().splitlines()
    msgs.append(f"\n===== {tag} job={jid} rc={rc} lines={len(lines)} =====")
    for i, ln in enumerate(lines):
        s = STRIP.sub("", ln)
        if re.search(r'^\s*-\s*name:\s*"go"\s*$', s):
            for j in range(max(0, i - 2), min(len(lines), i + 15)):
                msgs.append(f"{j:5d}| {STRIP.sub('', lines[j])[:150]}")
            msgs.append("---")

open(f"{OUT}/cmpgo.out", "w", encoding="utf-8").write("\n".join(msgs))
print("\n".join(msgs))
