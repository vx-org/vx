## 2026-10-14: Distinguishing a 7z path-guard rejection from an OS error in vx

In `crates/vx-runtime-http/src/installer.rs`, every error raised inside the 7z extractor is wrapped
as `Failed to extract 7z archive: {e}` (and `vx-installer` uses `7z extraction failed: {e}`).
So when a test expecting the `Unsafe path in 7z archive` rejection reports a *bare* OS error such as
`Access is denied. (os error 5)`, the error came from the setup that runs **before** the guard ever
sees an entry name: `create_dir_all(dest)`, `sevenz_signature_offset()`, or `open_sevenz_payload()`.

**Why it matters:** none of those three see the archive's entry names, so a bare OS error in this
path cannot be a path-traversal defect. A missing wrapper prefix is the fastest way to prove it.

**How to apply:** before treating such a CI failure as deterministic, (1) check the error for the
wrapper prefix, and (2) check whether the identical test passed the same job on adjacent `main`
heads. On 2026-10-14 `test_sfx_rejects_paths_outside_destination::case_1` failed once on a Windows
full job with os error 5 but had passed on the two previous `main` heads — environment flake, not a
product regression. Note the default nextest profile gives non-e2e tests **0 retries**, so a single
transient OS error fails the whole `CI Success` gate.
