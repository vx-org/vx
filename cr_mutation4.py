"""M10 clean: insert a NEW legitimate 'run: |' step inside ci-success.steps,
BEFORE the existing 'Check results' step — the exact scenario the prior review
flagged as 'will silently validate the wrong script'.
"""
import base64
import re
import subprocess
import textwrap

REPO = "vx-org/vx"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"
W = r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"
WSL_W = "/mnt/p/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"


def raw(path, ref):
    r = subprocess.run(
        ["gh", "api", f"repos/{REPO}/contents/{path}?ref={ref}", "--jq", ".content"],
        capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0
    return base64.b64decode(r.stdout.strip()).decode("utf-8")


CI = raw(".github/workflows/ci.yml", HEAD)

ANCHOR = "    if: always()\n    steps:\n      - name: Check results\n"
assert ANCHOR in CI, "anchor not found"

INJECTED = (
    "    if: always()\n    steps:\n"
    "      - name: Injected prep\n        shell: bash\n"
    '        run: |\n          echo "injected prep step"\n\n'
    "      - name: Check results\n"
)
m10 = CI.replace(ANCHOR, INJECTED, 1)

# Confirm the YAML is still structurally valid.
import json
try:
    import yaml  # type: ignore
    doc = yaml.safe_load(m10)
    steps = doc["jobs"]["ci-success"]["steps"]
    print("YAML parses:", True, "| step count:", len(steps),
          "| step names:", [s.get("name") for s in steps])
    print("gate still present in the real 'Check results' step:",
          "test-installer-extended-formats" in steps[-1]["run"])
except ImportError:
    print("(pyyaml unavailable; structural check skipped)")


def job_body(text, name):
    mm = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text,
                   re.MULTILINE | re.DOTALL)
    return mm.group(1)


# Exactly what the contract test's run_success_gate() extracts.
extracted = textwrap.dedent(job_body(m10, "ci-success").split("        run: |\n", 1)[1])
print()
print("extracted first 4 lines:")
for line in extracted.split("\n")[:4]:
    print("   ", repr(line))
print("extracted still contains the hard gate:",
      "test-installer-extended-formats (required but not successful)" in extracted)

# Same variable substitution the test performs for (False, "skipped").
values = {
    "needs.detect-changes.outputs.should_test": "false",
    "needs.test-installer-extended-formats.result": "skipped",
    "needs.coverage.result": "skipped",
}
script = re.sub(r"\$\{\{\s*(.*?)\s*\}\}",
                lambda m: values.get(m.group(1), "success"), extracted)
# The contract test invokes `bash -e -c <script>`; `set -e` first reproduces
# exactly that. Omitting it changes the verdict (errexit is what turns the
# "command not found" below into a non-zero exit).
open(W + "gate_m10.sh", "w", encoding="utf-8", newline="\n").write("set -e\n" + script)
r = subprocess.run(
    ["bash", "-c", f"export GITHUB_STEP_SUMMARY=/tmp/gs_m10; bash {WSL_W}gate_m10.sh"],
    capture_output=True, text=True, encoding="utf-8", errors="replace")
print()
print("=== M10 result ===")
print("rc for (unselected, skipped) =", r.returncode,
      "| contract test asserts rc == 0 here")
if r.returncode == 0:
    print("=> MUTATION SURVIVED: the test validates a WRONG script and stays green.")
else:
    print("=> MUTATION CAUGHT (test goes RED): no false-green, "
          "but future steps here will break the contract test noisily.")
print()
print("stderr head:", (r.stderr or "")[:300])
