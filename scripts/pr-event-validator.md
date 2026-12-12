# PR event validator

Run `pr_event_validator.py` from a reviewed checkout on a trusted host with Python 3.10 or newer. The worker reads GitHub's delivery log for a repository webhook subscribed to `pull_request`. GitHub records deliveries for conflicting PRs and commits containing CI skip markers. The webhook receiver does not decide the outcome.

Use a service credential restricted to `vx-org/vx` with Webhooks read, Contents read, Pull requests read and Commit statuses write. Supply it through the host's secret manager as `VX_PR_EVENT_TOKEN`. On Windows the worker can also read the current service account's Generic Credential named `vx-org/vx/pr-event-validator`. Use a service account with read access to the deployed scripts and write access to the receipt directory. Keep its credential and database outside the checkout.

Run the following command once per minute under the host's supervisor. Supply the numeric ID of the existing PR webhook and an absolute path in a persistent state directory.

```sh
python -E -s -B scripts/pr_event_validator.py --hook "$HOOK_ID" --database "$STATE_DIR/receipts.sqlite" --publish
```

The worker reads every retained relevant delivery, processes unseen IDs in order and records GitHub's status IDs after publication. Monitor the exit code and credential expiry. Restore service before GitHub's delivery retention window expires. After a longer outage, review outstanding PRs and obtain fresh PR events for their current heads. Duplicate delivery attempts can repeat a status after an interrupted write.

To inspect a specific delivery without writing any GitHub state, use a read-only credential with Webhooks and Pull requests access. This mode can use the operator's existing GitHub authentication via `GITHUB_TOKEN`.

```sh
python -E -s -B scripts/pr_event_validator.py --hook "$HOOK_ID" --delivery "$DELIVERY_ID"
```

The service compares its deployed validators with the immutable PR base files before evaluating metadata. If a base policy changes, review and deploy the matching policy. It checks the head SHA, complete commit and file counts, and PR metadata before writing results. A closed PR or superseded head is recorded without a status write.

Ordinary PRs receive `PR Title` and `CI Skip Marker`. Release branches targeting main also receive `Release PR Gate` and the existing release-policy commit status `CI Success`. The Actions CI check run retains its own conclusion. When both a commit status and a check run share a required name, GitHub requires both to pass. [GitHub status check semantics](https://docs.github.com/en/pull-requests/how-tos/merge-and-close-pull-requests/troubleshooting-required-status-checks)

The worker has no merge, review, Actions administration or release operation. Release operators still check the current head's CI, review decision, open review threads and mergeability.
