//! Runtime trait tests

use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::{Result, bail};
use async_trait::async_trait;
use rstest::rstest;
use tempfile::TempDir;
use vx_runtime::{
    Arch, Ecosystem, HttpClient, Installer, Libc, ManifestDrivenRuntime, Os, Platform,
    ProviderSource, RealFileSystem, RealPathProvider, Runtime, RuntimeContext, VersionInfo,
};

#[derive(Debug)]
struct NoopHttpClient;

#[async_trait]
impl HttpClient for NoopHttpClient {
    async fn get(&self, _url: &str) -> Result<String> {
        bail!("not used in runtime_tests")
    }

    async fn get_json_value(&self, _url: &str) -> Result<serde_json::Value> {
        bail!("not used in runtime_tests")
    }

    async fn download(&self, _url: &str, _dest: &Path) -> Result<()> {
        bail!("not used in runtime_tests")
    }

    async fn download_with_progress(
        &self,
        _url: &str,
        _dest: &Path,
        _on_progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> Result<()> {
        bail!("not used in runtime_tests")
    }
}

#[derive(Debug)]
struct NoopInstaller;

#[async_trait]
impl Installer for NoopInstaller {
    async fn extract(&self, _archive: &Path, _dest: &Path) -> Result<()> {
        bail!("not used in runtime_tests")
    }

    async fn download_and_extract(&self, _url: &str, _dest: &Path) -> Result<()> {
        bail!("not used in runtime_tests")
    }
}

#[derive(Debug)]
struct RepairingInstaller {
    called: Arc<AtomicBool>,
}

#[async_trait]
impl Installer for RepairingInstaller {
    async fn extract(&self, _archive: &Path, _dest: &Path) -> Result<()> {
        bail!("not used in runtime_tests")
    }

    async fn download_and_extract(&self, _url: &str, dest: &Path) -> Result<()> {
        self.called.store(true, Ordering::SeqCst);
        std::fs::create_dir_all(dest.join("bin"))?;
        std::fs::create_dir_all(dest.join("usr/bin"))?;
        std::fs::write(dest.join("bin/tool.exe"), b"")?;
        std::fs::write(dest.join("usr/bin/bash.exe"), b"")?;
        Ok(())
    }
}

fn test_context() -> (TempDir, RuntimeContext) {
    let temp_dir = tempfile::tempdir().expect("temp dir should be created");
    let ctx = RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(temp_dir.path())),
        Arc::new(NoopHttpClient),
        Arc::new(RealFileSystem::new()),
        Arc::new(NoopInstaller),
    );

    (temp_dir, ctx)
}

#[tokio::test]
async fn manifest_runtime_reports_provider_declared_system_installation() {
    let (temp_dir, ctx) = test_context();
    let executable = temp_dir.path().join("cl.exe");
    std::fs::write(&executable, b"").expect("mock compiler should be created");
    let runtime = ManifestDrivenRuntime::new("msvc", "cl", ProviderSource::BuiltIn)
        .with_system_paths(vec![executable.to_string_lossy().to_string()]);

    assert_eq!(
        runtime
            .installed_versions(&ctx)
            .await
            .expect("system path detection should succeed"),
        vec!["system"]
    );
}

