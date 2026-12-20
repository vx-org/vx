"""Mutation probe, part 2.

Two arms, because the two shell-gate subtests depend on a POSIX bash with a
writable GITHUB_STEP_SUMMARY (not true for WSL bash handed a Windows temp path):

  arm A - the 5 pure-text/YAML assertions, run through unittest with -k.
  arm B - the ci-success shell gate, replayed directly with a POSIX summary path.
"""
import base64
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap

REPO = "vx-org/vx"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"
W = r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"
TMP = W + "mutation_lane_cr"


def raw(path, ref):
    r = subprocess.run(
        ["gh", "api", f"repos/{REPO}/contents/{path}?ref={ref}", "--jq", ".content"],
        capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, (path, r.stderr[:300])
    return base64.b64decode(r.stdout.strip()).decode("utf-8")


CI = raw(".github/workflows/ci.yml", HEAD)
TEST = raw("scripts/tests/test_installer_extended_formats_workflow.py", HEAD)
JUST = raw("justfile", HEAD)

TEXT_CASES = [
    "test_native_matrix_covers_all_supported_operating_systems",
    "test_real_regressions_are_feature_enabled_and_cannot_silently_skip",
    "test_contract_and_success_gate_are_wired_into_ci",
    "test_whole_workspace_coverage_is_preserved",
]


def build(text_ci):
    shutil.rmtree(TMP, ignore_errors=True)
    os.makedirs(TMP + "/.github/workflows")
    os.makedirs(TMP + "/scripts/tests")
    open(TMP + "/.github/workflows/ci.yml", "w", encoding="utf-8").write(text_ci)
    open(TMP + "/scripts/tests/test_installer_extended_formats_workflow.py", "w",
         encoding="utf-8").write(TEST)
    open(TMP + "/justfile", "w", encoding="utf-8").write(JUST)


def run_arm_a(label):
    rcs = []
    for case in TEXT_CASES:
        r = subprocess.run(
            [sys.executable, "-m", "unittest", "discover", "-s", "scripts/tests",
             "-p", "test_installer_extended_formats_workflow.py", "-k", case],
            cwd=TMP, capture_output=True, text=True, encoding="utf-8", errors="replace")
        tail = (r.stderr or r.stdout).strip().split("\n")[-1]
        rcs.append(r.returncode)
        print("     %-58s rc=%s %s" % (case.split("_", 1)[1][:56], r.returncode, tail[:40]))
    print("     -> %-52s %s" % (label, "PASS(all ok)" if all(x == 0 for x in rcs)
                                else "FAIL(%d/%d red)" % (sum(1 for x in rcs if x), len(rcs))))
    return rcs


print("=== ARM A: pure YAML/text contract assertions ===")
print("  baseline (MUST be all-ok):")
build(CI)
run_arm_a("baseline")

m2 = CI.replace("          - name: Windows\n            os: windows-latest",
                "          - name: Windows\n            os: ubuntu-latest")
assert m2 != CI
print("  M2 Windows leg -> ubuntu-latest:")
build(m2)
run_arm_a("M2")

m3 = CI.replace("--no-fail-fast --no-tests fail --retries 0", "--no-fail-fast --retries 0")
assert m3 != CI
print("  M3 --no-tests fail removed:")
build(m3)
run_arm_a("M3")

m4 = CI.replace("      - test-installer-extended-formats\n", "")
assert m4 != CI
print("  M4 job dropped from ci-success needs:")
build(m4)
run_arm_a("M4")

m5 = CI.replace("python3 -m unittest discover -s scripts/tests "
                '-p "test_installer_extended_formats_workflow.py" -v', "true")
assert m5 != CI
print("  M5 contract test unwired:")
build(m5)
run_arm_a("M5")

m6 = CI.replace("    fail-fast: false", "    fail-fast: true")
assert m6 != CI
print("  M6 fail-fast flipped to true:")
build(m6)
run_arm_a("M6")

print()
print("=== ARM B: ci-success shell gate replayed under POSIX bash ===")


def job_body(text, name):
    m = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text,
                  re.MULTILINE | re.DOTALL)
    return m.group(1)


def gate(text_ci, selected, result, coverage="skipped"):
    body = job_body(text_ci, "ci-success")
    script = textwrap.dedent(body.split("        run: |\n", 1)[1])
    values = {
        "needs.detect-changes.outputs.should_test": str(selected).lower(),
        "needs.test-installer-extended-formats.result": result,
        "needs.coverage.result": coverage,
    }
    script = re.sub(r"\$\{\{\s*(.*?)\s*\}\}",
                    lambda m: values.get(m.group(1), "success"), script)
    with tempfile.TemporaryDirectory() as directory:
        summary = "/tmp/gate_summary_%d" % (abs(hash(directory)) % 10 ** 9)
        r = subprocess.run(
            ["bash", "-e", "-c", script], capture_output=True, text=True,
            encoding="utf-8", errors="replace",
            env={**os.environ, "GITHUB_STEP_SUMMARY": summary})
        return r.returncode, (r.stderr or r.stdout or "")[:200], summary


cases = [
    (True, "success", 0, "selected + success", None),
    (True, "skipped", 1, "selected + skipped", None),
    (True, "failure", 1, "selected + failure", None),
    (True, "cancelled", 1, "selected + cancelled", None),
    (False, "skipped", 0, "unselected + skipped", None),
    (False, "failure", 1, "unselected + failure", None),
    (True, "success", 1, "selected + success + coverage failed", "failure"),
]
print("  baseline:")
ok = True
for sel, res, want, label, cov in cases:
    rc, out, _ = gate(CI, sel, res, cov)
    good = (rc != 0) if want else (rc == 0)
    ok = ok and good
    print("     %-42s rc=%-3s want=%-3s %s" % (label, rc, want, "OK" if good else "MISMATCH"))
print("     -> baseline gate semantics:", "ALL AS SPECIFIED" if ok else "DEVIATION")

HARD_GATE = ('if [[ "${{ needs.detect-changes.outputs.should_test }}" == "true" &&\n'
             '                "${{ needs.test-installer-extended-formats.result }}" != "success" ]]; then')
m1 = CI.replace(HARD_GATE, "if false; then")
assert m1 != CI
print("  M1 hard gate neutralised (if false) - selected+skipped must still FAIL:")
rc, out, _ = gate(m1, True, "skipped")
print("     rc=%s  -> %s" % (rc, "MUTATION CAUGHT" if rc != 0 else "*** MUTATION SURVIVED ***"))
rc2, out2, _ = gate(m1, True, "failure")
print("     selected+failure rc=%s -> %s" % (rc2, "caught" if rc2 != 0 else "SURVIVED"))
