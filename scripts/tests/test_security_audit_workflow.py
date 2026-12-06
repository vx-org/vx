"""Keep audit failures visible and audit the committed lock without regeneration."""

import os
from pathlib import Path
import re
import subprocess
import tempfile
import textwrap
import unittest


ROOT = Path(__file__).resolve().parents[2]
JUSTFILE = (ROOT / "justfile").read_text(encoding="utf-8")
CI = (ROOT / ".github/workflows/ci.yml").read_text(encoding="utf-8")
SCHEDULED = (ROOT / ".github/workflows/security-audit.yml").read_text(encoding="utf-8")
SCRIPT_TESTS = (ROOT / ".github/workflows/scripts-tests.yml").read_text(encoding="utf-8")


def recipe_lines() -> list[str]:
    match = re.search(r"^security-audit-ci:\n((?:[ \t].*\n|\n)*)", JUSTFILE, re.MULTILINE)
    if match is None:
        raise AssertionError("Missing security-audit-ci recipe")
    return [line.strip() for line in match.group(1).splitlines()
            if line.strip() and not line.lstrip().startswith("#")]


def job_body(workflow: str, name: str) -> str:
    match = re.search(rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)",
                      workflow, re.MULTILINE | re.DOTALL)
    if match is None:
        raise AssertionError(f"Missing CI job: {name}")
    return match.group(1)


def filter_pattern(name: str) -> str:
    """Return the grep -E pattern assigned to a detect-changes output."""
    match = re.search(rf'echo "{name}=\$\(check_pattern \'([^\']+)\'\)"', CI)
    if match is None:
        raise AssertionError(f"Missing detect-changes filter: {name}")
    return match.group(1)


def check_pattern(pattern: str, changed: str) -> bool:
    return subprocess.run(
        ["grep", "-qE", pattern], input=changed, text=True, check=False,
    ).returncode == 0