#[tokio::test]
async fn manifest_runtime_repairs_incomplete_managed_installation() {
    let temp_dir = tempfile::tempdir().expect("temp dir should be created");
    let called = Arc::new(AtomicBool::new(false));
    let ctx = RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(temp_dir.path())),
        Arc::new(NoopHttpClient),
        Arc::new(RealFileSystem::new()),
        Arc::new(RepairingInstaller {
            called: Arc::clone(&called),
        }),
    );
    let runtime = ManifestDrivenRuntime::new("tool", "tool", ProviderSource::BuiltIn)
        .with_download_url(|_, _| {
            Box::pin(async { Ok(Some("https://example.invalid/tool.zip".to_string())) })
        })
        .with_install_layout(|_, _| {
            Box::pin(async {
                Ok(Some(serde_json::json!({
                    "executable_paths": ["bin/tool.exe"],
                    "required_paths": ["usr/bin/bash.exe"]
                })))
            })
        });
    let install_dir = ctx.paths.version_store_dir("tool", "1.0.0");
    std::fs::create_dir_all(install_dir.join("cmd")).unwrap();
    std::fs::create_dir_all(install_dir.join("bin")).unwrap();
    std::fs::write(install_dir.join("cmd/tool.exe"), b"").unwrap();
    std::fs::write(install_dir.join("bin/tool.exe"), b"").unwrap();

    assert!(!runtime.is_installed("1.0.0", &ctx).await.unwrap());
    runtime.install("1.0.0", &ctx).await.unwrap();

    assert!(called.load(Ordering::SeqCst));
    assert!(install_dir.join("bin/tool.exe").is_file());
    assert!(!install_dir.join("cmd/tool.exe").exists());
    assert!(runtime.is_installed("1.0.0", &ctx).await.unwrap());
}

/// Test runtime implementation
struct TestRuntime {
    name: &'static str,
    ecosystem: Ecosystem,
    aliases: &'static [&'static str],
}

impl TestRuntime {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            ecosystem: Ecosystem::Unknown,
            aliases: &[],
        }
    }

    fn with_ecosystem(mut self, ecosystem: Ecosystem) -> Self {
        self.ecosystem = ecosystem;
        self
    }

    fn with_aliases(mut self, aliases: &'static [&'static str]) -> Self {
        self.aliases = aliases;
        self
    }
}

#[async_trait]
impl Runtime for TestRuntime {
    fn name(&self) -> &str {
        self.name
    }

    fn ecosystem(&self) -> Ecosystem {
        self.ecosystem
    }

    fn aliases(&self) -> Vec<&str> {
        self.aliases.to_vec()
    }

    async fn fetch_versions(&self, _ctx: &RuntimeContext) -> anyhow::Result<Vec<VersionInfo>> {
        Ok(vec![VersionInfo::new("2.0.0"), VersionInfo::new("1.0.0")])
    }
}

#[test]
fn test_runtime_name() {
    let runtime = TestRuntime::new("test-runtime");
    assert_eq!(runtime.name(), "test-runtime");
}

#[test]
fn test_runtime_ecosystem() {
    let runtime = TestRuntime::new("node").with_ecosystem(Ecosystem::NodeJs);
    assert_eq!(runtime.ecosystem(), Ecosystem::NodeJs);
}

#[test]
fn test_runtime_aliases() {
    let runtime = TestRuntime::new("node").with_aliases(&["nodejs"]);
    assert_eq!(runtime.aliases(), vec!["nodejs"]);
}

#[tokio::test]
async fn test_fetch_versions() {
    let (_temp_dir, ctx) = test_context();
    let runtime = TestRuntime::new("test");

    let versions = runtime.fetch_versions(&ctx).await.unwrap();

    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].version, "2.0.0");
    assert_eq!(versions[1].version, "1.0.0");
}

#[tokio::test]
async fn test_is_installed_false() {
    let (_temp_dir, ctx) = test_context();
    let runtime = TestRuntime::new("test");

    let installed = runtime.is_installed("1.0.0", &ctx).await.unwrap();
    assert!(!installed);
}

#[tokio::test]
async fn test_installed_versions_empty() {
    let (_temp_dir, ctx) = test_context();
    let runtime = TestRuntime::new("test");

    let versions = runtime.installed_versions(&ctx).await.unwrap();
    assert!(versions.is_empty());
}

#[test]
fn test_platform_current() {
    let platform = Platform::current();

    // Should detect something
    assert!(!platform.as_str().is_empty());
}

