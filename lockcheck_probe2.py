import os, shutil, subprocess, tempfile, re, pathlib, base64, json

def gh_text(args):
    return subprocess.run(["gh"] + args, capture_output=True, text=True,
                          encoding="utf-8", errors="replace").stdout

CANDIDATES = [
    ("dcc-mcp/dcc-mcp-photoshop", "15f69c58c4dded20e87691ce7724de05a5cb2beb"),
    ("dcc-mcp/dcc-cua", "c9d792ba807937c9153e5892f8f82d4771379117"),
    ("dcc-mcp/dcc-mcp-core", "d94b63916d76be45aa1cdd58bd185f04c16004c2"),
]

def fetch(repo, ref, path):
    b64 = gh_text(["api", f"repos/{repo}/contents/{path}?ref={ref}", "-q", ".content"])
    try:
        return base64.b64decode("".join(b64.split())).decode("utf-8")
    except Exception:
        return None

base = pathlib.Path(tempfile.mkdtemp(prefix="lockprobe2_"))
work = base / "r"
work.mkdir()

picked = None
for repo, ref in CANDIDATES:
    toml = fetch(repo, ref, "vx.toml")
    lock = fetch(repo, ref, "vx.lock")
    if not toml or not lock:
        print(f"{repo}: fetch failed"); continue
    (work / "vx.toml").write_text(toml, encoding="utf-8")
    (work / "vx.lock").write_text(lock, encoding="utf-8")
    r = subprocess.run(["vx", "lock", "--check"], cwd=work, capture_output=True,
                       text=True, encoding="utf-8", errors="replace")
    print(f"{repo}: baseline exit={r.returncode} :: {(r.stdout+r.stderr).strip().splitlines()[-1:] }")
    if r.returncode == 0:
        picked = (repo, toml, lock)
        break
if not picked:
    print("NO CLEAN BASELINE FOUND"); shutil.rmtree(base, ignore_errors=True); raise SystemExit(1)

repo, toml, lock = picked
print(f"\n>>> using clean baseline from {repo}\n")

def probe(case):
    r = subprocess.run(["vx", "lock", "--check"], cwd=work, capture_output=True,
                       text=True, encoding="utf-8", errors="replace")
    tail = [l for l in (r.stdout + r.stderr).strip().splitlines() if l.strip()][-1:]
    print(f"[exit {r.returncode}]  {case}")
    print(f"          last: {tail[0] if tail else ''}")
    print()
    return r.returncode

probe("A. baseline as committed")

os.remove(work / "vx.lock")
probe("B. vx.lock deleted  <-- the hole the PR's `test -f` closes")
(work / "vx.lock").write_text(lock, encoding="utf-8")

m = re.search(r'^(\s*)(\w[\w-]*)\s*=\s*"([^"]+)"', toml, re.M)
drifted = toml.replace(m.group(0), m.group(0).replace(m.group(3), m.group(3) + ".drifted"), 1)
(work / "vx.toml").write_text(drifted, encoding="utf-8")
probe(f"C. vx.toml spec drifted ({m.group(0).strip()})")
(work / "vx.toml").write_text(toml, encoding="utf-8")

m2 = re.search(r'^version = "([^"]+)"', lock, re.M)
(work / "vx.lock").write_text(lock.replace(m2.group(0), 'version = "0.0.1-tampered"', 1), encoding="utf-8")
probe(f"D. resolved version in vx.lock tampered ({m2.group(0)} -> 0.0.1-tampered)")
(work / "vx.lock").write_text(lock, encoding="utf-8")

p = re.search(r'^platform = "([^"]+)"', lock, re.M)
if p:
    (work / "vx.lock").write_text(lock.replace(p.group(0), 'platform = "x86_64-unknown-linux-gnu"', 1), encoding="utf-8")
    probe(f"E. platform metadata changed ({p.group(1)} -> linux) in lock; guard runs on ubuntu")
    (work / "vx.lock").write_text(lock, encoding="utf-8")

# F: add a brand-new tool to vx.toml that is absent from the lock
(work / "vx.toml").write_text(toml + '\n[tools]\nripgrep = "14"\n', encoding="utf-8")
probe("F. new tool added to vx.toml, absent from lock")
(work / "vx.toml").write_text(toml, encoding="utf-8")

shutil.rmtree(base, ignore_errors=True)
