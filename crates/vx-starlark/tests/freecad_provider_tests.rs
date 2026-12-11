//! FreeCAD provider tests
//!
//! FreeCAD moved from 1.x tags to calendar releases such as 26.3. The
//! calendar release assets dropped the `-py311` suffix and renamed the
//! Windows executables to lowercase. These tests pin both layouts so an
//! upstream rename cannot silently break portable installs again.

use vx_starlark::ProviderContext;
use vx_starlark::StarlarkEngine;
use vx_starlark::StarlarkProvider;

fn load_provider_content() -> (std::path::PathBuf, String) {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let star_path = manifest_dir
        .parent()
        .unwrap()
        .join("vx-providers")
        .join("freecad")
        .join("provider.star");
    let content = std::fs::read_to_string(&star_path).unwrap();
    (star_path, content)
}

fn context(os: &str, arch: &str) -> ProviderContext {
    let mut ctx = ProviderContext::new("freecad", std::env::temp_dir().join("vx-freecad-test"));
    ctx.platform.os = os.to_string();
    ctx.platform.arch = arch.to_string();
    ctx
}

fn call(
    star_path: &std::path::Path,
    content: &str,
    function: &str,
    ctx: &ProviderContext,
    version: &str,
) -> serde_json::Value {
    StarlarkEngine::new()
        .call_function(
            star_path,
            content,
            function,
            ctx,
            &[serde_json::json!(version)],
        )
        .unwrap_or_else(|e| panic!("{} failed for {}: {}", function, version, e))
}

#[tokio::test]
async fn test_load_freecad_provider() {
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let star_path = manifest_dir
        .parent()
        .unwrap()
        .join("vx-providers")
        .join("freecad")
        .join("provider.star");
    let provider = StarlarkProvider::load(&star_path).await.unwrap();
    assert_eq!(provider.name(), "freecad");
}

#[test]
fn test_calendar_windows_download_url_drops_py311() {
    let (star_path, content) = load_provider_content();
    let url = call(
        &star_path,
        &content,
        "download_url",
        &context("windows", "x64"),
        "26.3",
    );
    let url = url
        .as_str()
        .expect("calendar Windows build must resolve a URL");
    assert_eq!(
        url,
        "https://github.com/FreeCAD/FreeCAD/releases/download/26.3/FreeCAD_26.3-Windows-x86_64.7z"
    );
}

#[test]
fn test_calendar_linux_download_url_drops_py311() {
    let (star_path, content) = load_provider_content();
    let url = call(
        &star_path,
        &content,
        "download_url",
        &context("linux", "x64"),
        "26.3",
    );
    let url = url
        .as_str()
        .expect("calendar Linux build must resolve a URL");
    assert_eq!(
        url,
        "https://github.com/FreeCAD/FreeCAD/releases/download/26.3/FreeCAD_26.3-Linux-x86_64.AppImage"
    );
}

#[test]
fn test_legacy_download_url_keeps_py311() {
    let (star_path, content) = load_provider_content();
    let url = call(
        &star_path,
        &content,
        "download_url",
        &context("windows", "x64"),
        "1.1.4",
    );
    let url = url
        .as_str()
        .expect("legacy Windows build must resolve a URL");
    assert_eq!(
        url,
        "https://github.com/FreeCAD/FreeCAD/releases/download/1.1.4/FreeCAD_1.1.4-Windows-x86_64-py311.7z"
    );
}

#[test]
fn test_unsupported_version_has_no_download() {
    let (star_path, content) = load_provider_content();
    let url = call(
        &star_path,
        &content,
        "download_url",
        &context("windows", "x64"),
        "0.20.2",
    );
    assert!(url.is_null(), "unsupported versions must not resolve a URL");
}

#[test]
fn test_calendar_install_layout_uses_lowercase_executables() {
    let (star_path, content) = load_provider_content();
    let layout = call(
        &star_path,
        &content,
        "install_layout",
        &context("windows", "x64"),
        "26.3",
    );
    assert_eq!(layout["strip_prefix"], "FreeCAD_26.3-Windows-x86_64");
    assert_eq!(
        layout["required_paths"],
        serde_json::json!(["bin/freecad.exe", "bin/freecadcmd.exe"])
    );
}

#[test]
fn test_legacy_install_layout_keeps_py311_and_uppercase_executables() {
    let (star_path, content) = load_provider_content();
    let layout = call(
        &star_path,
        &content,
        "install_layout",
        &context("windows", "x64"),
        "1.1.4",
    );
    assert_eq!(layout["strip_prefix"], "FreeCAD_1.1.4-Windows-x86_64-py311");
    assert_eq!(
        layout["required_paths"],
        serde_json::json!(["bin/FreeCAD.exe", "bin/FreeCADCmd.exe"])
    );
}

#[test]
fn test_calendar_execute_paths_are_lowercase_on_windows() {
    let (star_path, content) = load_provider_content();
    let mut ctx = context("windows", "x64");
    let gui = call(&star_path, &content, "get_execute_path", &ctx, "26.3");
    assert_eq!(gui, "/bin/freecad.exe");

    ctx.runtime_name = Some("freecadcmd".to_string());
    let console = call(&star_path, &content, "get_execute_path", &ctx, "26.3");
    assert_eq!(console, "/bin/freecadcmd.exe");
}

#[test]
fn test_legacy_execute_paths_are_uppercase_on_windows() {
    let (star_path, content) = load_provider_content();
    let ctx = context("windows", "x64");
    let gui = call(&star_path, &content, "get_execute_path", &ctx, "1.1.4");
    assert_eq!(gui, "/bin/FreeCAD.exe");
}
