import json, os, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
BASE = "b9dd8fedbd9c2ae920d10a5741d56791da8fa829"   # 22:22 run, go tests PASSED
HEAD = "f7e3382840f34e048467fffed38d6c1b7f738292"   # 14:17 run, go tests FAILED

def api(args):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if r.returncode != 0:
        raise SystemExit("ERR " + r.stderr[:400])
    return json.loads(r.stdout)

d = api([f"repos/loonghao/vx/compare/{BASE}...{HEAD}"])
lines = [f"status={d.get('status')} ahead={d.get('ahead_by')} behind={d.get('behind_by')} "
         f"total_commits={d.get('total_commits')} files={len(d.get('files', []))}"]
for c in d.get("commits", []):
    lines.append(f"commit {c['sha'][:12]} {c['commit']['author']['date']} {c['commit']['message'].splitlines()[0][:110]}")
lines.append("--- files ---")
for f in d.get("files", []):
    lines.append(f"{f['status']:8s} +{f.get('additions')} -{f.get('deletions')} {f['filename']}")

open(os.path.join(OUT, "compare.out"), "w", encoding="utf-8").write("\n".join(lines))
print("\n".join(lines))
