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