class SecurityAuditWorkflowTests(unittest.TestCase):
    def test_recipe_audits_existing_lock_and_propagates_failure(self) -> None:
        # A leading '-' makes just ignore a failing command. Keep one command,
        # with no regeneration, error suppression, or weaker warning policy.
        self.assertEqual(recipe_lines(), ["vx cargo audit --deny warnings"])

    def test_scheduled_and_pr_audits_share_the_recipe(self) -> None:
        for workflow, name in ((CI, "security-audit"), (SCHEDULED, "cargo-audit")):
            with self.subTest(job=name):
                job = job_body(workflow, name)
                self.assertRegex(job, r"(?m)^        run: vx just security-audit-ci$")
                self.assertNotRegex(job, r"(?m)^        if:")
                self.assertNotIn("continue-on-error", job)
                self.assertNotIn("|| true", job)
                self.assertNotIn("generate-lockfile", job)
        # The weekly/manual audit must not be disabled at the job level either.
        self.assertNotRegex(job_body(SCHEDULED, "cargo-audit"), r"(?m)^    if:")

    def test_contract_runs_when_audit_entrypoints_change(self) -> None:
        triggers = SCRIPT_TESTS.split("permissions:", 1)[0]
        for path in ("justfile", ".github/workflows/security-audit.yml", ".github/workflows/ci.yml"):
            with self.subTest(path=path):
                self.assertEqual(triggers.count(f'      - "{path}"'), 2,
                                 "Both push and pull_request must run the regression tests")

    def test_recipe_command_preserves_audit_status_and_lock_bytes(self) -> None:
        commands = recipe_lines()
        self.assertEqual(commands, ["vx cargo audit --deny warnings"])
        # Execute the recipe's actual shell command with a controlled vx process.
        # This verifies orchestration, not cargo-audit's advisory database.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            lock = root / "Cargo.lock"
            original = b"# committed lock fixture\nversion = 4\n"
            lock.write_bytes(original)
            stub = root / "vx"
            # newline="\n" keeps the shebang LF-terminated on Windows too;
            # a CRLF shebang makes /bin/sh fail with a bad interpreter.
            with stub.open("w", encoding="utf-8", newline="\n") as handle:
                handle.write("#!/bin/sh\nprintf '%s\\n' \"$*\" > args.txt\n"
                             'exit "$AUDIT_STATUS"\n')
            stub.chmod(0o755)
            for status in (0, 1, 2, 101):
                with self.subTest(status=status):
                    result = subprocess.run(
                        ["bash", "-cu", commands[0]], cwd=root, check=False,
                        capture_output=True, text=True,
                        env={**os.environ, "PATH": f"{root}{os.pathsep}{os.environ['PATH']}",
                             "AUDIT_STATUS": str(status)},
                    )
                    self.assertEqual(result.returncode, status, result.stderr)
                    self.assertEqual((root / "args.txt").read_text(), "cargo audit --deny warnings\n")
                    self.assertEqual(lock.read_bytes(), original)

    def test_audit_input_changes_run_the_gate(self) -> None:
        # A change to any audit input must select the security-audit job, even
        # when no Rust crate changed and should_build is false. Otherwise the
        # aggregate CI Success reports green while the audit never ran.
        audit_pattern = filter_pattern("audit")
        condition = re.search(
            r"(?m)^\s*if:\s*(.*)$", job_body(CI, "security-audit")
        )
        self.assertIsNotNone(condition, "security-audit must have an if condition")
        # The job must run on should_build OR on the dedicated audit flag.
        self.assertRegex(
            condition.group(1),
            r"should_build\s*==\s*'true'\s*\|\|\s*needs\.detect-changes\.outputs\.audit\s*==\s*'true'",
        )

        for path in (
            ".cargo/audit.toml",
            "justfile",
            "Cargo.toml",
            "Cargo.lock",
            ".github/workflows/ci.yml",
            ".github/workflows/security-audit.yml",
        ):
            with self.subTest(path=path):
                self.assertTrue(
                    check_pattern(audit_pattern, path),
                    f"{path} must be detected as an audit input",
                )

        # Unrelated changes must not trigger the gate on the audit flag.
        for path in ("docs/index.md", "crates/vx-cli/src/main.rs"):
            with self.subTest(path=path):
                self.assertFalse(check_pattern(audit_pattern, path))

    def test_detect_changes_exposes_audit_output(self) -> None:
        self.assertIn("      audit: ${{ steps.filter.outputs.audit }}\n", CI)
        self.assertIn("steps.filter.outputs.audit", CI)

    def test_change_detection_disables_rename_detection(self) -> None:
        # With rename detection on, moving .cargo/audit.toml reports only the new
        # path, so the deleted old path never matches the audit filter.
        self.assertRegex(CI, r'git diff --name-only --no-renames "\$BASE" HEAD')

    def test_rename_of_audit_input_is_detected(self) -> None:
        audit_pattern = filter_pattern("audit")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True, capture_output=True)
            subprocess.run(["git", "config", "user.email", "a@b.c"], cwd=root, check=True, capture_output=True)
            subprocess.run(["git", "config", "user.name", "t"], cwd=root, check=True, capture_output=True)
            (root / ".cargo").mkdir()
            (root / ".cargo" / "audit.toml").write_text("x\n", encoding="utf-8")
            subprocess.run(["git", "add", "-A"], cwd=root, check=True, capture_output=True)
            subprocess.run(["git", "commit", "-qm", "init"], cwd=root, check=True, capture_output=True)
            (root / "docs").mkdir()
            subprocess.run(["git", "mv", ".cargo/audit.toml", "docs/audit.toml"],
                           cwd=root, check=True, capture_output=True)

            def diff(*extra: str) -> str:
                return subprocess.run(
                    ["git", "diff", "--name-only", *extra, "HEAD"],
                    cwd=root, check=True, capture_output=True, text=True,
                ).stdout

            # Default behaviour reports only the destination -> audit would be
            # skipped. This is the false-green the workflow must not reproduce.
            self.assertFalse(check_pattern(audit_pattern, diff()))
            # The workflow disables rename detection, exposing the deleted path.
            self.assertIn(".cargo/audit.toml", diff("--no-renames"))
            self.assertTrue(check_pattern(audit_pattern, diff("--no-renames")))

    def test_failed_or_cancelled_audit_fails_ci_success(self) -> None:
        gate = job_body(CI, "ci-success")
        self.assertIn("      - security-audit\n", gate)
        self.assertIn("if: always()", gate)
        script = textwrap.dedent(gate.split("        run: |\n", 1)[1])
        for status in ("success", "failure", "cancelled"):
            with self.subTest(status=status), tempfile.TemporaryDirectory() as directory:
                values = {"needs.security-audit.result": status,
                          "needs.detect-changes.outputs.audit": "false",
                          "needs.detect-changes.outputs.should_test": "true"}
                substituted = re.sub(r"\$\{\{\s*(.*?)\s*\}\}",
                                     lambda match: values.get(match.group(1), "success"), script)
                result = subprocess.run(
                    ["bash", "-e", "-s"], input=substituted.replace("\r\n", "\n"), check=False,
                    capture_output=True, text=True,
                    env={**os.environ, "GITHUB_STEP_SUMMARY": str(Path(directory) / "summary")},
                )
                self.assertEqual(result.returncode == 0, status == "success", result.stderr)

    def test_skipped_audit_fails_when_audit_input_changed(self) -> None:
        # If change detection misses an audit input (e.g. a rename) and the
        # security-audit job is skipped or cancelled, the aggregate gate must
        # still go red. Assert the guard structurally: it must compare both the
        # audit flag and the job result, set failed=1, and only accept success.
        gate = job_body(CI, "ci-success")
        script = textwrap.dedent(gate.split("        run: |\n", 1)[1])

        guard = re.search(
            r'if \[\[ "\$\{\{ needs\.detect-changes\.outputs\.audit \}\}" == "true" &&\s*\n'
            r'\s*"\$\{\{ needs\.security-audit\.result \}\}" != "success" \]\]; then\n'
            r'(.*?)\n\s*else',
            script, re.DOTALL,
        )
        self.assertIsNotNone(guard,
                             "ci-success must fail when an audit input changed but the audit job did not succeed")
        self.assertIn("failed=1", guard.group(1))
        self.assertIn("security-audit", guard.group(1))
        # In all results other than success (skipped/cancelled/failure) the
        # condition `!= "success"` holds, so failed=1 is set. On success it does
        # not hold and the normal check_job path is used instead.
        self.assertIn('check_job "security-audit" "${{ needs.security-audit.result }}"', script)


if __name__ == "__main__":
    unittest.main()
