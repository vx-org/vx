//! Pure Starlark logic tests for cmake provider.star

use starlark::assert::Assert;
use starlark::syntax::Dialect;
use vx_starlark::test_mocks::setup_provider_test_mocks;

fn make_assert() -> Assert<'static> {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    setup_provider_test_mocks(&mut a);
    a.module("provider.star", vx_provider_cmake::PROVIDER_STAR);
    a
}

fn provider_star_prefix() -> String {
    use vx_starlark::test_mocks::prepare_provider_source;
    prepare_provider_source(vx_provider_cmake::PROVIDER_STAR)
}

// ── provider metadata ─────────────────────────────────────────────────────────

#[test]
fn test_provider_name_is_cmake() {
    make_assert().eq(r#"load("provider.star", "name"); name"#, r#""cmake""#);
}

#[test]
fn test_provider_ecosystem_is_devtools() {
    make_assert().eq(
        r#"load("provider.star", "ecosystem"); ecosystem"#,
        r#""devtools""#,
    );
}

#[test]
fn test_provider_has_homepage() {
    make_assert().is_true(r#"load("provider.star", "homepage"); homepage.startswith("https://")"#);
}

// ── runtimes metadata ─────────────────────────────────────────────────────────

#[test]
fn test_runtimes_has_cmake() {
    make_assert().is_true(
        r#"
load("provider.star", "runtimes")
names = [r["name"] for r in runtimes]
"cmake" in names
"#,
    );
}

#[test]
fn test_runtimes_has_ctest() {
    make_assert().is_true(
        r#"
load("provider.star", "runtimes")
names = [r["name"] for r in runtimes]
"ctest" in names
"#,
    );
}

#[test]
fn test_runtimes_has_cpack() {
    make_assert().is_true(
        r#"
load("provider.star", "runtimes")
names = [r["name"] for r in runtimes]
"cpack" in names
"#,
    );
}

#[test]
fn test_ctest_is_bundled_with_cmake() {
    make_assert().is_true(
        r#"
load("provider.star", "runtimes")
rt = [r for r in runtimes if r["name"] == "ctest"][0]
rt["bundled_with"] == "cmake"
"#,
    );
}

// ── download_url logic ────────────────────────────────────────────────────────

#[test]
fn test_download_url_linux_x64_is_tar_gz() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "linux", arch = "x64", target = ""))
url = download_url(ctx, "3.28.0")
url != None and url.endswith(".tar.gz")
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_download_url_windows_x64_returns_none() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "windows", arch = "x64", target = ""))
url = download_url(ctx, "3.28.0")
url == None
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_download_url_macos_arm64_is_tar_gz() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "macos", arch = "arm64", target = ""))
url = download_url(ctx, "3.28.0")
url != None and url.endswith(".tar.gz")
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_download_url_contains_version() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "linux", arch = "x64", target = ""))
url = download_url(ctx, "3.28.0")
"3.28.0" in url
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_download_url_uses_cmake_org() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "linux", arch = "x64", target = ""))
url = download_url(ctx, "3.28.0")
"cmake.org" in url or "github.com" in url
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_download_url_linux_arm64_is_aarch64() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "linux", arch = "arm64", target = ""))
url = download_url(ctx, "3.28.0")
url != None and "aarch64" in url
"#,
        provider_star_prefix()
    ));
}

// ── install_layout logic ──────────────────────────────────────────────────────

#[test]
fn test_install_layout_linux_is_archive() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "linux", arch = "x64", target = ""))
layout = install_layout(ctx, "3.28.0")
layout["type"] == "archive"
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_install_layout_has_cmake_in_executable_paths() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "linux", arch = "x64", target = ""))
layout = install_layout(ctx, "3.28.0")
any(["cmake" in p for p in layout["executable_paths"]])
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_install_layout_macos_universal_uses_app_bundle() {
    for arch in ["arm64", "x64"] {
        let mut a = Assert::new();
        a.dialect(&Dialect::Standard);
        a.is_true(&format!(
            r#"
{}
ctx = struct(platform = struct(os = "macos", arch = "{}", target = ""))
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
"#,
            provider_star_prefix(),
            arch
        ));
    }
}

#[test]
fn test_install_layout_linux_and_windows_use_bin_dir() {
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
        let mut a = Assert::new();
        a.dialect(&Dialect::Standard);
        a.is_true(&format!(
            r#"
{}
ctx = struct(platform = struct(os = "{}", arch = "{}", target = ""))
layout = install_layout(ctx, "3.28.0")
(
    layout["type"] == "archive"
    and layout["strip_prefix"] == "{}"
    and layout["executable_paths"] == {}
)
"#,
            provider_star_prefix(),
            os,
            arch,
            strip,
            expected_paths
        ));
    }
}

