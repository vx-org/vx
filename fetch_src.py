import base64, json, subprocess, sys, os

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
HEAD = "f7e3382840f34e048467fffed38d6c1b7f738292"

def get(path, ref=HEAD):
    r = subprocess.run(
        ["gh", "api", f"repos/loonghao/vx/contents/{path}?ref={ref}"],
        capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return None, r.stderr.strip()[:400]
    d = json.loads(r.stdout)
    if "content" not in d:
        return None, f"no content: {str(d)[:200]}"
    return base64.b64decode(d["content"]).decode("utf-8", "replace"), None

lines = []
for path in ["crates/vx-cli/tests/go/mod.rs",
             "crates/vx-providers/go/provider.star"]:
    txt, err = get(path)
    if err:
        lines.append(f"=== {path} :: ERROR {err}")
        continue
    name = path.replace("/", "_")
    with open(os.path.join(OUT, name), "w", encoding="utf-8") as f:
        f.write(txt)
    lines.append(f"=== {path} :: {len(txt.splitlines())} lines -> {name}")

with open(os.path.join(OUT, "fetch_src.out"), "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
print("\n".join(lines))
