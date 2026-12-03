"""Evaluate authenticated GitHub PR webhook deliveries outside PR-controlled CI."""

from __future__ import annotations

import argparse
import base64
import json
import os
import re
import sqlite3
import sys
from pathlib import Path
from urllib.error import HTTPError
from urllib.request import HTTPRedirectHandler, Request, build_opener

from validate_commit_markers import Commit, validate_commits
from validate_pr_title import is_valid_title
from validate_release_pr import EXPECTED_HEAD_PREFIX, validation_errors

REPOSITORY = "vx-org/vx"
API = f"https://api.github.com/repos/{REPOSITORY}/"
ACTIONS = {"opened", "edited", "reopened", "synchronize"}
POLICIES = (
    "validate_pr_title.py",
    "validate_commit_markers.py",
    "validate_release_pr.py",
)


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


class Repository:
    def __init__(self, token: str, publish: bool):
        self.token = token
        self.publish = publish
        self.client = build_opener(NoRedirect())

    def request(self, url, body=None):
        if not url.startswith(API):
            raise ValueError("Unexpected repository URL")
        if body is not None and not self.publish:
            raise ValueError("Read-only verification cannot write statuses")
        headers = {
            "Authorization": f"Bearer {self.token}",
            "Accept": "application/vnd.github+json",
            "X-GitHub-Api-Version": "2022-11-28",
            "User-Agent": "vx-pr-event-validator",
            "Content-Type": "application/json",
        }
        data = json.dumps(body).encode() if body is not None else None
        with self.client.open(
            Request(url, data=data, headers=headers), timeout=30
        ) as response:
            return json.load(response), response.headers.get("Link", "")

    def get(self, path):
        return self.request(API + path)[0]

    def pages(self, path):
        url = API + path + "?per_page=100"
        while url:
            items, links = self.request(url)
            yield from items
            match = re.search(r'<([^>]+)>; rel="next"', links)
            url = match.group(1) if match else None

    def check_baseline(self, base_sha):
        # Compare data only. Never import or execute a file supplied by the PR or API.
        for name in POLICIES:
            blob = self.get(f"contents/scripts/{name}?ref={base_sha}")
            remote = base64.b64decode(blob["content"]).replace(b"\r\n", b"\n")
            deployed = (
                Path(__file__).with_name(name).read_bytes().replace(b"\r\n", b"\n")
            )
            if blob["type"] != "file" or remote != deployed:
                raise ValueError(f"Deployed policy differs from base commit: {name}")

    def write(self, sha, context, state, number, delivery_id):
        status, _ = self.request(
            API + f"statuses/{sha}",
            {
                "context": context,
                "state": state,
                "description": f"{context}: {state}; PR #{number}, delivery {delivery_id}",
                "target_url": f"https://github.com/{REPOSITORY}/pull/{number}",
            },
        )
        if status["context"] != context or status["state"] != state:
            raise RuntimeError("GitHub did not confirm the submitted status")
        return status["id"]


def snapshot(pr):
    return (
        pr["state"],
        pr["title"],
        pr["head"]["sha"],
        pr["head"]["ref"],
        (pr["head"]["repo"] or {}).get("full_name"),
        pr["base"]["sha"],
        pr["base"]["ref"],
        pr["base"]["repo"]["full_name"],
        pr["user"]["login"],
        pr["commits"],
        pr["changed_files"],
    )


def is_release(pr):
    return pr["base"]["ref"] == "main" and pr["head"]["ref"].startswith(
        EXPECTED_HEAD_PREFIX
    )


