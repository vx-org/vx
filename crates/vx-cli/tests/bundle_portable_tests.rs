//! Regression tests for portable `vx bundle` creation, `#1261` custom Rez source
//! identity isolation, fail-closed error handling, integrity digests, and safe import/export.

use flate2::Compression;
use flate2::write::GzEncoder;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use tokio::sync::Mutex;
use vx_cli::commands::bundle::{
    BUNDLE_DIR, BUNDLE_MANIFEST, BundleManifest, handle_create, handle_export, handle_import,
    handle_update,
};
use vx_resolver::{LockFile, LockedTool};
use vx_runtime::{ProviderRegistry, RezSourceInfo, RuntimeContext};

static ENV_LOCK: Mutex<()> = Mutex::const_new(());

struct EnvGuard {
    original_cwd: PathBuf,
    original_vx_home: Option<std::ffi::OsString>,
}

impl EnvGuard {
    fn enter(cwd: &Path, vx_home: &Path) -> Self {
        let original_cwd = std::env::current_dir().unwrap();
        let original_vx_home = std::env::var_os("VX_HOME");
        // Safety: serialized by ENV_LOCK within this test binary.
        unsafe {
            std::env::set_var("VX_HOME", vx_home);
        }
        std::env::set_current_dir(cwd).unwrap();
        Self {
            original_cwd,
            original_vx_home,
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.original_cwd);
        // Safety: serialized by ENV_LOCK within this test binary.
        unsafe {
            match &self.original_vx_home {
                Some(v) => std::env::set_var("VX_HOME", v),
                None => std::env::remove_var("VX_HOME"),
            }
        }
    }
}

fn current_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn dummy_context() -> (ProviderRegistry, RuntimeContext) {
    (
        ProviderRegistry::new(),
        vx_cli::registry::create_context().unwrap(),
    )
}

fn write_rez_store_payload(
    store_dir: &Path,
    store_name: &str,
    version: &str,
    marker: &str,
    receipt_sha256: Option<&str>,
) {
    let dir = store_dir.join(store_name).join(version);
    fs::create_dir_all(dir.join("python").join(version)).unwrap();
    fs::write(dir.join("marker.txt"), marker).unwrap();
    fs::write(
        dir.join("python").join(version).join("package.py"),
        format!("name = 'python'\nversion = '{version}'\n# {marker}\n"),
    )
    .unwrap();
    if let Some(sha) = receipt_sha256 {
        fs::write(
            dir.join(".vx-rez-artifact.json"),
            serde_json::json!({
                "schema_version": 1,
                "sha256": sha,
                "source": "rez-test",
                "checksum_url": "https://example.com/py.sha256",
                "index_url": null
            })
            .to_string(),
        )
        .unwrap();
    }
}

fn write_rez_project(
    project: &Path,
    source_dir: &Path,
    source_rel: &str,
    build: &str,
) -> RezSourceInfo {
    fs::create_dir_all(source_dir).unwrap();
    let config = format!(
        "[tools]\npython = \"3.7.17\"\n\n[providers.python]\nsource = \"{source_rel}\"\nbuild = \"{build}\"\n"
    );
    fs::write(project.join("vx.toml"), config).unwrap();
    RezSourceInfo::resolve(
        "python",
        source_rel,
        None,
        Some(build),
        &BTreeMap::new(),
        None,
        Some(project),
        true,
    )
    .unwrap()
}

fn write_lockfile(project: &Path, tool_name: &str, tool: LockedTool) {
    let mut lock = LockFile::new();
    lock.lock_tool(tool_name.to_string(), tool);
    lock.save(project.join("vx.lock")).unwrap();
}

#[tokio::test]
async fn create_selects_exact_rez_source_and_preserves_portable_identity() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();

    let source_a = write_rez_project(
        &project,
        &project.join("src-a"),
        "file:./src-a",
        "py-3.7.17-a.1",
    );
    let source_b = RezSourceInfo::resolve(
        "python",
        "file:./src-b",
        None,
        Some("py-3.7.17-b.1"),
        &BTreeMap::new(),
        None,
        Some(&project),
        true,
    )
    .unwrap();

    let sha_a = "1111111111111111111111111111111111111111111111111111111111111111";
    let sha_b = "2222222222222222222222222222222222222222222222222222222222222222";

    // Put decoy default store, Source A, and Source B with the exact same upstream version.
    write_rez_store_payload(&store_dir, "python", "3.7.17", "PUBLIC-DECOY", None);
    write_rez_store_payload(
        &store_dir,
        &source_a.store_name,
        "3.7.17",
        "SOURCE-A",
        Some(sha_a),
    );
    write_rez_store_payload(
        &store_dir,
        &source_b.store_name,
        "3.7.17",
        "SOURCE-B",
        Some(sha_b),
    );

    let locked = LockedTool::new("3.7.17", &source_a.source_id)
        .with_resolved_from("3.7.17")
        .with_checksum(format!("sha256:{sha_a}"))
        .with_metadata("rez_source_id", &source_a.identity_hash)
        .with_metadata("rez_build", "py-3.7.17-a.1")
        .with_metadata("api_token", "SUPER-SECRET-TOKEN");
    write_lockfile(&project, "python", locked);

    let _env = EnvGuard::enter(&project, &vx_home);
    let (registry, ctx) = dummy_context();
    handle_create(&registry, &ctx, None, false).await.unwrap();

    let manifest_path = project.join(".vx").join(BUNDLE_DIR).join(BUNDLE_MANIFEST);
    let raw_manifest = fs::read_to_string(&manifest_path).unwrap();
    let manifest = BundleManifest::load(&manifest_path).unwrap();
    let py = manifest.tools.get("python").unwrap();

    assert_eq!(py.version, "3.7.17");
    assert_eq!(
        py.source, source_a.source_id,
        "source must be portable id, not local path"
    );
    assert!(
        !raw_manifest.contains(&vx_home.to_string_lossy().to_string()),
        "must not leak VX_HOME path"
    );
    assert!(
        !raw_manifest.contains("SUPER-SECRET-TOKEN"),
        "must not leak sensitive metadata"
    );
    assert_eq!(
        py.rez_source_id.as_deref(),
        Some(source_a.identity_hash.as_str())
    );
    assert_eq!(py.rez_build.as_deref(), Some("py-3.7.17-a.1"));
    assert_eq!(
        py.checksum.as_deref(),
        Some(format!("sha256:{sha_a}").as_str())
    );
    assert!(
        py.platform_digests
            .get(&current_platform())
            .is_some_and(|d| d.starts_with("sha256:") && d.len() == 71),
        "must record deterministic sha256 platform digest"
    );

    let bundled_marker = fs::read_to_string(
        project
            .join(".vx")
            .join(BUNDLE_DIR)
            .join("store/python/3.7.17")
            .join(current_platform())
            .join("marker.txt"),
    )
    .unwrap();
    assert_eq!(
        bundled_marker, "SOURCE-A",
        "must bundle Source A, never default decoy or Source B"
    );
}

