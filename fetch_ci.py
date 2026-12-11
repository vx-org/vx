import base64, json, subprocess, os

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
REF = "f7e3382840f34e048467fffed38d6c1b7f738292"

def get(path, ref=REF):
    r = subprocess.run(["gh", "api", f"repos/loonghao/vx/contents/{path}?ref={ref}"],
                       capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return None, r.stderr.strip()[:300]
    d = json.loads(r.stdout)
    if "content" not in d:
        return None, "no content"
    return base64.b64decode(d["content"]).decode("utf-8", "replace"), None

msgs = []
for p in [".github/workflows/ci.yml", "justfile", "vx.toml",
          "crates/vx-cli/tests/common/mod.rs"]:
    t, e = get(p)
    if e:
        msgs.append(f"!! {p}: {e}")
        continue
    fn = os.path.join(OUT, p.replace("/", "_"))
    with open(fn, "w", encoding="utf-8") as f:
        f.write(t)
    msgs.append(f"ok {p} -> {os.path.basename(fn)} ({len(t.splitlines())} lines)")

with open(os.path.join(OUT, "fetch_ci.out"), "w", encoding="utf-8") as f:
    f.write("\n".join(msgs))
print("\n".join(msgs))