def verdicts(api, pr):
    # Statuses attach to commits, not PR numbers. A verdict for one PR must
    # never make a different open PR with the same head appear to pass.
    matching = [
        item["number"]
        for item in api.pages("pulls")
        if item["head"]["sha"] == pr["head"]["sha"]
    ]
    if matching != [pr["number"]]:
        raise ValueError("PR head is not unique among open pull requests")
    api.check_baseline(pr["base"]["sha"])
    number = pr["number"]
    commits = list(api.pages(f"pulls/{number}/commits"))
    if (
        len(commits) != pr["commits"]
        or not commits
        or commits[-1]["sha"] != pr["head"]["sha"]
    ):
        raise ValueError("Incomplete or stale PR commit list")
    records = [Commit("title", pr["title"])]
    records.extend(Commit(item["sha"], item["commit"]["message"]) for item in commits)
    results = {
        "PR Title": is_valid_title(pr["title"]),
        "CI Skip Marker": validate_commits(records).ok,
    }
    if is_release(pr):
        files = list(api.pages(f"pulls/{number}/files"))
        if len(files) != pr["changed_files"]:
            raise ValueError("Incomplete PR file list")
        errors = validation_errors(
            head_ref=pr["head"]["ref"],
            base_ref=pr["base"]["ref"],
            author=pr["user"]["login"],
            files=[item["filename"] for item in files],
        )
        valid = not errors and (pr["head"]["repo"] or {}).get("full_name") == REPOSITORY
        results["Release PR Gate"] = valid
        # Same commit-status context as ci-release-pr.yml. The normal CI check run
        # is independent, and the release operator must also verify that run.
        results["CI Success"] = (
            valid and results["CI Skip Marker"] and results["PR Title"]
        )
    return {context: "success" if ok else "failure" for context, ok in results.items()}


def process(api, hook, delivery_id):
    delivery = api.get(f"hooks/{hook}/deliveries/{delivery_id}")
    if delivery["id"] != delivery_id or delivery["event"] != "pull_request":
        raise ValueError("Unexpected delivery identity")
    payload = delivery["request"]["payload"]
    if delivery["action"] != payload["action"] or payload["action"] not in ACTIONS:
        raise ValueError("Unexpected PR event action")
    if (
        payload["repository"]["full_name"] != REPOSITORY
        or payload["repository"]["id"] != delivery["repository_id"]
    ):
        raise ValueError("Unexpected event repository")
    number = payload["number"]
    event_pr = payload["pull_request"]
    if type(number) is not int or event_pr["number"] != number:
        raise ValueError("Invalid PR number")
    sha = event_pr["head"]["sha"]
    if not re.fullmatch(r"[a-f0-9]{40}", sha):
        raise ValueError("Invalid head SHA")
    pr = api.get(f"pulls/{number}")
    if pr["state"] != "open" or pr["head"]["sha"] != sha:
        return {"pr": number, "head": sha, "superseded": True}
    if pr["base"]["repo"]["full_name"] != REPOSITORY:
        raise ValueError("Unexpected PR base repository")
    try:
        if event_pr["base"]["sha"] != pr["base"]["sha"]:
            api.check_baseline(event_pr["base"]["sha"])
        results = verdicts(api, pr)
    except (ValueError, KeyError, OSError) as exc:
        # Invalidate earlier successes on a still-current SHA if inputs cannot
        # be verified. Leave the delivery unacknowledged so the worker retries.
        contexts = ["PR Title", "CI Skip Marker"]
        if is_release(pr):
            contexts.extend(["Release PR Gate", "CI Success"])
        if api.publish and snapshot(api.get(f"pulls/{number}")) == snapshot(pr):
            for context in contexts:
                api.write(sha, context, "error", number, delivery_id)
        raise RuntimeError(f"Cannot verify PR #{number}") from exc
    if snapshot(api.get(f"pulls/{number}")) != snapshot(pr):
        raise RuntimeError(f"PR #{number} changed during validation; retry")
    status_ids = {}
    if api.publish:
        for context, state in results.items():
            status_ids[context] = api.write(sha, context, state, number, delivery_id)
        if snapshot(api.get(f"pulls/{number}")) != snapshot(pr):
            raise RuntimeError(f"PR #{number} changed while writing statuses; retry")
    return {
        "pr": number,
        "head": sha,
        "base": pr["base"]["sha"],
        "delivery": delivery_id,
        "published": api.publish,
        "checks": results,
        "status_ids": status_ids,
    }


