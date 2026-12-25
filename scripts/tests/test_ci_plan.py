"""Exercise the same planner invoked by each workflow, without Cargo or network."""

import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "scripts"))
import ci_plan as ci  # noqa: E402
from check_docs import check_docs  # noqa: E402


class RouteTests(unittest.TestCase):
    def test_docs_never_select_native_work(self):
        for path in ("README.md", "README_zh.md", "llms-full.txt", "CONTRIBUTING.md",
                     "docs/guide/start.md", "docs/zh/guide/start.md", "docs/public/logo.svg",
                     "docs/.vitepress/config.ts", "docs/package-lock.json", "crates/vx-cli/README.md"):
            with self.subTest(path=path):
                route = ci.plan({path})
                self.assertTrue(route.pop("docs"))
                self.assertEqual(route.pop("site"), path.startswith("docs/"))
                self.assertFalse(any(route.values()), route)
        self.assertFalse(ci.plan({"docs/index.md"}, main_push=True)["site"])
        self.assertEqual(check_docs(ROOT), [])

    def test_source_selects_actual_consumers(self):
        route = ci.plan({"crates/vx-output-filter/src/lib.rs"})
        packages = set(route["test_packages"].split()[1::2])
        self.assertTrue({"vx-output-filter", "vx-resolver", "vx-cli", "vx"} <= packages)
        self.assertNotIn("vx-installer", packages)
        self.assertFalse(route["docs"])
        self.assertTrue(route["cross"])
        self.assertTrue(route["codeql"])

    def test_test_only_selects_owner_without_reverse_dependencies(self):
        route = ci.plan({"crates/vx-cache/tests/cache_tests.rs"})
        self.assertEqual(route["test_packages"], "-p vx-cache")
        for key in ("cross", "action", "docker", "provider_e2e", "benchmark"):
            self.assertFalse(route[key], key)

    def test_mixed_is_union(self):
        code = "crates/vx-config/src/lib.rs"
        mixed = ci.plan({"docs/zh/index.md", code})
        self.assertEqual(mixed, {**ci.plan({code}), "docs": True, "site": True})
        self.assertTrue(mixed["benchmark"])

    def test_embedded_skills_select_vx_cli_without_unrelated_companions(self):
        for path in ("skills/vx-usage/SKILL.md", "skills/worktrunk/SKILL.md"):
            with self.subTest(path=path):
                route = ci.plan({path})
                self.assertTrue(route["should_build"] and route["should_test"])
                self.assertEqual(route["test_packages"], "-p vx -p vx-cli")
                self.assertTrue(route["cross"] and route["codeql"])
                for key in ("docs", "site", "provider_e2e", "action", "docker", "benchmark"):
                    self.assertFalse(route[key], key)
        doc_route = ci.plan({"skills/README.md"})
        self.assertTrue(doc_route.pop("docs"))
        self.assertFalse(any(doc_route.values()), doc_route)

    def test_transitive_rust_changes_route_companions_without_provider_bleed(self):
        for path in (
            "crates/vx-runtime-core/src/lib.rs",
            "crates/vx-versions/src/lib.rs",
            "crates/vx-cache/src/lib.rs",
        ):
            with self.subTest(path=path):
                route = ci.plan({path})
                for key in ("provider_e2e", "action", "docker", "benchmark"):
                    self.assertTrue(route[key], key)
                self.assertFalse(route["provider_subset"])
        ripgrep = ci.plan({"crates/vx-providers/ripgrep/provider.star"})
        self.assertTrue(ripgrep["provider_e2e"] and ripgrep["provider_subset"])
        self.assertEqual(ripgrep["changed_providers"], "ripgrep")
        for key in ("action", "docker", "benchmark"):
            self.assertFalse(ripgrep[key], key)
        node = ci.plan({"crates/vx-providers/node/provider.star"})
        self.assertFalse(node["benchmark"])

    def test_shared_planner_and_rust_ci_inputs_trigger_companions(self):
        for path in (
            "scripts/ci_plan.py",
            ".github/actions/setup-rust-sccache/action.yml",
            "Cargo.lock",
            "crates/vx-args/Cargo.toml",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            "crates/vx-unknown/src/lib.rs",
        ):
            with self.subTest(path=path):
                route = ci.plan({path})
                self.assertEqual(route["test_packages"], "--workspace")
                for key in ("provider_e2e", "action", "docker", "benchmark"):
                    self.assertTrue(route[key], key)
                self.assertFalse(route["provider_subset"])
        mixed = ci.plan({"scripts/ci_plan.py", "crates/vx-providers/node/provider.star"})
        self.assertTrue(mixed["provider_e2e"])
        self.assertFalse(mixed["provider_subset"])
        self.assertEqual(mixed["changed_providers"], "")
        build_docs = ci.plan({".github/actions/build-docs/action.yml"})
        self.assertTrue(build_docs["site"])
        for key in ("provider_e2e", "action", "docker", "benchmark"):
            self.assertFalse(build_docs[key], key)

    def test_windows_bridge_is_embedded_in_cli(self):
        route = ci.plan({"crates/vx-msbuild-bridge/src/main.rs"})
        self.assertIn("-p vx-cli", route["test_packages"])
        self.assertFalse(route["cross"])
        self.assertFalse(route["docker"])

    def test_provider_selection_and_removal(self):
        node = "crates/vx-providers/node/provider.star"
        for main in (False, True):
            route = ci.plan({node, "README.md"}, main_push=main)
            self.assertTrue(route["provider_subset"])
            self.assertEqual(route["changed_providers"], "node")
            self.assertTrue(route["provider_static"] and route["action"] and route["docker"])
        for path in ("crates/vx-runtime/src/lib.rs", "crates/vx-providers/deleted/provider.star"):
            route = ci.plan({node, path})
            self.assertTrue(route["provider_e2e"])
            self.assertFalse(route["provider_subset"])
            self.assertEqual(route["changed_providers"], "")

    def test_build_inputs_and_unknown_crates_cannot_hide_in_a_mixed_change(self):
        for path in ("Cargo.lock", "vx.lock", ".config/nextest.toml", ".cargo/config.toml",
                     "crates/vx-cli/build.rs", "crates/vx-args/Cargo.toml", "rust-toolchain.toml",
                     ".github/workflows/ci.yml", ".github/actions/setup-rust-sccache/action.yml",
                     "scripts/ci_plan.py", "crates/vx-unknown/src/lib.rs"):
            with self.subTest(path=path):
                route = ci.plan({path, "crates/vx-args/src/lib.rs", "docs/index.md"})
                self.assertEqual(route["test_packages"], "--workspace")
                self.assertTrue(route["should_test"] and route["site"])

    def test_empty_diff_and_manual_checks(self):
        for paths in (None, set()):
            route = ci.plan(paths)
            self.assertEqual(route["test_packages"], "--workspace")
            for key in ("should_build", "should_test", "audit", "provider_static", "cross",
                        "site", "codeql", "docker", "provider_e2e", "action", "benchmark"):
                self.assertTrue(route[key], key)
            self.assertFalse(route["provider_subset"])

    def test_companions_use_the_same_plan(self):
        for name, key in (("ci", "should_test"), ("codeql", "codeql"), ("benchmark", "benchmark"),
                          ("test-docker", "docker"), ("test-action", "action"),
                          ("test-providers", "provider_e2e")):
            workflow = (ROOT / ".github/workflows" / f"{name}.yml").read_text(encoding="utf-8")
            self.assertIn("python3 scripts/ci_plan.py", workflow)
            self.assertIn(f"steps.filter.outputs.{key}", workflow)
            self.assertNotIn("git diff --name-only", workflow)


