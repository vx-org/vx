//! Runtime-level contract tests for Rez bundle activation.

#![cfg(feature = "rez-bundles")]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use vx_runtime::{
    ExecutionContext, HttpClient, Installer, ManifestDrivenRuntime, ProviderSource,
    RealCommandExecutor, RealFileSystem, RealPathProvider, RezBundleRequest, Runtime,
    RuntimeContext,
};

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

struct NoopInstaller;

#[async_trait]
impl Installer for NoopInstaller {
    async fn extract(&self, _archive: &Path, _dest: &Path) -> Result<()> {
        bail!("installation is not used by this test")
    }

    async fn download_and_extract(&self, _url: &str, _dest: &Path) -> Result<()> {
        bail!("installation is not used by this test")
    }
}

fn runtime_context(base: &Path) -> RuntimeContext {
    RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(base)),
        Arc::new(NoopHttpClient),
        Arc::new(RealFileSystem::new()),
        Arc::new(NoopInstaller),
    )
}

#[test]
fn rez_bundle_preparation_resolves_the_program_and_inherits_the_parent_environment() {
    let fixture = BundleFixture::new();
    let package_root = fixture.write_package(
        "tool",
        "1.0.0",
        "def commands():\n    env.PATH.prepend(\"{root}/bin\")\n    env.VX_REZ_PACKAGE = \"enabled\"\n",
    );
    fixture.write_host_packages();
    let executable = write_test_executable(&package_root.join("bin"));
    let repository = fixture.repository().to_path_buf();

    let runtime = ManifestDrivenRuntime::new("tool", "test", ProviderSource::BuiltIn)
        .with_store_name("tool-rez")
        .with_rez_bundle(move |_version| {
            let repository = repository.clone();
            Box::pin(async move {
                Ok(Some(RezBundleRequest::new(
                    repository,
                    ["tool-1.0.0"],
                    host_platform(),
                    host_architecture(),
                    "vx-rez-runtime-test-tool",
                )))
            })
        });
    let context = ExecutionContext {
        working_dir: None,
        env: HashMap::from([("VX_REZ_PARENT".to_string(), "preserved".to_string())]),
        capture_output: false,
        timeout: None,
        executor: Arc::new(RealCommandExecutor),
    };

    let prepared = tokio_test::block_on(runtime.prepare_execution("1.0.0", &context))
        .expect("Rez bundle activation should succeed");

    assert!(prepared.proxy_ready);
    assert_same_path(
        prepared
            .executable_override
            .as_deref()
            .expect("Rez program should resolve"),
        &executable,
    );
    assert_eq!(
        prepared.env_vars.get("VX_REZ_PARENT").map(String::as_str),
        Some("preserved")
    );
    assert_eq!(
        prepared.env_vars.get("VX_REZ_PACKAGE").map(String::as_str),
        Some("enabled")
    );
    assert_eq!(runtime.store_name(), "tool-rez");
    assert!(runtime.is_version_installable("1.0.0"));
}

struct BundleFixture {
    _temporary: tempfile::TempDir,
    repository: PathBuf,
}

impl BundleFixture {
    fn new() -> Self {
        let temporary = tempfile::tempdir().expect("temporary directory should be created");
        let repository = temporary.path().join("bundle");
        fs::create_dir_all(&repository).expect("bundle directory should be created");
        Self {
            _temporary: temporary,
            repository,
        }
    }

    fn repository(&self) -> &Path {
        &self.repository
    }

    fn write_host_packages(&self) {
        self.write_package("platform", host_platform(), "");
        self.write_package("arch", host_architecture(), "");
    }

    fn write_package(&self, name: &str, version: &str, commands: &str) -> PathBuf {
        let package_root = self.repository.join(name).join(version);
        fs::create_dir_all(&package_root).expect("package root should be created");
        fs::write(
            package_root.join("package.py"),
            format!("name = \"{name}\"\nversion = \"{version}\"\n\n{commands}"),
        )
        .expect("package definition should be written");
        package_root
    }
}

fn host_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "osx",
        platform => platform,
    }
}

fn host_architecture() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm_64",
        architecture => architecture,
    }
}

#[cfg(windows)]
fn write_test_executable(directory: &Path) -> PathBuf {
    fs::create_dir_all(directory).expect("bin directory should be created");
    let executable = directory.join("vx-rez-runtime-test-tool.exe");
    fs::copy(
        std::env::current_exe().expect("test executable should be available"),
        &executable,
    )
    .expect("test executable should be copied");
    executable
}

#[cfg(unix)]
fn write_test_executable(directory: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;

    fs::create_dir_all(directory).expect("bin directory should be created");
    let executable = directory.join("vx-rez-runtime-test-tool");
    fs::write(&executable, "#!/bin/sh\nexit 0\n").expect("test executable should be written");
    let mut permissions = executable
        .metadata()
        .expect("test executable metadata should be readable")
        .permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&executable, permissions)
        .expect("test executable permissions should be set");
    executable
}

