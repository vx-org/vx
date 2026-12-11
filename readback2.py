import json, subprocess

r = subprocess.run(["monica", "issue", "get", "01a0e65e-61e7-7c5a-b28c-fe46d07342e4", "--output", "json"],
                   capture_output=True, text=True, encoding="utf-8", errors="replace")
d = json.loads(r.stdout)
m = d["metadata"]
print("bytes:", sum(len(k) + len(str(v)) for k, v in m.items()), "/8192  | status:", d["status"])

EXP_BLOB = "core#2619=6549edc32904490002242fd7d5db4a3de98c430e,photoshop#136=2c4b7a0355b9037c755b5088132b22c440912fdc,dcc-cua#305=c30650c914b3ce45859fd2e79d0842aaed9345de"
EXP_HEAD = "core#2619=2a7a77f58ac343398ada420c86bae44655a18503,photoshop#136=15f69c58c4dded20e87691ce7724de05a5cb2beb,cua#305=c9d792ba807937c9153e5892f8f82d4771379117"
EXP_FP = "aa339ae618ccfc924ffd5cac8cda5b32a84ae6deb5f06a2870a7bcda3aabf069"

checks = {
    "review_status == approved": m.get("review_status") == "approved",
    "approved_blob_sha correct": m.get("approved_blob_sha") == EXP_BLOB,
    "approved_blob_sha == assigner binding_blob_sha": m.get("approved_blob_sha") == m.get("binding_blob_sha"),
    "approved_head_sha updated to rebased core head": m.get("approved_head_sha") == EXP_HEAD,
    "review_head_sha matches approved_head_sha": m.get("review_head_sha") == m.get("approved_head_sha"),
    "approved_diff_fingerprint intact (core fp present)": EXP_FP in (m.get("approved_diff_fingerprint") or ""),
    "merge_result recorded": "MERGED" in (m.get("merge_result") or ""),
    "ack_status recorded": "still_valid" in (m.get("ack_status") or ""),
}
for k, v in checks.items():
    print(("  OK   " if v else "  FAIL ") + k)
print("\nALL OK:", all(checks.values()))