#[test]
fn test_linux_lock_key_includes_libc() {
    let gnu = Platform::with_libc(Os::Linux, Arch::X86_64, Libc::Gnu);
    let musl = Platform::with_libc(Os::Linux, Arch::X86_64, Libc::Musl);
    let win = Platform::new(Os::Windows, Arch::X86_64);

    assert_eq!(gnu.lock_key(), "linux-x64-gnu");
    assert_eq!(musl.lock_key(), "linux-x64-musl");
    assert_eq!(win.lock_key(), "windows-x64");
}

#[rstest]
#[case(Arch::PowerPC64, Libc::Musl, "powerpc64-unknown-linux-musl")]
#[case(Arch::PowerPC64LE, Libc::Musl, "powerpc64le-unknown-linux-musl")]
#[case(Arch::S390x, Libc::Musl, "s390x-unknown-linux-musl")]
#[case(Arch::Riscv64, Libc::Musl, "riscv64gc-unknown-linux-musl")]
#[case(Arch::PowerPC64, Libc::Gnu, "powerpc64-unknown-linux-gnu")]
#[case(Arch::PowerPC64LE, Libc::Gnu, "powerpc64le-unknown-linux-gnu")]
#[case(Arch::S390x, Libc::Gnu, "s390x-unknown-linux-gnu")]
#[case(Arch::Riscv64, Libc::Gnu, "riscv64gc-unknown-linux-gnu")]
fn test_linux_secondary_arch_target_triples_preserve_arch_and_libc(
    #[case] arch: Arch,
    #[case] libc: Libc,
    #[case] expected: &str,
) {
    let platform = Platform::with_libc(Os::Linux, arch, libc);
    assert_eq!(platform.rust_target_triple(), expected);
}

#[rstest]
#[case(Some("musl"), false, None, false, true, Libc::Musl)]
#[case(Some("gnu"), true, Some("ID=alpine"), true, false, Libc::Gnu)]
#[case(Some(" GNU "), true, Some("ID=alpine"), true, false, Libc::Gnu)]
#[case(None, false, Some("ID=alpine"), true, false, Libc::Gnu)]
#[case(
    None,
    true,
    Some("ID=alpine\nNAME=\"Alpine Linux\""),
    true,
    true,
    Libc::Musl
)]
#[case(None, true, Some("ID=ubuntu"), true, true, Libc::Gnu)]
#[case(None, true, Some("ID=debian"), true, false, Libc::Musl)]
#[case(None, true, Some("ID=ubuntu"), false, true, Libc::Gnu)]
#[case(None, true, None, false, false, Libc::Gnu)]
fn test_libc_detect_from_signals(
    #[case] vx_libc: Option<&str>,
    #[case] is_linux: bool,
    #[case] os_release: Option<&str>,
    #[case] has_musl_loader: bool,
    #[case] has_glibc_loader: bool,
    #[case] expected: Libc,
) {
    assert_eq!(
        Libc::detect_from(
            vx_libc,
            is_linux,
            os_release,
            has_musl_loader,
            has_glibc_loader
        ),
        expected
    );
}

#[test]
fn test_ecosystem_contains() {
    assert!(Ecosystem::NodeJs.contains("node"));
    assert!(Ecosystem::NodeJs.contains("npm"));
    assert!(Ecosystem::NodeJs.contains("npx"));
    assert!(!Ecosystem::NodeJs.contains("go"));

    assert!(Ecosystem::Python.contains("uv"));
    assert!(Ecosystem::Python.contains("pip"));
    assert!(!Ecosystem::Python.contains("node"));

    assert!(Ecosystem::Go.contains("go"));
    assert!(Ecosystem::Go.contains("gofmt"));
    assert!(!Ecosystem::Go.contains("node"));
}

#[test]
fn test_ecosystem_primary_runtime() {
    assert_eq!(Ecosystem::NodeJs.primary_runtime(), Some("node"));
    assert_eq!(Ecosystem::Python.primary_runtime(), Some("uv"));
    assert_eq!(Ecosystem::Go.primary_runtime(), Some("go"));
    assert_eq!(Ecosystem::Unknown.primary_runtime(), None);
}

