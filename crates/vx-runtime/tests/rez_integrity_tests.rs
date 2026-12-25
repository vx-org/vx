//! Unit and runtime contract tests for Rez asset integrity verification.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Result, bail};
use async_trait::async_trait;
use vx_runtime::manifest_runtime::DownloadDescriptor;
use vx_runtime::manifest_runtime::integrity::{
    ARTIFACT_RECEIPT_FILE, REZ_ARTIFACT_RECEIPT_FILE, artifact_basename, find_index_digest,
    merge_expected_sha256, parse_checksum_text, receipt_matches_contract,
};
use vx_runtime::{
    HttpClient, Installer, ManifestDrivenRuntime, ProviderSource, RealFileSystem, RealPathProvider,
    Runtime, RuntimeContext,
};

const DIGEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DIGEST_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct CountingHttpClient {
    checksum_body: String,
    index_body: serde_json::Value,
    checksum_fetches: AtomicUsize,
    index_fetches: AtomicUsize,
}

#[async_trait]
impl HttpClient for CountingHttpClient {
    async fn get(&self, url: &str) -> Result<String> {
        if url.ends_with(".sha256") {
            self.checksum_fetches.fetch_add(1, Ordering::SeqCst);
            return Ok(self.checksum_body.clone());
        }
        bail!("unexpected GET {url}")
    }

    async fn get_json_value(&self, url: &str) -> Result<serde_json::Value> {
        if url.ends_with("index.json") {
            self.index_fetches.fetch_add(1, Ordering::SeqCst);
            return Ok(self.index_body.clone());
        }
        bail!("unexpected GET JSON {url}")
    }

    async fn download(&self, _url: &str, _dest: &Path) -> Result<()> {
        bail!("unused")
    }

    async fn download_with_progress(
        &self,
        _url: &str,
        _dest: &Path,
        _on_progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> Result<()> {
        bail!("unused")
    }
}

struct StubInstaller {
    calls: AtomicUsize,
    write_exe: bool,
}

impl StubInstaller {
    fn new(write_exe: bool) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            write_exe,
        }
    }
}

#[async_trait]
impl Installer for StubInstaller {
    async fn extract(&self, _archive: &Path, _dest: &Path) -> Result<()> {
        bail!("unused")
    }

    async fn download_and_extract(&self, _url: &str, dest: &Path) -> Result<()> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.write_exe {
            std::fs::create_dir_all(dest.join("bin"))?;
            let root_exe = dest.join(exe_name());
            let bin_exe = dest.join("bin").join(exe_name());
            std::fs::write(&root_exe, b"bin")?;
            std::fs::write(&bin_exe, b"bin")?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                for path in [&root_exe, &bin_exe] {
                    let mut perms = std::fs::metadata(path)?.permissions();
                    perms.set_mode(0o755);
                    std::fs::set_permissions(path, perms)?;
                }
            }
        }
        Ok(())
    }

    async fn download_with_layout(
        &self,
        url: &str,
        dest: &Path,
        _metadata: &HashMap<String, String>,
    ) -> Result<()> {
        self.download_and_extract(url, dest).await
    }
}

struct DefaultCoreInstaller;

#[async_trait]
impl vx_runtime_core::Installer for DefaultCoreInstaller {
    async fn extract(&self, _archive: &Path, _dest: &Path) -> Result<()> {
        Ok(())
    }

    async fn download_and_extract(&self, _url: &str, _dest: &Path) -> Result<()> {
        Ok(())
    }
}

struct DefaultRuntimeInstaller;

#[async_trait]
impl Installer for DefaultRuntimeInstaller {
    async fn extract(&self, _archive: &Path, _dest: &Path) -> Result<()> {
        Ok(())
    }

    async fn download_and_extract(&self, _url: &str, _dest: &Path) -> Result<()> {
        Ok(())
    }
}

fn exe_name() -> &'static str {
    if cfg!(windows) { "tool.exe" } else { "tool" }
}