#[test]
fn missing_required_bundle_payload_skips_activation_and_uses_the_portable_runtime() {
    let fixture = BundleFixture::new();
    // No package.py is written: this is what a clean portable install of the
    // same version looks like in the shared store directory.
    let repository = fixture.repository().to_path_buf();
    let runtime = ManifestDrivenRuntime::new("tool", "test", ProviderSource::BuiltIn)
        .with_store_name("tool-rez")
        .with_rez_bundle(move |_version| {
            let repository = repository.clone();
            Box::pin(async move {
                Ok(Some(
                    RezBundleRequest::new(
                        repository,
                        ["tool-1.0.0"],
                        host_platform(),
                        host_architecture(),
                        "vx-rez-runtime-test-tool",
                    )
                    .with_required_package_path("tool/1.0.0/package.py")
                    .with_integrity_urls(
                        Some("https://assets.example.test/tool.sha256".to_string()),
                        Some("https://assets.example.test/index.json".to_string()),
                    ),
                ))
            })
        });
    let context = ExecutionContext {
        working_dir: None,
        env: HashMap::new(),
        capture_output: false,
        timeout: None,
        executor: Arc::new(RealCommandExecutor),
    };

    let prepared = tokio_test::block_on(runtime.prepare_execution("1.0.0", &context))
        .expect("a missing Rez payload must not abort ordinary startup");

    assert!(!prepared.proxy_ready);
    assert!(prepared.executable_override.is_none());
    assert!(prepared.env_vars.is_empty());
}

#[test]
fn test_rez_activation_gates_on_verified_rez_receipt() {
    let fixture = BundleFixture::new();
    let package_root = fixture.write_package(
        "tool",
        "1.0.0",
        "def commands():\n    env.PATH.prepend(\"{root}/bin\")\n",
    );
    fixture.write_host_packages();
    let executable = write_test_executable(&package_root.join("bin"));
    let repository = fixture.repository().to_path_buf();

    let runtime = ManifestDrivenRuntime::new("tool", "test", ProviderSource::BuiltIn)
        .with_store_name("tool-rez")
        .with_rez_bundle(move |_version| {
            let repository = repository.clone();
            Box::pin(async move {
                Ok(Some(
                    RezBundleRequest::new(
                        repository,
                        ["tool-1.0.0"],
                        host_platform(),
                        host_architecture(),
                        "vx-rez-runtime-test-tool",
                    )
                    .with_integrity_urls(
                        Some("https://assets.example.test/tool.sha256".to_string()),
                        Some("https://assets.example.test/index.json".to_string()),
                    ),
                ))
            })
        });
    let context = ExecutionContext {
        working_dir: None,
        env: HashMap::new(),
        capture_output: false,
        timeout: None,
        executor: Arc::new(RealCommandExecutor),
    };

    // Missing receipt must block activation.
    assert!(tokio_test::block_on(runtime.prepare_execution("1.0.0", &context)).is_err());

    // Tampered receipt must block activation.
    let receipt_path = fixture
        .repository()
        .join(vx_runtime::manifest_runtime::integrity::REZ_ARTIFACT_RECEIPT_FILE);
    fs::write(
        &receipt_path,
        r#"{"schema_version":1,"sha256":"0000000000000000000000000000000000000000000000000000000000000000","checksum_url":"https://assets.example.test/wrong.sha256","index_url":"https://assets.example.test/index.json"}"#,
    )
    .unwrap();
    assert!(tokio_test::block_on(runtime.prepare_execution("1.0.0", &context)).is_err());

    // Valid receipt unlocks activation.
    fs::write(
        &receipt_path,
        serde_json::json!({
            "schema_version": 1,
            "sha256": "a".repeat(64),
            "checksum_url": "https://assets.example.test/tool.sha256",
            "index_url": "https://assets.example.test/index.json"
        })
        .to_string(),
    )
    .unwrap();
    let prepared = tokio_test::block_on(runtime.prepare_execution("1.0.0", &context))
        .expect("verified Rez receipt allows activation");
    assert!(prepared.proxy_ready);
    assert_same_path(
        prepared.executable_override.as_deref().unwrap(),
        &executable,
    );
}

