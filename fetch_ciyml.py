import json
import re
import subprocess

REPO = "vx-org/vx"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"
BASE = "747785221dfbe3389dabffcbdf4209d85ab23d0c"
W = r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"


def raw(path, ref):
    r = subprocess.run(
        ["gh", "api", f"repos/{REPO}/contents/{path}?ref={ref}", "--jq", ".content"],
        capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, r.stderr
    import base64
    return base64.b64decode(r.stdout.strip()).decode("utf-8")


def job_body(text, name):
    m = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text,
                  re.MULTILINE | re.DOTALL)
    return m.group(1) if m else None


for ref in (HEAD, BASE):
    text = raw(".github/workflows/ci.yml", ref)
    open(W + f"ciyml_{ref[:8]}.yml", "w", encoding="utf-8").write(text)
    print("#" * 30, ref[:8], "len", len(text), "lines", text.count("\n") + 1)
    print("  extended-formats hits:", len(re.findall(r"extended-formats", text)))
    print("  sevenz hits:", len(re.findall(r"sevenz", text)))
    print("  continue-on-error hits:", len(re.findall(r"continue-on-error", text)))

print()
for name in ("detect-changes", "ci-success", "coverage"):
    body = job_body(open(W + f"ciyml_{HEAD[:8]}.yml", encoding="utf-8").read(), name)
    print("=" * 25, "HEAD job:", name, "=" * 25)
    print(body if body else "  <MISSING>")