#[test]
fn test_artifact_basename_strips_query_fragment_and_rejects_empty() {
    assert_eq!(
        artifact_basename("https://example.invalid/dir/just-1.59.0.zip?token=1#frag"),
        Some("just-1.59.0.zip")
    );
    assert_eq!(
        artifact_basename("*./sub/just-1.59.0.zip"),
        Some("just-1.59.0.zip")
    );
    assert_eq!(artifact_basename("*"), None);
    assert_eq!(artifact_basename("https://example.invalid/"), None);
    assert_eq!(artifact_basename(".."), None);
}

#[test]
fn test_parse_checksum_text_exact_basename_only() {
    let text = format!("{DIGEST_A}  prefix-just-1.59.0.zip\n{DIGEST_A} *\n{DIGEST_A}  zip\n");
    assert!(parse_checksum_text(&text, "https://example.invalid/just-1.59.0.zip").is_err());

    let valid = format!("{DIGEST_B}  other.zip\n{DIGEST_A} *./just-1.59.0.zip\n");
    assert_eq!(
        parse_checksum_text(&valid, "https://example.invalid/just-1.59.0.zip").unwrap(),
        DIGEST_A
    );
}

#[test]
fn test_find_index_digest_supports_download_url_and_rejects_conflicts() {
    let index = serde_json::json!({
        "assets": [
            {
                "download_url": "https://example.invalid/releases/just-1.59.0.rez.tar.zst",
                "digest": format!("sha256:{}", DIGEST_A.to_ascii_uppercase())
            },
            {
                "download_url": "https://example.invalid/releases/prefix-just-1.59.0.rez.tar.zst",
                "sha256": DIGEST_B
            }
        ]
    });
    assert_eq!(
        find_index_digest(&index, "https://example.invalid/just-1.59.0.rez.tar.zst").unwrap(),
        DIGEST_A
    );

    let conflict = serde_json::json!({
        "assets": [
            {"name": "just-1.59.0.rez.tar.zst", "sha256": DIGEST_A},
            {"name": "just-1.59.0.rez.tar.zst", "sha256": DIGEST_B}
        ]
    });
    assert!(
        find_index_digest(&conflict, "https://example.invalid/just-1.59.0.rez.tar.zst").is_err()
    );
}

#[test]
fn test_merge_expected_sha256_detects_conflicts() {
    let merged = merge_expected_sha256(
        Some(&DIGEST_A.to_ascii_uppercase()),
        Some(DIGEST_A),
        Some(DIGEST_A),
        "https://example.invalid/a.zip",
    )
    .unwrap();
    assert_eq!(merged.as_deref(), Some(DIGEST_A));

    assert!(
        merge_expected_sha256(
            Some(DIGEST_A),
            Some(DIGEST_B),
            None,
            "https://example.invalid/a.zip",
        )
        .is_err()
    );
}

#[test]
fn test_receipt_matches_contract_requires_matching_urls_and_valid_digest() {
    let receipt = serde_json::json!({
        "schema_version": 1,
        "sha256": DIGEST_A,
        "checksum_url": "https://example.invalid/a.sha256",
        "index_url": "https://example.invalid/index.json"
    })
    .to_string();
    assert!(receipt_matches_contract(
        &receipt,
        Some(DIGEST_A),
        Some("https://example.invalid/a.sha256"),
        Some("https://example.invalid/index.json")
    ));
    assert!(!receipt_matches_contract(
        &receipt,
        None,
        Some("https://example.invalid/other.sha256"),
        Some("https://example.invalid/index.json")
    ));
    assert!(!receipt_matches_contract(
        &receipt,
        None,
        Some("https://example.invalid/a.sha256"),
        None
    ));
}

