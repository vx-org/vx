import shutil, subprocess, tempfile, re, pathlib, base64

def gh_text(args):
    return subprocess.run(["gh"] + args, capture_output=True, text=True,
                          encoding="utf-8", errors="replace").stdout

repo, ref = "dcc-mcp/dcc-mcp-photoshop", "15f69c58c4dded20e87691ce7724de05a5cb2beb"

def fetch(path):
    b64 = gh_text(["api", f"repos/{repo}/contents/{path}?ref={ref}", "-q", ".content"])
    return base64.b64decode("".join(b64.split())).decode("utf-8")

base = pathlib.Path(tempfile.mkdtemp(prefix="lockprobe3_"))
work = base / "r"; work.mkdir()
toml, lock = fetch("vx.toml"), fetch("vx.lock")
(work / "vx.toml").write_text(toml, encoding="utf-8")
(work / "vx.lock").write_text(lock, encoding="utf-8")

print("--- vx.toml [tools] section ---")
seg = toml[toml.find("[tools]"):]
print("\n".join(seg.splitlines()[:10]))
print()
print("--- vx.lock [tools.*] keys ---")
print(", ".join(sorted(set(re.findall(r'\[tools\.([\w.-]+)\]', lock)))))
print()

def probe(case):
    r = subprocess.run(["vx", "lock", "--check"], cwd=work, capture_output=True,
                       text=True, encoding="utf-8", errors="replace")
    lines = [l for l in (r.stdout + r.stderr).strip().splitlines() if l.strip()]
    print(f"[exit {r.returncode}]  {case}")
    for l in lines[-3:]:
        print("          | " + l)
    print()
    return r.returncode

probe("A. baseline")

# F1: insert a NEW tool into the existing [tools] table (not in lock)
lines = toml.splitlines()
idx = lines.index("[tools]")
new_toml = "\n".join(lines[:idx+1] + ['ripgrep = "14"'] + lines[idx+1:])
(work / "vx.toml").write_text(new_toml, encoding="utf-8")
probe("F1. NEW tool 'ripgrep = \"14\"' added to [tools], absent from lock")

# F2: remove an existing tool from [tools] (still present in lock)
t = new_toml
m = re.search(r'^(\w[\w-]*)\s*=\s*"([^"]+)"$', "\n".join(lines[idx+1:]), re.M)
removed = toml
m0 = re.search(r'^(\w[\w-]*)\s*=\s*"([^"]+)"$', toml[toml.find("[tools]"):], re.M)
print(f"    (removing spec line: {m0.group(0)!r})")
(work / "vx.toml").write_text(toml.replace(m0.group(0), "", 1), encoding="utf-8")
probe("F2. EXISTING tool spec removed from vx.toml (still in lock)")

# F3: delete a [tools.x] section from the lock (still in toml)
(work / "vx.toml").write_text(toml, encoding="utf-8")
sec = re.search(r'\[tools\.[\w.-]+\]\n(?:[^\[].*\n)*', lock)
name = sec.group(0).splitlines()[0]
(work / "vx.lock").write_text(lock.replace(sec.group(0), "", 1), encoding="utf-8")
probe(f"F3. lock section {name} deleted (tool still declared in vx.toml)")
(work / "vx.lock").write_text(lock, encoding="utf-8")

shutil.rmtree(base, ignore_errors=True)
