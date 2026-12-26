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
