import json, os, re, subprocess

OUT = r"P:\monica\issues\i-01a0e3e6d434\agents\a-ce3a0e3300ad\workdir"
rows = json.load(open(os.path.join(OUT, "scan_runs2.json"), encoding="utf-8"))
STRIP = re.compile(r"\x1b\[[0-9;]*m")

def raw(args):
    r = subprocess.run(["gh", "api"] + args, capture_output=True, text=True,
                       encoding="utf-8", errors="replace")
    return r.stdout if r.returncode == 0 else ""

for f in rows:
    log = raw([f"repos/loonghao/vx/actions/jobs/{f['job_id']}/logs"])
    if not log or "BlobNotFound" in log[:200]:
        print(f["created"], "log unavailable"); continue
    s = STRIP.sub("", log)
    img = re.search(r"Image: (ubuntu-\S+)\nVersion: (\S+)", s)
    hc = re.search(r"Hosted Compute Agent\s*\n?Version: (\S+)", s)
    # go runtime entry from `vx list`
    m = re.search(r"- name: go\n\s+versions\[(\d+)\]: ([^\n]*)\n\s+installed: (\w+)\n\s+description: ([^\n]*)", s)
    m2 = re.search(r"- name: gofmt\n\s+versions\[(\d+)\]: ([^\n]*)\n\s+installed: (\w+)\n\s+description: ([^\n]*)", s)
    vet = len(re.findall(r"PASS \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::test_go_vet", s))
    syn = len(re.findall(r"PASS \[[^\]]*\] \(\d+/\d+\) vx-cli::tool_e2e_tests go::test_go_run_syntax_error", s))
    print(f"{f['created']} {f['sha']} {f['conclusion']}")
    print(f"   image={img.group(0) if img else '?'} hc={hc.group(1) if hc else '?'}")
    print(f"   go: versions[{m.group(1)}]={m.group(2)!r} installed={m.group(3)} desc={m.group(4)!r}" if m else "   go: entry ?")
    print(f"   gofmt: versions[{m2.group(1)}]={m2.group(2)!r} installed={m2.group(3)}" if m2 else "   gofmt: ?")
    print(f"   vetPASS={vet} synPASS={syn} notool={len(re.findall('no such tool', s))}")
