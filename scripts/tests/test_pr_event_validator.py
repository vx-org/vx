"""Regression checks for delivery identity, immutable inputs and publication boundaries."""

import copy
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from pr_event_validator import REPOSITORY, process


class FakeRepository:
    publish = True

    def __init__(self):
        self.pr = {
            "number": 7,
            "title": "chore: release v1.2.3",
            "state": "open",
            "user": {"login": "loonghao"},
            "changed_files": 3,
            "commits": 1,
            "head": {
                "ref": "release-please--main",
                "sha": "a" * 40,
                "repo": {"full_name": REPOSITORY},
            },
            "base": {"ref": "main", "sha": "b" * 40, "repo": {"full_name": REPOSITORY}},
        }
        self.event = {
            "id": 123,
            "event": "pull_request",
            "action": "synchronize",
            "repository_id": 17,
            "request": {
                "payload": {
                    "action": "synchronize",
                    "number": 7,
                    "pull_request": copy.deepcopy(self.pr),
                    "repository": {"id": 17, "full_name": REPOSITORY},
                }
            },
        }
        self.files = [".release-please-manifest.json", "Cargo.toml", "CHANGELOG.md"]
        self.message = "chore: bump version"
        self.writes = []
        self.reads = 0
        self.change_while_reading = False
        self.open_prs = [self.pr]

    def get(self, path):
        if path == "hooks/9/deliveries/123":
            return self.event
        assert path == "pulls/7"
        self.reads += 1
        if self.change_while_reading and self.reads == 2:
            self.pr["title"] = "changed"
        return copy.deepcopy(self.pr)

    def pages(self, path):
        if path == "pulls":
            return self.open_prs
        if path == "pulls/7/files":
            return [{"filename": name} for name in self.files]
        assert path == "pulls/7/commits"
        return [{"sha": self.pr["head"]["sha"], "commit": {"message": self.message}}]

    def check_baseline(self, base_sha):
        assert base_sha == "b" * 40

    def write(self, sha, context, state, number, delivery):
        self.writes.append((sha, context, state, number, delivery))


class DeliveryTests(unittest.TestCase):
    def setUp(self):
        self.api = FakeRepository()

    def evaluate(self):
        return process(self.api, 9, 123)

    def test_release_success_is_bound_to_event_sha(self):
        result = self.evaluate()
        self.assertEqual(set(result["checks"].values()), {"success"})
        self.assertEqual(len(self.api.writes), 4)
        self.assertTrue(
            all(row[0] == "a" * 40 and row[3:] == (7, 123) for row in self.api.writes)
        )

    def test_ordinary_pr_cannot_receive_ci_success_from_the_service(self):
        self.api.pr["head"]["ref"] = "task/change"
        self.assertEqual(set(self.evaluate()["checks"]), {"PR Title", "CI Skip Marker"})

    def test_marker_fails_release_status_even_with_valid_files(self):
        self.api.message += " [skip ci]"
        result = self.evaluate()["checks"]
        self.assertEqual(result["CI Skip Marker"], "failure")
        self.assertEqual(result["CI Success"], "failure")

    def test_release_branch_in_a_fork_is_rejected(self):
        self.api.pr["head"]["repo"]["full_name"] = "contributor/vx"
        self.assertEqual(self.evaluate()["checks"]["Release PR Gate"], "failure")

    def test_superseded_head_has_no_status(self):
        self.api.pr["head"]["sha"] = "c" * 40
        self.assertTrue(self.evaluate()["superseded"])
        self.assertFalse(self.api.writes)

    def test_shared_head_cannot_approve_either_pr(self):
        other = copy.deepcopy(self.api.pr)
        other["number"] = 8
        self.api.open_prs.append(other)
        with self.assertRaises(RuntimeError):
            self.evaluate()
        self.assertEqual({row[2] for row in self.api.writes}, {"error"})

    def test_changed_metadata_cannot_be_published(self):
        self.api.change_while_reading = True
        with self.assertRaises(RuntimeError):
            self.evaluate()
        self.assertFalse(self.api.writes)

    def test_incomplete_files_fail_closed(self):
        self.api.pr["changed_files"] = 4
        with self.assertRaises(RuntimeError):
            self.evaluate()
        self.assertTrue(self.api.writes)
        self.assertEqual({row[2] for row in self.api.writes}, {"error"})

    def test_foreign_delivery_cannot_publish(self):
        self.api.event["request"]["payload"]["repository"]["id"] = 22
        with self.assertRaises(ValueError):
            self.evaluate()
        self.assertFalse(self.api.writes)

    def test_read_only_is_side_effect_free(self):
        self.api.publish = False
        self.assertEqual(self.evaluate()["checks"]["CI Success"], "success")
        self.assertFalse(self.api.writes)
