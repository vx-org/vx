import subprocess, json, io, os

REPO = "loonghao/vx"
PR = 1175
HEAD = "ddacb046667b3dfe424baeb85cc033f8c1c86c6f"
out = io.open(r"P:\monica\issues\i-01a0e9172ed1\agents\a-32ae990e957f\workdir\ci1175.out.txt",
              "w", encoding="utf-8", newline="")
def p(*a):
    out.write(" ".join(str(x) for x in a) + "\n")

def api(path, method="GET"):
    r = subprocess.run(["gh", "api", "-X", method, "repos/%s/%s" % (REPO, path)],
                       capture_output=True)
    return r.returncode, r.stdout.decode("utf-8", "replace"), r.stderr.decode("utf-8", "replace")

rc, so, se = api("commits/%s/status" % HEAD)
p("== combined status for %s (rc=%d)" % (HEAD, rc))
if rc == 0:
    d = json.loads(so)
    p("  state:", d.get("state"), "total:", len(d.get("statuses", [])))
    for s in d.get("statuses", []):
        p("   -", s.get("context"), s.get("state"))

rc, so, se = api("commits/%s/check-runs?per_page=100" % HEAD)
p("\n== check-runs for head (rc=%d)" % rc)
if rc == 0:
    d = json.loads(so)
    runs = d.get("check_runs", [])
    p("  total_count:", d.get("total_count"), "returned:", len(runs))
    agg = {}
    for c in runs:
        agg.setdefault((c.get("status"), c.get("conclusion")), []).append(c.get("name"))
    for k in sorted(agg, key=lambda x: str(x)):
        p("  %-28s x%d" % (str(k), len(agg[k])))
    for c in runs:
        p("   - [%s/%s] %s" % (c.get("status"), c.get("conclusion"), c.get("name")))

rc, so, se = api("branches/main/protection")
p("\n== branch protection main (rc=%d)" % rc)
if rc == 0:
    d = json.loads(so)
    p("  required_status_checks:", json.dumps(d.get("required_status_checks"), ensure_ascii=False)[:1200])
    p("  enforce_admins:", d.get("enforce_admins"))
else:
    p("  err:", se[:400])

q = """
query($owner:String!,$repo:String!,$pr:Int!){
  repository(owner:$owner,name:$repo){
    pullRequest(number:$pr){
      reviewThreads(first:50){
        nodes{ id isResolved isOutdated
          comments(first:10){ nodes{ author{login} createdAt body } } }
      }
      reviews(first:50){ nodes{ author{login} state submittedAt body } }
      comments(first:50){ nodes{ author{login} createdAt body } }
      latestReviews(first:20){ nodes{ author{login} state } }
    }
  }
}
"""
r = subprocess.run(["gh", "api", "graphql", "-f", "query=" + q, "-F", "owner=loonghao",
                    "-F", "repo=vx", "-F", "pr=%d" % PR], capture_output=True)
p("\n== graphql reviewThreads/reviews (rc=%d)" % r.returncode)
if r.returncode == 0:
    d = json.loads(r.stdout.decode("utf-8", "replace"))
    prn = d["data"]["repository"]["pullRequest"]
    for t in prn["reviewThreads"]["nodes"]:
        cs = t["comments"]["nodes"]
        first = cs[0]["body"][:300].replace("\n", " ") if cs else ""
        p("  thread resolved=%s outdated=%s by=%s :: %s" % (
            t["isResolved"], t["isOutdated"],
            cs[0]["author"]["login"] if cs and cs[0]["author"] else "?", first))
    p("  -- reviews --")
    for rv in prn["reviews"]["nodes"]:
        p("  review by=%s state=%s at=%s body=%s" % (
            rv["author"]["login"] if rv["author"] else "?", rv["state"], rv["submittedAt"],
            (rv["body"] or "")[:200].replace("\n", " ")))
    p("  -- issue comments --")
    for c in prn["comments"]["nodes"]:
        p("  comment by=%s at=%s :: %s" % (
            c["author"]["login"] if c["author"] else "?", c["createdAt"],
            (c["body"] or "")[:300].replace("\n", " ")))
else:
    p("  err:", r.stderr.decode("utf-8", "replace")[:800])

out.close()
print("done")
