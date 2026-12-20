import json, subprocess, base64

def gh_text(args):
    return subprocess.run(["gh"] + args, capture_output=True, text=True,
                          encoding="utf-8", errors="replace").stdout

def gh_json(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    try:
        return json.loads(r.stdout)
    except Exception:
        return {"_raw": r.stdout[:200]}

PRS = [("dcc-mcp/dcc-mcp-core", "d94b63916d76be45aa1cdd58bd185f04c16004c2"),
       ("dcc-mcp/dcc-mcp-photoshop", "15f69c58c4dded20e87691ce7724de05a5cb2beb"),
       ("dcc-mcp/dcc-cua", "c9d792ba807937c9153e5892f8f82d4771379117")]

for repo, head in PRS:
    tree = gh_json(["api", f"repos/{repo}/git/trees/{head}?recursive=1"])
    paths = [e["path"] for e in tree.get("tree", [])
             if e["path"].startswith(".github/workflows/")
             and e["path"].endswith((".yml", ".yaml"))]
    print("=" * 70)
    print(f"{repo}: {len(paths)} workflow files")
    seen = {}
    for p in paths:
        b64 = gh_text(["api", f"repos/{repo}/contents/{p}?ref={head}", "-q", ".content"])
        try:
            txt = base64.b64decode("".join(b64.split())).decode("utf-8", errors="replace")
        except Exception:
            continue
        for i, line in enumerate(txt.splitlines(), 1):
            s = line.strip()
            if "actions/checkout@" in s:
                seen.setdefault(s.split("#")[0].strip(), []).append(f"{p}:{i}")
            if "vx lock" in s or "vx.lock" in s:
                if "vx-lock-guard" not in p:
                    print("   [other vx.lock usage]", p, "L%d" % i, s[:100])
    for k, v in sorted(seen.items(), key=lambda x: -len(x[1])):
        print(f"   {k}  x{len(v)}   e.g. {v[0]}")

    # duplicated guard workflow already present?
    if ".github/workflows/vx-lock-guard.yml" in paths:
        print("   vx-lock-guard.yml present (this PR adds it)")