#[tokio::test]
async fn create_fails_closed_when_locked_tool_missing_or_source_mismatched() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();

    // Case 1: locked tool not installed at all -> must fail (no fake Ok(())).
    fs::write(project.join("vx.toml"), "[tools]\npython = \"3.12.0\"\n").unwrap();
    write_lockfile(
        &project,
        "python",
        LockedTool::new("3.12.0", "python-build-standalone").with_resolved_from("3.12.0"),
    );
    {
        let _env = EnvGuard::enter(&project, &vx_home);
        let (registry, ctx) = dummy_context();
        let err = handle_create(&registry, &ctx, None, false)
            .await
            .expect_err("missing locked tool must fail closed");
        assert!(err.to_string().contains("python"));
    }

    // Case 2: active source is A, lockfile expects B -> must fail closed even though default decoy exists.
    let source_a = write_rez_project(
        &project,
        &project.join("src-a"),
        "file:./src-a",
        "py-3.7.17-a.1",
    );
    let source_b = RezSourceInfo::resolve(
        "python",
        "file:./src-b",
        None,
        Some("py-3.7.17-b.1"),
        &BTreeMap::new(),
        None,
        Some(&project),
        true,
    )
    .unwrap();
    write_rez_store_payload(&store_dir, "python", "3.7.17", "PUBLIC-DECOY", None);
    write_rez_store_payload(&store_dir, &source_a.store_name, "3.7.17", "SOURCE-A", None);
    write_lockfile(
        &project,
        "python",
        LockedTool::new("3.7.17", &source_b.source_id)
            .with_resolved_from("3.7.17")
            .with_metadata("rez_source_id", &source_b.identity_hash)
            .with_metadata("rez_build", "py-3.7.17-b.1"),
    );
    {
        let _env = EnvGuard::enter(&project, &vx_home);
        let (registry, ctx) = dummy_context();
        let err = handle_create(&registry, &ctx, None, false)
            .await
            .expect_err("source mismatch must fail closed");
        assert!(
            err.to_string().to_lowercase().contains("source")
                || err.to_string().contains("mismatch")
        );
    }

    // Case 3: receipt sha256 disagrees with lockfile checksum -> must fail closed.
    let good_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let bad_sha = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    write_rez_store_payload(
        &store_dir,
        &source_a.store_name,
        "3.7.17",
        "SOURCE-A",
        Some(bad_sha),
    );
    write_lockfile(
        &project,
        "python",
        LockedTool::new("3.7.17", &source_a.source_id)
            .with_resolved_from("3.7.17")
            .with_checksum(format!("sha256:{good_sha}"))
            .with_metadata("rez_source_id", &source_a.identity_hash)
            .with_metadata("rez_build", "py-3.7.17-a.1"),
    );
    {
        let _env = EnvGuard::enter(&project, &vx_home);
        let (registry, ctx) = dummy_context();
        let err = handle_create(&registry, &ctx, None, false)
            .await
            .expect_err("digest mismatch between vx.lock and receipt must fail closed");
        assert!(
            err.to_string().to_lowercase().contains("digest")
                || err.to_string().to_lowercase().contains("checksum")
        );
    }
}

#[tokio::test]
async fn create_expands_locked_dependency_closure() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("vx.toml"), "[tools]\nnpm = \"10.0.0\"\n").unwrap();

    fs::create_dir_all(store_dir.join("npm/10.0.0")).unwrap();
    fs::write(store_dir.join("npm/10.0.0/npm.cmd"), "@echo npm").unwrap();
    fs::create_dir_all(store_dir.join("node/22.0.0")).unwrap();
    fs::write(store_dir.join("node/22.0.0/node.exe"), "node-bin").unwrap();

    let mut lock = LockFile::new();
    lock.lock_tool("npm".to_string(), LockedTool::new("10.0.0", "nodejs.org"));
    lock.lock_tool("node".to_string(), LockedTool::new("22.0.0", "nodejs.org"));
    lock.add_dependency("npm", vec!["node".to_string()]);
    lock.save(project.join("vx.lock")).unwrap();

    let _env = EnvGuard::enter(&project, &vx_home);
    let (registry, ctx) = dummy_context();
    handle_create(&registry, &ctx, Some(vec!["npm".to_string()]), false)
        .await
        .unwrap();

    let manifest = BundleManifest::load(&project.join(".vx/bundle/manifest.json")).unwrap();
    assert!(manifest.tools.contains_key("npm"));
    assert!(
        manifest.tools.contains_key("node"),
        "transitive dependency 'node' from vx.lock must be bundled"
    );
}

