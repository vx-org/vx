import json, subprocess

PRS = [
    ("dcc-mcp/dcc-mcp-core", 2619, "d94b63916d76be45aa1cdd58bd185f04c16004c2"),
    ("dcc-mcp/dcc-mcp-photoshop", 136, "15f69c58c4dded20e87691ce7724de05a5cb2beb"),
    ("dcc-mcp/dcc-cua", 305, "c9d792ba807937c9153e5892f8f82d4771379117"),
]

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return {"_error": (r.stderr or "").strip()[:300]}
    try:
        return json.loads(r.stdout)
    except Exception:
        return r.stdout

def gql(query):
    r = subprocess.run(["gh", "api", "graphql", "-f", f"query={query}"],
                       capture_output=True, text=True, encoding="utf-8", errors="replace")
    if r.returncode != 0:
        return {"_error": (r.stderr or "").strip()[:300]}
    try:
        return json.loads(r.stdout)
    except Exception:
        return r.stdout

for repo, n, head in PRS:
    print("=" * 70)
    print(f"{repo}#{n}  head={head[:8]}")
    d = gh(["pr", "view", str(n), "--repo", repo, "--json", "statusCheckRollup"])
    roll = d.get("statusCheckRollup") or []
    counts = {}
    pending = []
    for c in roll:
        if c.get("__typename") == "StatusContext":
            k = "StatusContext:" + str(c.get("state"))
        else:
            k = str(c.get("conclusion"))
            if c.get("conclusion") is None:
                pending.append(c.get("name"))
        counts[k] = counts.get(k, 0) + 1
    print("  counts:", counts)
    print("  pending(in_progress/queued):", pending)
    guard = [c.get("name") for c in roll if "vx" in (c.get("name") or "").lower()]
    print("  vx-related checks:", guard)

    # review threads
    owner, name = repo.split("/")
    q = """
    query { repository(owner:"%s", name:"%s") { pullRequest(number:%d) {
      reviewThreads(first:50){ nodes{ id isResolved isOutdated path
        comments(first:5){ nodes{ author{login} body createdAt originalCommit{oid} } } } }
      reviews(first:20){ nodes{ author{login} state body submittedAt } }
      comments(first:20){ nodes{ author{login} body createdAt } }
    } } }
    """ % (owner, name, n)
    g = gql(q)
    pr = (g.get("data") or {}).get("repository", {}).get("pullRequest") or g
    threads = pr.get("reviewThreads", {}).get("nodes", [])
    print(f"  reviewThreads={len(threads)}")
    for t in threads:
        cs = t["comments"]["nodes"]
        first = cs[0] if cs else {}
        body = (first.get("body") or "").replace("\n", " ")
        print(f"    - resolved={t['isResolved']} outdated={t['isOutdated']} path={t['path']} "
              f"author={ (first.get('author') or {}).get('login') } commit={(first.get('originalCommit') or {}).get('oid','')[:8]} :: {body[:180]}")
    for r_ in pr.get("reviews", {}).get("nodes", []):
        b = (r_.get("body") or "").replace("\n", " ")
        print(f"    REVIEW author={(r_.get('author') or {}).get('login')} state={r_.get('state')} :: {b[:160]}")
    for c in pr.get("comments", {}).get("nodes", []):
        b = (c.get("body") or "").replace("\n", " ")
        print(f"    ISSUE-COMMENT author={(c.get('author') or {}).get('login')} :: {b[:160]}")

    # does vx.toml / vx.lock exist at head?
    tree = gh(["api", f"repos/{repo}/git/trees/{head}?recursive=0"])
    entries = [e["path"] for e in (tree.get("tree") or [])]
    print("  root has vx.toml:", "vx.toml" in entries, "| vx.lock:", "vx.lock" in entries,
          "| workflows dir present:", any(e["path"] == ".github" for e in (tree.get("tree") or [])))
