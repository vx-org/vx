//! Installing a portable payload must not destroy an existing Rez bundle in
//! the same store directory (Python 3.7.9 shares one directory between the
//! pinned portable build and its published Rez package).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, bail};
use async_trait::async_trait;
use vx_runtime::{
    FileSystem, HttpClient, Installer, ManifestDrivenRuntime, ProviderSource, RealFileSystem,
    RealPathProvider, Runtime, RuntimeContext,
};

const VERSION: &str = "3.7.9";

struct NoopHttpClient;

#[async_trait]
impl HttpClient for NoopHttpClient {
    async fn get(&self, _url: &str) -> Result<String> {
        bail!("HTTP is not used by this test")
    }

    async fn get_json_value(&self, _url: &str) -> Result<serde_json::Value> {
        bail!("HTTP is not used by this test")
    }

    async fn download(&self, _url: &str, _dest: &Path) -> Result<()> {
        bail!("HTTP is not used by this test")
    }

    async fn download_with_progress(
        &self,
        _url: &str,
        _dest: &Path,
        _on_progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> Result<()> {
        bail!("HTTP is not used by this test")
    }
}

struct PortableInstaller;

#[async_trait]
impl Installer for PortableInstaller {
    async fn extract(&self, _archive: &Path, _dest: &Path) -> Result<()> {
        bail!("only layout downloads are used")
    }

    async fn download_and_extract(&self, _url: &str, _dest: &Path) -> Result<()> {
        bail!("the integrity contract must be retained")
    }

    async fn download_with_layout(
        &self,
        _url: &str,
        dest: &Path,
        _metadata: &HashMap<String, String>,
    ) -> Result<()> {
        // Stand in for extracting the portable archive into the store.
        std::fs::create_dir_all(dest.join("bin"))?;
        std::fs::write(
            dest.join("bin").join(portable_executable()),
            b"portable python",
        )?;
        Ok(())
    }
}

fn portable_executable() -> &'static str {
    if cfg!(windows) {
        "python.exe"
    } else {
        "python3"
    }
}

fn layout() -> serde_json::Value {
    serde_json::json!({
        "type": "archive",
        "strip_prefix": "python/install",
        "executable_paths": [format!("bin/{}", portable_executable())],
    })
}

#[tokio::test]
async fn portable_reinstall_keeps_existing_rez_bundle_packages() -> Result<()> {
    let temp = tempfile::tempdir().unwrap();
    let ctx = RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(temp.path())),
        Arc::new(NoopHttpClient),
        Arc::new(RealFileSystem::new()),
        Arc::new(PortableInstaller),
    );
    let runtime = ManifestDrivenRuntime::new("python", "python", ProviderSource::BuiltIn)
        .with_download_url(|_, _| {
            Box::pin(async {
                Ok(Some(
                    "https://example.invalid/python-3.7.9.tar.zst".to_string(),
                ))
            })
        })
        .with_install_layout(|_| Box::pin(async { Ok(Some(layout())) }));

    let install_path = ctx.paths.version_store_dir("python", VERSION);
    std::fs::create_dir_all(install_path.join("python/3.7.9"))?;
    std::fs::create_dir_all(install_path.join("platform/windows"))?;
    std::fs::create_dir_all(install_path.join("arch/x86_64"))?;
    std::fs::write(
        install_path.join("python/3.7.9/package.py"),
        b"python package",
    )?;
    std::fs::write(
        install_path.join("platform/windows/package.py"),
        b"platform package",
    )?;
    std::fs::write(install_path.join("arch/x86_64/package.py"), b"arch package")?;

    let result = runtime
        .install(VERSION, &ctx)
        .await
        .expect("install succeeds");
    assert!(result.success);

    assert_eq!(
        std::fs::read_to_string(install_path.join("python/3.7.9/package.py")).unwrap(),
        "python package"
    );
    assert_eq!(
        std::fs::read_to_string(install_path.join("platform/windows/package.py")).unwrap(),
        "platform package"
    );
    assert_eq!(
        std::fs::read_to_string(install_path.join("arch/x86_64/package.py")).unwrap(),
        "arch package"
    );
    assert!(
        install_path
            .join("bin")
            .join(portable_executable())
            .is_file()
    );
    Ok(())
}