#[tokio::test]
async fn export_and_import_verify_digests_platforms_and_reject_traversal() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project_a = temp.path().join("project-a");
    let project_b = temp.path().join("project-b");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();

    let source_a = write_rez_project(
        &project_a,
        &project_a.join("src-a"),
        "file:./src-a",
        "py-3.7.17-a.1",
    );
    let sha_a = "3333333333333333333333333333333333333333333333333333333333333333";
    write_rez_store_payload(
        &store_dir,
        &source_a.store_name,
        "3.7.17",
        "SOURCE-A",
        Some(sha_a),
    );
    write_lockfile(
        &project_a,
        "python",
        LockedTool::new("3.7.17", &source_a.source_id)
            .with_resolved_from("3.7.17")
            .with_checksum(format!("sha256:{sha_a}"))
            .with_metadata("rez_source_id", &source_a.identity_hash)
            .with_metadata("rez_build", "py-3.7.17-a.1"),
    );

    let archive = temp.path().join("portable.tar.gz");
    {
        let _env = EnvGuard::enter(&project_a, &vx_home);
        let (registry, ctx) = dummy_context();
        handle_create(&registry, &ctx, None, false).await.unwrap();

        // Unknown tool or missing platform must fail closed on export.
        assert!(
            handle_export(
                Some(temp.path().join("bad1.tar.gz")),
                Some(vec!["python".to_string(), "missing".to_string()]),
                None,
                false
            )
            .await
            .is_err()
        );
        assert!(
            handle_export(
                Some(temp.path().join("bad2.tar.gz")),
                None,
                Some(vec!["freebsd-riscv64".to_string()]),
                false
            )
            .await
            .is_err()
        );

        handle_export(Some(archive.clone()), None, None, false)
            .await
            .unwrap();

        // Tamper bundled payload -> export must fail closed on digest mismatch.
        let marker_path = project_a
            .join(".vx/bundle/store/python/3.7.17")
            .join(current_platform())
            .join("marker.txt");
        fs::write(&marker_path, "TAMPERED").unwrap();
        assert!(
            handle_export(Some(temp.path().join("bad3.tar.gz")), None, None, false)
                .await
                .is_err(),
            "export must reject tampered bundle payload"
        );
    }

    // Import into a brand-new relocated project with an empty VX_HOME.
    let empty_vx_home = temp.path().join("empty-vx-home");
    fs::write(project_b.join("vx.toml"), "[tools]\npython = \"3.7.17\"\n").unwrap();
    {
        let _env = EnvGuard::enter(&project_b, &empty_vx_home);
        handle_import(&archive, false, false).await.unwrap();
    }

    let imported_manifest =
        BundleManifest::load(&project_b.join(".vx/bundle/manifest.json")).unwrap();
    let py = imported_manifest.tools.get("python").unwrap();
    assert_eq!(
        py.rez_source_id.as_deref(),
        Some(source_a.identity_hash.as_str())
    );
    assert_eq!(py.rez_build.as_deref(), Some("py-3.7.17-a.1"));
    assert_eq!(
        py.checksum.as_deref(),
        Some(format!("sha256:{sha_a}").as_str())
    );

    // Unsupported manifest version fails on load.
    let bad_manifest_path = temp.path().join("bad-manifest.json");
    fs::write(
        &bad_manifest_path,
        serde_json::json!({
            "version": 99,
            "created_at": "2026-12-26T00:00:00Z",
            "vx_version": "0.9.42",
            "platform": current_platform(),
            "platforms": [current_platform()],
            "tools": {},
            "total_size": 0
        })
        .to_string(),
    )
    .unwrap();
    assert!(BundleManifest::load(&bad_manifest_path).is_err());

    // Zip-slip archive must be rejected without clobbering existing bundle.
    let evil_archive = temp.path().join("evil.tar.gz");
    {
        let file = fs::File::create(&evil_archive).unwrap();
        let enc = GzEncoder::new(file, Compression::default());
        let mut tar = tar::Builder::new(enc);
        let manifest_bytes = serde_json::to_vec(&imported_manifest).unwrap();
        let mut h = tar::Header::new_gnu();
        h.set_path("manifest.json").unwrap();
        h.set_size(manifest_bytes.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append(&h, manifest_bytes.as_slice()).unwrap();

        let evil_bytes = b"pwned";
        let mut h2 = tar::Header::new_gnu();
        let raw_name = b"store/../../evil.txt";
        h2.as_gnu_mut().unwrap().name[..raw_name.len()].copy_from_slice(raw_name);
        h2.set_size(evil_bytes.len() as u64);
        h2.set_mode(0o644);
        h2.set_cksum();
        tar.append(&h2, evil_bytes.as_slice()).unwrap();
        tar.finish().unwrap();
    }
    {
        let _env = EnvGuard::enter(&project_b, &empty_vx_home);
        assert!(
            handle_import(&evil_archive, true, false).await.is_err(),
            "zip-slip archive must be rejected"
        );
    }
    assert!(!project_b.join(".vx/evil.txt").exists());
    assert!(
        project_b.join(".vx/bundle/manifest.json").exists(),
        "failed import must preserve existing bundle"
    );
}

#[tokio::test]
async fn update_refreshes_same_version_when_rez_build_changes_without_double_counting_size() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();

    let source_a = write_rez_project(
        &project,
        &project.join("src-a"),
        "file:./src-a",
        "py-3.7.17-a.1",
    );
    write_rez_store_payload(&store_dir, &source_a.store_name, "3.7.17", "BUILD-A", None);
    write_lockfile(
        &project,
        "python",
        LockedTool::new("3.7.17", &source_a.source_id)
            .with_resolved_from("3.7.17")
            .with_metadata("rez_source_id", &source_a.identity_hash)
            .with_metadata("rez_build", "py-3.7.17-a.1"),
    );

    let _env = EnvGuard::enter(&project, &vx_home);
    let (registry, ctx) = dummy_context();
    handle_create(&registry, &ctx, None, false).await.unwrap();
    let initial = BundleManifest::load(&project.join(".vx/bundle/manifest.json")).unwrap();
    let initial_size = initial.total_size;

    // Switch same upstream version 3.7.17 to build B.
    let source_b = write_rez_project(
        &project,
        &project.join("src-b"),
        "file:./src-b",
        "py-3.7.17-b.1",
    );
    write_rez_store_payload(&store_dir, &source_b.store_name, "3.7.17", "BUILD-B", None);
    write_lockfile(
        &project,
        "python",
        LockedTool::new("3.7.17", &source_b.source_id)
            .with_resolved_from("3.7.17")
            .with_metadata("rez_source_id", &source_b.identity_hash)
            .with_metadata("rez_build", "py-3.7.17-b.1"),
    );

    handle_update(&registry, &ctx, None, false).await.unwrap();
    let updated = BundleManifest::load(&project.join(".vx/bundle/manifest.json")).unwrap();
    let py = updated.tools.get("python").unwrap();

    assert_eq!(py.rez_build.as_deref(), Some("py-3.7.17-b.1"));
    assert_eq!(
        py.rez_source_id.as_deref(),
        Some(source_b.identity_hash.as_str())
    );
    assert_eq!(
        updated.total_size, initial_size,
        "same-size replacement must not double-count total_size"
    );
    let marker = fs::read_to_string(
        project
            .join(".vx/bundle/store/python/3.7.17")
            .join(current_platform())
            .join("marker.txt"),
    )
    .unwrap();
    assert_eq!(marker, "BUILD-B");
}

#[tokio::test]
async fn create_resolves_bundled_runtime_store_name() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();

    // Place rustc under store/rust/<ver> (its runtime.store_name()), NOT store/rustc/<ver>.
    let rust_dir = store_dir.join("rust/1.29.3");
    let exe_name = if cfg!(windows) { "rustc.cmd" } else { "rustc" };
    fs::create_dir_all(rust_dir.join("cargo/bin")).unwrap();
    fs::create_dir_all(rust_dir.join("rustup")).unwrap();
    fs::write(rust_dir.join("cargo/bin").join(exe_name), "@echo rustc\r\n").unwrap();

    // Also place rg under store/ripgrep/14.0.0 (provider alias store_name).
    let rg_dir = store_dir.join("ripgrep/14.0.0");
    let rg_exe = if cfg!(windows) { "rg.exe" } else { "rg" };
    fs::create_dir_all(&rg_dir).unwrap();
    fs::write(rg_dir.join(rg_exe), "rg-bin").unwrap();

    fs::write(
        project.join("vx.toml"),
        "[tools]\nrustc = \"1.29.3\"\nrg = \"14.0.0\"\n",
    )
    .unwrap();
    let mut lock = LockFile::new();
    lock.lock_tool(
        "rustc".to_string(),
        LockedTool::new("1.29.3", "rust-lang.org"),
    );
    lock.lock_tool("rg".to_string(), LockedTool::new("14.0.0", "github.com"));
    lock.save(project.join("vx.lock")).unwrap();

    let _env = EnvGuard::enter(&project, &vx_home);
    let registry = vx_cli::registry::create_registry();
    let ctx = vx_cli::registry::create_context().unwrap();
    handle_create(&registry, &ctx, None, false)
        .await
        .expect("handle_create must resolve runtime.store_name() for rustc and rg");

    let manifest = BundleManifest::load(&project.join(".vx/bundle/manifest.json")).unwrap();
    assert!(manifest.tools.contains_key("rustc"));
    assert!(manifest.tools.contains_key("rg"));
}

