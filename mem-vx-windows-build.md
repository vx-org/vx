## 2026-10-14: Building/testing vx locally on Windows needs the MSVC toolchain

In the vx repo (`G:\PycharmProjects\github\vx`), a plain `cargo test` dies instantly with
`error: Option 'remap-path-scope' given more than once`. Cause: rustup's default host on this
machine is `x86_64-pc-windows-gnu`, so the pinned `rust-toolchain.toml` channel `1.98.1` resolves
to the gnu toolchain; the repo `.cargo/config.toml` sets `[build] rustflags = ["--remap-path-scope=all"]`,
which collides with the copy cargo's target-info probe adds. The repo's
`[target.x86_64-pc-windows-msvc]` section *replaces* `[build] rustflags` instead of adding to it,
so the MSVC toolchain builds cleanly — and MSVC is what GitHub's windows runners use anyway.

**How to apply:** prefix cargo with the MSVC toolchain, e.g.
`cargo +1.98.1-x86_64-pc-windows-msvc test --locked -p vx-runtime-http --features extended-formats`.
Also give long builds a private `CARGO_TARGET_DIR`: `~/.cargo/config.toml` points the default one at a
shared `P:\monica\.cargo-target`, and another agent's build there makes yours print only
"Blocking waiting for file lock on build directory" until it times out. The main checkout's own
`target/` is 74 GB and likewise contended.