#[tokio::test]
async fn test_default_installer_traits_align_on_integrity_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let plain = HashMap::from([("strip_prefix".to_string(), "".to_string())]);
    vx_runtime_core::Installer::download_with_layout(
        &DefaultCoreInstaller,
        "https://example.invalid/a.zip",
        temp.path(),
        &plain,
    )
    .await
    .expect("plain layout metadata must not be rejected by core default trait");
    DefaultRuntimeInstaller
        .download_with_layout("https://example.invalid/a.zip", temp.path(), &plain)
        .await
        .expect("plain layout metadata must not be rejected by runtime default trait");

    for key in ["sha256", "checksum_url", "index_url"] {
        let meta = HashMap::from([(key.to_string(), "value".to_string())]);
        let core_err = vx_runtime_core::Installer::download_with_layout(
            &DefaultCoreInstaller,
            "https://example.invalid/a.zip",
            temp.path(),
            &meta,
        )
        .await
        .unwrap_err();
        let rt_err = DefaultRuntimeInstaller
            .download_with_layout("https://example.invalid/a.zip", temp.path(), &meta)
            .await
            .unwrap_err();
        assert_eq!(core_err.to_string(), rt_err.to_string());
    }
}

#[tokio::test]
async fn test_direct_download_without_layout_fetches_metadata_once_without_panic() {
    let temp = tempfile::tempdir().unwrap();
    let http = Arc::new(CountingHttpClient {
        checksum_body: format!("{DIGEST_A}  tool-1.0.0.zip\n"),
        index_body: serde_json::json!({
            "assets": [{
                "download_url": "https://example.invalid/tool-1.0.0.zip",
                "sha256": DIGEST_A
            }]
        }),
        checksum_fetches: AtomicUsize::new(0),
        index_fetches: AtomicUsize::new(0),
    });
    let installer = Arc::new(StubInstaller::new(true));
    let ctx = RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(temp.path())),
        http.clone(),
        Arc::new(RealFileSystem::new()),
        installer.clone(),
    );
    let runtime = ManifestDrivenRuntime::new("tool", "tool", ProviderSource::BuiltIn)
        .with_download_descriptor_fn(Arc::new(|_, _| {
            Box::pin(async {
                Ok(Some(DownloadDescriptor {
                    url: "https://example.invalid/tool-1.0.0.zip".into(),
                    checksum_url: Some("https://example.invalid/tool-1.0.0.zip.sha256".into()),
                    index_url: Some("https://example.invalid/index.json".into()),
                }))
            })
        }));

    let result = runtime.install("1.0.0", &ctx).await.unwrap();
    assert!(result.success);
    assert_eq!(http.checksum_fetches.load(Ordering::SeqCst), 1);
    assert_eq!(http.index_fetches.load(Ordering::SeqCst), 1);
    assert_eq!(installer.calls.load(Ordering::SeqCst), 1);

    let install_dir = ctx.paths.version_store_dir("tool", "1.0.0");
    assert!(install_dir.join(REZ_ARTIFACT_RECEIPT_FILE).is_file());
    assert!(runtime.is_installed("1.0.0", &ctx).await.unwrap());
    assert!(
        runtime
            .get_executable_path_for_version("1.0.0", &ctx)
            .await
            .unwrap()
            .is_some()
    );

    // Tampered or missing Rez receipt must block cache reuse and exe resolution.
    std::fs::write(
        install_dir.join(REZ_ARTIFACT_RECEIPT_FILE),
        r#"{"schema_version":1,"sha256":"bad"}"#,
    )
    .unwrap();
    assert!(!runtime.is_installed("1.0.0", &ctx).await.unwrap());
    assert!(
        runtime
            .get_executable_path_for_version("1.0.0", &ctx)
            .await
            .unwrap()
            .is_none()
    );
    std::fs::remove_file(install_dir.join(REZ_ARTIFACT_RECEIPT_FILE)).unwrap();
    assert!(!runtime.is_installed("1.0.0", &ctx).await.unwrap());
}

