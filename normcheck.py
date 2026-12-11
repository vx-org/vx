import json, subprocess, re

r = subprocess.run(["monica", "issue", "get", "01a0e65e-61e7-7c5a-b28c-fe46d07342e4", "--output", "json"],
                   capture_output=True, text=True, encoding="utf-8", errors="replace")
m = json.loads(r.stdout)["metadata"]

def parse(s, sep=","):
    out = {}
    for part in s.split(sep):
        if "=" not in part:
            continue
        k, v = part.split("=", 1)
        out[re.sub(r"^(dcc-)?", "", k.strip())] = v.strip()
    return out

a = parse(m["binding_blob_sha"])
b = parse(m["approved_blob_sha"])
print("normalized keys:", sorted(a), sorted(b))
same = all(a.get(k) == b.get(k) for k in set(a) | set(b))
print("blob values identical (label-normalized):", same)
for k in sorted(set(a) | set(b)):
    print(f"  {k}: assigner={a.get(k)}  |  mine={b.get(k)}  -> {a.get(k) == b.get(k)}")