// ── get_execute_path logic ────────────────────────────────────────────────────

#[test]
fn test_get_execute_path_macos_bundle_for_cmake_and_bundled_runtimes() {
    for arch in ["arm64", "x64"] {
        for runtime in ["cmake", "ctest", "cpack"] {
            let mut a = Assert::new();
            a.dialect(&Dialect::Standard);
            a.is_true(&format!(
                r#"
{}
ctx = struct(
    platform = struct(os = "macos", arch = "{}", target = ""),
    install_dir = "/opt/cmake",
    vx_home = "/Users/dev/.vx",
    runtime_name = "{}",
)
get_execute_path(ctx, "4.3.1") == "/opt/cmake/CMake.app/Contents/bin/{}"
"#,
                provider_star_prefix(),
                arch,
                runtime,
                runtime
            ));
        }
    }
}

#[test]
fn test_get_execute_path_macos_defaults_to_cmake_when_runtime_name_missing() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(
    platform = struct(os = "macos", arch = "arm64", target = ""),
    install_dir = "/opt/cmake",
    vx_home = "/Users/dev/.vx",
)
get_execute_path(ctx, "4.3.1") == "/opt/cmake/CMake.app/Contents/bin/cmake"
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_get_execute_path_linux_and_windows_preserved() {
    let cases = [
        ("linux", "x64", "cmake", "/opt/cmake/bin/cmake"),
        ("linux", "x64", "ctest", "/opt/cmake/bin/ctest"),
        ("linux", "x64", "cpack", "/opt/cmake/bin/cpack"),
        ("windows", "x64", "cmake", "/opt/cmake/bin/cmake.exe"),
        ("windows", "x64", "ctest", "/opt/cmake/bin/ctest.exe"),
        ("windows", "x64", "cpack", "/opt/cmake/bin/cpack.exe"),
    ];

    for (os, arch, runtime, expected) in cases {
        let mut a = Assert::new();
        a.dialect(&Dialect::Standard);
        a.is_true(&format!(
            r#"
{}
ctx = struct(
    platform = struct(os = "{}", arch = "{}", target = ""),
    install_dir = "/opt/cmake",
    vx_home = "/home/user/.vx",
    runtime_name = "{}",
)
get_execute_path(ctx, "3.28.0") == "{}"
"#,
            provider_star_prefix(),
            os,
            arch,
            runtime,
            expected
        ));
    }
}

// ── environment logic ─────────────────────────────────────────────────────────

#[test]
fn test_environment_prepends_path() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "linux", arch = "x64", target = ""), install_dir = "/opt/cmake", vx_home = "/home/user/.vx")
env = environment(ctx, "3.28.0")
path_ops = [op for op in env if op.get("key") == "PATH"]
len(path_ops) > 0 and path_ops[0]["value"] == "/opt/cmake/bin"
"#,
        provider_star_prefix()
    ));
}

#[test]
fn test_environment_macos_prepends_app_bundle_bin() {
    for arch in ["arm64", "x64"] {
        let mut a = Assert::new();
        a.dialect(&Dialect::Standard);
        a.is_true(&format!(
            r#"
{}
ctx = struct(platform = struct(os = "macos", arch = "{}", target = ""), install_dir = "/opt/cmake", vx_home = "/Users/dev/.vx")
env = environment(ctx, "4.3.1")
path_ops = [op for op in env if op.get("key") == "PATH" and op.get("op") == "prepend"]
len(path_ops) == 1 and path_ops[0]["value"] == "/opt/cmake/CMake.app/Contents/bin"
"#,
            provider_star_prefix(),
            arch
        ));
    }
}

#[test]
fn test_environment_windows_prepends_bin() {
    let mut a = Assert::new();
    a.dialect(&Dialect::Standard);
    a.is_true(&format!(
        r#"
{}
ctx = struct(platform = struct(os = "windows", arch = "x64", target = ""), install_dir = "C:/vx/cmake", vx_home = "C:/vx")
env = environment(ctx, "3.28.0")
path_ops = [op for op in env if op.get("key") == "PATH" and op.get("op") == "prepend"]
len(path_ops) == 1 and path_ops[0]["value"] == "C:/vx/cmake/bin"
"#,
        provider_star_prefix()
    ));
}

// ── lint check ────────────────────────────────────────────────────────────────

#[test]
fn test_provider_star_lint_clean() {
    vx_starlark::provider_test_support::assert_provider_star_lint_clean(
        vx_provider_cmake::PROVIDER_STAR,
    );
}
