import os, shutil, subprocess, tempfile, re, pathlib

SRC = pathlib.Path(r"G:\PycharmProjects\github\vx")
base = pathlib.Path(tempfile.mkdtemp(prefix="lockprobe_"))
work = base / "r"
work.mkdir()
shutil.copy(SRC / "vx.toml", work / "vx.toml")
shutil.copy(SRC / "vx.lock", work / "vx.lock")

def run():
    r = subprocess.run(["vx", "lock", "--check"], cwd=work, capture_output=True,
                       text=True, encoding="utf-8", errors="replace")
    return r.returncode, (r.stdout + r.stderr).strip().splitlines()[-1:] , (r.stdout + r.stderr).strip()

def report(case):
    rc, last, full = run()
    print(f"[exit {rc}]  {case}")
    for line in (full.splitlines()[-4:]):
        print("        | " + line)
    print()

report("A. baseline (lock as committed)")
print("    --- lock header ---")
print("    " + "\n    ".join((work / "vx.lock").read_text(encoding="utf-8").splitlines()[:6]))
print()

# B: remove lock
os.remove(work / "vx.lock")
report("B. vx.lock deleted")
shutil.copy(SRC / "vx.lock", work / "vx.lock")

# C: spec drift in vx.toml
toml = (work / "vx.toml").read_text(encoding="utf-8")
m = re.search(r'^(\s*)(\w[\w-]*)\s*=\s*"([^"]+)"', toml, re.M)
print(f"    (toml spec line found: {m.group(0).strip()!r})" if m else "    (no spec line found)")
drifted = toml.replace(m.group(0), m.group(0).replace(m.group(3), m.group(3) + ".drifted"), 1)
(work / "vx.toml").write_text(drifted, encoding="utf-8")
report("C. vx.toml spec drifted (version string changed)")
(work / "vx.toml").write_text(toml, encoding="utf-8")

# D: tamper a resolved version inside vx.lock
lock = (work / "vx.lock").read_text(encoding="utf-8")
m2 = re.search(r'^version = "([^"]+)"', lock, re.M)
print(f"    (lock resolved version found: {m2.group(0)!r})" if m2 else "    (none)")
tampered = lock.replace(m2.group(0), 'version = "0.0.1-tampered"', 1)
(work / "vx.lock").write_text(tampered, encoding="utf-8")
report("D. resolved version inside vx.lock tampered")
(work / "vx.lock").write_text(lock, encoding="utf-8")

# E: platform metadata changed (windows lock checked on linux in the guard)
p = re.search(r'^platform = "([^"]+)"', lock, re.M)
if p:
    (work / "vx.lock").write_text(lock.replace(p.group(0), 'platform = "x86_64-unknown-linux-gnu"', 1), encoding="utf-8")
    report("E. lock platform metadata changed (windows -> linux)")
    (work / "vx.lock").write_text(lock, encoding="utf-8")

shutil.rmtree(base, ignore_errors=True)