#[test]
fn installed_rez_bundle_skips_a_portable_only_store_directory() {
    // A project pin that resolved to a portable-only install shares its store
    // directory with a published bundle. Without the bundle payload on disk,
    // installed_rez_bundle() must not offer it for project activation.
    let temporary = tempfile::tempdir().expect("temporary directory should be created");
    let store = temporary
        .path()
        .join("store")
        .join("tool-rez")
        .join("1.0.0");
    fs::create_dir_all(&store).expect("store directory should be created");
    // No package.py is written: this is a clean portable install.

    let runtime = ManifestDrivenRuntime::new("tool", "test", ProviderSource::BuiltIn)
        .with_store_name("tool-rez")
        .with_rez_bundle(move |version| {
            Box::pin(async move {
                Ok(Some(
                    RezBundleRequest::new(
                        "bundle",
                        [format!("tool-{version}")],
                        host_platform(),
                        host_architecture(),
                        "vx-rez-runtime-test-tool",
                    )
                    .with_required_package_path("tool/1.0.0/package.py"),
                ))
            })
        });
    let context = runtime_context(temporary.path());

    let bundle = tokio_test::block_on(runtime.installed_rez_bundle("1.0.0", &context))
        .expect("a missing Rez payload must not be an error");
    assert!(
        bundle.is_none(),
        "a portable-only directory must be skipped"
    );
}

#[test]
fn installed_rez_bundle_returns_a_request_when_the_payload_exists() {
    let temporary = tempfile::tempdir().expect("temporary directory should be created");
    let store = temporary
        .path()
        .join("store")
        .join("tool-rez")
        .join("1.0.0");
    let repository = store.join("bundle");
    let package = repository.join("tool").join("1.0.0").join("package.py");
    fs::create_dir_all(package.parent().expect("package parent should exist"))
        .expect("package directory should be created");
    fs::write(&package, "name = \"tool\"\nversion = \"1.0.0\"\n")
        .expect("package definition should be written");

    let runtime = ManifestDrivenRuntime::new("tool", "test", ProviderSource::BuiltIn)
        .with_store_name("tool-rez")
        .with_rez_bundle(move |version| {
            Box::pin(async move {
                Ok(Some(
                    RezBundleRequest::new(
                        "bundle",
                        [format!("tool-{version}")],
                        host_platform(),
                        host_architecture(),
                        "vx-rez-runtime-test-tool",
                    )
                    .with_required_package_path("tool/1.0.0/package.py"),
                ))
            })
        });
    let context = runtime_context(temporary.path());

    let bundle = tokio_test::block_on(runtime.installed_rez_bundle("1.0.0", &context))
        .expect("an installed Rez bundle should resolve");
    let bundle = bundle.expect("a bundle with its payload present must be returned");
    assert_eq!(bundle.repository, repository);
    assert_eq!(
        bundle.required_package_path.as_deref(),
        Some(Path::new("tool/1.0.0/package.py"))
    );
}

#[cfg(windows)]
fn assert_same_path(actual: &Path, expected: &Path) {
    assert!(
        actual
            .canonicalize()
            .expect("actual path should canonicalize")
            .to_string_lossy()
            .eq_ignore_ascii_case(
                &expected
                    .canonicalize()
                    .expect("expected path should canonicalize")
                    .to_string_lossy()
            )
    );
}

#[cfg(unix)]
fn assert_same_path(actual: &Path, expected: &Path) {
    assert_eq!(actual, expected);
}

#[test]
fn project_bundles_share_one_resolve_and_explicit_parent_environment() {
    let a = BundleFixture::new();
    let b = BundleFixture::new();
    a.write_host_packages();
    b.write_host_packages();
    a.write_package(
        "first",
        "1",
        "def commands():\n    env.FIRST = \"active\"\n",
    );
    b.write_package(
        "second",
        "2",
        "def commands():\n    env.SECOND = \"active\"\n",
    );
    let bundles = [
        RezBundleRequest::new(
            a.repository(),
            ["first-1"],
            host_platform(),
            host_architecture(),
            "first",
        ),
        RezBundleRequest::new(
            b.repository(),
            ["second-2"],
            host_platform(),
            host_architecture(),
            "second",
        ),
    ];
    let parent = HashMap::from([("PROJECT_VALUE".to_owned(), "kept".to_owned())]);
    let env = tokio_test::block_on(vx_runtime::manifest_runtime::activate_rez_bundles(
        &bundles, parent,
    ))
    .expect("both package definitions resolve together");
    assert_eq!(env["PROJECT_VALUE"], "kept");
    assert_eq!(env["FIRST"], "active");
    assert_eq!(env["SECOND"], "active");
    assert!(env["REZ_USED_RESOLVE"].contains("first-1"));
    assert!(env["REZ_USED_RESOLVE"].contains("second-2"));
}

#[test]
fn project_activation_propagates_missing_requirements() {
    let fixture = BundleFixture::new();
    fixture.write_host_packages();
    let bundle = RezBundleRequest::new(
        fixture.repository(),
        ["absent-1"],
        host_platform(),
        host_architecture(),
        "absent",
    );
    let result = tokio_test::block_on(vx_runtime::manifest_runtime::activate_rez_bundles(
        &[bundle],
        HashMap::new(),
    ));
    assert!(result.is_err());
}
