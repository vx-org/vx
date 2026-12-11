import json, subprocess

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return {"_error": (r.stderr or "").strip()[:200]}
    try:
        return json.loads(r.stdout)
    except Exception:
        return r.stdout

# 1. does the pinned SHA in dcc-cua#305 match actions/checkout v7?
for tag in ["v7", "v6", "v4"]:
    r = gh(["api", f"repos/actions/checkout/git/ref/tags/{tag}"])
    print(f"actions/checkout {tag} ->", r.get("object", {}).get("sha") if isinstance(r, dict) else r)
r = gh(["api", "repos/actions/checkout/commits/3d3c42e5aac5ba805825da76410c181273ba90b1"])
print("pinned commit 3d3c42e5 date:", r.get("commit", {}).get("committer", {}).get("date") if isinstance(r, dict) else r)

# 2. existing actions/checkout convention per repo (sample of workflow files)
PRS = [("dcc-mcp/dcc-mcp-core", "d94b63916d76be45aa1cdd58bd185f04c16004c2"),
       ("dcc-mcp/dcc-mcp-photoshop", "15f69c58c4dded20e87691ce7724de05a5cb2beb"),
       ("dcc-mcp/dcc-cua", "c9d792ba807937c9153e5892f8f82d4771379117")]
for repo, head in PRS:
    tree = gh(["api", f"repos/{repo}/git/trees/{head}?recursive=1"])
    if isinstance(tree, dict) and tree.get("truncated") is False:
        paths = [e["path"] for e in tree["tree"] if e["path"].startswith(".github/workflows/")
                 and (e["path"].endswith(".yml") or e["path"].endswith(".yaml"))]
    else:
        paths = []
    print("=" * 60)
    print(repo, "workflow files:", len(paths))
    seen = {}
    for p in paths:
        c = subprocess.run(["gh", "api", f"repos/{repo}/contents/{p}?ref={head}", "-q", ".content"],
                           capture_output=True, text=True, encoding="utf-8", errors="replace").stdout
        for line in c.splitlines():
            if "actions/checkout@" in line:
                key = line.strip()
                seen.setdefault(key, []).append(p)
    for k, v in sorted(seen.items()):
        print(f"   {k}   <- {len(v)} file(s)  e.g. {v[0]}")

# 3. vx.lock header: which vx wrote it
for repo, head in PRS:
    c = subprocess.run(["gh", "api", f"repos/{repo}/contents/vx.lock?ref={head}", "-q", ".content"],
                       capture_output=True, text=True, encoding="utf-8", errors="replace").stdout
    import base64
    try:
        txt = base64.b64decode("".join(c.split())).decode("utf-8", errors="replace")
    except Exception:
        txt = c
    print("=" * 60)
    print(f"--- {repo} vx.lock (first 12 lines) ---")
    print("\n".join(txt.splitlines()[:12]))
