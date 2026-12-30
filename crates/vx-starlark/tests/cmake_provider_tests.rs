//! Regression tests for the CMake provider's platform layout resolution.
//!
//! macOS universal archives (`cmake-{version}-macos-universal.tar.gz`) place
//! `cmake`, `ctest`, and `cpack` under `CMake.app/Contents/bin/`, whereas Linux
//! and Windows use `bin/`.
//!
//! See <https://github.com/vx-org/vx/issues/1268>.

use std::path::PathBuf;
use std::sync::Arc;

use starlark::assert::Assert;
use starlark::syntax::Dialect;
use vx_runtime::{Platform, Runtime};
use vx_starlark::build_runtimes;
use vx_starlark::provider_test_support::assert_provider_star_lint_clean;

fn cmake_provider_star() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/ parent")
        .join("vx-providers/cmake/provider.star");
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

/// Strip top-level `load(...)` statements and stub the symbols used at module
/// scope so pure layout/path/env functions can be evaluated with arbitrary
/// mock `ctx.platform` values on any host OS.
fn cmake_provider_source_for_eval() -> String {
    let mut out = String::from(
        r#"
def runtime_def(name, **_kwargs):
    return {"name": name}
def bundled_runtime_def(name, bundled_with, **_kwargs):
    return {"name": name, "bundled_with": bundled_with}
def github_permissions(**_kwargs):
    return {}
def system_install_strategies(s):
    return s
def winget_install(pkg, **_kwargs):
    return {"pkg": pkg}
def choco_install(pkg, **_kwargs):
    return {"pkg": pkg}
def brew_install(pkg, **_kwargs):
    return {"pkg": pkg}
def apt_install(pkg, **_kwargs):
    return {"pkg": pkg}
def make_fetch_versions(_owner, _repo):
    return lambda _ctx: []
def rez_bundle_source(_owner, _repo, _tool, **_kwargs):
    return {
        "fetch_versions": lambda _ctx: [],
        "download_url": lambda _ctx, _version: None,
        "install_layout": lambda _ctx, _version: None,
        "rez_bundle": lambda _ctx, _version: None,
    }
def github_asset_url(owner, repo, tag, asset):
    return "https://github.com/{}/{}/releases/download/{}/{}".format(owner, repo, tag, asset)
"#,
    );
    let src = cmake_provider_star();
    let mut in_load = false;
    for line in src.lines() {
        let trimmed = line.trim();
        if in_load {
            if trimmed.contains(')') {
                in_load = false;
            }
            continue;
        }
        if trimmed.starts_with("load(") {
            if !trimmed.contains(')') {
                in_load = true;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn eval_true(expr: &str) {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    let source = format!("{}\n{}", cmake_provider_source_for_eval(), expr);
    a.is_true(&source);
}

#[test]
fn test_cmake_provider_star_lint_clean() {
    assert_provider_star_lint_clean(&cmake_provider_star());
}

#[test]
fn test_cmake_install_layout_macos_universal_uses_app_bundle() {
    for arch in ["arm64", "x64"] {
        eval_true(&format!(
            r#"
ctx = struct(platform = struct(os = "macos", arch = "{arch}", target = ""))
layout = install_layout(ctx, "4.3.1")
(
    layout["type"] == "archive"
    and layout["strip_prefix"] == "cmake-4.3.1-macos-universal"
    and layout["executable_paths"] == [
        "CMake.app/Contents/bin/cmake",
        "CMake.app/Contents/bin/ctest",
        "CMake.app/Contents/bin/cpack",
    ]
)
"#
        ));
    }
}

#[test]
fn test_cmake_install_layout_linux_and_windows_preserve_bin_dir() {
    let cases = [
        (
            "linux",
            "x64",
            "cmake-3.28.0-linux-x86_64",
            r#"["bin/cmake", "bin/ctest", "bin/cpack"]"#,
        ),
        (
            "linux",
            "arm64",
            "cmake-3.28.0-linux-aarch64",
            r#"["bin/cmake", "bin/ctest", "bin/cpack"]"#,
        ),
        (
            "windows",
            "x64",
            "cmake-3.28.0-windows-x86_64",
            r#"["bin/cmake.exe", "bin/ctest.exe", "bin/cpack.exe"]"#,
        ),
        (
            "windows",
            "arm64",
            "cmake-3.28.0-windows-arm64",
            r#"["bin/cmake.exe", "bin/ctest.exe", "bin/cpack.exe"]"#,
        ),
    ];

    for (os, arch, strip, expected_paths) in cases {
        eval_true(&format!(
            r#"
ctx = struct(platform = struct(os = "{os}", arch = "{arch}", target = ""))
layout = install_layout(ctx, "3.28.0")
(
    layout["type"] == "archive"
    and layout["strip_prefix"] == "{strip}"
    and layout["executable_paths"] == {expected_paths}
)
"#
        ));
    }
}

#[test]
fn test_cmake_get_execute_path_macos_bundle_for_all_runtimes() {
    for arch in ["arm64", "x64"] {
        for runtime in ["cmake", "ctest", "cpack"] {
            eval_true(&format!(
                r#"
ctx = struct(
    platform = struct(os = "macos", arch = "{arch}", target = ""),
    install_dir = "/opt/cmake",
    vx_home = "/Users/dev/.vx",
    runtime_name = "{runtime}",
)
get_execute_path(ctx, "4.3.1") == "/opt/cmake/CMake.app/Contents/bin/{runtime}"
"#
            ));
        }
    }
}

#[test]
fn test_cmake_get_execute_path_macos_defaults_to_cmake_when_runtime_name_missing() {
    eval_true(
        r#"
ctx = struct(
    platform = struct(os = "macos", arch = "arm64", target = ""),
    install_dir = "/opt/cmake",
    vx_home = "/Users/dev/.vx",
)
get_execute_path(ctx, "4.3.1") == "/opt/cmake/CMake.app/Contents/bin/cmake"
"#,
    );
}

#[test]
fn test_cmake_get_execute_path_linux_and_windows_preserved() {
    let cases = [
        ("linux", "x64", "cmake", "/opt/cmake/bin/cmake"),
        ("linux", "x64", "ctest", "/opt/cmake/bin/ctest"),
        ("linux", "x64", "cpack", "/opt/cmake/bin/cpack"),
        ("windows", "x64", "cmake", "/opt/cmake/bin/cmake.exe"),
        ("windows", "x64", "ctest", "/opt/cmake/bin/ctest.exe"),
        ("windows", "x64", "cpack", "/opt/cmake/bin/cpack.exe"),
    ];

    for (os, arch, runtime, expected) in cases {
        eval_true(&format!(
            r#"
ctx = struct(
    platform = struct(os = "{os}", arch = "{arch}", target = ""),
    install_dir = "/opt/cmake",
    vx_home = "/home/user/.vx",
    runtime_name = "{runtime}",
)
get_execute_path(ctx, "3.28.0") == "{expected}"
"#
        ));
    }
}

#[test]
fn test_cmake_environment_macos_prepends_app_bundle_bin() {
    for arch in ["arm64", "x64"] {
        eval_true(&format!(
            r#"
ctx = struct(
    platform = struct(os = "macos", arch = "{arch}", target = ""),
    install_dir = "/opt/cmake",
    vx_home = "/Users/dev/.vx",
)
env = environment(ctx, "4.3.1")
path_ops = [op for op in env if op.get("key") == "PATH" and op.get("op") == "prepend"]
len(path_ops) == 1 and path_ops[0]["value"] == "/opt/cmake/CMake.app/Contents/bin"
"#
        ));
    }
}

#[test]
fn test_cmake_environment_linux_and_windows_prepend_bin() {
    let cases = [
        ("linux", "x64", "/opt/cmake", "/opt/cmake/bin"),
        ("windows", "x64", "C:/vx/cmake", "C:/vx/cmake/bin"),
    ];

    for (os, arch, install_dir, expected) in cases {
        eval_true(&format!(
            r#"
ctx = struct(
    platform = struct(os = "{os}", arch = "{arch}", target = ""),
    install_dir = "{install_dir}",
    vx_home = "/vx",
)
env = environment(ctx, "3.28.0")
path_ops = [op for op in env if op.get("key") == "PATH" and op.get("op") == "prepend"]
len(path_ops) == 1 and path_ops[0]["value"] == "{expected}"
"#
        ));
    }
}

#[test]
fn test_cmake_verify_installation_reports_expected_path_on_unknown_layout() {
    let root = tempfile::tempdir().expect("tempdir");
    let unexpected_dir = root.path().join("unexpected");
    std::fs::create_dir_all(&unexpected_dir).expect("create unexpected dir");
    std::fs::write(unexpected_dir.join("README.txt"), b"unknown layout").expect("write marker");

    let runtimes = build_runtimes("cmake".to_string(), cmake_provider_star(), None::<String>);
    let cmake_rt: Arc<dyn Runtime> = runtimes
        .into_iter()
        .find(|rt| rt.name() == "cmake")
        .expect("cmake runtime");

    let verification = cmake_rt.verify_installation("4.3.1", root.path(), &Platform::current());
    assert!(!verification.valid, "unknown layout must fail verification");
    let issues = verification.issues.join("\n");
    assert!(
        issues.contains("Executable not found at expected path"),
        "expected clear missing-executable message, got: {issues}"
    );
}
