import json, os, re, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
rows = json.load(open(os.path.join(OUT, "scan_runs2.json"), encoding="utf-8"))
STRIP = re.compile(r"\x1b\[[0-9;]*m")
GAP = r"[\s\S]{0,40}?"

def raw(args):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    return r.stdout if r.returncode == 0 else ""

def entry(s, name):
    pat = (r"- name: " + re.escape(name) + r"\n" + GAP +
           r"versions\[(\d+)\]: ([^\n]*)\n" + GAP + r"installed: (\w+)\n" + GAP +
           r"description: ([^\n]*)")
    m = re.search(pat, s)
    return m.groups() if m else None

for f in rows:
    log = raw([f"repos/loonghao/vx/actions/jobs/{f['job_id']}/logs"])
    if not log or "BlobNotFound" in log[:200]:
        print(f["created"], "log unavailable"); continue
    s = STRIP.sub("", log)
    img = re.search(r"Image: (ubuntu-\S+)" + GAP + r"Version: (\S+)", s)
    go = entry(s, "go")
    gf = entry(s, "gofmt")
    vet = len(re.findall(r"PASS \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::test_go_vet", s))
    syn = len(re.findall(r"PASS \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::test_go_run_syntax_error", s))
    print(f"{f['created']} {f['sha']} {f['conclusion']}  vetPASS={vet} synPASS={syn} notool={len(re.findall('no such tool', s))}")
    print(f"   image = {img.group(1)} / {img.group(2)}" if img else "   image = ?")
    print(f"   go     = versions[{go[0]}]={go[1]!r} installed={go[2]} desc={go[3]!r}" if go else "   go = ?")
    print(f"   gofmt  = versions[{gf[0]}]={gf[1]!r} installed={gf[2]}" if gf else "   gofmt = ?")