#[tokio::test]
async fn update_is_atomic_when_second_tool_is_empty() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();

    fs::create_dir_all(store_dir.join("tool-a/1.0.0")).unwrap();
    fs::write(store_dir.join("tool-a/1.0.0/marker.txt"), "A-OLD").unwrap();
    fs::create_dir_all(store_dir.join("tool-b/1.0.0")).unwrap();
    fs::write(store_dir.join("tool-b/1.0.0/marker.txt"), "B-OLD").unwrap();

    fs::write(
        project.join("vx.toml"),
        "[tools]\ntool-a = \"1.0.0\"\ntool-b = \"1.0.0\"\n",
    )
    .unwrap();
    let mut lock = LockFile::new();
    lock.lock_tool("tool-a".to_string(), LockedTool::new("1.0.0", "local"));
    lock.lock_tool("tool-b".to_string(), LockedTool::new("1.0.0", "local"));
    lock.save(project.join("vx.lock")).unwrap();

    let _env = EnvGuard::enter(&project, &vx_home);
    let (registry, ctx) = dummy_context();
    handle_create(&registry, &ctx, None, false).await.unwrap();

    let manifest_path = project.join(".vx/bundle/manifest.json");
    let manifest_before = fs::read_to_string(&manifest_path).unwrap();

    // Update tool-a to valid 2.0.0, but tool-b to an EMPTY directory 2.0.0.
    fs::create_dir_all(store_dir.join("tool-a/2.0.0")).unwrap();
    fs::write(store_dir.join("tool-a/2.0.0/marker.txt"), "A-NEW").unwrap();
    fs::create_dir_all(store_dir.join("tool-b/2.0.0")).unwrap();

    let mut lock2 = LockFile::new();
    lock2.lock_tool("tool-a".to_string(), LockedTool::new("2.0.0", "local"));
    lock2.lock_tool("tool-b".to_string(), LockedTool::new("2.0.0", "local"));
    lock2.save(project.join("vx.lock")).unwrap();

    let err = handle_update(&registry, &ctx, None, false)
        .await
        .expect_err("empty store dir for second tool must abort entire update");
    assert!(err.to_string().contains("empty"));

    // Neither tool-a's disk directory nor manifest.json may have changed.
    assert!(
        !project.join(".vx/bundle/store/tool-a/2.0.0").exists(),
        "atomic update must not leave tool-a/2.0.0 behind when tool-b fails"
    );
    let marker_a = fs::read_to_string(
        project
            .join(".vx/bundle/store/tool-a/1.0.0")
            .join(current_platform())
            .join("marker.txt"),
    )
    .unwrap();
    assert_eq!(marker_a, "A-OLD");
    assert_eq!(fs::read_to_string(&manifest_path).unwrap(), manifest_before);
}

