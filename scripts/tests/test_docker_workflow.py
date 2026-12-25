"""Regression tests for Docker CI's Runtime pin change filters."""

from pathlib import Path
import re
import sys
import unittest


REPOSITORY_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPOSITORY_ROOT / "scripts"))
import ci_plan  # noqa: E402

WORKFLOW = REPOSITORY_ROOT / ".github" / "workflows" / "test-docker.yml"
SCRIPT_WORKFLOW = REPOSITORY_ROOT / ".github" / "workflows" / "scripts-tests.yml"


class DockerWorkflowTests(unittest.TestCase):
    def setUp(self) -> None:
        self.workflow = WORKFLOW.read_text(encoding="utf-8")

    def test_push_trigger_includes_runtime_pin_files(self) -> None:
        push = self.workflow.split("\n  push:\n", 1)[1].split("\n  pull_request:", 1)[0]
        paths = re.findall(r'^\s+- "([^"]+)"$', push, re.MULTILINE)
        for path in ("vx.toml", "vx.lock"):
            with self.subTest(path=path):
                self.assertIn(path, paths)

    def test_pull_request_trigger_keeps_required_check_unconditional(self) -> None:
        pull_request = self.workflow.split("\n  pull_request:\n", 1)[1].split(
            "\n  workflow_dispatch:", 1
        )[0]
        self.assertNotIn("paths:", pull_request)
        self.assertNotIn("paths-ignore:", pull_request)

    def test_workflow_changes_run_script_regressions(self) -> None:
        script_workflow = SCRIPT_WORKFLOW.read_text(encoding="utf-8")
        for event, following in (
            ("push", "pull_request"),
            ("pull_request", "workflow_dispatch"),
        ):
            with self.subTest(event=event):
                trigger = script_workflow.split(f"\n  {event}:\n", 1)[1].split(
                    f"\n  {following}:", 1
                )[0]
                self.assertIn('".github/workflows/test-docker.yml"', trigger)

    def test_change_filter_selects_pin_and_existing_docker_inputs(self) -> None:
        self.assertIn("python3 scripts/ci_plan.py", self.workflow)
        self.assertIn("should_run: ${{ steps.filter.outputs.docker }}", self.workflow)
        cases = {
            "vx.toml": True,
            "vx.lock": True,
            "pkg/docker/Dockerfile.prebuilt": True,
            "Dockerfile": True,
            ".github/workflows/test-docker.yml": True,
            "crates/vx-cli/src/main.rs": True,
            "Cargo.toml": True,
            "Cargo.lock": True,
            "README.md\nvx.lock\ndocs/guide.md": True,
            "": True,  # Unknown or empty diffs fail open to full validation.
            "README.md\ndocs/guide.md": False,
            "docs/vx.toml": False,
            "nested/vx.lock": False,
            "vx.toml.bak": False,
            "vx.locked": False,
            "vxXtoml": False,
        }
        for changed, expected in cases.items():
            with self.subTest(changed=changed):
                self.assertEqual(ci_plan.plan(set(changed.splitlines()))["docker"], expected)


if __name__ == "__main__":
    unittest.main()
