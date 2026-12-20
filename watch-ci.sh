#!/usr/bin/env bash
SHA="b4a3f105e6043c0a3a54f50e232333feadf9aa02"
REPO=vx-org/vx
BRANCH=renovate/test-case-3.x-lockfile
RUN=""
for i in $(seq 1 90); do
  RUN=$(gh run list --repo $REPO --branch $BRANCH --workflow ci.yml --limit 10 --json databaseId,headSha,status         --jq ".[] | select(.headSha==\"$SHA\") | .databaseId" | head -1)
  [ -n "$RUN" ] && break
  sleep 20
done
if [ -z "$RUN" ]; then echo "NO_RUN_FOUND"; exit 1; fi
echo "CI_RUN=$RUN"
for i in $(seq 1 400); do
  st=$(gh run view $RUN --repo $REPO --json status,conclusion --jq '.status + " " + (.conclusion // "pending")')
  case "$st" in completed*) echo "FINAL $st"; break;; esac
  sleep 30
done
echo "--- jobs ---"
gh run view $RUN --repo $REPO --json jobs --jq '.jobs[] | select(.name|test("Windows|CI Success|Installer")) | {name, conclusion}'
