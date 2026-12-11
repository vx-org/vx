import base64, json, os, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
BASE = "b9dd8fedbd9c2ae920d10a5741d56791da8fa829"
HEAD = "f7e3382840f34e048467fffed38d6c1b7f738292"
WANT = ["vx.toml",
        "crates/vx-resolver/src/executor/environment.rs",
        "crates/vx-resolver/src/executor/fallback.rs",
        "crates/vx-providers/rust/provider.star"]

def api(args, raw=False):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return None
    return r.stdout if raw else json.loads(r.stdout)

def file_at(path, ref):
    d = api([f"repos/loonghao/vx/contents/{path}?ref={ref}"])
    if not d or "content" not in d:
        return None
    return base64.b64decode(d["content"]).decode("utf-8", "replace")

msgs = []
d = api([f"repos/loonghao/vx/compare/{BASE}...{HEAD}"])
patches = {f["filename"]: f.get("patch") for f in d.get("files", [])}

for p in WANT:
    fn = "PATCH_" + p.replace("/", "_") + ".txt"
    body = patches.get(p)
    if body is None:
        # fall back to full file at both refs
        a = file_at(p, BASE); b = file_at(p, HEAD)
        body = (f"<<< {p} @ {BASE[:12]} >>>\n" + (a or "<missing>") +
                f"\n\n<<< {p} @ {HEAD[:12]} >>>\n" + (b or "<missing>"))
        msgs.append(f"{p}: full-file fallback ({'both' if a and b else 'partial'})")
    else:
        msgs.append(f"{p}: patch ({len(body.splitlines())} lines)")
    open(os.path.join(OUT, fn), "w", encoding="utf-8").write(body)

open(os.path.join(OUT, "patches.out"), "w", encoding="utf-8").write("\n".join(msgs))
print("\n".join(msgs))