class ChangeDetectionTests(unittest.TestCase):
    base, head = "a" * 40, "b" * 40
    pr = {"pull_request": {"base": {"sha": base}, "head": {"sha": head}, "changed_files": 1}}
    push = {"before": base, "after": head}

    @patch("ci_plan.subprocess.check_output")
    def test_pr_merge_base_and_push_range_preserve_removed_paths(self, run):
        run.return_value = b".cargo/audit.toml\0docs/audit.toml\0"
        for event, payload, dots in (("pull_request", self.pr, "..."), ("push", self.push, "..")):
            route = ci.plan(ci.changed_files(event, payload))
            self.assertTrue(route["audit"] and route["site"])
            args = run.call_args.args[0]
            self.assertIn(self.base + dots + self.head, args)
            self.assertIn("--no-renames", args)
            self.assertIn("-z", args)

    @patch("ci_plan.subprocess.check_output")
    def test_unreliable_diff_falls_back_without_guessing_head_parent(self, run):
        for event, payload in (("workflow_dispatch", {}), ("schedule", {}),
                               ("push", {**self.push, "before": "0" * 40}), ("pull_request", {})):
            self.assertIsNone(ci.changed_files(event, payload))
        run.assert_not_called()
        run.return_value = b"README.md\0"
        pr = {"pull_request": {**self.pr["pull_request"], "changed_files": 2}}
        self.assertIsNone(ci.changed_files("pull_request", pr))
        run.return_value = b""
        self.assertIsNone(ci.changed_files("push", self.push))
        run.side_effect = subprocess.CalledProcessError(1, "git")
        self.assertIsNone(ci.changed_files("push", self.push))