/// File system decorator that injects a copy failure to simulate a full
/// temporary volume while staging a Rez payload backup.
struct FailingCopyFileSystem {
    inner: RealFileSystem,
    fail_copy: AtomicBool,
}

impl FailingCopyFileSystem {
    fn new() -> Self {
        Self {
            inner: RealFileSystem::new(),
            fail_copy: AtomicBool::new(false),
        }
    }
}

impl FileSystem for FailingCopyFileSystem {
    fn exists(&self, path: &Path) -> bool {
        self.inner.exists(path)
    }

    fn is_dir(&self, path: &Path) -> bool {
        self.inner.is_dir(path)
    }

    fn is_file(&self, path: &Path) -> bool {
        self.inner.is_file(path)
    }

    fn create_dir_all(&self, path: &Path) -> Result<()> {
        self.inner.create_dir_all(path)
    }

    fn remove_dir_all(&self, path: &Path) -> Result<()> {
        self.inner.remove_dir_all(path)
    }

    fn remove_file(&self, path: &Path) -> Result<()> {
        self.inner.remove_file(path)
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<std::path::PathBuf>> {
        self.inner.read_dir(path)
    }

    fn read_to_string(&self, path: &Path) -> Result<String> {
        self.inner.read_to_string(path)
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>> {
        self.inner.read(path)
    }

    fn write(&self, path: &Path, content: &str) -> Result<()> {
        self.inner.write(path, content)
    }

    fn write_bytes(&self, path: &Path, content: &[u8]) -> Result<()> {
        self.inner.write_bytes(path, content)
    }

    fn copy(&self, from: &Path, to: &Path) -> Result<()> {
        if self.fail_copy.load(Ordering::SeqCst) {
            bail!("simulated temporary volume full");
        }
        self.inner.copy(from, to)
    }

    fn hard_link(&self, src: &Path, dst: &Path) -> Result<()> {
        self.inner.hard_link(src, dst)
    }

    fn symlink(&self, src: &Path, dst: &Path) -> Result<()> {
        self.inner.symlink(src, dst)
    }

    #[cfg(unix)]
    fn set_permissions(&self, path: &Path, mode: u32) -> Result<()> {
        self.inner.set_permissions(path, mode)
    }
}

#[tokio::test]
async fn staging_copy_failure_aborts_reinstall_and_keeps_existing_rez_bundle() -> Result<()> {
    let temp = tempfile::tempdir().unwrap();
    let fs = Arc::new(FailingCopyFileSystem::new());
    let ctx = RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(temp.path())),
        Arc::new(NoopHttpClient),
        fs.clone(),
        Arc::new(PortableInstaller),
    );
    let runtime = ManifestDrivenRuntime::new("python", "python", ProviderSource::BuiltIn)
        .with_download_url(|_, _| {
            Box::pin(async {
                Ok(Some(
                    "https://example.invalid/python-3.7.9.tar.zst".to_string(),
                ))
            })
        })
        .with_install_layout(|_| Box::pin(async { Ok(Some(layout())) }));

    let install_path = ctx.paths.version_store_dir("python", VERSION);
    let rez_package = install_path.join("python/3.7.9/package.py");
    std::fs::create_dir_all(rez_package.parent().unwrap())?;
    std::fs::write(&rez_package, b"python package")?;

    // Simulate a staging copy failure before the original store is removed.
    fs.fail_copy.store(true, Ordering::SeqCst);
    let error = runtime
        .install(VERSION, &ctx)
        .await
        .expect_err("reinstall aborts when Rez payload staging fails");
    assert!(
        format!("{error:#}").contains("preserve existing Rez payloads"),
        "unexpected error: {error:#}"
    );

    // The original Rez package must stay intact; the portable payload must not
    // have been installed into the now-deleted directory.
    assert_eq!(
        std::fs::read_to_string(&rez_package).unwrap(),
        "python package"
    );
    assert!(
        !install_path
            .join("bin")
            .join(portable_executable())
            .is_file()
    );
    Ok(())
}
