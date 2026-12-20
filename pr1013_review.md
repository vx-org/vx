## ACK — PR #1013 tower-http 0.6 → 0.7

**Verdict: ACK** — clean dependency bump, no issues.

### Changes reviewed:
- `Cargo.lock`: `tower-http 0.7.0` added alongside existing `0.6.11` (dual-version compatible)
- `crates/workspace-hack/Cargo.toml`: version bump `0.6` → `0.7` across all target triples

### Sanity checks:
- Same feature set preserved: `decompression-br`, `decompression-deflate`, `decompression-gzip`, `follow-redirect`
- `default-features = false` maintained
- vx-runtime-http still uses 0.6.x — no forced upgrade, no API breakage
- cargo-hakari workspace-hack properly regenerated
- All CI green (build, test, benchmark, CodeQL, Docker, providers)
- Mergeable: MERGEABLE

No code changes, no API surface change. Good to merge.

`approved_head_sha=88f6cc66e7f9b06f83caff1d012651dd8099ec5c`
