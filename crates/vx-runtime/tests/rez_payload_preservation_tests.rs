//! Installing a portable payload must not destroy an existing Rez bundle in
//! the same store directory (Python 3.7.9 shares one directory between the
//! pinned portable build and its published Rez package).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use vx_runtime::{
    HttpClient, Installer, ManifestDrivenRuntime, ProviderSource, RealFileSystem, RealPathProvider,
    Runtime, RuntimeContext,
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