#[tokio::test]
async fn test_direct_download_rejects_conflicting_layout_and_checksum_sha256() {
    let temp = tempfile::tempdir().unwrap();
    let http = Arc::new(CountingHttpClient {
        checksum_body: format!("{DIGEST_B}  tool-1.0.0.zip\n"),
        index_body: serde_json::json!({}),
        checksum_fetches: AtomicUsize::new(0),
        index_fetches: AtomicUsize::new(0),
    });
    let installer = Arc::new(StubInstaller::new(true));
    let ctx = RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(temp.path())),
        http,
        Arc::new(RealFileSystem::new()),
        installer.clone(),
    );
    let runtime = ManifestDrivenRuntime::new("tool", "tool", ProviderSource::BuiltIn)
        .with_download_descriptor_fn(Arc::new(|_, _| {
            Box::pin(async {
                Ok(Some(DownloadDescriptor {
                    url: "https://example.invalid/tool-1.0.0.zip".into(),
                    checksum_url: Some("https://example.invalid/tool-1.0.0.zip.sha256".into()),
                    index_url: None,
                }))
            })
        }))
        .with_install_layout(|_, _| {
            Box::pin(async {
                Ok(Some(serde_json::json!({
                    "type": "archive",
                    "sha256": DIGEST_A,
                    "executable_paths": [format!("bin/{}", exe_name())]
                })))
            })
        });

    let err = runtime.install("1.0.0", &ctx).await.unwrap_err();
    assert!(err.to_string().contains("does not match expected SHA-256"));
    assert_eq!(installer.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_portable_reinstall_preserves_rez_receipt_in_shared_store_dir() {
    let temp = tempfile::tempdir().unwrap();
    let http = Arc::new(CountingHttpClient {
        checksum_body: String::new(),
        index_body: serde_json::json!({}),
        checksum_fetches: AtomicUsize::new(0),
        index_fetches: AtomicUsize::new(0),
    });
    let ctx = RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(temp.path())),
        http,
        Arc::new(RealFileSystem::new()),
        Arc::new(StubInstaller::new(true)),
    );
    let runtime = ManifestDrivenRuntime::new("python", "python", ProviderSource::BuiltIn)
        .with_download_url(|_, _| {
            Box::pin(async {
                Ok(Some(
                    "https://example.invalid/python-3.7.9.tar.zst".to_string(),
                ))
            })
        })
        .with_install_layout(|_, _| {
            Box::pin(async {
                Ok(Some(serde_json::json!({
                    "type": "archive",
                    "sha256": DIGEST_A,
                    "executable_paths": [format!("bin/{}", exe_name())]
                })))
            })
        });

    let install_dir = ctx.paths.version_store_dir("python", "3.7.9");
    let rez_pkg = install_dir.join("python/3.7.9/package.py");
    std::fs::create_dir_all(rez_pkg.parent().unwrap()).unwrap();
    std::fs::write(&rez_pkg, b"python package").unwrap();
    let rez_receipt = serde_json::json!({
        "schema_version": 1,
        "sha256": DIGEST_B,
        "source": "https://example.invalid/python-3.7.9.rez.tar.zst",
        "checksum_url": "https://example.invalid/python-3.7.9.rez.tar.zst.sha256",
        "index_url": "https://example.invalid/index.json"
    })
    .to_string();
    std::fs::write(install_dir.join(REZ_ARTIFACT_RECEIPT_FILE), &rez_receipt).unwrap();

    let result = runtime.install("3.7.9", &ctx).await.unwrap();
    assert!(result.success);
    assert_eq!(
        std::fs::read_to_string(install_dir.join(REZ_ARTIFACT_RECEIPT_FILE)).unwrap(),
        rez_receipt
    );
    assert!(receipt_matches_contract(
        &std::fs::read_to_string(install_dir.join(ARTIFACT_RECEIPT_FILE)).unwrap(),
        Some(DIGEST_A),
        None,
        None,
    ));
}
