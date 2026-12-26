//! Regression tests for offline bundle manifest validation, executable discovery,
//! platform filtering, path-traversal rejection, and relocated execution.

use rstest::rstest;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use tempfile::TempDir;
use vx_resolver::{BUNDLE_DIR, BUNDLE_MANIFEST, execute_bundle, try_get_bundle_context};

static CWD_LOCK: Mutex<()> = Mutex::new(());

struct CwdGuard {
    original: std::path::PathBuf,
}

impl CwdGuard {
    fn enter(path: &Path) -> Self {
        let original = std::env::current_dir().unwrap();
        std::env::set_current_dir(path).unwrap();
        Self { original }
    }
}

impl Drop for CwdGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.original);
    }
}

fn current_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn write_project_with_manifest(project: &Path, manifest_json: &str) {
    fs::write(project.join("vx.toml"), "[tools]\n").unwrap();
    let bundle_dir = project.join(".vx").join(BUNDLE_DIR);
    fs::create_dir_all(&bundle_dir).unwrap();
    fs::write(bundle_dir.join(BUNDLE_MANIFEST), manifest_json).unwrap();
}

#[cfg(windows)]
fn write_echo_script(path: &Path, output: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, format!("@echo off\r\necho {output}\r\n")).unwrap();
}

#[cfg(not(windows))]
fn write_echo_script(path: &Path, output: &str) {
    use std::os::unix::fs::PermissionsExt;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, format!("#!/bin/sh\necho '{output}'\n")).unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

#[test]
fn rejects_unsupported_manifest_version() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let platform = current_platform();
    let tool_dir = temp
        .path()
        .join(".vx/bundle/store/demo/1.0.0")
        .join(&platform);
    let exe_name = if cfg!(windows) { "demo.cmd" } else { "demo" };
    write_echo_script(&tool_dir.join(exe_name), "should-not-run");

    let manifest = serde_json::json!({
        "version": 99,
        "platforms": [platform],
        "tools": {
            "demo": {
                "version": "1.0.0",
                "platform_paths": {
                    current_platform(): format!("store/demo/1.0.0/{}", current_platform())
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    let _guard = CwdGuard::enter(temp.path());
    assert!(
        try_get_bundle_context("demo", true).is_none(),
        "unsupported manifest version must be rejected"
    );
}

#[test]
fn rejects_platform_mismatch_even_for_v1_layout() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let other_platform = if cfg!(windows) {
        "linux-aarch64"
    } else {
        "windows-x86_64"
    };
    let tool_dir = temp.path().join(".vx/bundle/store/demo/1.0.0");
    let exe_name = if cfg!(windows) { "demo.cmd" } else { "demo" };
    write_echo_script(&tool_dir.join(exe_name), "wrong-platform");

    let manifest = serde_json::json!({
        "version": 2,
        "platforms": [other_platform],
        "tools": {
            "demo": {
                "version": "1.0.0",
                "platform_paths": {
                    other_platform: format!("store/demo/1.0.0/{other_platform}")
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    let _guard = CwdGuard::enter(temp.path());
    assert!(
        try_get_bundle_context("demo", true).is_none(),
        "bundle missing current platform must not execute"
    );
}

#[test]
fn rejects_path_traversal_in_platform_paths() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let platform = current_platform();
    let escaped = temp.path().join("escaped");
    let exe_name = if cfg!(windows) { "demo.cmd" } else { "demo" };
    write_echo_script(&escaped.join(exe_name), "escaped");

    let manifest = serde_json::json!({
        "version": 2,
        "platforms": [platform],
        "tools": {
            "demo": {
                "version": "1.0.0",
                "platform_paths": {
                    current_platform(): "../../../escaped"
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    let _guard = CwdGuard::enter(temp.path());
    assert!(
        try_get_bundle_context("demo", true).is_none(),
        "traversal path in platform_paths must be rejected"
    );
}

#[rstest]
#[case("root", "")]
#[case("bin", "bin")]
#[case("cargo_bin", "cargo/bin")]
#[case("rez_nested", "demo/1.0.0")]
#[case("rez_nested_bin", "demo/1.0.0/bin")]
fn finds_bundle_executable_across_layouts(#[case] label: &str, #[case] rel_dir: &str) {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let platform = current_platform();
    let tool_dir = temp
        .path()
        .join(".vx/bundle/store/demo/1.0.0")
        .join(&platform);
    let exe_name = if cfg!(windows) { "demo.cmd" } else { "demo" };
    let exe_path = if rel_dir.is_empty() {
        tool_dir.join(exe_name)
    } else {
        tool_dir.join(rel_dir).join(exe_name)
    };
    write_echo_script(&exe_path, label);

    let manifest = serde_json::json!({
        "version": 2,
        "platforms": [platform],
        "tools": {
            "demo": {
                "version": "1.0.0",
                "platform_paths": {
                    current_platform(): format!("store/demo/1.0.0/{}", current_platform())
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    let _guard = CwdGuard::enter(temp.path());
    let ctx = try_get_bundle_context("demo", true)
        .unwrap_or_else(|| panic!("expected executable to be found for layout '{label}'"));
    assert_eq!(ctx.version, "1.0.0");
    assert_eq!(ctx.executable, exe_path);
}

#[tokio::test]
async fn finds_and_runs_rustc_from_bundled_rust_entry() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let platform = current_platform();
    let rust_dir = temp
        .path()
        .join(".vx/bundle/store/rust/1.29.3")
        .join(&platform);
    let exe_name = if cfg!(windows) { "rustc.cmd" } else { "rustc" };
    write_echo_script(&rust_dir.join("cargo/bin").join(exe_name), "rustc-ok");
    fs::create_dir_all(rust_dir.join("rustup")).unwrap();

    let manifest = serde_json::json!({
        "version": 2,
        "platforms": [platform],
        "tools": {
            "rust": {
                "version": "1.29.3",
                "platform_paths": {
                    current_platform(): format!("store/rust/1.29.3/{}", current_platform())
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    let ctx = {
        let _guard = CwdGuard::enter(temp.path());
        try_get_bundle_context("rustc", true).expect("rustc must resolve from bundled rust entry")
    };
    drop(_lock);
    assert_eq!(ctx.tool_name, "rustc");
    assert_eq!(ctx.version, "1.29.3");
    let code = execute_bundle(&ctx, &[]).await.unwrap();
    assert_eq!(code, 0);
}