def poll(api, hook, database):
    with sqlite3.connect(database, timeout=2) as db:
        db.execute(
            "CREATE TABLE IF NOT EXISTS receipts (hook INTEGER, delivery INTEGER, "
            "result TEXT NOT NULL, PRIMARY KEY (hook, delivery))"
        )
        # Oldest first, including redeliveries. Serialize evaluation and writing
        # across worker processes sharing this database.
        events = [
            row
            for row in api.pages(f"hooks/{hook}/deliveries")
            if row["event"] == "pull_request" and row["action"] in ACTIONS
        ]
        failed = False
        for event in reversed(events):
            db.execute("BEGIN IMMEDIATE")
            try:
                receipt = db.execute(
                    "SELECT 1 FROM receipts WHERE hook=? AND delivery=?",
                    (hook, event["id"]),
                ).fetchone()
                if not receipt:
                    result = process(api, hook, event["id"])
                    db.execute(
                        "INSERT INTO receipts VALUES (?,?,?)",
                        (hook, event["id"], json.dumps(result)),
                    )
                    print(json.dumps(result), flush=True)
                db.commit()
            except (OSError, KeyError, RuntimeError, ValueError) as exc:
                db.rollback()
                print(
                    f"Delivery {event['id']} failed: {type(exc).__name__}",
                    file=sys.stderr,
                )
                failed = True
    return int(failed)


def windows_service_token():
    """Read the current user's service-specific Windows Generic Credential."""
    from ctypes import POINTER, Structure, byref, c_void_p, cast, string_at, windll
    from ctypes.wintypes import BOOL, DWORD, FILETIME, LPBYTE, LPCWSTR

    class Credential(Structure):
        _fields_ = [
            ("Flags", DWORD),
            ("Type", DWORD),
            ("TargetName", LPCWSTR),
            ("Comment", LPCWSTR),
            ("LastWritten", FILETIME),
            ("CredentialBlobSize", DWORD),
            ("CredentialBlob", LPBYTE),
            ("Persist", DWORD),
            ("AttributeCount", DWORD),
            ("Attributes", c_void_p),
            ("TargetAlias", LPCWSTR),
            ("UserName", LPCWSTR),
        ]

    pointer = POINTER(Credential)()
    advapi = windll.advapi32
    advapi.CredReadW.argtypes = [LPCWSTR, DWORD, DWORD, POINTER(POINTER(Credential))]
    advapi.CredReadW.restype = BOOL
    advapi.CredFree.argtypes = [c_void_p]
    advapi.CredFree.restype = None
    if not advapi.CredReadW("vx-org/vx/pr-event-validator", 1, 0, byref(pointer)):
        return None
    try:
        credential = pointer.contents
        return string_at(
            credential.CredentialBlob, credential.CredentialBlobSize
        ).decode("utf-16-le")
    finally:
        advapi.CredFree(cast(pointer, c_void_p))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--hook", required=True, type=int)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--delivery", type=int)
    mode.add_argument("--database", type=Path)
    parser.add_argument("--publish", action="store_true")
    args = parser.parse_args()
    if args.database and not args.publish:
        parser.error("Receipt storage is for published results only")
    if args.delivery and args.publish:
        parser.error("Publish through the serialized delivery queue with --database")
    token = os.environ.get("VX_PR_EVENT_TOKEN")
    if not token and args.publish and os.name == "nt":
        token = windows_service_token()
    if not token and not args.publish:
        token = os.environ.get("GITHUB_TOKEN")
    if not token:
        parser.error("Configure the dedicated VX_PR_EVENT_TOKEN credential")
    if args.publish and not token.startswith(("github_pat_", "ghs_")):
        parser.error(
            "Publication requires a repository-scoped fine-grained or installation token"
        )
    api = Repository(token, args.publish)
    if args.delivery:
        result = process(api, args.hook, args.delivery)
        print(json.dumps(result))
        return int(any(s != "success" for s in result.get("checks", {}).values()))
    return poll(api, args.hook, args.database)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except HTTPError as exc:
        sys.exit(f"GitHub API request failed (HTTP {exc.code})")
    except (OSError, ValueError, KeyError, RuntimeError, sqlite3.Error) as exc:
        sys.exit(f"PR validation failed: {type(exc).__name__}: {exc}")
