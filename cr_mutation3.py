import base64
import os
import re
import shutil
import subprocess
import sys
import textwrap

REPO = "vx-org/vx"
HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"
W = r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"
TMP = W + "mutation_lane_cr"
WSL_W = "/mnt/p/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/"


def raw(path, ref):
    r = subprocess.run(
        ["gh", "api", f"repos/{REPO}/contents/{path}?ref={ref}", "--jq", ".content"],
        capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0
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


def arm_a(label, text_ci):
    build(text_ci)
    rcs = []
    for case in TEXT_CASES:
        r = subprocess.run(
            [sys.executable, "-m", "unittest", "discover", "-s", "scripts/tests",
             "-p", "test_installer_extended_formats_workflow.py", "-k", case],
            cwd=TMP, capture_output=True, text=True, encoding="utf-8", errors="replace")
        rcs.append(r.returncode)
    verdict = "all ok (MUTATION SURVIVED)" if all(x == 0 for x in rcs) else "RED (caught)"
    print("  %-46s %s" % (label, verdict))
    return rcs


print("=== ARM A continued ===")
arm_a("baseline", CI)
m7 = CI.replace("--features extended-formats ", "")
assert m7 != CI
arm_a("M7 --features extended-formats removed", m7)
m8 = CI.replace("--test sevenz_sfx_tests", "")
assert m8 != CI
arm_a("M8 --test sevenz_sfx_tests removed", m8)
m9 = CI.replace("--retries 0", "--retries 3")
assert m9 != CI
arm_a("M9 --retries 0 -> 3", m9)

print()
print("=== M10: an extra 'run: |' step BEFORE the gate step ===")


def job_body(text, name):
    m = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text,
                  re.MULTILINE | re.DOTALL)
    return m.group(1)


m10 = CI.replace(
    '  ci-success:\n    name: CI Success\n    runs-on: ubuntu-latest',
    '  ci-success:\n    name: CI Success\n    runs-on: ubuntu-latest\n    steps:\n'
    '      - name: Injected pre-gate step\n        shell: bash\n        run: |\n'
    '          echo "injected prep step"')
assert m10 != CI
body = job_body(m10, "ci-success")
extracted = textwrap.dedent(body.split("        run: |\n", 1)[1])
print("  extracted script is now:", repr(extracted.strip()))
print("  contains the hard gate?", "test-installer-extended-formats" in extracted)
open(W + "gate_injected.sh", "w", encoding="utf-8", newline="\n").write(extracted)
r = subprocess.run(
    ["bash", "-c", f"export GITHUB_STEP_SUMMARY=/tmp/gs_i; bash {WSL_W}gate_injected.sh"],
    capture_output=True, text=True, encoding="utf-8", errors="replace")
print("  rc of extracted script =", r.returncode)
print("  -> contract test's assertions:")
print("     test_selected...(True,'skipped') expects rc!=0 -> actual rc=%s -> %s"
      % (r.returncode, "assert fires (test goes RED)" if r.returncode == 0
         else "assert passes"))
print("     test_unselected...(False,'skipped') expects rc==0 -> actual rc=%s -> %s"
      % (r.returncode, "assert passes (but validates the WRONG script)"
         if r.returncode == 0 else "assert fires"))
print("  => M10 is %s" % ("SILENT (wrong script validated, tests stay green)"
                          if r.returncode == 0 else "LOUD (test goes red, no false-green)"))
