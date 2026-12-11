import json, subprocess, os

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"

def get(url):
    r = subprocess.run(["gh", "api", url], capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    return r.returncode, r.stdout, r.stderr[:300]

# go.dev JSON is not a GitHub API endpoint; use curl-free python via urllib.
import urllib.request
req = urllib.request.Request("https://go.dev/dl/?mode=json&include=all",
                             headers={"User-Agent": "curl/8"})
try:
    data = json.load(urllib.request.urlopen(req, timeout=60))
except Exception as e:
    print("ERR", e)
    raise SystemExit(1)

lines = [f"entries: {len(data)}"]
for rel in data[:8]:
    v = rel.get("version")
    stable = rel.get("stable")
    files = [f.get("filename") for f in rel.get("files", [])
             if f.get("os") == "linux" and f.get("arch") == "amd64" and f.get("kind") == "archive"]
    lines.append(f"{v} stable={stable} linux-amd64 archives={files}")
open(os.path.join(OUT, "go_versions.out"), "w", encoding="utf-8").write("\n".join(lines))
print("\n".join(lines))
