On Windows, `gh api` (including via the `vx gh` wrapper) emits CRLF line endings. Reproducing the `compare-lines-final-lf` PR diff fingerprint straight from that output yields a **wrong** hash, which looks exactly like head drift or a stale dispatch record.

Strip CR first:

```bash
gh api repos/<owner>/<repo>/compare/<base>...<head> \
  | jq -r '.files[] | .filename + "\t" + (.patch // "")' \
  | tr -d '\r' | LC_ALL=C sort | sha256sum
```

Verified on vx-org/vx#1114 (PIP-4780): without `tr -d '\r'` → `b05300cbb5b3c938c073eaa563f8d3e98b5edbea410908af005846db88b7badf`; with it → `da2fb0d0b5f9f1ffe717570e60ebe17f03e19c20d88056520c58baedd2b8d826`, matching the dispatch record.

Why: the recipe name says "final-lf", so the canonical hash is computed over LF-only bytes; CRLF from the Windows pipe silently changes it.

How to apply: never conclude "head changed / fingerprint mismatch" on this recipe until you have re-computed with CR stripped. If a mismatch persists after stripping, then treat the head as moved and re-dispatch.
