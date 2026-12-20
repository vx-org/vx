import json, subprocess, hashlib

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    try:
        return json.loads(r.stdout)
    except Exception:
        return None

PRS = [("dcc-mcp/dcc-mcp-core", 2619, "d94b63916d76be45aa1cdd58bd185f04c16004c2", "36779afc0945a4429e5a4885bc983676ded34a34"),
       ("dcc-mcp/dcc-mcp-photoshop", 136, "15f69c58c4dded20e87691ce7724de05a5cb2beb", "c615ad79dc982c771a801bd27ec504355387486b"),
       ("dcc-mcp/dcc-cua", 305, "c9d792ba807937c9153e5892f8f82d4771379117", "41fe461c0f7fd9c0166813d76ca7a03c0df3f700")]

for repo, n, head, base in PRS:
    cmp_ = gh(["api", f"repos/{repo}/compare/{base}...{head}", "--paginate"])
    cmpfiles = (cmp_ or {}).get("files", [])
    cmp_parts = [f["filename"] + "\t" + (f.get("patch") or "") for f in cmpfiles]
    cmp_fp = hashlib.sha256("\n".join(sorted(cmp_parts)).encode("utf-8")).hexdigest()
    files = gh(["api", f"repos/{repo}/pulls/{n}/files", "--paginate"])
    p_parts = [f["filename"] + "\t" + (f.get("patch") or "") for f in files]
    p_fp = hashlib.sha256("\n".join(sorted(p_parts)).encode("utf-8")).hexdigest()
    print(f"{repo}#{n}")
    print(f"   compare/  -> {len(cmpfiles)} files, fp={cmp_fp[:16]}  (ahead_by={(cmp_ or {}).get('ahead_by')}, behind_by={(cmp_ or {}).get('behind_by')})")
    print(f"   pulls/n   -> {len(files)} files, fp={p_fp[:16]}")
