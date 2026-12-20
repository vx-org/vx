import json
import re
import subprocess

REPO = "vx-org/vx"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"


def gh(argv):
    r = subprocess.run(["gh"] + argv, capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, r.stderr[:600]
    return r.stdout


print("### crates/vx-installer/tests/ @ HEAD ###")
tree = json.loads(gh(["api", f"repos/{REPO}/contents/crates/vx-installer/tests?ref={HEAD}"]))
for e in tree:
    print("  ", e["type"], e["name"], e.get("size"))

print()
print("### vx-installer test files with extended-formats gate ###")
for e in tree:
    if not e["name"].endswith(".rs"):
        continue
    out = gh(["api", f"repos/{REPO}/contents/crates/vx-installer/tests/{e['name']}?ref={HEAD}",
              "--jq", ".content"])
    import base64
    src = base64.b64decode(out.strip()).decode("utf-8")
    gated = 'cfg(feature = "extended-formats")' in src
    tests = len(re.findall(r"#\[(?:tokio::)?test\]", src))
    print("   %-40s gated=%-5s tests=%d" % (e["name"], gated, tests))

print()
print("### build-vx artifact upload names ###")
yml = json.loads(gh(["api", f"repos/{REPO}/contents/.github/workflows/ci.yml?ref={HEAD}",
                     "--jq", ".content"]))
import base64
src = base64.b64decode(yml.strip()).decode("utf-8")
lines = src.split("\n")
for i, line in enumerate(lines):
    if "upload-artifact" in line:
        window = lines[max(0, i - 25):i + 12]
        for w in window:
            if re.match(r"^\s*name:\s*vx-", w) or "include:" in w or "matrix" in w:
                print("   ", w.strip())
        print("   ---")
print()
print("### any vx-macos-arm64 mention in ci.yml ###")
print("   hits:", len(re.findall(r"macos-arm64", src)))
for m in re.finditer(r".*macos-arm64.*", src):
    print("   ", m.group(0).strip())
