import json
p = r"P:\monica\issues\i-01a0e65e61e7\agents\a-32ae990e957f\workdir\issue2.json"
d = json.load(open(p, encoding="utf-8"))
m = d["metadata"]
print("bytes:", sum(len(k) + len(str(val)) for k, val in m.items()), "/8192")
print("status:", d["status"], "| revision:", d["revision"])
want = ["review_status", "review_status_at", "approved_head_sha", "review_head_sha",
        "approved_diff_fingerprint", "review_diff_fingerprint",
        "approved_diff_fingerprint_at", "review_fingerprint_at", "review_freeze_fingerprint"]
for k in want:
    val = str(m.get(k, "<MISSING>"))
    print(f"{k} = {val[:110]}")
EXP = {
 "core": "aa339ae618ccfc924ffd5cac8cda5b32a84ae6deb5f06a2870a7bcda3aabf069",
 "photoshop": "84615f91399b827abf5c4f3910586b73b564d47b77f42e39ca8ac5cf5ea5bdd6",
 "cua": "981792dc4d255dd3662b9ebf5837634c8f5e8f256c0bb7003fc7244ace99f018",
}
ok = all(
    f"core#2619={EXP['core']}" in m.get("approved_diff_fingerprint", "")
    and f"photoshop#136={EXP['photoshop']}" in m.get("approved_diff_fingerprint", "")
    and f"dcc-cua#305={EXP['cua']}" in m.get("approved_diff_fingerprint", "")
    and m.get("review_status") == "approved"
    for _ in [0]
)
print("VERIFIED:", m.get("review_status") == "approved"
      and EXP["core"] in m.get("approved_diff_fingerprint", "")
      and EXP["photoshop"] in m.get("approved_diff_fingerprint", "")
      and EXP["cua"] in m.get("approved_diff_fingerprint", "")
      and m.get("review_diff_fingerprint") == m.get("approved_diff_fingerprint"))
