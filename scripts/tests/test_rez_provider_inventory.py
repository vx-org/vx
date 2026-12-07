"""Validate the report's classification independently of future provider releases."""

import tempfile
import unittest
from pathlib import Path

from scripts.rez_provider_inventory import PROVIDERS, inspect_provider


class ProviderInventoryTests(unittest.TestCase):
    def test_each_builtin_has_source_evidence(self):
        paths = list(PROVIDERS.glob("*/provider.star"))
        self.assertTrue(paths)
        for path in paths:
            with self.subTest(provider=path.parent.name):
                row = inspect_provider(path)
                self.assertEqual(row["provider"], path.parent.name)
                self.assertTrue(row["source"].startswith(
                    f"crates/vx-providers/{path.parent.name}/provider.star:"
                ))

    def test_activation_is_separate_from_install_route(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "provider.star"
            for published, activation in [("False", "disabled"), ("True", "pinned")]:
                with self.subTest(published=published):
                    path.write_text(
                        'runtimes = [runtime_def("demo"), bundled_runtime_def("demox", "demo")]\n'
                        '_releases = {"1": "demo-1-r1"}\n'
                        f'_source = rez_bundle_source("owner", "demo", "demo", '
                        f'release_tags=_releases, published={published})\n'
                        'rez_bundle = _source["rez_bundle"]\n'
                        '_legacy = github_rust_provider("upstream", "demo")\n'
                        'download_url = _legacy["download_url"]\n',
                        encoding="utf-8",
                    )
                    row = inspect_provider(path)
                    self.assertEqual(row["existing_route"], "template-download")
                    self.assertEqual(row["bundled_runtimes"], ["demox"])
                    self.assertEqual(row["rez"]["activation"], activation)
                    self.assertEqual(row["rez"]["release_tags"],
                                     {"1": "demo-1-r1"} if published == "True" else {})


if __name__ == "__main__":
    unittest.main()
