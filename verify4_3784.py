import json, subprocess, hashlib

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    try:
        return json.loads(r.stdout)
    except Exception:
        return None

CLAIM = {
    "core#2619":     ("dcc-mcp/dcc-mcp-core", 2619, "d94b63916d76be45aa1cdd58bd185f04c16004c2",
                      "6549edc32904490002242fd7d5db4a3de98c430e"),
    "photoshop#136": ("dcc-mcp/dcc-mcp-photoshop", 136, "15f69c58c4dded20e87691ce7724de05a5cb2beb",
                      "2c4b7a0355b9037c755b5088132b22c440912fdc"),
    "dcc-cua#305":   ("dcc-mcp/dcc-cua", 305, "c9d792ba807937c9153e5892f8f82d4771379117",
                      "c30650c914b3ce45859fd2e79d0842aaed9345de"),
}
TARGET = ".github/workflows/vx-lock-guard.yml"

for label, (repo, n, head, claimed_blob) in CLAIM.items():
    print("=" * 70)
    print(label)
    p = gh(["pr", "view", str(n), "--repo", repo, "--json", "state,mergedAt,headRefOid,mergeable,mergeStateStatus"])
    print(f"  state={p['state']} mergedAt={p['mergedAt']} head={p['headRefOid']}")
    print(f"  head unchanged: {p['headRefOid'] == head}")
    print(f"  mergeable={p['mergeable']} merge_state={p['mergeStateStatus']}")

    # authoritative blob SHA from the commit tree
    tree = gh(["api", f"repos/{repo}/git/trees/{head}?recursive=1"])
    entry = [e for e in tree.get("tree", []) if e["path"] == TARGET]
    got = entry[0]["sha"] if entry else None
    print(f"  blob  actual  = {got}")
    print(f"  blob  claimed = {claimed_blob}")
    print(f"  BLOB MATCH: {got == claimed_blob}   size={entry[0].get('size') if entry else '?'}")

    # re-derive blob from raw content as an independent cross-check
    raw = subprocess.run(["gh", "api", f"repos/{repo}/contents/{TARGET}?ref={head}", "-q", ".content"],
                         capture_output=True, text=True, encoding="utf-8", errors="replace").stdout
    import base64
    data = base64.b64decode("".join(raw.split()))
    derived = hashlib.sha1(b"blob " + str(len(data)).encode() + b"\x00" + data).hexdigest()
    print(f"  blob from content = {derived}  MATCH: {derived == got == claimed_blob}")
    print(f"  line count: {len(data.decode('utf-8').splitlines())}")

    # fingerprint re-check vs what I approved
    files = gh(["api", f"repos/{repo}/pulls/{n}/files", "--paginate"])
    parts = [f["filename"] + "\t" + (f.get("patch") or "") for f in files]
    fp = hashlib.sha256("\n".join(sorted(parts)).encode("utf-8")).hexdigest()
    print(f"  pulls/n fp = {fp}")

    # late AI-reviewer findings?
    owner, name = repo.split("/")
    q = """
    query { repository(owner:"%s", name:"%s") { pullRequest(number:%d) {
      reviewThreads(first:50){ nodes{ isResolved isOutdated path
        comments(first:3){ nodes{ author{login} body originalCommit{oid} } } } }
      reviews(first:20){ nodes{ author{login} state } }
    } } }
    """ % (owner, name, n)
    r = subprocess.run(["gh", "api", "graphql", "-f", f"query={q}"],
                       capture_output=True, text=True, encoding="utf-8", errors="replace")
    try:
        pr = json.loads(r.stdout)["data"]["repository"]["pullRequest"]
        th = pr["reviewThreads"]["nodes"]
        print(f"  reviewThreads={len(th)} resolved={sum(1 for t in th if t['isResolved'])} unresolved={sum(1 for t in th if not t['isResolved'])}")
        for t in th:
            c = t["comments"]["nodes"][0]
            print(f"    - [{c['author']['login']}] resolved={t['isResolved']} outdated={t['isOutdated']} "
                  f"commit={(c.get('originalCommit') or {}).get('oid','')[:8]} :: {c['body'][:120]!r}")
        print(f"  reviews: {[(rv['author']['login'], rv['state']) for rv in pr['reviews']['nodes']]}")
    except Exception as e:
        print("  thread query failed:", str(e)[:120], r.stdout[:200])
