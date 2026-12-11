import os
import shutil
import subprocess
import sys

TMP = r"P:/monica/issues/i-01a134e31cb2/agents/a-32ae990e957f/workdir/mutation_lane_cr"


def raw(path, ref):
    import base64
    r = subprocess.run(
        ["gh", "api", f"repos/vx-org/vx/contents/{path}?ref={ref}", "--jq", ".content"],
        capture_output=True, text=True, encoding="utf-8")
    assert r.returncode == 0, r.stderr[:300]
    return base64.b64decode(r.stdout.strip()).decode("utf-8")


HEAD = "0e5708955b6a9b6c43f89bea198ad00935eca2b8"
CI = raw(".github/workflows/ci.yml", HEAD)
TEST = raw("scripts/tests/test_installer_extended_formats_workflow.py", HEAD)
JUST = raw("justfile", HEAD)

shutil.rmtree(TMP, ignore_errors=True)
os.makedirs(TMP + "/.github/workflows")
os.makedirs(TMP + "/scripts/tests")
open(TMP + "/.github/workflows/ci.yml", "w", encoding="utf-8").write(CI)
open(TMP + "/scripts/tests/test_installer_extended_formats_workflow.py", "w",
     encoding="utf-8").write(TEST)
open(TMP + "/justfile", "w", encoding="utf-8").write(JUST)

r = subprocess.run(
    [sys.executable, "-m", "unittest", "discover", "-s", "scripts/tests",
     "-p", "test_installer_extended_formats_workflow.py", "-v"],
    cwd=TMP, capture_output=True, text=True, encoding="utf-8", errors="replace")
print((r.stdout or "")[-2000:])
print("STDERR:")
print((r.stderr or "")[-6000:])

print()
print("### matrix block as it appears in ci.yml (repr) ###")
i = CI.find("test-installer-extended-formats:")
print(repr(CI[i:i + 900]))
