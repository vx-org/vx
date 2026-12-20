import json, subprocess
r = subprocess.run(["monica", "issue", "get", "01a0e3e6-d434-7c81-9fdb-f4f84a10c9e5",
                    "--output", "json"], capture_output=True, text=True)
d = json.loads(r.stdout)
md = d["metadata"]
total = sum(len(k) + len(str(v)) for k, v in md.items())
print("keys=%d  sum(len(k)+len(v))=%d" % (len(md), total))
for k in sorted(md):
    print("  %-32s %5d" % (k, len(k) + len(str(md[k]))))