#[tokio::test(flavor = "multi_thread")]
async fn build_script_environment_and_export_use_bundle_and_rez_activation() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let empty_vx_home = temp.path().join("empty-vx-home");
    fs::create_dir_all(&empty_vx_home).unwrap();
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let platform = current_platform();
    let rez_plat = match std::env::consts::OS {
        "macos" => "osx",
        other => other,
    };
    let rez_arch = match std::env::consts::ARCH {
        "aarch64" => "arm_64",
        other => other,
    };

    // Go payload with nested go/bin layout.
    let go_tool_root = project.join(".vx/bundle/store/go/1.25.3").join(&platform);
    let go_root = go_tool_root.join("go");
    fs::create_dir_all(go_root.join("bin")).unwrap();
    fs::write(
        go_root
            .join("bin")
            .join(if cfg!(windows) { "go.cmd" } else { "go" }),
        "echo go",
    )
    .unwrap();
    fs::write(go_root.join("VERSION"), "go1.25.3\n").unwrap();

    // Rez demo payload setting DEMO_REZ_ENV=active via package.py.
    let demo_root = project.join(".vx/bundle/store/demo/1.0.0").join(&platform);
    let demo_pkg = demo_root.join("demo/1.0.0");
    fs::create_dir_all(demo_pkg.join("bin")).unwrap();
    fs::write(
        demo_pkg
            .join("bin")
            .join(if cfg!(windows) { "demo.cmd" } else { "demo" }),
        "echo demo",
    )
    .unwrap();
    fs::write(
        demo_pkg.join("package.py"),
        "name = \"demo\"\nversion = \"1.0.0\"\n\ndef commands():\n    env.DEMO_REZ_ENV = \"active\"\n    env.PATH.prepend(\"{root}/bin\")\n",
    )
    .unwrap();
    let plat_dir = demo_root.join("platform").join(rez_plat);
    fs::create_dir_all(&plat_dir).unwrap();
    fs::write(
        plat_dir.join("package.py"),
        format!("name = \"platform\"\nversion = \"{rez_plat}\"\n"),
    )
    .unwrap();
    let arch_dir = demo_root.join("arch").join(rez_arch);
    fs::create_dir_all(&arch_dir).unwrap();
    fs::write(
        arch_dir.join("package.py"),
        format!("name = \"arch\"\nversion = \"{rez_arch}\"\n"),
    )
    .unwrap();

    fs::write(
        project.join("vx.toml"),
        "[tools]\ngo = \"1.25.3\"\ndemo = \"1.0.0\"\n",
    )
    .unwrap();
    let manifest = serde_json::json!({
        "version": 2,
        "created_at": "2026-12-26T00:00:00Z",
        "vx_version": "0.9.42",
        "platform": platform,
        "platforms": [platform],
        "total_size": 100,
        "tools": {
            "go": {
                "version": "1.25.3",
                "platform_paths": {
                    current_platform(): format!("store/go/1.25.3/{}", current_platform())
                },
                "size": 50,
                "source": "go.dev"
            },
            "demo": {
                "version": "1.0.0",
                "platform_paths": {
                    current_platform(): format!("store/demo/1.0.0/{}", current_platform())
                },
                "size": 50,
                "source": "rez-test",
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
    let bundle_dir = project.join(".vx").join(BUNDLE_DIR);
    fs::create_dir_all(&bundle_dir).unwrap();
    fs::write(bundle_dir.join(BUNDLE_MANIFEST), manifest.to_string()).unwrap();

    let _env = EnvGuard::enter(&project, &empty_vx_home);
    let (_, config) = vx_cli::commands::common::load_config_view_cwd().unwrap();

    // `vx run` environment path
    let script_env = vx_cli::commands::dev::build_script_environment(&config)
        .expect("build_script_environment must succeed from project bundle");
    let script_path = script_env.get("PATH").cloned().unwrap_or_default();
    let path_entries: Vec<PathBuf> = std::env::split_paths(&script_path).collect();
    assert!(
        path_entries.iter().any(|p| p == &go_root.join("bin")),
        "PATH must contain bundled go/bin: {script_path}"
    );
    assert!(
        path_entries.iter().any(|p| p == &demo_pkg.join("bin")),
        "PATH must contain bundled Rez demo/bin: {script_path}"
    );
    assert!(
        script_env.get("GOROOT").map(std::path::Path::new) == Some(go_root.as_path()),
        "GOROOT must point to relocated go_root: {:?}",
        script_env.get("GOROOT")
    );
    assert_eq!(
        script_env.get("DEMO_REZ_ENV").map(String::as_str),
        Some("active")
    );

    // `vx dev --export` path
    let exported = vx_cli::commands::dev::generate_env_export(
        &config,
        vx_cli::commands::dev::ExportFormat::Shell,
    )
    .await
    .expect("generate_env_export must succeed from project bundle");
    assert!(
        exported.contains("DEMO_REZ_ENV"),
        "exported script must include Rez-activated env vars: {exported}"
    );
    assert!(
        exported.contains("GOROOT"),
        "exported script must include relocated GOROOT: {exported}"
    );
    assert!(
        exported.replace('\\', "/").contains("go/1.25.3"),
        "exported script must include bundled go bin path: {exported}"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn create_export_import_preserves_safe_relative_symlinks() {
    use std::os::unix::fs::symlink;

    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project_a = temp.path().join("project-a");
    let project_b = temp.path().join("project-b");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();

    let tool_dir = store_dir.join("symtool/1.0.0/bin");
    fs::create_dir_all(&tool_dir).unwrap();
    fs::write(tool_dir.join("real"), b"#!/bin/sh\necho ok\n").unwrap();
    symlink("real", tool_dir.join("alias")).unwrap();

    fs::write(project_a.join("vx.toml"), "[tools]\nsymtool = \"1.0.0\"\n").unwrap();
    write_lockfile(&project_a, "symtool", LockedTool::new("1.0.0", "local"));

    let archive = temp.path().join("sym.tar.gz");
    {
        let _env = EnvGuard::enter(&project_a, &vx_home);
        let (registry, ctx) = dummy_context();
        handle_create(&registry, &ctx, None, false).await.unwrap();
        let bundled_alias = project_a
            .join(".vx/bundle/store/symtool/1.0.0")
            .join(current_platform())
            .join("bin/alias");
        assert!(
            fs::symlink_metadata(&bundled_alias)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_link(&bundled_alias).unwrap(),
            PathBuf::from("real")
        );
        handle_export(Some(archive.clone()), None, None, false)
            .await
            .unwrap();
    }

    fs::write(project_b.join("vx.toml"), "[tools]\nsymtool = \"1.0.0\"\n").unwrap();
    let empty_home = temp.path().join("empty-home");
    {
        let _env = EnvGuard::enter(&project_b, &empty_home);
        handle_import(&archive, false, false).await.unwrap();
    }
    let imported_alias = project_b
        .join(".vx/bundle/store/symtool/1.0.0")
        .join(current_platform())
        .join("bin/alias");
    assert!(
        fs::symlink_metadata(&imported_alias)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_link(&imported_alias).unwrap(),
        PathBuf::from("real")
    );
}

#[tokio::test]
async fn export_fails_closed_when_lock_missing_tool_or_drifted_and_filters_platform_rez() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();

    let source_a = write_rez_project(
        &project,
        &project.join("src-a"),
        "file:./src-a",
        "py-3.7.17-a.1",
    );
    let sha_a = "4444444444444444444444444444444444444444444444444444444444444444";
    write_rez_store_payload(
        &store_dir,
        &source_a.store_name,
        "3.7.17",
        "SOURCE-A",
        Some(sha_a),
    );
    let locked_a = LockedTool::new("3.7.17", &source_a.source_id)
        .with_resolved_from("3.7.17")
        .with_checksum(format!("sha256:{sha_a}"))
        .with_metadata("rez_source_id", &source_a.identity_hash)
        .with_metadata("rez_build", "py-3.7.17-a.1");
    write_lockfile(&project, "python", locked_a.clone());

    let _env = EnvGuard::enter(&project, &vx_home);
    let (registry, ctx) = dummy_context();
    handle_create(&registry, &ctx, None, false).await.unwrap();

    // Case 1: vx.lock adds a second tool not present in the bundle -> export must fail closed.
    let mut expanded_lock = LockFile::new();
    expanded_lock.lock_tool("python".to_string(), locked_a.clone());
    expanded_lock.lock_tool("go".to_string(), LockedTool::new("1.25.3", "go.dev"));
    expanded_lock.save(project.join("vx.lock")).unwrap();
    let err = handle_export(
        Some(temp.path().join("missing-tool.tar.gz")),
        None,
        None,
        false,
    )
    .await
    .expect_err("export must fail when vx.lock contains a tool missing from bundle");
    assert!(err.to_string().contains("go"));

    // Case 2: vx.lock switches same-version tool to source B -> export must fail closed.
    let source_b = RezSourceInfo::resolve(
        "python",
        "file:./src-b",
        None,
        Some("py-3.7.17-b.1"),
        &BTreeMap::new(),
        None,
        Some(&project),
        true,
    )
    .unwrap();
    write_lockfile(
        &project,
        "python",
        LockedTool::new("3.7.17", &source_b.source_id)
            .with_resolved_from("3.7.17")
            .with_metadata("rez_source_id", &source_b.identity_hash)
            .with_metadata("rez_build", "py-3.7.17-b.1"),
    );
    assert!(
        handle_export(Some(temp.path().join("drift.tar.gz")), None, None, false)
            .await
            .is_err(),
        "export must fail when bundle drifts from vx.lock source/build"
    );

    // Case 3: Restore matching lock, remove platform_digests from v2 manifest -> export must fail closed.
    write_lockfile(&project, "python", locked_a);
    let manifest_path = project.join(".vx/bundle/manifest.json");
    let orig_raw = fs::read_to_string(&manifest_path).unwrap();
    let mut stripped: serde_json::Value = serde_json::from_str(&orig_raw).unwrap();
    stripped["tools"]["python"]["platform_digests"] = serde_json::json!({});
    fs::write(&manifest_path, stripped.to_string()).unwrap();
    assert!(
        handle_export(
            Some(temp.path().join("no-digest.tar.gz")),
            None,
            None,
            false
        )
        .await
        .is_err(),
        "export must reject v2 manifest missing platform_digests"
    );

    // Case 4: Verify platform_rez is filtered to only exported platforms.
    let other_plat = if cfg!(windows) {
        "linux-x86_64"
    } else {
        "windows-x86_64"
    };
    let mut multi: serde_json::Value = serde_json::from_str(&orig_raw).unwrap();
    multi["platforms"] = serde_json::json!([current_platform(), other_plat]);
    multi["tools"]["python"]["platform_rez"] = serde_json::json!({
        current_platform(): {
            "bundle_schema_version": 1,
            "repository": ".",
            "requirements": ["python-3.7.17"],
            "platform": std::env::consts::OS,
            "architecture": std::env::consts::ARCH,
            "program": "python"
        },
        other_plat: {
            "bundle_schema_version": 1,
            "repository": ".",
            "requirements": ["python-3.7.17"],
            "platform": "other",
            "architecture": "x86_64",
            "program": "python"
        }
    });
    fs::write(&manifest_path, multi.to_string()).unwrap();
    let filtered_archive = temp.path().join("filtered.tar.gz");
    handle_export(
        Some(filtered_archive.clone()),
        None,
        Some(vec![current_platform()]),
        false,
    )
    .await
    .unwrap();
    let dec = flate2::read::GzDecoder::new(fs::File::open(&filtered_archive).unwrap());
    let mut archive = tar::Archive::new(dec);
    let mut exported_manifest_json = String::new();
    for entry in archive.entries().unwrap() {
        let mut entry = entry.unwrap();
        if entry.path().unwrap().to_string_lossy() == BUNDLE_MANIFEST {
            std::io::Read::read_to_string(&mut entry, &mut exported_manifest_json).unwrap();
            break;
        }
    }
    let exported: serde_json::Value = serde_json::from_str(&exported_manifest_json).unwrap();
    let rez_keys: Vec<&str> = exported["tools"]["python"]["platform_rez"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(rez_keys, vec![current_platform().as_str()]);
}

#[tokio::test]
async fn import_rejects_missing_v2_platform_digests_and_tampered_rez_receipt() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project_a = temp.path().join("project-a");
    let project_b = temp.path().join("project-b");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();

    let source_a = write_rez_project(
        &project_a,
        &project_a.join("src-a"),
        "file:./src-a",
        "py-3.7.17-a.1",
    );
    let sha_a = "5555555555555555555555555555555555555555555555555555555555555555";
    let sha_bad = "6666666666666666666666666666666666666666666666666666666666666666";
    write_rez_store_payload(
        &store_dir,
        &source_a.store_name,
        "3.7.17",
        "SOURCE-A",
        Some(sha_a),
    );
    write_lockfile(
        &project_a,
        "python",
        LockedTool::new("3.7.17", &source_a.source_id)
            .with_resolved_from("3.7.17")
            .with_checksum(format!("sha256:{sha_a}"))
            .with_metadata("rez_source_id", &source_a.identity_hash)
            .with_metadata("rez_build", "py-3.7.17-a.1"),
    );

    let archive = temp.path().join("ok.tar.gz");
    {
        let _env = EnvGuard::enter(&project_a, &vx_home);
        let (registry, ctx) = dummy_context();
        handle_create(&registry, &ctx, None, false).await.unwrap();
        handle_export(Some(archive.clone()), None, None, false)
            .await
            .unwrap();
    }

    // Build archive missing platform_digests in v2 manifest.
    let no_digest_archive = temp.path().join("no-digest.tar.gz");
    {
        let dec = flate2::read::GzDecoder::new(fs::File::open(&archive).unwrap());
        let mut src = tar::Archive::new(dec);
        let enc = GzEncoder::new(
            fs::File::create(&no_digest_archive).unwrap(),
            Compression::default(),
        );
        let mut dst = tar::Builder::new(enc);
        for entry in src.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().to_path_buf();
            let mut buf = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut buf).unwrap();
            if path.to_string_lossy() == BUNDLE_MANIFEST {
                let mut v: serde_json::Value = serde_json::from_slice(&buf).unwrap();
                v["tools"]["python"]["platform_digests"] = serde_json::json!({});
                buf = serde_json::to_vec(&v).unwrap();
            }
            let mut h = tar::Header::new_gnu();
            h.set_size(buf.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            dst.append_data(&mut h, &path, buf.as_slice()).unwrap();
        }
        dst.finish().unwrap();
    }

    // Build archive with matching platform_digests but tampered .vx-rez-artifact.json vs tool.checksum.
    let bad_receipt_archive = temp.path().join("bad-receipt.tar.gz");
    {
        let dec = flate2::read::GzDecoder::new(fs::File::open(&archive).unwrap());
        let mut src = tar::Archive::new(dec);
        let mut entries: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        for entry in src.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().to_path_buf();
            let mut buf = Vec::new();
            std::io::Read::read_to_end(&mut entry, &mut buf).unwrap();
            if path.ends_with(".vx-rez-artifact.json") {
                buf = serde_json::json!({
                    "schema_version": 1,
                    "sha256": sha_bad
                })
                .to_string()
                .into_bytes();
            }
            entries.push((path, buf));
        }
        // Recompute platform_digests over the tampered tree so only receipt check catches it.
        let prefix = format!("store/python/3.7.17/{}/", current_platform());
        let mut files: Vec<(String, &[u8])> = entries
            .iter()
            .filter_map(|(p, b)| {
                let s = p.to_string_lossy().replace('\\', "/");
                s.strip_prefix(&prefix)
                    .map(|rel| (rel.to_string(), b.as_slice()))
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for (rel, data) in files {
            hasher.update(b"F\0");
            hasher.update(rel.as_bytes());
            hasher.update(b"\0");
            hasher.update((data.len() as u64).to_le_bytes());
            hasher.update(b"\0");
            hasher.update(data);
        }
        let recomputed = format!(
            "sha256:{}",
            hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        let enc = GzEncoder::new(
            fs::File::create(&bad_receipt_archive).unwrap(),
            Compression::default(),
        );
        let mut dst = tar::Builder::new(enc);
        for (path, mut buf) in entries {
            if path.to_string_lossy() == BUNDLE_MANIFEST {
                let mut v: serde_json::Value = serde_json::from_slice(&buf).unwrap();
                v["tools"]["python"]["platform_digests"][current_platform()] =
                    serde_json::Value::String(recomputed.clone());
                buf = serde_json::to_vec(&v).unwrap();
            }
            let mut h = tar::Header::new_gnu();
            h.set_size(buf.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            dst.append_data(&mut h, &path, buf.as_slice()).unwrap();
        }
        dst.finish().unwrap();
    }

    fs::write(project_b.join("vx.toml"), "[tools]\npython = \"3.7.17\"\n").unwrap();
    let empty_home = temp.path().join("empty-home");
    let _env = EnvGuard::enter(&project_b, &empty_home);
    assert!(
        handle_import(&no_digest_archive, false, false)
            .await
            .is_err(),
        "import must reject v2 manifest missing platform_digests"
    );
    assert!(
        handle_import(&bad_receipt_archive, false, false)
            .await
            .is_err(),
        "import must reject .vx-rez-artifact.json mismatching tool.checksum"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn activation_rejects_same_version_wrong_rez_source_in_run_and_export() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let empty_vx_home = temp.path().join("empty-vx-home");
    fs::create_dir_all(&empty_vx_home).unwrap();
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    let platform = current_platform();
    let rez_plat = match std::env::consts::OS {
        "macos" => "osx",
        other => other,
    };
    let rez_arch = match std::env::consts::ARCH {
        "aarch64" => "arm_64",
        other => other,
    };

    let source_a = RezSourceInfo::resolve(
        "demo",
        "file:./src-a",
        None,
        Some("demo-1.0.0-a.1"),
        &BTreeMap::new(),
        None,
        Some(&project),
        true,
    )
    .unwrap();
    let source_b = RezSourceInfo::resolve(
        "demo",
        "file:./src-b",
        None,
        Some("demo-1.0.0-b.1"),
        &BTreeMap::new(),
        None,
        Some(&project),
        true,
    )
    .unwrap();

    // Put Source A in .vx/bundle setting DEMO_ACTIVE_SOURCE=A.
    let demo_root = project.join(".vx/bundle/store/demo/1.0.0").join(&platform);
    let demo_pkg = demo_root.join("demo/1.0.0");
    fs::create_dir_all(demo_pkg.join("bin")).unwrap();
    fs::write(
        demo_pkg
            .join("bin")
            .join(if cfg!(windows) { "demo.cmd" } else { "demo" }),
        "echo demo-a",
    )
    .unwrap();
    fs::write(
        demo_pkg.join("package.py"),
        "name = \"demo\"\nversion = \"1.0.0\"\n\ndef commands():\n    env.DEMO_ACTIVE_SOURCE = \"A\"\n    env.PATH.prepend(\"{root}/bin\")\n",
    )
    .unwrap();
    fs::create_dir_all(demo_root.join("platform").join(rez_plat)).unwrap();
    fs::write(
        demo_root.join("platform").join(rez_plat).join("package.py"),
        format!("name = \"platform\"\nversion = \"{rez_plat}\"\n"),
    )
    .unwrap();
    fs::create_dir_all(demo_root.join("arch").join(rez_arch)).unwrap();
    fs::write(
        demo_root.join("arch").join(rez_arch).join("package.py"),
        format!("name = \"arch\"\nversion = \"{rez_arch}\"\n"),
    )
    .unwrap();

    let manifest = serde_json::json!({
        "version": 2,
        "created_at": "2026-12-26T00:00:00Z",
        "vx_version": "0.9.42",
        "platform": platform,
        "platforms": [platform],
        "total_size": 100,
        "tools": {
            "demo": {
                "version": "1.0.0",
                "source": source_a.source_id,
                "rez_source_id": source_a.identity_hash,
                "rez_build": "demo-1.0.0-a.1",
                "platform_paths": {
                    current_platform(): format!("store/demo/1.0.0/{}", current_platform())
                },
                "size": 100,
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
    let bundle_dir = project.join(".vx").join(BUNDLE_DIR);
    fs::create_dir_all(&bundle_dir).unwrap();
    fs::write(bundle_dir.join(BUNDLE_MANIFEST), manifest.to_string()).unwrap();

    // Configure project vx.toml + vx.lock to expect Source B (same version 1.0.0).
    fs::create_dir_all(project.join("src-b")).unwrap();
    fs::write(
        project.join("vx.toml"),
        "[tools]\ndemo = \"1.0.0\"\n\n[providers.demo]\nsource = \"file:./src-b\"\nbuild = \"demo-1.0.0-b.1\"\n",
    )
    .unwrap();
    write_lockfile(
        &project,
        "demo",
        LockedTool::new("1.0.0", &source_b.source_id)
            .with_resolved_from("1.0.0")
            .with_metadata("rez_source_id", &source_b.identity_hash)
            .with_metadata("rez_build", "demo-1.0.0-b.1"),
    );

    let _env = EnvGuard::enter(&project, &empty_vx_home);
    let registry = ProviderRegistry::new();
    assert!(
        vx_cli::commands::tool_paths::resolve_project_bundle(&registry, "demo", "1.0.0").is_none(),
        "resolve_project_bundle must reject same-version bundle from Source A when Source B is active"
    );
    let (_, config) = vx_cli::commands::common::load_config_view_cwd().unwrap();
    let script_env = vx_cli::commands::dev::build_script_environment(&config).unwrap();
    assert!(
        !script_env.contains_key("DEMO_ACTIVE_SOURCE"),
        "build_script_environment must not activate wrong-source Rez bundle A"
    );
    let exported = vx_cli::commands::dev::generate_env_export(
        &config,
        vx_cli::commands::dev::ExportFormat::Shell,
    )
    .await
    .unwrap();
    assert!(
        !exported.contains("DEMO_ACTIVE_SOURCE"),
        "generate_env_export must not export wrong-source Rez bundle A"
    );
}

#[tokio::test]
async fn import_handles_foreign_unix_symlinks_and_v1_relative_symlinks() {
    use sha2::{Digest, Sha256};

    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let empty_home = temp.path().join("empty-home");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join("vx.toml"), "[tools]\n").unwrap();

    // Build a v2 multi-platform archive containing a foreign Unix platform payload with a safe relative symlink.
    let foreign_plat = if cfg!(windows) {
        "linux-x86_64"
    } else {
        "darwin-arm64"
    };
    let foreign_root = format!("store/symtool/1.0.0/{foreign_plat}");
    let real_bytes = b"#!/bin/sh\necho ok\n";
    let mut hasher = Sha256::new();
    // Sorted order: bin/py (L) then lib/py-real (F)
    hasher.update(b"L\0bin/py\0../lib/py-real\0");
    hasher.update(b"F\0lib/py-real\0");
    hasher.update((real_bytes.len() as u64).to_le_bytes());
    hasher.update(b"\0");
    hasher.update(real_bytes);
    let foreign_digest = format!(
        "sha256:{}",
        hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );

    let foreign_archive = temp.path().join("foreign-sym.tar.gz");
    {
        let manifest_json = serde_json::json!({
            "version": 2,
            "created_at": "2026-12-26T00:00:00Z",
            "vx_version": "0.9.42",
            "platform": foreign_plat,
            "platforms": [foreign_plat],
            "total_size": real_bytes.len(),
            "tools": {
                "symtool": {
                    "version": "1.0.0",
                    "platform_paths": { foreign_plat: foreign_root },
                    "platform_digests": { foreign_plat: foreign_digest },
                    "size": real_bytes.len(),
                    "source": "test"
                }
            }
        });
        let manifest_bytes = serde_json::to_vec(&manifest_json).unwrap();
        let enc = GzEncoder::new(
            fs::File::create(&foreign_archive).unwrap(),
            Compression::default(),
        );
        let mut tar = tar::Builder::new(enc);
        let mut h_m = tar::Header::new_gnu();
        h_m.set_size(manifest_bytes.len() as u64);
        h_m.set_mode(0o644);
        h_m.set_cksum();
        tar.append_data(&mut h_m, BUNDLE_MANIFEST, manifest_bytes.as_slice())
            .unwrap();

        let mut h_f = tar::Header::new_gnu();
        h_f.set_size(real_bytes.len() as u64);
        h_f.set_mode(0o755);
        h_f.set_cksum();
        tar.append_data(
            &mut h_f,
            format!("{foreign_root}/lib/py-real"),
            real_bytes.as_slice(),
        )
        .unwrap();

        let mut h_l = tar::Header::new_gnu();
        h_l.set_entry_type(tar::EntryType::Symlink);
        h_l.set_size(0);
        h_l.set_mode(0o777);
        h_l.set_cksum();
        tar.append_link(&mut h_l, format!("{foreign_root}/bin/py"), "../lib/py-real")
            .unwrap();
        tar.finish().unwrap();
    }

    // Build a v1 archive where `bin/python3 -> ../lib/python3-real` must be accepted
    // (old strip_bundle_tool_prefix stripped `bin` and falsely rejected this link).
    let v1_archive = temp.path().join("v1-sym.tar.gz");
    {
        let manifest_json = serde_json::json!({
            "version": 1,
            "created_at": "2026-12-26T00:00:00Z",
            "vx_version": "0.9.40",
            "platform": foreign_plat,
            "tools": {
                "python": {
                    "version": "3.12.12",
                    "path": "store/python/3.12.12",
                    "size": real_bytes.len(),
                    "source": "test"
                }
            },
            "total_size": real_bytes.len()
        });
        let manifest_bytes = serde_json::to_vec(&manifest_json).unwrap();
        let enc = GzEncoder::new(
            fs::File::create(&v1_archive).unwrap(),
            Compression::default(),
        );
        let mut tar = tar::Builder::new(enc);
        let mut h_m = tar::Header::new_gnu();
        h_m.set_size(manifest_bytes.len() as u64);
        h_m.set_mode(0o644);
        h_m.set_cksum();
        tar.append_data(&mut h_m, BUNDLE_MANIFEST, manifest_bytes.as_slice())
            .unwrap();

        let mut h_f = tar::Header::new_gnu();
        h_f.set_size(real_bytes.len() as u64);
        h_f.set_mode(0o755);
        h_f.set_cksum();
        tar.append_data(
            &mut h_f,
            "store/python/3.12.12/lib/python3-real",
            real_bytes.as_slice(),
        )
        .unwrap();

        let mut h_l = tar::Header::new_gnu();
        h_l.set_entry_type(tar::EntryType::Symlink);
        h_l.set_size(0);
        h_l.set_mode(0o777);
        h_l.set_cksum();
        tar.append_link(
            &mut h_l,
            "store/python/3.12.12/bin/python3",
            "../lib/python3-real",
        )
        .unwrap();
        tar.finish().unwrap();
    }

    let _env = EnvGuard::enter(&project, &empty_home);
    handle_import(&foreign_archive, true, false)
        .await
        .expect("foreign Unix platform symlink archive must verify digest cleanly on all hosts");
    handle_import(&v1_archive, true, false)
        .await
        .expect("v1 relative symlink inside bin/ -> ../lib/ must not be falsely rejected");
}

#[tokio::test]
async fn update_invalidates_other_platforms_when_identity_changes() {
    let _guard_lock = ENV_LOCK.lock().await;
    let temp = TempDir::new().unwrap();
    let vx_home = temp.path().join("vx-home");
    let store_dir = vx_home.join("store");
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();

    fs::create_dir_all(store_dir.join("demo/1.0.0")).unwrap();
    fs::write(store_dir.join("demo/1.0.0/marker.txt"), "v1").unwrap();
    fs::write(project.join("vx.toml"), "[tools]\ndemo = \"1.0.0\"\n").unwrap();
    write_lockfile(&project, "demo", LockedTool::new("1.0.0", "local"));

    let _env = EnvGuard::enter(&project, &vx_home);
    let (registry, ctx) = dummy_context();
    handle_create(&registry, &ctx, None, false).await.unwrap();

    // Simulate a second platform already present in manifest.json.
    let other_plat = if cfg!(windows) {
        "linux-x86_64"
    } else {
        "windows-x86_64"
    };
    let manifest_path = project.join(".vx/bundle/manifest.json");
    let mut m: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    m["platforms"] = serde_json::json!([current_platform(), other_plat]);
    m["tools"]["demo"]["platform_paths"][other_plat] =
        serde_json::Value::String(format!("store/demo/1.0.0/{other_plat}"));
    m["tools"]["demo"]["platform_sizes"][other_plat] = serde_json::json!(2);
    m["tools"]["demo"]["platform_digests"][other_plat] =
        serde_json::Value::String(format!("sha256:{}", "a".repeat(64)));
    fs::write(&manifest_path, m.to_string()).unwrap();

    // Update demo to version 2.0.0 on current platform only.
    fs::create_dir_all(store_dir.join("demo/2.0.0")).unwrap();
    fs::write(store_dir.join("demo/2.0.0/marker.txt"), "v2").unwrap();
    write_lockfile(&project, "demo", LockedTool::new("2.0.0", "local"));
    handle_update(&registry, &ctx, None, false).await.unwrap();

    let updated = BundleManifest::load(&manifest_path).unwrap();
    let demo = updated.tools.get("demo").unwrap();
    assert_eq!(demo.version, "2.0.0");
    assert!(
        !demo.platform_paths.contains_key(other_plat),
        "stale platform_paths entry must be pruned when version changes"
    );
    assert!(!demo.platform_digests.contains_key(other_plat));
    assert!(!updated.platforms.contains(&other_plat.to_string()));
}
