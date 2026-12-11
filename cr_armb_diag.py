import base64
import os
import re
import subprocess
import textwrap

REPO = "vx-org/vx"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"


def raw(path, ref):
    r = subprocess.run(
        ["gh", "api", f"repos/{REPO}/contents/{path}?ref={ref}", "--jq", ".content"],
        capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0
    return base64.b64decode(r.stdout.strip()).decode("utf-8")


CI = raw(".github/workflows/ci.yml", HEAD)


def job_body(text, name):
    m = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text,
                  re.MULTILINE | re.DOTALL)
    return m.group(1)


body = job_body(CI, "ci-success")
script = textwrap.dedent(body.split("        run: |\n", 1)[1])
values = {
    "needs.detect-changes.outputs.should_test": "true",
    "needs.test-installer-extended-formats.result": "success",
    "needs.coverage.result": "skipped",
}
script = re.sub(r"\$\{\{\s*(.*?)\s*\}\}",
                lambda m: values.get(m.group(1), "success"), script)

open(r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/gate_script.sh",
     "w", encoding="utf-8").write(script)
print("### script head ###")
print(script[:300])
print("...")
print("### script tail ###")
print(script[-400:])
print()

r = subprocess.run(["bash", "-e", "-c", script], capture_output=True, text=True,
                   encoding="utf-8", errors="replace",
                   env={**os.environ, "GITHUB_STEP_SUMMARY": "/tmp/gs_test"})
print("rc =", r.returncode)
print("STDOUT:", (r.stdout or "")[:1500])
print("STDERR:", (r.stderr or "")[:2000])
