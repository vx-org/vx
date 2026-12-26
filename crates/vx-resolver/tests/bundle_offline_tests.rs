//! Regression tests for offline bundle manifest validation, executable discovery,
//! platform filtering, path-traversal rejection, and relocated execution.

use rstest::rstest;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use tempfile::TempDir;
use vx_resolver::{
    BUNDLE_DIR, BUNDLE_MANIFEST, activate_bundle_environment, bundle_env_overrides, execute_bundle,
    try_get_bundle_context, try_get_bundle_context_for_version,
};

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

fn rez_host_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "osx",
        other => other,
    }
}

fn rez_host_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm_64",
        other => other,
    }
}

#[test]
fn go_bin_layout_sets_goroot_to_nested_go_dir() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let platform = current_platform();
    let tool_root = temp
        .path()
        .join(".vx/bundle/store/go/1.25.3")
        .join(&platform);
    let go_root = tool_root.join("go");
    let exe_name = if cfg!(windows) { "go.cmd" } else { "go" };
    write_echo_script(&go_root.join("bin").join(exe_name), "go-ok");
    fs::write(go_root.join("VERSION"), "go1.25.3\n").unwrap();

    let manifest = serde_json::json!({
        "version": 2,
        "platforms": [platform],
        "tools": {
            "go": {
                "version": "1.25.3",
                "platform_paths": {
                    current_platform(): format!("store/go/1.25.3/{}", current_platform())
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    let _guard = CwdGuard::enter(temp.path());
    let ctx = try_get_bundle_context("go", true).expect("go must resolve from go/bin layout");
    assert_eq!(ctx.tool_root, tool_root);
    let overrides = bundle_env_overrides(&ctx);
    assert_eq!(
        overrides.get("GOROOT").map(std::path::Path::new),
        Some(go_root.as_path()),
        "GOROOT must point to nested go/ root, not leak host GOROOT"
    );
}

#[test]
fn v1_nested_rust_and_go_layouts_preserve_exact_tool_root() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();

    // v1 Rust layout: store/rust/1.29.3/cargo/bin/rustc
    let rust_root = temp.path().join(".vx/bundle/store/rust/1.29.3");
    let rustc_name = if cfg!(windows) { "rustc.cmd" } else { "rustc" };
    write_echo_script(&rust_root.join("cargo/bin").join(rustc_name), "rustc-v1");
    fs::create_dir_all(rust_root.join("rustup")).unwrap();

    // v1 Go layout: store/go/1.25.3/bin/go
    let go_root = temp.path().join(".vx/bundle/store/go/1.25.3");
    let go_name = if cfg!(windows) { "go.cmd" } else { "go" };
    write_echo_script(&go_root.join("bin").join(go_name), "go-v1");
    fs::write(go_root.join("VERSION"), "go1.25.3\n").unwrap();

    let manifest = serde_json::json!({
        "version": 1,
        "tools": {
            "rust": {
                "version": "1.29.3",
                "path": "store/rust/1.29.3"
            },
            "go": {
                "version": "1.25.3",
                "path": "store/go/1.25.3"
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    let _guard = CwdGuard::enter(temp.path());
    let rust_ctx = try_get_bundle_context("rustc", true).expect("v1 rustc must resolve");
    assert_eq!(rust_ctx.tool_root, rust_root);
    let rust_env = bundle_env_overrides(&rust_ctx);
    assert_eq!(
        rust_env.get("CARGO_HOME").map(std::path::Path::new),
        Some(rust_root.join("cargo").as_path())
    );
    assert_eq!(
        rust_env.get("RUSTUP_HOME").map(std::path::Path::new),
        Some(rust_root.join("rustup").as_path())
    );

    let go_ctx = try_get_bundle_context("go", true).expect("v1 go must resolve");
    assert_eq!(go_ctx.tool_root, go_root);
    let go_env = bundle_env_overrides(&go_ctx);
    assert_eq!(
        go_env.get("GOROOT").map(std::path::Path::new),
        Some(go_root.as_path())
    );
}

#[tokio::test]
async fn activate_bundle_environment_executes_rez_package_py() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let platform = current_platform();
    let rez_plat = rez_host_platform();
    let rez_arch = rez_host_arch();
    let tool_root = temp
        .path()
        .join(".vx/bundle/store/demo/1.0.0")
        .join(&platform);
    let pkg_dir = tool_root.join("demo/1.0.0");
    let exe_name = if cfg!(windows) { "demo.cmd" } else { "demo" };
    write_echo_script(&pkg_dir.join("bin").join(exe_name), "rez-demo");

    // Write Rez package definitions inside the relocated bundle.
    fs::write(
        pkg_dir.join("package.py"),
        "name = \"demo\"\nversion = \"1.0.0\"\n\ndef commands():\n    env.DEMO_REZ_ACTIVATED = \"yes\"\n    env.DEMO_REZ_ROOT = \"{root}\"\n    env.PATH.prepend(\"{root}/bin\")\n",
    )
    .unwrap();
    let plat_dir = tool_root.join("platform").join(rez_plat);
    fs::create_dir_all(&plat_dir).unwrap();
    fs::write(
        plat_dir.join("package.py"),
        format!("name = \"platform\"\nversion = \"{rez_plat}\"\n"),
    )
    .unwrap();
    let arch_dir = tool_root.join("arch").join(rez_arch);
    fs::create_dir_all(&arch_dir).unwrap();
    fs::write(
        arch_dir.join("package.py"),
        format!("name = \"arch\"\nversion = \"{rez_arch}\"\n"),
    )
    .unwrap();

    let manifest = serde_json::json!({
        "version": 2,
        "platforms": [platform],
        "tools": {
            "demo": {
                "version": "1.0.0",
                "platform_paths": {
                    current_platform(): format!("store/demo/1.0.0/{}", current_platform())
                },
                "platform_rez": {
                    current_platform(): {
                        "bundle_schema_version": 1,
                        "repository": ".",
                        "requirements": [
                            "demo-1.0.0",
                            format!("platform-{rez_plat}"),
                            format!("arch-{rez_arch}")
                        ],
                        "platform": rez_plat,
                        "architecture": rez_arch,
                        "program": "demo"
                    }
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    let ctx = {
        let _guard = CwdGuard::enter(temp.path());
        try_get_bundle_context("demo", true).expect("demo with Rez metadata must resolve")
    };
    drop(_lock);

    assert!(ctx.rez_request.is_some());
    let env = activate_bundle_environment(&ctx, std::collections::HashMap::new())
        .await
        .expect("Rez package.py activation must succeed");
    assert_eq!(
        env.get("DEMO_REZ_ACTIVATED").map(String::as_str),
        Some("yes")
    );
    assert_eq!(
        env.get("DEMO_REZ_ROOT").map(std::path::Path::new),
        Some(pkg_dir.as_path())
    );
    let code = execute_bundle(&ctx, &[]).await.unwrap();
    assert_eq!(code, 0);
}

#[test]
fn rejects_unsafe_rez_metadata_and_checks_version_matching() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let platform = current_platform();
    let tool_root = temp
        .path()
        .join(".vx/bundle/store/demo/3.12.12")
        .join(&platform);
    let exe_name = if cfg!(windows) { "demo.cmd" } else { "demo" };
    write_echo_script(&tool_root.join("bin").join(exe_name), "ok");

    // Traversal repository in platform_rez must fail closed.
    let bad_manifest = serde_json::json!({
        "version": 2,
        "platforms": [platform],
        "tools": {
            "demo": {
                "version": "3.12.12",
                "platform_paths": {
                    current_platform(): format!("store/demo/3.12.12/{}", current_platform())
                },
                "platform_rez": {
                    current_platform(): {
                        "bundle_schema_version": 1,
                        "repository": "../../escaped",
                        "requirements": ["demo-3.12.12"],
                        "platform": rez_host_platform(),
                        "architecture": rez_host_arch(),
                        "program": "demo"
                    }
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &bad_manifest.to_string());
    let _guard = CwdGuard::enter(temp.path());
    assert!(
        try_get_bundle_context("demo", true).is_none(),
        "unsafe Rez repository path must be rejected"
    );

    // Valid manifest checks prefix version matching.
    let good_manifest = serde_json::json!({
        "version": 2,
        "platforms": [platform],
        "tools": {
            "demo": {
                "version": "3.12.12",
                "platform_paths": {
                    current_platform(): format!("store/demo/3.12.12/{}", current_platform())
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &good_manifest.to_string());
    assert!(try_get_bundle_context_for_version("demo", "demo", "3.12").is_some());
    assert!(try_get_bundle_context_for_version("demo", "demo", "3.12.12").is_some());
    assert!(try_get_bundle_context_for_version("demo", "demo", "latest").is_some());
    assert!(try_get_bundle_context_for_version("demo", "demo", "3.11").is_none());
}

#[test]
fn rejects_mismatched_lock_identity_and_tampered_receipt_on_activation() {
    let _lock = CWD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let temp = TempDir::new().unwrap();
    let platform = current_platform();
    let tool_root = temp
        .path()
        .join(".vx/bundle/store/python/3.7.17")
        .join(&platform);
    let exe_name = if cfg!(windows) {
        "python.cmd"
    } else {
        "python"
    };
    write_echo_script(&tool_root.join("bin").join(exe_name), "source-a");
    let sha_a = "1111111111111111111111111111111111111111111111111111111111111111";
    let sha_b = "2222222222222222222222222222222222222222222222222222222222222222";
    fs::write(
        tool_root.join(".vx-rez-artifact.json"),
        serde_json::json!({ "sha256": sha_a }).to_string(),
    )
    .unwrap();

    let manifest = serde_json::json!({
        "version": 2,
        "platforms": [platform],
        "tools": {
            "python": {
                "version": "3.7.17",
                "source": "rez:source-a",
                "rez_source_id": "aaaaaaaaaaaaaaaa",
                "rez_build": "py-3.7.17-a.1",
                "checksum": format!("sha256:{sha_a}"),
                "platform_paths": {
                    current_platform(): format!("store/python/3.7.17/{}", current_platform())
                }
            }
        }
    });
    write_project_with_manifest(temp.path(), &manifest.to_string());

    // Matching vx.lock accepts activation.
    let mut matching_lock = vx_resolver::LockFile::new();
    matching_lock.lock_tool(
        "python".to_string(),
        vx_resolver::LockedTool::new("3.7.17", "rez:source-a")
            .with_checksum(format!("sha256:{sha_a}"))
            .with_metadata("rez_source_id", "aaaaaaaaaaaaaaaa")
            .with_metadata("rez_build", "py-3.7.17-a.1"),
    );
    matching_lock.save(temp.path().join("vx.lock")).unwrap();
    let _guard = CwdGuard::enter(temp.path());
    let ctx = try_get_bundle_context("python", true).expect("matching lock must activate");
    assert_eq!(ctx.rez_source_id.as_deref(), Some("aaaaaaaaaaaaaaaa"));

    // Same version, different Rez source B in vx.lock must fail closed.
    let mut wrong_source_lock = vx_resolver::LockFile::new();
    wrong_source_lock.lock_tool(
        "python".to_string(),
        vx_resolver::LockedTool::new("3.7.17", "rez:source-b")
            .with_checksum(format!("sha256:{sha_b}"))
            .with_metadata("rez_source_id", "bbbbbbbbbbbbbbbb")
            .with_metadata("rez_build", "py-3.7.17-b.1"),
    );
    wrong_source_lock.save(temp.path().join("vx.lock")).unwrap();
    assert!(
        try_get_bundle_context("python", true).is_none(),
        "mismatched same-version Rez source must be rejected"
    );
    assert!(
        try_get_bundle_context_for_version("python", "python", "3.7.17").is_none(),
        "versioned activation must also reject mismatched Rez source"
    );

    // Matching lock but tampered receipt checksum must fail closed.
    matching_lock.save(temp.path().join("vx.lock")).unwrap();
    fs::write(
        tool_root.join(".vx-rez-artifact.json"),
        serde_json::json!({ "sha256": sha_b }).to_string(),
    )
    .unwrap();
    assert!(
        try_get_bundle_context("python", true).is_none(),
        "tampered .vx-rez-artifact.json must be rejected"
    );
}
