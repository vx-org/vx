"""ARM B retry: run the extracted ci-success gate as a FILE via WSL bash.

`bash -c <multiline script>` loses newlines when the script crosses the
Windows->WSL boundary, so every line collapses into `line 1`. Passing a file
keeps the newline structure intact.
"""
import base64
import os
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


def job_body(text, name):
    m = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text,
                  re.MULTILINE | re.DOTALL)
    return m.group(1)


def gate(text_ci, selected, result, coverage="skipped", tag="g"):
    body = job_body(text_ci, "ci-success")
    script = textwrap.dedent(body.split("        run: |\n", 1)[1])
    values = {
        "needs.detect-changes.outputs.should_test": str(selected).lower(),
        "needs.test-installer-extended-formats.result": result,
        "needs.coverage.result": coverage,
    }
    script = re.sub(r"\$\{\{\s*(.*?)\s*\}\}",
                    lambda m: values.get(m.group(1), "success"), script)
    win = W + f"gate_{tag}.sh"
    open(win, "w", encoding="utf-8", newline="\n").write(script)
    r = subprocess.run(
        ["bash", "-c",
         f"export GITHUB_STEP_SUMMARY=/tmp/gs_{tag}; bash {WSL_W}gate_{tag}.sh"],
        capture_output=True, text=True, encoding="utf-8", errors="replace")
    return r.returncode, ((r.stdout or "") + (r.stderr or ""))


print("== smoke: baseline selected+success (expect rc=0) ==")
rc, out = gate(CI, True, "success", tag="smoke")
print("rc =", rc)
print("out:", out[:800])

if rc != 0:
    print()
    print("!! ARM B still not reproducible locally; will rely on CI evidence.")
else:
    HARD_GATE = ('if [[ "${{ needs.detect-changes.outputs.should_test }}" == "true" &&\n'
                 '                "${{ needs.test-installer-extended-formats.result }}" != "success" ]]; then')
    cases = [
        (True, "success", 0, "selected + success"),
        (True, "skipped", 1, "selected + skipped"),
        (True, "failure", 1, "selected + failure"),
        (True, "cancelled", 1, "selected + cancelled"),
        (False, "skipped", 0, "unselected + skipped"),
        (False, "failure", 1, "unselected + failure"),
        (True, "success", 1, "selected + success + coverage failed", "failure"),
    ]
    print()
    print("== baseline gate matrix ==")
    ok = True
    for c in cases:
        sel, res, want, label = c[0], c[1], c[2], c[3]
        cov = c[4] if len(c) > 4 else "skipped"
        rc, out = gate(CI, sel, res, cov, tag="b")
        good = (rc != 0) if want else (rc == 0)
        ok = ok and good
        print("   %-40s rc=%-3s want=%-3s %s" % (label, rc, want,
                                                 "OK" if good else "MISMATCH"))
    print("   baseline:", "ALL AS SPECIFIED" if ok else "DEVIATION")

    print()
    print("== M1: hard gate neutralised ==")
    m1 = CI.replace(HARD_GATE, "if false; then")
    assert m1 != CI
    for res in ("skipped", "failure", "cancelled"):
        rc, out = gate(m1, True, res, tag="m1")
        print("   selected + %-10s rc=%-3s -> %s" % (
            res, rc, "MUTATION CAUGHT" if rc != 0 else "*** SURVIVED ***"))