// ============================================================================
// Platform helper method tests
// ============================================================================

/// Test executable_with_extensions for Windows
#[rstest]
#[case(Os::Windows, "npm", &[".cmd", ".exe"], "npm.cmd")]
#[case(Os::Windows, "node", &[".exe"], "node.exe")]
#[case(Os::Windows, "cargo", &[".exe"], "cargo.exe")]
#[case(Os::Linux, "npm", &[".cmd", ".exe"], "npm")]
#[case(Os::MacOS, "npm", &[".cmd", ".exe"], "npm")]
fn test_executable_with_extensions(
    #[case] os: Os,
    #[case] base: &str,
    #[case] extensions: &[&str],
    #[case] expected: &str,
) {
    let platform = Platform::new(os, Arch::X86_64);
    let result = platform.executable_with_extensions(base, extensions);
    assert_eq!(result, expected);
}

/// Test all_executable_names for Windows
#[rstest]
#[case(Os::Windows, "npm", &[".cmd", ".exe"], vec!["npm.cmd", "npm.exe", "npm"])]
#[case(Os::Windows, "node", &[".exe"], vec!["node.exe", "node"])]
#[case(Os::Linux, "npm", &[".cmd", ".exe"], vec!["npm"])]
#[case(Os::MacOS, "node", &[".exe"], vec!["node"])]
fn test_all_executable_names(
    #[case] os: Os,
    #[case] base: &str,
    #[case] extensions: &[&str],
    #[case] expected: Vec<&str>,
) {
    let platform = Platform::new(os, Arch::X86_64);
    let result = platform.all_executable_names(base, extensions);
    assert_eq!(result, expected);
}

/// Test exe_name (legacy method)
#[rstest]
#[case(Os::Windows, "cargo", "cargo.exe")]
#[case(Os::Linux, "cargo", "cargo")]
#[case(Os::MacOS, "cargo", "cargo")]
fn test_exe_name(#[case] os: Os, #[case] base: &str, #[case] expected: &str) {
    let platform = Platform::new(os, Arch::X86_64);
    let result = platform.exe_name(base);
    assert_eq!(result, expected);
}

/// Test is_windows, is_linux, is_macos
#[test]
fn test_platform_os_checks() {
    let windows = Platform::new(Os::Windows, Arch::X86_64);
    assert!(windows.is_windows());
    assert!(!windows.is_linux());
    assert!(!windows.is_macos());

    let linux = Platform::new(Os::Linux, Arch::X86_64);
    assert!(!linux.is_windows());
    assert!(linux.is_linux());
    assert!(!linux.is_macos());

    let macos = Platform::new(Os::MacOS, Arch::Aarch64);
    assert!(!macos.is_windows());
    assert!(!macos.is_linux());
    assert!(macos.is_macos());
}

/// `download_url_fn` must receive the requested target platform so
/// Starlark-backed providers can compute per-platform URLs
/// (e.g. for `vx lock` `platform_urls`).
#[tokio::test]
async fn test_download_url_fn_receives_requested_platform() {
    let runtime = ManifestDrivenRuntime::new("test-tool", "test-tool", ProviderSource::BuiltIn)
        .with_download_url(|version: String, platform: Platform| {
            Box::pin(async move { Ok(Some(format!("{version}-{}", platform.as_str()))) })
        });

    let url = runtime
        .download_url("1.2.3", &Platform::new(Os::Linux, Arch::Aarch64))
        .await
        .expect("download_url should resolve");
    assert_eq!(url.as_deref(), Some("1.2.3-linux-arm64"));

    let url = runtime
        .download_url("1.2.3", &Platform::new(Os::Windows, Arch::X86_64))
        .await
        .expect("download_url should resolve");
    assert_eq!(url.as_deref(), Some("1.2.3-windows-x64"));
}
