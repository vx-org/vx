import json, subprocess, hashlib, os, re
from pathlib import Path

OUT = Path(r"P:/monica/issues/i-01a0e3e6d434/agents/a-32ae990e957f/workdir/art")
OUT.mkdir(parents=True, exist_ok=True)
HEAD = "b9dd8fedbd9c2ae920d10a5741d56791da8fa829"
REPO = "loonghao/vx"

def gh(args):
    r = subprocess.run(["gh"] + args, capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit("gh failed: %s\n%s" % (args, r.stderr[:1500]))
    return r.stdout

# 1. full issue comments
d = json.loads(gh(["api", "repos/%s/issues/1165/comments" % REPO, "-X", "GET", "--paginate"]))
(OUT / "comments.txt").write_text(
    "\n\n".join("=== %s | %s ===\n%s" % (c["user"]["login"], c["created_at"], c["body"]) for c in d),
    encoding="utf-8")
print("comments: %d" % len(d))

# 2. review comments (inline) + threads via GraphQL for isResolved/isOutdated
try:
    rc = json.loads(gh(["api", "repos/%s/pulls/1165/comments" % REPO, "-X", "GET", "--paginate"]))
    (OUT / "inline_comments.txt").write_text(
        "\n\n".join("=== %s | commit=%s | orig=%s | path=%s L%s ===\n%s"
                    % (c["user"]["login"], c.get("commit_id"), c.get("original_commit_id"),
                       c.get("path"), c.get("line"), c["body"]) for c in rc),
        encoding="utf-8")
    print("inline comments: %d" % len(rc))
except SystemExit as e:
    print("inline comments fetch failed")

q = """query { repository(owner:"loonghao", name:"vx") { pullRequest(number:1165) {
  reviewThreads(first:50) { nodes { isResolved isOutdated
    comments(first:3){nodes{author{login} body createdAt}} } }
  reviews(first:20){nodes{author{login} state submittedAt body}}
} } }"""
try:
    g = json.loads(gh(["api", "graphql", "-f", "query=" + q]))
    pr = g["data"]["repository"]["pullRequest"]
    threads = pr["reviewThreads"]["nodes"]
    (OUT / "threads.json").write_text(json.dumps(pr, indent=2, ensure_ascii=False), encoding="utf-8")
    print("reviewThreads=%d resolved=%d outdated=%d reviews=%d"
          % (len(threads), sum(1 for t in threads if t["isResolved"]),
             sum(1 for t in threads if t["isOutdated"]), len(pr["reviews"]["nodes"])))
except SystemExit as e:
    print("graphql failed")

# 3. per-file patches
files, page = [], 1
while True:
    b = json.loads(gh(["api", "repos/%s/pulls/1165/files" % REPO, "-X", "GET",
                       "-f", "per_page=100", "-f", "page=%d" % page]))
    files.extend(b)
    if len(b) < 100:
        break
    page += 1
(OUT / "full.diff").write_text(
    "\n".join("diff --git a/%s b/%s\n%s\n" % (f["filename"], f["filename"], f.get("patch") or "")
              for f in files), encoding="utf-8")
print("diff written: %d files" % len(files))

# 4. raw file contents at head for key files
for p in ["crates/vx-cli/src/commands/ai.rs",
          "crates/vx-cli/tests/ai_setup_tests.rs",
          "crates/vx-cli/src/cli.rs",
          "skills/vx-repo-contract/SKILL.md",
          "justfile",
          "skills/README.md"]:
    raw = gh(["api", "repos/%s/contents/%s?ref=%s" % (REPO, p, HEAD), "-X", "GET",
              "-q", ".content"]) 
    import base64
    txt = base64.b64decode(raw.replace("\n", "")).decode("utf-8", "replace")
    name = p.replace("/", "__")
    (OUT / name).write_text(txt, encoding="utf-8")
    print("fetched %s (%d bytes)" % (p, len(txt)))
