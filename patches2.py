import base64, json, os, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
BASE = "b9dd8fedbd9c2ae920d10a5741d56791da8fa829"
HEAD = "f7e3382840f34e048467fffed38d6c1b7f738292"
WANT = ["crates/vx-resolver/src/executor/pipeline/stages/resolve.rs",
        "crates/vx-resolver/src/executor/pipeline/stages/ensure.rs",
        "crates/vx-resolver/src/executor/pipeline/stages/prepare.rs",
        "crates/vx-resolver/src/executor/pipeline/plan.rs",
        "crates/vx-resolver/src/executor/project_config.rs",
        "crates/vx-resolver/src/lib.rs",
        "crates/vx-resolver/src/rust_toolchain.rs",
        "crates/vx-starlark/src/provider/mod.rs"]

def api(args):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    return json.loads(r.stdout) if r.returncode == 0 else None

def file_at(path, ref):
    d = api([f"repos/loonghao/vx/contents/{path}?ref={ref}"])
    if not d or "content" not in d:
        return None
    return base64.b64decode(d["content"]).decode("utf-8", "replace")

d = api([f"repos/loonghao/vx/compare/{BASE}...{HEAD}"])
patches = {f["filename"]: f.get("patch") for f in d.get("files", [])}
msgs = []
for p in WANT:
    fn = "P2_" + p.replace("/", "_") + ".txt"
    body = patches.get(p)
    tag = "patch"
    if body is None:
        a, b = file_at(p, BASE), file_at(p, HEAD)
        body = (f"<<< {p} @ {BASE[:12]} >>>\n" + (a or "<missing>") +
                f"\n<<<END {BASE[:12]}>>>\n\n<<< {p} @ {HEAD[:12]} >>>\n" + (b or "<missing>"))
        tag = "fullfiles"
    open(os.path.join(OUT, fn), "w", encoding="utf-8").write(body)
    msgs.append(f"{tag:10s} {len(body.splitlines()):5d} lines  {p}")
open(os.path.join(OUT, "patches2.out"), "w", encoding="utf-8").write("\n".join(msgs))
print("\n".join(msgs))
