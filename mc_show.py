import json, sys, os
def show(path, keys=None, clip=1200):
    with open(path, "r", encoding="utf-8") as f:
        d = json.load(f)
    print("RC=", d["rc"], "ARGV=", " ".join(d["argv"]))
    if d["stderr"].strip():
        print("STDERR:", d["stderr"][:2000])
    s = d["stdout"]
    try:
        j = json.loads(s)
    except Exception:
        print("RAW:", s[:3000])
        return
    if keys:
        for k in keys:
            j = {kk: vv for kk, vv in (j.items() if isinstance(j, dict) else []) if k in kk}
    txt = json.dumps(j, ensure_ascii=False, indent=1)
    print(txt[:clip])
    if len(txt) > clip:
        print("...TRUNC total", len(txt))

if __name__ == "__main__":
    path = sys.argv[1]
    clip = int(sys.argv[2]) if len(sys.argv) > 2 else 1200
    show(path, clip=clip)
