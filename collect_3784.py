import json, subprocess, hashlib, sys

PRS = [
    ("dcc-mcp/dcc-mcp-core", 2619),
    ("dcc-mcp/dcc-mcp-photoshop", 136),
    ("dcc-mcp/dcc-cua", 305),
]

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return {"_error": r.stderr.strip()[:400], "_rc": r.returncode}
    try:
        return json.loads(r.stdout)
    except Exception:
        return r.stdout

out = {}
for repo, n in PRS:
    rec = {}
    api = f"repos/{repo}/pulls/{n}"
    p = gh(["api", api])
    rec["title"] = p.get("title")
    rec["state"] = p.get("state")
    rec["merged_at"] = p.get("merged_at")
    rec["head"] = p.get("head", {}).get("sha")
    rec["base_sha"] = p.get("base", {}).get("sha")
    rec["mergeable"] = p.get("mergeable")
    rec["mergeable_state"] = p.get("mergeable_state")

    files = gh(["api", f"{api}/files", "--paginate"])
    if isinstance(files, list):
        parts = [f["filename"] + "\t" + (f.get("patch") or "") for f in files]
        rec["fp_pulls"] = hashlib.sha256("\n".join(sorted(parts)).encode("utf-8")).hexdigest()
        rec["files"] = [(f["filename"], f.get("additions"), f.get("deletions"), f.get("status")) for f in files]
        rec["patch"] = "\n".join((f.get("patch") or "") for f in files)
    else:
        rec["files"] = files
    out[f"{repo}#{n}"] = rec

print(json.dumps({k: {kk: vv for kk, vv in v.items() if kk != "patch"} for k, v in out.items()}, indent=1))
print("=== PATCHES ===")
for k, v in out.items():
    print(f"----- {k} -----")
    print(v.get("patch"))
