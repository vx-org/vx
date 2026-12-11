"""Mutation probe: does the new contract test actually guard the new hard gate?

Layout mirrors the repo layout the test expects (ROOT = parents[2] of the test file).
Baseline (unmutated) must PASS (positive control); each mutation must FAIL.
"""
import base64
import json
import os
import re
import shutil
import subprocess
import sys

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


def build(text_ci):
    if os.path.exists(TMP):
        shutil.rmtree(TMP)
    os.makedirs(TMP + "/.github/workflows")
    os.makedirs(TMP + "/scripts/tests")
    open(TMP + "/.github/workflows/ci.yml", "w", encoding="utf-8").write(text_ci)
    open(TMP + "/scripts/tests/test_installer_extended_formats_workflow.py", "w",
         encoding="utf-8").write(TEST)
    open(TMP + "/justfile", "w", encoding="utf-8").write(JUST)


def run(label):
    r = subprocess.run(
        [sys.executable, "-m", "unittest", "discover", "-s", "scripts/tests",
         "-p", "test_installer_extended_formats_workflow.py"],
        cwd=TMP, capture_output=True, text=True, encoding="utf-8", errors="replace")
    tail = (r.stderr or r.stdout).strip().split("\n")[-1]
    print("  %-52s rc=%-3s %s" % (label, r.returncode, tail))
    return r.returncode


CI = raw(".github/workflows/ci.yml", HEAD)
TEST = raw("scripts/tests/test_installer_extended_formats_workflow.py", HEAD)
JUST = raw("justfile", HEAD)

BASH = shutil.which("bash")
print("bash available for the shell-gate subtests:", BASH)
print()

# sanity: the contract string under test must exist verbatim
HARD_GATE = ('if [[ "${{ needs.detect-changes.outputs.should_test }}" == "true" &&\n'
             '                "${{ needs.test-installer-extended-formats.result }}" != "success" ]]; then')
print("hard-gate block found verbatim in ci.yml:", HARD_GATE in CI)

print("=== A. baseline (unmutated) - MUST PASS ===")
build(CI)
base_rc = run("baseline")

print()
print("=== B. mutations - each MUST FAIL ===")

# M1: the gate no longer demands success when selected (the exact loosen the PR guards against)
m1 = CI.replace(HARD_GATE, 'if false; then')
assert m1 != CI, "M1 did not apply"
build(m1)
run("M1 hard gate neutralised (if false)")

# M2: matrix drops Windows (non-native platform coverage silently removed)
m2 = re.sub(r"(\n            name: Windows\n            os: )windows-latest", r"\1ubuntu-latest", CI)
assert m2 != CI, "M2 did not apply"
build(m2)
run("M2 matrix: Windows leg -> ubuntu-latest")

# M3: --no-tests fail removed (zero selected tests would pass silently)
m3 = CI.replace("--no-fail-fast --no-tests fail --retries 0", "--no-fail-fast --retries 0")
assert m3 != CI, "M3 did not apply"
build(m3)
run("M3 --no-tests fail removed")

# M4: job removed from ci-success needs (gate would never run)
m4 = CI.replace("      - test-installer-extended-formats\n", "")
assert m4 != CI, "M4 did not apply"
build(m4)
run("M4 job dropped from ci-success needs")

# M5: contract test no longer wired into detect-changes
m5 = CI.replace("python3 -m unittest discover -s scripts/tests "
                '-p "test_installer_extended_formats_workflow.py" -v', "true")
assert m5 != CI, "M5 did not apply"
build(m5)
run("M5 contract test unwired from detect-changes")

print()
print("baseline_rc =", base_rc, "(0 expected)")
