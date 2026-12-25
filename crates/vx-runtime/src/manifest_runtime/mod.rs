//! Manifest-Driven Runtime implementation.
//!
//! This module provides a [`ManifestDrivenRuntime`] that is driven entirely by
//! `provider.star` configuration. It is designed for system tools that don't
//! require strict version management (git, cmake, curl, etc.) as well as for
//! Starlark-driven providers that inject `fetch_versions`, `download_url`, and
//! `install_layout` closures.
//!
//! # Sub-modules
//!
//! - [`types`] — All data types (`InstallStrategy`, `DetectionConfig`, …)
//! - [`detection`] — Version detection and executable search
//! - [`shell`] — Shell path resolution (RFC 0038)
//! - [`install`] — `install()` strategy dispatch

pub mod detection;
pub mod install;
pub mod integrity;
pub mod rez_source;
pub mod shell;
pub mod types;

pub use rez_source::{RezSourceInfo, SourceAuthRule};
pub use types::{
    DetectionConfig, InstallStrategy, ProvidedTool, ProviderSource, ScriptType, ShellDefinition,
    SystemDepType, SystemDependency, SystemDepsConfig,
};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(any(windows, feature = "rez-bundles"))]
use anyhow::Context;
use anyhow::Result;
use async_trait::async_trait;
use tracing::{debug, warn};

/// On Windows, if `path` has no known executable extension, check for `.cmd` /
/// `.exe` / `.bat` variants in the same directory and return the first one that
/// exists.  This prevents accidentally executing a bare Unix shell script
/// (e.g., `npm` instead of `npm.cmd`) which causes OS error 193.
///
/// Returns the original path unchanged on non-Windows platforms or when the
/// path already has a recognized extension.
#[cfg(windows)]
fn prefer_windows_executable(path: std::path::PathBuf) -> std::path::PathBuf {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    if matches!(ext.as_str(), "exe" | "cmd" | "bat" | "com" | "ps1") {
        return path;
    }

    // Try Windows-native extensions in priority order
    for try_ext in &["cmd", "exe", "bat"] {
        let variant = path.with_extension(try_ext);
        if variant.is_file() {
            debug!(
                "prefer_windows_executable: {} → {} (prefer .{} over bare script)",
                path.display(),
                variant.display(),
                try_ext
            );
            return variant;
        }
    }

    path
}

/// Identity passthrough on non-Windows platforms.
#[cfg(not(windows))]
#[allow(dead_code)]
fn prefer_windows_executable(path: std::path::PathBuf) -> std::path::PathBuf {
    path
}

/// Search a list of glob patterns and return the first matching **file** path.
///
/// Used to locate system-installed tools (e.g. MSVC `cl.exe`) that are not
/// on the system PATH but reside in well-known directories.
///
/// Only returns paths that are regular files (not directories). This prevents
/// mistakenly treating a directory such as `C:/Program Files/7-Zip` as an
/// executable when the glob pattern matches the directory itself.
pub fn find_first_glob_match(patterns: &[String]) -> Option<PathBuf> {
    for pattern in patterns {
        if let Ok(mut paths) = glob::glob(pattern)
            && let Some(Ok(path)) = paths.next()
            && path.is_file()
        {
            return Some(path);
        }
    }
    None
}

pub(crate) fn rez_receipt_matches(
    install_path: &Path,
    checksum_url: Option<&str>,
    index_url: Option<&str>,
    ctx: &RuntimeContext,
) -> bool {
    if checksum_url.is_none() && index_url.is_none() {
        return true;
    }
    let Ok(receipt) = ctx
        .fs
        .read_to_string(&install_path.join(integrity::REZ_ARTIFACT_RECEIPT_FILE))
    else {
        return false;
    };
    integrity::receipt_matches_contract(&receipt, None, checksum_url, index_url)
}

#[cfg(windows)]
fn msvc_toolset_dir(cl_path: &Path) -> Option<&Path> {
    cl_path.ancestors().nth(4)
}

#[cfg(windows)]
fn has_spectre_libs(cl_path: &Path) -> bool {
    let Some(toolset_dir) = msvc_toolset_dir(cl_path) else {
        return false;
    };
    let Some(arch) = cl_path.parent().and_then(Path::file_name) else {
        return false;
    };
    toolset_dir.join("lib").join("spectre").join(arch).is_dir()
}

#[cfg(windows)]
fn find_msvc_cl(patterns: &[String], require_spectre: bool) -> Option<PathBuf> {
    // Prefer a toolchain that ships Spectre-mitigated libraries so that build
    // scripts (e.g. `msvc_spectre_libs`) which resolve `cl.exe` through
    // `cc::windows_registry` pick a toolchain whose `lib\spectre\<arch>`
    // directory exists. When no toolchain has Spectre libs, fall back to the
    // first available `cl.exe` (unless Spectre is explicitly required).
    let mut fallback = None;
    for pattern in patterns {
        let Ok(paths) = glob::glob(pattern) else {
            continue;
        };
        for path in paths.filter_map(Result::ok) {
            if !path.is_file() {
                continue;
            }
            if has_spectre_libs(&path) {
                return Some(path);
            }
            if fallback.is_none() {
                fallback = Some(path);
            }
        }
    }
    if require_spectre { None } else { fallback }
}

#[cfg(windows)]
fn read_msvc_environment(cl_path: &Path) -> Result<HashMap<String, String>> {
    let toolset_dir = msvc_toolset_dir(cl_path)
        .with_context(|| format!("unexpected MSVC compiler path: {}", cl_path.display()))?;
    let vc_dir = toolset_dir
        .ancestors()
        .nth(3)
        .with_context(|| format!("cannot locate VC root from {}", cl_path.display()))?;
    let arch = cl_path
        .parent()
        .and_then(Path::file_name)
        .with_context(|| {
            format!(
                "cannot determine MSVC architecture from {}",
                cl_path.display()
            )
        })?;
    let sdk_root = [
        Path::new(r"C:\Program Files (x86)\Windows Kits\10"),
        Path::new(r"C:\Program Files\Windows Kits\10"),
    ]
    .into_iter()
    .find(|root| root.join("Include").is_dir())
    .context("Windows 10 SDK was not found")?;
    let mut sdk_versions = std::fs::read_dir(sdk_root.join("Include"))?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().join("ucrt").is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect::<Vec<_>>();
    sdk_versions.sort();
    let sdk_version = sdk_versions
        .last()
        .context("Windows 10 SDK has no usable version")?;
    let sdk_include = sdk_root.join("Include").join(sdk_version);
    let sdk_lib = sdk_root.join("Lib").join(sdk_version);
    let sdk_bin = sdk_root.join("bin").join(sdk_version).join(arch);

    let join = |paths: Vec<PathBuf>| -> Result<String> {
        Ok(std::env::join_paths(paths)?.to_string_lossy().into_owned())
    };
    let mut path = vec![
        cl_path
            .parent()
            .expect("compiler has a parent")
            .to_path_buf(),
        sdk_bin,
    ];
    path.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));

    Ok(HashMap::from([
        ("PATH".to_string(), join(path)?),
        (
            "INCLUDE".to_string(),
            join(
                [
                    toolset_dir.join("include"),
                    sdk_include.join("ucrt"),
                    sdk_include.join("shared"),
                    sdk_include.join("um"),
                    sdk_include.join("winrt"),
                    sdk_include.join("cppwinrt"),
                ]
                .into_iter()
                .filter(|path| path.is_dir())
                .collect(),
            )?,
        ),
        (
            "LIB".to_string(),
            join(vec![
                toolset_dir.join("lib").join(arch),
                sdk_lib.join("ucrt").join(arch),
                sdk_lib.join("um").join(arch),
            ])?,
        ),
        (
            "VCINSTALLDIR".to_string(),
            vc_dir.to_string_lossy().into_owned(),
        ),
        (
            "VCToolsInstallDir".to_string(),
            toolset_dir.to_string_lossy().into_owned(),
        ),
        (
            "VCToolsVersion".to_string(),
            toolset_dir
                .file_name()
                .expect("toolset has a version")
                .to_string_lossy()
                .into_owned(),
        ),
        (
            "VSINSTALLDIR".to_string(),
            vc_dir
                .parent()
                .expect("VC root has a parent")
                .to_string_lossy()
                .into_owned(),
        ),
        (
            "WindowsSdkDir".to_string(),
            sdk_root.to_string_lossy().into_owned(),
        ),
        ("WindowsSDKVersion".to_string(), format!("{sdk_version}\\")),
    ]))
}

use crate::runtime::install_impl::InstallLock;
use crate::{Ecosystem, InstallResult, Platform, Runtime, RuntimeContext, VersionInfo};
use vx_runtime_core::{MirrorConfig, NormalizeConfig};

/// Type alias for an async `fetch_versions` function injected from Starlark providers.
///
/// Allows `ManifestDrivenRuntime` to delegate `fetch_versions` to a Starlark-driven
/// implementation without creating a circular dependency between `vx-runtime` and
/// `vx-starlark`.
pub type FetchVersionsFn = Arc<
    dyn Fn()
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<VersionInfo>>> + Send>>
        + Send
        + Sync,
>;

/// Type alias for an async `download_url` function injected from Starlark providers.
///
/// Signature: `(version: String, platform: Platform) -> Option<String>`
///
/// The platform parameter lets Starlark-backed runtimes compute download URLs
/// for a specific target platform (used by `vx lock` to fill `platform_urls`).
pub type DownloadUrlFn = Arc<
    dyn Fn(
            String,
            crate::platform::Platform,
        )
            -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<String>>> + Send>>
        + Send
        + Sync,
>;

/// Complete provider download information, including integrity metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadDescriptor {
    pub url: String,
    pub checksum_url: Option<String>,
    pub index_url: Option<String>,
}

pub type DownloadDescriptorFn = Arc<
    dyn Fn(
            String,
            crate::platform::Platform,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Option<DownloadDescriptor>>> + Send>,
        > + Send
        + Sync,
>;

/// Type alias for an async `install_layout` function injected from Starlark providers.
///
/// Returns a serialized JSON value describing the install layout, or `None`.
pub type InstallLayoutFn = Arc<
    dyn Fn(
            String,
            crate::platform::Platform,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Option<serde_json::Value>>> + Send>,
        > + Send
        + Sync,
>;

/// Type alias for an async `deps(version)` function injected from Starlark providers.
pub type DepsFn = Arc<
    dyn Fn(
            String,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Vec<crate::RuntimeDependency>>> + Send>,
        > + Send
        + Sync,
>;

/// Type alias for the `version_info(user_version)` function (RFC 0040).
pub type VersionInfoFn = Arc<
    dyn Fn(
            String,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Option<crate::VersionInfoResult>>> + Send>,
        > + Send
        + Sync,
>;

/// Type alias for the `get_execute_path(version)` function injected from Starlark providers.
///
/// Returns the executable the provider wants vx to run (see `get_execute_path` in
/// `provider.star`), or `None` when the provider does not declare one. This is the
/// authoritative "what to run" answer and can differ from the file the installer
/// dropped into the store — Rust is the canonical case: `install_layout` places
/// `bin/rustup-init` (a bootstrapper), while `get_execute_path` points at
/// `cargo/bin/rustup` (the real manager created afterwards by `post_extract`).
///
/// The returned path is joined onto the `install_dir` argument, so providers that
/// answer with a path relative to their own install directory (the vx-star contract
/// is an absolute path built from `ctx.install_dir`) work against whichever store vx
/// is currently using.
pub type ExecutePathFn = Arc<
    dyn Fn(
            String, // version
            String, // install_dir as string
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Option<std::path::PathBuf>>> + Send>,
        > + Send
        + Sync,
>;

/// Type alias for the `post_extract(version, install_dir)` function injected from
/// Starlark providers.
///
/// Called after a successful download/extract, receives the install directory
/// path as a string. Returns a list of serialized post-extract action descriptors.
/// An empty `Vec` means "no actions".
pub type PostExtractFn = Arc<
    dyn Fn(
            String, // version
            String, // install_dir as string
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Vec<serde_json::Value>>> + Send>,
        > + Send
        + Sync,
>;

/// One resolved Rez bundle activation request supplied by a provider bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RezBundleRequest {
    /// Bundle schema understood by the adapter boundary.
    pub bundle_schema_version: u64,
    /// Absolute repository path, or a path relative to this runtime's store directory.
    pub repository: PathBuf,
    /// Rez requirements to solve from the unpacked bundle.
    pub requirements: Vec<String>,
    /// Rez platform name (`windows`, `linux`, or `osx`).
    pub platform: String,
    /// Rez architecture name (`x86_64` or `arm_64`).
    pub architecture: String,
    /// Program to resolve from the activated environment.
    pub program: PathBuf,
    /// Optional leading arguments passed to `program` (e.g. `["-m", "pip"]` for bundled pip).
    pub program_args: Vec<String>,
    /// Optional path relative to the resolved repository that must exist for
    /// activation to proceed. Providers with both a portable install and a
    /// published Rez bundle use this to keep ordinary portable installs from
    /// being blocked by a Rez solve against a directory that has no packages.
    pub required_package_path: Option<PathBuf>,
    /// Integrity metadata that must match the completed install receipt before activation.
    pub checksum_url: Option<String>,
    pub index_url: Option<String>,
}

impl RezBundleRequest {
    /// Create a schema-v1 activation request.
    pub fn new<P, I, S, T, A, E>(
        repository: P,
        requirements: I,
        platform: T,
        architecture: A,
        program: E,
    ) -> Self
    where
        P: Into<PathBuf>,
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
        T: Into<String>,
        A: Into<String>,
        E: Into<PathBuf>,
    {
        Self {
            bundle_schema_version: 1,
            repository: repository.into(),
            requirements: requirements
                .into_iter()
                .map(|requirement| requirement.as_ref().to_string())
                .collect(),
            platform: platform.into(),
            architecture: architecture.into(),
            program: program.into(),
            program_args: Vec::new(),
            required_package_path: None,
            checksum_url: None,
            index_url: None,
        }
    }

    /// Prepend fixed arguments whenever `program` is executed (e.g. `["-m", "pip"]`).
    pub fn with_program_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.program_args = args.into_iter().map(Into::into).collect();
        self
    }

    /// Require a package payload file (relative to the repository) to exist
    /// before this bundle is activated.
    pub fn with_required_package_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.required_package_path = Some(path.into());
        self
    }

    pub fn with_integrity_urls(
        mut self,
        checksum_url: Option<String>,
        index_url: Option<String>,
    ) -> Self {
        self.checksum_url = checksum_url;
        self.index_url = index_url;
        self
    }
}

/// Activate the selected bundle repositories in a single SDK solve, using the
/// caller's filtered environment as the parent. Paths must be rooted in the
/// corresponding installed repositories before calling this function.
pub async fn activate_rez_bundles(
    bundles: &[RezBundleRequest],
    parent: HashMap<String, String>,
) -> Result<HashMap<String, String>> {
    let Some(target) = bundles.first() else {
        return Ok(parent);
    };
    #[cfg(not(feature = "rez-bundles"))]
    {
        let _ = target;
        anyhow::bail!("Rez bundle activation requires the vx-runtime `rez-bundles` feature");
    }
    #[cfg(feature = "rez-bundles")]
    {
        let mut requirements = Vec::new();
        let mut repositories = Vec::new();
        for bundle in bundles {
            anyhow::ensure!(
                bundle.bundle_schema_version == 1,
                "unsupported Rez bundle schema version: {}",
                bundle.bundle_schema_version
            );
            anyhow::ensure!(
                bundle.platform == target.platform && bundle.architecture == target.architecture,
                "project Rez bundles require different target platforms"
            );
            if bundle.checksum_url.is_some() || bundle.index_url.is_some() {
                let receipt_path = bundle.repository.join(integrity::REZ_ARTIFACT_RECEIPT_FILE);
                let receipt = std::fs::read_to_string(&receipt_path).map_err(|error| {
                    anyhow::anyhow!(
                        "verified artifact receipt is required before Rez activation at {}: {error}",
                        receipt_path.display()
                    )
                })?;
                anyhow::ensure!(
                    integrity::receipt_matches_contract(
                        &receipt,
                        None,
                        bundle.checksum_url.as_deref(),
                        bundle.index_url.as_deref(),
                    ),
                    "verified artifact receipt does not match the Rez asset integrity contract"
                );
            }
            if !repositories.contains(&bundle.repository) {
                repositories.push(bundle.repository.clone());
            }
            for requirement in &bundle.requirements {
                if !requirements.contains(requirement) {
                    requirements.push(requirement.clone());
                }
            }
        }
        let request = vx_rez_adapter::ResolveRequest::new(requirements)
            .package_paths(repositories)
            .target(&target.platform, &target.architecture)
            .parent_environment(parent);
        let resolved = vx_rez_adapter::RezAdapter::new()
            .resolve_env_async(&request)
            .await
            .context("Rez bundle activation failed")?;
        Ok(resolved.environment.into_iter().collect())
    }
}

/// Async provider bridge for optional Rez bundle activation.
pub type RezBundleFn = Arc<
    dyn Fn(
            String,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<Option<RezBundleRequest>>> + Send>,
        > + Send
        + Sync,
>;

/// Locate `program` on the `PATH` of an already resolved bundle environment.
///
/// The adapter resolves packages into an isolated environment, so the program
/// must be found through that environment rather than the ambient process
/// `PATH`. A program that is already absolute is accepted as-is after it is
/// confirmed to exist, which keeps provider-declared payload paths working.
#[cfg(feature = "rez-bundles")]
fn resolve_on_environment_path(
    program: &Path,
    environment: &HashMap<String, String>,
) -> Option<PathBuf> {
    if program.is_absolute() {
        return program.is_file().then(|| program.to_path_buf());
    }

    let path = environment.get("PATH")?;
    // `PATHEXT` holds already-dotted extensions separated by the same
    // separator as `PATH` (`.COM;.EXE` on Windows); it is absent on Unix.
    // A resolved bundle environment is deliberately isolated and normally
    // carries no `PATHEXT`, so fall back to the host's own executable
    // extensions rather than requiring a bare name to match a file exactly.
    let extensions = environment
        .get("PATHEXT")
        .cloned()
        .or_else(|| std::env::var("PATHEXT").ok())
        .map(|extensions| {
            std::env::split_paths(&extensions)
                .filter(|extension| !extension.as_os_str().is_empty())
                .map(|extension| extension.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    for directory in std::env::split_paths(path) {
        if directory.as_os_str().is_empty() {
            continue;
        }
        let candidate = directory.join(program);
        if candidate.is_file() {
            return Some(candidate);
        }
        let stem = candidate.to_string_lossy().into_owned();
        for extension in &extensions {
            let with_extension = PathBuf::from(format!("{stem}{extension}"));
            if with_extension.is_file() {
                return Some(with_extension);
            }
        }
    }
    None
}

/// A runtime driven by manifest configuration (`provider.star`).
///
/// For Starlark-driven providers, the `fetch_versions_fn`, `download_url_fn`, and
/// `install_layout_fn` fields can be set to delegate to the Starlark engine.
#[derive(Clone)]
pub struct ManifestDrivenRuntime {
    pub name: String,
    pub description: String,
    pub executable: String,
    pub aliases: Vec<String>,
    pub command_prefix: Vec<String>,
    pub ecosystem_override: Option<Ecosystem>,
    pub bundled_with: Option<String>,
    pub provider_name: String,
    pub source: ProviderSource,
    pub install_strategies: Vec<InstallStrategy>,
    pub provides: Vec<ProvidedTool>,
    pub detection: Option<DetectionConfig>,
    pub system_deps: Option<SystemDepsConfig>,
    pub normalize: Option<NormalizeConfig>,
    pub mirrors: Vec<MirrorConfig>,
    /// Optional Starlark-driven `fetch_versions` implementation.
    pub fetch_versions_fn: Option<FetchVersionsFn>,
    /// Optional Starlark-driven `download_url` implementation.
    pub download_url_fn: Option<DownloadUrlFn>,
    /// Optional provider download descriptor, preserving checksum metadata.
    pub download_descriptor_fn: Option<DownloadDescriptorFn>,
    /// Optional offline-only Rez descriptor check for providers whose
    /// `rez_bundle()` hook is omitted or returns `None`.
    pub rez_integrity_descriptor_fn: Option<DownloadDescriptorFn>,
    /// Optional Starlark-driven `install_layout` implementation.
    pub install_layout_fn: Option<InstallLayoutFn>,
    /// Optional Starlark-driven `deps(version)` implementation.
    pub deps_fn: Option<DepsFn>,
    /// Optional Starlark-driven `version_info(user_version)` implementation (RFC 0040).
    pub version_info_fn: Option<VersionInfoFn>,
    /// Optional Starlark-driven `post_extract(version, install_dir)` hook.
    ///
    /// Called after the binary/archive has been placed in `install_dir`.
    /// Used by providers like Rust that need to run an installer binary
    /// (e.g. `rustup-init`) after extraction before the tool is usable.
    pub post_extract_fn: Option<PostExtractFn>,
    /// Optional Starlark-driven `get_execute_path(version)` implementation.
    ///
    /// Takes priority over the layout-derived path when it points at an existing
    /// file. See [`ExecutePathFn`].
    pub execute_path_fn: Option<ExecutePathFn>,
    /// Optional Rez bundle activation bridge.
    pub rez_bundle_fn: Option<RezBundleFn>,
    /// Optional store override for alternate immutable distributions.
    pub store_name_override: Option<String>,
    /// Optional pip package name for Python-based tools.
    pub pip_package: Option<String>,

    /// Shells provided by this runtime (RFC 0038).
    pub shells: Vec<ShellDefinition>,
    /// Platform OS constraint (e.g. `["macos"]` for macOS-only tools).
    pub platform_os: Vec<String>,
    /// Known system paths (glob patterns) for system-installed tools.
    ///
    /// Used after system package manager installation to locate the executable
    /// (e.g. MSVC cl.exe which is not on PATH).
    pub system_paths: Vec<String>,
}

impl std::fmt::Debug for ManifestDrivenRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ManifestDrivenRuntime")
            .field("name", &self.name)
            .field("description", &self.description)
            .field("executable", &self.executable)
            .field("aliases", &self.aliases)
            .field("provider_name", &self.provider_name)
            .field(
                "fetch_versions_fn",
                &self.fetch_versions_fn.as_ref().map(|_| "<fn>"),
            )
            .field("deps_fn", &self.deps_fn.as_ref().map(|_| "<fn>"))
            .finish()
    }
}

// ============================================================================
// Constructor & Builder
// ============================================================================

impl ManifestDrivenRuntime {
    /// Create a new manifest-driven runtime.
    pub fn new(
        name: impl Into<String>,
        provider_name: impl Into<String>,
        source: ProviderSource,
    ) -> Self {
        let name = name.into();
        Self {
            executable: name.clone(),
            name,
            description: String::new(),
            aliases: Vec::new(),
            command_prefix: Vec::new(),
            ecosystem_override: None,
            bundled_with: None,
            provider_name: provider_name.into(),
            source,
            install_strategies: Vec::new(),
            provides: Vec::new(),
            detection: None,
            system_deps: None,
            normalize: None,
            mirrors: Vec::new(),
            fetch_versions_fn: None,
            download_url_fn: None,
            download_descriptor_fn: None,
            rez_integrity_descriptor_fn: None,
            install_layout_fn: None,
            deps_fn: None,
            version_info_fn: None,
            post_extract_fn: None,
            execute_path_fn: None,
            rez_bundle_fn: None,
            store_name_override: None,
            pip_package: None,

            shells: Vec::new(),
            platform_os: Vec::new(),
            system_paths: Vec::new(),
        }
    }

    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    pub fn with_mirrors(mut self, mirrors: Vec<MirrorConfig>) -> Self {
        self.mirrors = mirrors;
        self
    }

    pub fn with_bundled_with(mut self, bundled_with: impl Into<String>) -> Self {
        self.bundled_with = Some(bundled_with.into());
        self
    }

    pub fn with_platform_os(mut self, platform_os: Vec<String>) -> Self {
        self.platform_os = platform_os;
        self
    }

    /// Set the `version_info` function (RFC 0040).
    pub fn with_version_info(mut self, f: VersionInfoFn) -> Self {
        self.version_info_fn = Some(f);
        self
    }

    /// Set the Starlark-driven `post_extract(version, install_dir)` hook.
    ///
    /// The hook is called after the provider binary/archive has been placed in
    /// `install_dir`.  Use this for providers (like Rust) that ship a downloader
    /// binary (`rustup-init`) rather than the final tool, and therefore need an
    /// extra run step before `cargo`/`rustc` become available.
    pub fn with_post_extract(mut self, f: PostExtractFn) -> Self {
        self.post_extract_fn = Some(f);
        self
    }

    /// Set the Starlark-driven `get_execute_path(version)` implementation.
    ///
    /// Providers that install a bootstrapper (Rust's `rustup-init`) declare the real
    /// executable here so dispatch does not target the bootstrapper on a cold store.
    pub fn with_execute_path(mut self, f: ExecutePathFn) -> Self {
        self.execute_path_fn = Some(f);
        self
    }

    /// Activate this runtime from an immutable Rez bundle instead of a bare
    /// executable path.
    pub fn with_rez_bundle<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(String) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Result<Option<RezBundleRequest>>> + Send + 'static,
    {
        self.rez_bundle_fn = Some(Arc::new(move |version| Box::pin(f(version))));
        self
    }

    /// Install an already boxed Rez bundle activation bridge.
    pub fn with_rez_bundle_fn(mut self, f: RezBundleFn) -> Self {
        self.rez_bundle_fn = Some(f);
        self
    }

    /// Store this runtime under a different directory than its own name, which
    /// lets an immutable distribution replace the default one without a rename.
    pub fn with_store_name(mut self, store_name: impl Into<String>) -> Self {
        self.store_name_override = Some(store_name.into());
        self
    }

    /// Expose the store directory this runtime occupies.
    pub fn store_name(&self) -> &str {
        self.store_name_override
            .as_deref()
            .or(self.bundled_with.as_deref())
            .unwrap_or(&self.name)
    }

    pub fn with_executable(mut self, executable: impl Into<String>) -> Self {
        self.executable = executable.into();
        self
    }

    pub fn with_alias(mut self, alias: impl Into<String>) -> Self {
        self.aliases.push(alias.into());
        self
    }

    pub fn with_aliases(mut self, aliases: Vec<String>) -> Self {
        self.aliases.extend(aliases);
        self
    }

    pub fn with_command_prefix(mut self, command_prefix: Vec<String>) -> Self {
        self.command_prefix = command_prefix;
        self
    }

    pub fn with_ecosystem(mut self, ecosystem: Ecosystem) -> Self {
        self.ecosystem_override = Some(ecosystem);
        self
    }

    pub fn with_strategy(mut self, strategy: InstallStrategy) -> Self {
        self.install_strategies.push(strategy);
        self
    }

    pub fn with_install_strategies(mut self, strategies: Vec<InstallStrategy>) -> Self {
        self.install_strategies.extend(strategies);
        self
    }

    pub fn with_pip_package(mut self, package: impl Into<String>) -> Self {
        self.pip_package = Some(package.into());
        self
    }

    pub fn with_shells(mut self, shells: Vec<ShellDefinition>) -> Self {
        self.shells = shells;
        self
    }

    pub fn with_shell(mut self, name: impl Into<String>, path: impl Into<String>) -> Self {
        self.shells.push(ShellDefinition {
            name: name.into(),
            path: path.into(),
        });
        self
    }

    pub fn with_system_paths(mut self, paths: Vec<String>) -> Self {
        self.system_paths = paths;
        self
    }

    pub fn with_detection(mut self, detection: DetectionConfig) -> Self {
        self.detection = Some(detection);
        self
    }

    pub fn with_normalize(mut self, normalize: NormalizeConfig) -> Self {
        self.normalize = Some(normalize);
        self
    }

    /// Set install dependencies (vx-managed runtimes that must be installed first).
    pub fn with_install_deps(mut self, deps: Vec<String>) -> Self {
        if deps.is_empty() {
            return self;
        }

        let pre_depends: Vec<SystemDependency> = deps
            .into_iter()
            .map(|dep| {
                let (id, version) = if let Some(gt_pos) = dep.find(">=") {
                    (
                        dep[..gt_pos].to_string(),
                        Some(dep[gt_pos + 2..].to_string()),
                    )
                } else if let Some(eq_pos) = dep.find('=') {
                    (
                        dep[..eq_pos].to_string(),
                        Some(dep[eq_pos + 1..].to_string()),
                    )
                } else {
                    (dep, None)
                };

                SystemDependency {
                    dep_type: SystemDepType::Runtime,
                    id,
                    version,
                    reason: Some("Install dependency".to_string()),
                    platforms: vec![],
                    optional: false,
                }
            })
            .collect();

        self.system_deps = Some(SystemDepsConfig {
            pre_depends,
            depends: vec![],
            recommends: vec![],
            suggests: vec![],
        });
        self
    }

    /// Inject a Starlark-driven `fetch_versions` implementation.
    pub fn with_fetch_versions<F>(mut self, f: F) -> Self
    where
        F: Fn() -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<Vec<VersionInfo>>> + Send>,
            > + Send
            + Sync
            + 'static,
    {
        self.fetch_versions_fn = Some(Arc::new(f));
        self
    }

    /// Inject a Starlark-driven `download_url` implementation.
    pub fn with_download_url<F>(mut self, f: F) -> Self
    where
        F: Fn(
                String,
                crate::platform::Platform,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<Option<String>>> + Send>,
            > + Send
            + Sync
            + 'static,
    {
        self.download_url_fn = Some(Arc::new(f));
        self
    }

    pub fn with_download_descriptor_fn(mut self, f: DownloadDescriptorFn) -> Self {
        self.download_descriptor_fn = Some(f);
        self
    }

    pub fn with_rez_integrity_descriptor_fn(mut self, f: DownloadDescriptorFn) -> Self {
        self.rez_integrity_descriptor_fn = Some(f);
        self
    }

    pub(crate) async fn download_descriptor(
        &self,
        version: &str,
        platform: &Platform,
    ) -> Result<Option<DownloadDescriptor>> {
        if let Some(f) = &self.download_descriptor_fn {
            return f(version.to_string(), platform.clone()).await;
        }
        Ok(self
            .download_url(version, platform)
            .await?
            .map(|url| DownloadDescriptor {
                url,
                ..Default::default()
            }))
    }

    /// Inject a Starlark-driven `deps(version)` implementation.
    pub fn with_deps_fn<F>(mut self, f: F) -> Self
    where
        F: Fn(
                String,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<Vec<crate::RuntimeDependency>>> + Send>,
            > + Send
            + Sync
            + 'static,
    {
        self.deps_fn = Some(Arc::new(f));
        self
    }

    /// Inject a Starlark-driven `install_layout` implementation.
    pub fn with_install_layout<F>(mut self, f: F) -> Self
    where
        F: Fn(
                String,
                crate::platform::Platform,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<Option<serde_json::Value>>> + Send>,
            > + Send
            + Sync
            + 'static,
    {
        self.install_layout_fn = Some(Arc::new(f));
        self
    }

    // ========== Internal helpers ==========

    /// Resolve the executable declared by the provider's `get_execute_path`.
    ///
    /// Returns `Some(path)` only when the provider declares a path **and** that
    /// path exists on disk under `install_path`. A declared-but-missing path (for
    /// example a multi-runtime provider whose store directory is keyed by runtime
    /// name) is ignored so the layout-derived path stays in effect.
    pub(crate) async fn declared_execute_path(
        &self,
        version: &str,
        install_path: &std::path::Path,
    ) -> Option<PathBuf> {
        let execute_path_fn = self.execute_path_fn.as_ref()?;

        match execute_path_fn(
            version.to_string(),
            install_path.to_string_lossy().to_string(),
        )
        .await
        {
            Ok(Some(relative)) => {
                let candidate = install_path.join(relative);
                if candidate.is_file() {
                    Some(candidate)
                } else {
                    debug!(
                        runtime = %self.name,
                        version,
                        path = %candidate.display(),
                        "get_execute_path() points at a missing file, ignoring it"
                    );
                    None
                }
            }
            Ok(None) => None,
            Err(error) => {
                debug!(
                    runtime = %self.name,
                    version,
                    %error,
                    "get_execute_path() failed, falling back to layout resolution"
                );
                None
            }
        }
    }

    /// Resolve the executable path from a Starlark install_layout descriptor.
    pub(crate) fn resolve_exe_path_from_layout(
        &self,
        install_dir: &std::path::Path,
        layout: &serde_json::Value,
    ) -> PathBuf {
        if let (Some(target_dir), Some(target_name)) = (
            layout.get("target_dir").and_then(|d| d.as_str()),
            layout.get("target_name").and_then(|n| n.as_str()),
        ) {
            let candidate = install_dir.join(target_dir).join(target_name);
            if candidate.exists() {
                return candidate;
            }
        }

        if let Some(paths) = layout.get("executable_paths").and_then(|p| p.as_array()) {
            let mut preferred_rel: Option<&str> = None;
            let mut preferred_names: Vec<String> = vec![self.executable.clone()];
            if cfg!(windows)
                && !self.executable.ends_with(".exe")
                && !self.executable.ends_with(".cmd")
                && !self.executable.ends_with(".bat")
            {
                preferred_names.push(format!("{}.exe", self.executable));
                preferred_names.push(format!("{}.cmd", self.executable));
                preferred_names.push(format!("{}.bat", self.executable));
            }

            for p in paths {
                if let Some(rel) = p.as_str() {
                    let file_name = Path::new(rel).file_name().and_then(|n| n.to_str());
                    if let Some(name) = file_name
                        && preferred_names
                            .iter()
                            .any(|preferred| preferred.eq_ignore_ascii_case(name))
                    {
                        let candidate = install_dir.join(rel);
                        if candidate.exists() {
                            return candidate;
                        }
                        if preferred_rel.is_none() {
                            preferred_rel = Some(rel);
                        }
                    }
                }
            }

            for p in paths {
                if let Some(rel) = p.as_str() {
                    let candidate = install_dir.join(rel);
                    if candidate.exists() {
                        return candidate;
                    }
                }
            }

            if let Some(rel) = preferred_rel {
                return install_dir.join(rel);
            }

            if let Some(first) = paths.first().and_then(|p| p.as_str()) {
                return install_dir.join(first);
            }
        }

        if let (Some(target_dir), Some(target_name)) = (
            layout.get("target_dir").and_then(|d| d.as_str()),
            layout.get("target_name").and_then(|n| n.as_str()),
        ) {
            return install_dir.join(target_dir).join(target_name);
        }

        install_dir.join(vx_paths::with_executable_extension(&self.executable))
    }

    pub(crate) fn layout_executable_exists(
        &self,
        install_dir: &std::path::Path,
        layout: &serde_json::Value,
        ctx: &RuntimeContext,
    ) -> bool {
        if !self.layout_files_exist(install_dir, layout, ctx) {
            return false;
        }
        let Some(digest) = layout.get("sha256") else {
            return true;
        };
        let Some(digest) = digest.as_str() else {
            return false;
        };
        let Ok(receipt) = ctx
            .fs
            .read_to_string(&install_dir.join(integrity::ARTIFACT_RECEIPT_FILE))
        else {
            return false;
        };
        integrity::receipt_matches_contract(&receipt, Some(digest), None, None)
    }

    pub(crate) async fn rez_integrity_is_valid(
        &self,
        version: &str,
        install_dir: &std::path::Path,
        ctx: &RuntimeContext,
    ) -> bool {
        if let Some(ref rez_bundle_fn) = self.rez_bundle_fn {
            match rez_bundle_fn(version.to_string()).await {
                Ok(Some(request)) => {
                    if request.checksum_url.is_none() && request.index_url.is_none() {
                        return true;
                    }
                    if let Some(ref required) = request.required_package_path
                        && !install_dir.join(required).is_file()
                    {
                        return true;
                    }
                    return rez_receipt_matches(
                        install_dir,
                        request.checksum_url.as_deref(),
                        request.index_url.as_deref(),
                        ctx,
                    );
                }
                Ok(None) => {}
                Err(error) => {
                    debug!(
                        runtime = %self.name,
                        version,
                        %error,
                        "failed to evaluate Rez bundle integrity contract"
                    );
                    return false;
                }
            }
        }

        if let Some(ref rez_descriptor_fn) = self.rez_integrity_descriptor_fn {
            let platform = Platform::current();
            return match rez_descriptor_fn(version.to_string(), platform).await {
                Ok(Some(descriptor)) => rez_receipt_matches(
                    install_dir,
                    descriptor.checksum_url.as_deref(),
                    descriptor.index_url.as_deref(),
                    ctx,
                ),
                Ok(None) => true,
                Err(error) => {
                    debug!(
                        runtime = %self.name,
                        version,
                        %error,
                        "failed to evaluate offline Rez descriptor integrity contract"
                    );
                    false
                }
            };
        }

        if self.rez_bundle_fn.is_none() && self.download_descriptor_fn.is_some() {
            let platform = Platform::current();
            return match self.download_descriptor(version, &platform).await {
                Ok(Some(descriptor)) => rez_receipt_matches(
                    install_dir,
                    descriptor.checksum_url.as_deref(),
                    descriptor.index_url.as_deref(),
                    ctx,
                ),
                Ok(None) => true,
                Err(error) => {
                    debug!(
                        runtime = %self.name,
                        version,
                        %error,
                        "failed to evaluate download descriptor integrity contract"
                    );
                    false
                }
            };
        }

        true
    }

    pub(crate) fn layout_files_exist(
        &self,
        install_dir: &std::path::Path,
        layout: &serde_json::Value,
        ctx: &RuntimeContext,
    ) -> bool {
        let has_explicit_exe = layout
            .get("executable_paths")
            .and_then(|p| p.as_array())
            .is_some_and(|a| !a.is_empty())
            || (layout.get("target_dir").is_some() && layout.get("target_name").is_some());
        let required_paths = layout.get("required_paths").and_then(|p| p.as_array());
        let has_required_paths = required_paths.is_some_and(|a| !a.is_empty());

        let required_ok = required_paths.is_none_or(|paths| {
            paths.iter().all(|path| {
                path.as_str()
                    .is_some_and(|path| ctx.fs.exists(&install_dir.join(path)))
            })
        });
        if !required_ok {
            return false;
        }

        // Generic Rez bundle layouts declare package.py required_paths without a
        // root executable_paths hint because the executable lives inside the
        // Rez package payload resolved by RezAdapter.
        if has_required_paths && !has_explicit_exe {
            return true;
        }

        ctx.fs
            .exists(&self.resolve_exe_path_from_layout(install_dir, layout))
    }

    async fn managed_installation_is_complete(
        &self,
        version: &str,
        install_dir: &std::path::Path,
        ctx: &RuntimeContext,
    ) -> bool {
        // A launcher may exist while another process is still extracting its SDK.
        // Hold the same physical-store lock as writers until validation finishes.
        let _install_lock = match InstallLock::try_acquire(install_dir) {
            Ok(Some(lock)) => lock,
            Ok(None) => return false,
            Err(error) => {
                debug!(
                    runtime = %self.name,
                    version,
                    %error,
                    "cannot protect managed installation validation"
                );
                return false;
            }
        };

        if !self.rez_integrity_is_valid(version, install_dir, ctx).await {
            return false;
        }

        let Some(layout_fn) = &self.install_layout_fn else {
            return true;
        };

        match layout_fn(version.to_string(), crate::platform::Platform::current()).await {
            Ok(Some(layout)) => {
                let executable = self.resolve_exe_path_from_layout(install_dir, &layout);
                let complete = self.layout_executable_exists(install_dir, &layout, ctx);
                debug!(
                    runtime = %self.name,
                    version,
                    path = %executable.display(),
                    complete,
                    "validated managed installation"
                );
                complete
            }
            Ok(None) => true,
            Err(error) => {
                debug!(
                    runtime = %self.name,
                    version,
                    %error,
                    "failed to validate managed installation"
                );
                false
            }
        }
    }

    /// Select the best available installation strategy for the current platform.
    pub async fn select_best_strategy(&self, platform: &Platform) -> Option<&InstallStrategy> {
        let mut candidates: Vec<_> = self
            .install_strategies
            .iter()
            .filter(|s| s.matches_platform(platform))
            .collect();

        candidates.sort_by_key(|b| std::cmp::Reverse(b.priority()));

        for strategy in candidates {
            if self.is_strategy_available(strategy).await {
                return Some(strategy);
            }
        }

        None
    }

    async fn is_strategy_available(&self, strategy: &InstallStrategy) -> bool {
        match strategy {
            InstallStrategy::PackageManager { manager, .. } => {
                is_package_manager_available(manager).await
            }
            InstallStrategy::DirectDownload { .. } => true,
            InstallStrategy::Script { .. } => true,
            InstallStrategy::ProvidedBy { provider, .. } => which::which(provider).is_ok(),
        }
    }
}

// ============================================================================
// Runtime trait implementation
// ============================================================================

#[async_trait]
impl Runtime for ManifestDrivenRuntime {
    fn name(&self) -> &str {
        &self.name
    }

    fn description(&self) -> &str {
        if self.description.is_empty() {
            "System tool"
        } else {
            &self.description
        }
    }

    fn aliases(&self) -> Vec<&str> {
        self.aliases.iter().map(|s| s.as_str()).collect()
    }

    fn ecosystem(&self) -> Ecosystem {
        self.ecosystem_override.unwrap_or(Ecosystem::System)
    }

    /// Return the actual executable name from the manifest.
    ///
    /// For most runtimes `self.executable == self.name`, but some differ
    /// (e.g. `7zip` → `7z`, `msvc` → `cl`, `ripgrep` → `rg`).
    /// The default `Runtime::executable_name()` would return `self.name()`,
    /// giving the wrong binary name for those providers.
    fn executable_name(&self) -> &str {
        &self.executable
    }

    fn supported_platforms(&self) -> Vec<crate::platform::Platform> {
        if self.platform_os.is_empty() {
            return crate::platform::Platform::all_common();
        }
        let mut platforms = Vec::new();
        for os_name in &self.platform_os {
            match os_name.to_lowercase().as_str() {
                "windows" => platforms.extend(crate::platform::Platform::windows_only()),
                "macos" | "darwin" | "osx" => {
                    platforms.extend(crate::platform::Platform::macos_only())
                }
                "linux" => platforms.extend(crate::platform::Platform::linux_only()),
                "unix" => platforms.extend(crate::platform::Platform::unix_only()),
                _ => {}
            }
        }
        if platforms.is_empty() {
            crate::platform::Platform::all_common()
        } else {
            platforms
        }
    }

    fn metadata(&self) -> HashMap<String, String> {
        let mut meta = HashMap::new();
        meta.insert("provider".to_string(), self.provider_name.clone());
        meta.insert("source".to_string(), self.source.to_string());
        meta.insert("manifest_driven".to_string(), "true".to_string());
        if let Some(ref bundled) = self.bundled_with {
            meta.insert("bundled_with".to_string(), bundled.clone());
        }
        // Expose system_paths for system tool discovery (used by `list --system`)
        if !self.system_paths.is_empty() {
            meta.insert(
                "search_paths".to_string(),
                serde_json::to_string(&self.system_paths).unwrap_or_default(),
            );
        }
        meta
    }

    // `ctx` is only consumed by the Windows-only MSVC branch below; on other
    // targets it is legitimately unused, so scope the allowance to them.
    #[cfg_attr(not(windows), allow(unused_variables))]
    async fn prepare_environment(
        &self,
        _version: &str,
        ctx: &RuntimeContext,
    ) -> Result<HashMap<String, String>> {
        #[cfg(windows)]
        if self.name == "msvc" {
            let require_spectre = ctx
                .get_install_option("VX_MSVC_COMPONENTS")
                .map(|components| {
                    components
                        .split(',')
                        .any(|component| component.trim().eq_ignore_ascii_case("spectre"))
                })
                .unwrap_or(false);
            let cl_path = find_msvc_cl(&self.system_paths, require_spectre).with_context(|| {
                if require_spectre {
                    "no MSVC toolchain with Spectre-mitigated libraries was found".to_string()
                } else {
                    "no MSVC toolchain was found".to_string()
                }
            })?;
            return read_msvc_environment(&cl_path);
        }

        Ok(HashMap::new())
    }

    async fn versioned_dependencies(
        &self,
        version: &str,
        _ctx: &crate::RuntimeContext,
    ) -> Result<Vec<crate::RuntimeDependency>> {
        match &self.deps_fn {
            Some(f) => f(version.to_string()).await,
            None => Ok(vec![]),
        }
    }

    async fn version_info(
        &self,
        user_version: &str,
        _ctx: &crate::RuntimeContext,
    ) -> Result<Option<crate::VersionInfoResult>> {
        match &self.version_info_fn {
            Some(f) => f(user_version.to_string()).await,
            None => Ok(None),
        }
    }

    fn mirror_urls(&self) -> Vec<MirrorConfig> {
        self.mirrors.clone()
    }

    fn store_name(&self) -> &str {
        self.store_name_override
            .as_deref()
            .or(self.bundled_with.as_deref())
            .unwrap_or(&self.name)
    }

    fn is_version_installable(&self, _version: &str) -> bool {
        // A bundled runtime is installed through its parent, so direct
        // installation is never attempted for it. A Rez bundle does not change
        // that: the bridge is attached to every runtime built from a
        // provider.star and most never opt in, so its mere presence says
        // nothing about how this runtime is installed.
        self.bundled_with.is_none()
    }

    async fn installed_rez_bundle(
        &self,
        version: &str,
        context: &RuntimeContext,
    ) -> Result<Option<RezBundleRequest>> {
        let Some(descriptor) = &self.rez_bundle_fn else {
            return Ok(None);
        };
        let store = context.paths.version_store_dir(self.store_name(), version);
        if !store.is_dir() {
            return Ok(None);
        }
        let Some(mut request) = descriptor(version.to_owned()).await? else {
            return Ok(None);
        };
        request.repository = store.join(request.repository);
        // A provider may publish a Rez bundle while also installing a portable
        // payload into the same store directory (Python 3.7.9 is one such case).
        // Keep a clean portable install from being activated as a bundle by
        // requiring the bundle payload to actually be present, mirroring the
        // guard in prepare_execution().
        if let Some(ref required) = request.required_package_path
            && !request.repository.join(required).is_file()
        {
            debug!(
                "Skipping installed Rez bundle for {} {}: bundle payload {} is not installed",
                self.name,
                version,
                required.display()
            );
            return Ok(None);
        }
        if request.checksum_url.is_some() || request.index_url.is_some() {
            let receipt_path = request
                .repository
                .join(integrity::REZ_ARTIFACT_RECEIPT_FILE);
            let Ok(receipt) = context.fs.read_to_string(&receipt_path) else {
                anyhow::bail!(
                    "verified artifact receipt is required before Rez activation at {}: missing or unreadable",
                    receipt_path.display()
                );
            };
            anyhow::ensure!(
                integrity::receipt_matches_contract(
                    &receipt,
                    None,
                    request.checksum_url.as_deref(),
                    request.index_url.as_deref(),
                ),
                "verified artifact receipt does not match the Rez asset integrity contract"
            );
        }
        Ok(Some(request))
    }

    async fn prepare_execution(
        &self,
        version: &str,
        ctx: &crate::ExecutionContext,
    ) -> Result<crate::ExecutionPrep> {
        #[cfg_attr(not(feature = "rez-bundles"), allow(unused_mut))]
        if let Some(ref rez_bundle_fn) = self.rez_bundle_fn
            && let Some(mut request) = rez_bundle_fn(version.to_string()).await?
        {
            #[cfg(not(feature = "rez-bundles"))]
            {
                let _ = (&request, ctx);
                return Err(anyhow::anyhow!(
                    "Rez bundle activation requires the vx-runtime `rez-bundles` feature"
                ));
            }

            #[cfg(feature = "rez-bundles")]
            {
                if request.bundle_schema_version != 1 {
                    return Err(anyhow::anyhow!(
                        "unsupported Rez bundle schema version: {}",
                        request.bundle_schema_version
                    ));
                }

                if !request.repository.is_absolute() {
                    request.repository = vx_paths::VxPaths::new()
                        .map_err(|error| anyhow::anyhow!("failed to resolve vx paths: {error}"))?
                        .version_store_dir(self.store_name(), version)
                        .join(&request.repository);
                }
                // A provider may publish a Rez bundle while also installing a
                // portable payload into the same store directory (Python 3.7.9
                // is one such case). Only attempt activation when the bundle's
                // package payload is actually present. Otherwise fall through
                // to the ordinary resolved executable so a clean portable
                // install still starts.
                if let Some(ref required) = request.required_package_path
                    && !request.repository.join(required).is_file()
                {
                    debug!(
                        "Skipping Rez activation for {} {}: bundle payload {} is not installed",
                        self.name,
                        version,
                        required.display()
                    );
                    return Ok(crate::ExecutionPrep::default());
                }

                let environment =
                    activate_rez_bundles(std::slice::from_ref(&request), ctx.env.clone()).await?;
                let executable = resolve_on_environment_path(&request.program, &environment)
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "Rez bundle program was not found: {}",
                            request.program.display()
                        )
                    })?;
                let mut command_prefix = self.command_prefix.clone();
                command_prefix.extend(request.program_args.clone());

                return Ok(crate::ExecutionPrep {
                    executable_override: Some(executable),
                    env_vars: environment,
                    command_prefix,
                    proxy_ready: true,
                    message: Some(format!(
                        "Using {} {} from an immutable Rez bundle",
                        self.name, version
                    )),
                    ..Default::default()
                });
            }
        }

        if let Some(ref parent) = self.bundled_with {
            debug!(
                "Preparing bundled runtime {} (bundled with {}) at version {}",
                self.name, parent, version
            );

            let paths = vx_paths::VxPaths::new()
                .map_err(|e| anyhow::anyhow!("Failed to get VxPaths: {}", e))?;
            let store_name = self.store_name();
            let platform = crate::platform::Platform::current();

            let path_manager = vx_paths::PathManager::from_paths(paths.clone());
            let mut candidate_versions: Vec<String> = vec![version.to_string()];
            if let Ok(installed) = path_manager.list_store_versions(store_name) {
                for v in installed {
                    if v != version {
                        candidate_versions.push(v);
                    }
                }
            }

            let exe_name = &self.executable;
            // On Windows, build a list of possible extensions to try.
            // Many bundled runtimes (npm, npx, yarn, corepack) use .cmd on Windows,
            // not .exe. We must try both extensions to find the correct executable.
            let exe_candidates: Vec<String> = if cfg!(windows) {
                if exe_name.ends_with(".exe")
                    || exe_name.ends_with(".cmd")
                    || exe_name.ends_with(".bat")
                {
                    vec![exe_name.to_string()]
                } else {
                    vec![
                        format!("{}.exe", exe_name),
                        format!("{}.cmd", exe_name),
                        exe_name.to_string(),
                    ]
                }
            } else {
                vec![exe_name.clone()]
            };

            for parent_version in &candidate_versions {
                let version_dir = paths.version_store_dir(store_name, parent_version);
                let platform_dir = version_dir.join(platform.as_str());
                // New layout: version_dir first, then platform_dir fallback for old installs
                let search_dirs = [&version_dir, &platform_dir];

                for dir in &search_dirs {
                    // Build candidates from all possible executable names × locations
                    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
                    for ext_name in &exe_candidates {
                        candidates.push(dir.join(ext_name));
                    }
                    for ext_name in &exe_candidates {
                        candidates.push(dir.join("bin").join(ext_name));
                    }

                    for path in &candidates {
                        // Only accept files (not directories).  The install directory can contain
                        // subdirectories with the same name as the executable (e.g. rust stores
                        // cargo as a directory `cargo/` alongside the actual `cargo/bin/cargo.exe`).
                        if path.is_file() {
                            let resolved = prefer_windows_executable(path.clone());
                            debug!(
                                "Found bundled executable {} at {} (parent version: {})",
                                self.name,
                                resolved.display(),
                                parent_version
                            );
                            return Ok(crate::ExecutionPrep {
                                executable_override: Some(resolved),
                                command_prefix: self.command_prefix.clone(),
                                proxy_ready: true,
                                message: Some(format!(
                                    "Using {} from {} {} installation",
                                    self.name, parent, parent_version
                                )),
                                ..Default::default()
                            });
                        }
                    }

                    let primary_ext = exe_candidates
                        .first()
                        .cloned()
                        .unwrap_or_else(|| exe_name.clone());
                    if dir.exists()
                        && let Some(found) =
                            detection::find_executable_recursive(dir, exe_name, &primary_ext, 4)
                    {
                        let resolved = prefer_windows_executable(found);
                        debug!(
                            "Found bundled executable {} via recursive search at {} (parent version: {})",
                            self.name,
                            resolved.display(),
                            parent_version
                        );
                        return Ok(crate::ExecutionPrep {
                            executable_override: Some(resolved),
                            command_prefix: self.command_prefix.clone(),
                            proxy_ready: true,
                            message: Some(format!(
                                "Using {} from {} {} installation",
                                self.name, parent, parent_version
                            )),
                            ..Default::default()
                        });
                    }
                }
            }

            warn!(
                "Could not find {} executable in {} installation. {} may need to be installed.",
                self.name, parent, parent
            );

            // Before falling back to system PATH, try system_paths glob patterns.
            // This handles tools like `csc` that are bundled with MSVC but live in
            // well-known directories that are NOT on the system PATH.
            if !self.system_paths.is_empty()
                && let Some(found) = find_first_glob_match(&self.system_paths)
            {
                debug!(
                    "Found {} via system_paths glob at {}",
                    self.name,
                    found.display()
                );
                return Ok(crate::ExecutionPrep {
                    executable_override: Some(found),
                    command_prefix: self.command_prefix.clone(),
                    proxy_ready: true,
                    message: Some(format!(
                        "Using {} from system installation (via system_paths)",
                        self.name
                    )),
                    ..Default::default()
                });
            }

            if self.store_name_override.is_some() {
                anyhow::bail!(
                    "{} executable not found in configured Rez installation of {}",
                    self.name,
                    parent
                );
            }

            return Ok(crate::ExecutionPrep {
                use_system_path: true,
                command_prefix: self.command_prefix.clone(),
                message: Some(format!(
                    "{} not found in {} installation, trying system PATH",
                    self.name, parent
                )),
                ..Default::default()
            });
        }

        // Non-bundled runtime: try system_paths glob patterns before giving up.
        // This handles system-installed tools (e.g. MSVC cl.exe) that are not on PATH
        // but reside in well-known directories defined in system_paths.
        if !self.system_paths.is_empty()
            && let Some(found) = find_first_glob_match(&self.system_paths)
        {
            debug!(
                "Found {} via system_paths glob at {}",
                self.name,
                found.display()
            );
            return Ok(crate::ExecutionPrep {
                executable_override: Some(found),
                command_prefix: self.command_prefix.clone(),
                proxy_ready: true,
                message: Some(format!(
                    "Using {} from system installation (via system_paths)",
                    self.name
                )),
                ..Default::default()
            });
        }

        Ok(crate::ExecutionPrep {
            command_prefix: self.command_prefix.clone(),
            ..Default::default()
        })
    }

    async fn fetch_versions(&self, ctx: &RuntimeContext) -> Result<Vec<VersionInfo>> {
        if let Some(ref f) = self.fetch_versions_fn {
            return f().await;
        }
        // pip package: query PyPI for available versions
        if let Some(ref pkg) = self.pip_package {
            return fetch_pypi_versions(pkg, ctx).await;
        }
        Ok(vec![VersionInfo {
            version: "system".to_string(),
            released_at: None,
            prerelease: false,
            lts: true,
            download_url: None,
            checksum: None,
            metadata: HashMap::new(),
        }])
    }

    async fn is_installed(&self, version: &str, ctx: &RuntimeContext) -> Result<bool> {
        // 1. Check the vx-managed store first.
        //    Tools installed via `vx install` live in ~/.vx/store/<name>/<version>/
        //    and may NOT be on the system PATH, so which::which() would give a false
        //    negative.  Checking the store first avoids redundant install() calls on
        //    every `vx <tool>` invocation for already-installed tools.
        let runtime_dir = ctx.paths.runtime_store_dir(self.store_name());
        if runtime_dir.exists() {
            if version == "latest" {
                if let Ok(entries) = std::fs::read_dir(&runtime_dir) {
                    for entry in entries.filter_map(|entry| entry.ok()) {
                        let path = entry.path();
                        let Some(installed_version) = entry.file_name().to_str().map(str::to_owned)
                        else {
                            continue;
                        };
                        if path.is_dir()
                            && self
                                .managed_installation_is_complete(&installed_version, &path, ctx)
                                .await
                        {
                            return Ok(true);
                        }
                    }
                }
            } else {
                let install_dir = runtime_dir.join(version);
                if install_dir.is_dir()
                    && self
                        .managed_installation_is_complete(version, &install_dir, ctx)
                        .await
                {
                    return Ok(true);
                }
            }
        }

        // 2. Fall back to system_paths glob search (for tools like MSVC cl.exe not on PATH).
        //    This is the primary mechanism by which providers declare "this tool lives at
        //    a known system path" — it is an explicit opt-in in provider.star.
        if !self.system_paths.is_empty() {
            return Ok(find_first_glob_match(&self.system_paths).is_some());
        }

        // 3. Fall back to PATH lookup only for tools that vx cannot install itself.
        //    A tool "cannot be installed by vx" when:
        //    - it has no download_url (download_url_fn returns None) AND
        //    - it has system install strategies (brew/apt/choco) rather than a direct download.
        //
        //    For tools that vx CAN install (like rust, node, go), skipping this step ensures
        //    that a system-installed version never masks a missing vx-managed installation,
        //    preventing the "is_installed=true but find_executable=None → reinstall loop" bug.
        //
        //    The heuristic: if the provider has install_strategies (system package manager),
        //    it's a system-managed tool and we should check system PATH.
        //    If it has a direct download path (download_url_fn), vx manages it exclusively.
        let is_vx_managed = self.download_url_fn.is_some()
            || self.install_layout_fn.is_some()
            || self.pip_package.is_some();

        if !is_vx_managed && which::which(&self.executable).is_ok() {
            return Ok(true);
        }

        Ok(false)
    }

    async fn installed_versions(&self, ctx: &RuntimeContext) -> Result<Vec<String>> {
        // 1. Check the vx-managed store first.
        //    Tools installed via `vx install` live in ~/.vx/store/<name>/<version>/
        //    and may not be on the system PATH yet.  Checking the store prevents
        //    companion tools (e.g. uv, prek) from being auto-reinstalled every time
        //    the project environment is prepared.
        let runtime_dir = ctx.paths.runtime_store_dir(self.store_name());
        if runtime_dir.exists() {
            let mut versions: Vec<String> = std::fs::read_dir(&runtime_dir)
                .ok()
                .map(|entries| {
                    entries
                        .filter_map(|e| e.ok())
                        .filter(|e| e.path().is_dir())
                        .filter_map(|e| e.file_name().into_string().ok())
                        .collect()
                })
                .unwrap_or_default();
            if !versions.is_empty() {
                // Newest first – mirrors the convention used by ProviderHandle.
                #[allow(clippy::unnecessary_sort_by)]
                versions.sort_by(|a, b| b.cmp(a));
                return Ok(versions);
            }
        }

        if self.store_name_override.is_some() {
            return Ok(vec![]);
        }

        // 2. Honor provider-declared system paths for tools such as MSVC that
        // are intentionally not added to the global PATH.
        if !self.system_paths.is_empty() && find_first_glob_match(&self.system_paths).is_some() {
            return Ok(vec!["system".to_string()]);
        }

        // 3. Fall back to system PATH detection.
        if which::which(&self.executable).is_ok() {
            if let Ok(Some(version)) = detection::detect_version(
                &self.executable,
                self.detection.as_ref().unwrap_or(&DetectionConfig {
                    command: format!("{} --version", self.executable),
                    pattern: String::new(),
                    system_paths: vec![],
                    env_hints: vec![],
                }),
            )
            .await
            {
                return Ok(vec![version]);
            }
            Ok(vec!["system".to_string()])
        } else {
            Ok(vec![])
        }
    }

    async fn get_executable_path_for_version(
        &self,
        version: &str,
        ctx: &RuntimeContext,
    ) -> Result<Option<std::path::PathBuf>> {
        let platform = Platform::current();
        let base_path = ctx.paths.version_store_dir(self.store_name(), version);
        // New layout: install directly to version dir; fallback to platform dir for old installs.
        let platform_dir = base_path.join(platform.as_str());
        let install_path = if base_path.exists() {
            base_path
        } else {
            platform_dir
        };
        if !ctx.fs.exists(&install_path) {
            return Ok(None);
        }

        if !self
            .rez_integrity_is_valid(version, &install_path, ctx)
            .await
        {
            return Ok(None);
        }

        #[cfg(feature = "rez-bundles")]
        if let Some(ref rez_bundle_fn) = self.rez_bundle_fn
            && let Ok(Some(request)) = rez_bundle_fn(version.to_string()).await
        {
            let repository = if request.repository.is_absolute() {
                request.repository.clone()
            } else {
                install_path.join(&request.repository)
            };
            let payload_present = request
                .required_package_path
                .as_ref()
                .is_none_or(|required| repository.join(required).is_file());
            if payload_present && request.bundle_schema_version == 1 {
                let resolve_request = vx_rez_adapter::ResolveRequest::new(
                    request.requirements.iter().map(String::as_str),
                )
                .package_paths([repository])
                .target(&request.platform, &request.architecture);
                if let Ok(resolved) = vx_rez_adapter::RezAdapter::new()
                    .resolve_env_async(&resolve_request)
                    .await
                {
                    let resolved_env: HashMap<String, String> =
                        resolved.environment.into_iter().collect();
                    if let Some(executable) =
                        resolve_on_environment_path(&request.program, &resolved_env)
                    {
                        return Ok(Some(executable));
                    }
                }
            }
        }

        // The provider's own `get_execute_path` wins over the layout-derived path:
        // `install_layout` describes where the downloaded artifact lands, which is not
        // necessarily what should be executed (Rust: `bin/rustup-init` vs `cargo/bin/rustup`).
        if let Some(path) = self.declared_execute_path(version, &install_path).await {
            return Ok(Some(path));
        }

        if let Some(ref layout_fn) = self.install_layout_fn
            && let Ok(Some(layout)) = layout_fn(version.to_string(), platform.clone()).await
        {
            let exe_path = self.resolve_exe_path_from_layout(&install_path, &layout);
            if self.layout_executable_exists(&install_path, &layout, ctx) {
                return Ok(Some(exe_path));
            }
        }

        let verification = self.verify_installation(version, &install_path, &platform);
        if verification.valid {
            Ok(verification.executable_path)
        } else {
            Ok(None)
        }
    }

    async fn download_url(&self, version: &str, platform: &Platform) -> Result<Option<String>> {
        if let Some(ref f) = self.download_url_fn {
            return f(version.to_string(), platform.clone()).await;
        }

        for strategy in &self.install_strategies {
            if let InstallStrategy::DirectDownload { url, platforms, .. } = strategy
                && (platforms.is_empty()
                    || platforms
                        .iter()
                        .any(|p| p.eq_ignore_ascii_case(platform.os_name())))
            {
                let url = url.replace("{version}", version);
                return Ok(Some(url));
            }
        }
        Ok(None)
    }

    async fn install(&self, version: &str, ctx: &RuntimeContext) -> Result<InstallResult> {
        self.install_impl(version, ctx).await
    }

    fn has_post_extract_hook(&self) -> bool {
        self.post_extract_fn.is_some()
    }

    /// Run the Starlark `post_extract` hook after a successful installation.
    ///
    /// The hook is wired up from `provider.star::post_extract(ctx, version, install_dir)`.
    /// For providers like Rust, this runs `rustup-init -y ...` so that `cargo`/`rustc`
    /// are fully installed into the vx store directory before the tool is used.
    async fn post_install(&self, version: &str, ctx: &RuntimeContext) -> Result<()> {
        let Some(ref post_extract_fn) = self.post_extract_fn else {
            return Ok(());
        };

        let platform = crate::platform::Platform::current();
        let store_name = self.store_name();
        // New layout: install_dir = ~/.vx/store/<store_name>/<version>/
        // (no platform subdirectory). Fall back to platform dir for old installs.
        let version_dir = ctx.paths.version_store_dir(store_name, version);
        let platform_dir = version_dir.join(platform.as_str());
        let install_dir = if version_dir.exists() {
            version_dir
        } else {
            platform_dir
        };

        tracing::debug!(
            "post_install: running post_extract hook for {}@{} in {}",
            self.name,
            version,
            install_dir.display()
        );

        let actions = post_extract_fn(
            version.to_string(),
            install_dir.to_string_lossy().to_string(),
        )
        .await?;

        if actions.is_empty() {
            return Ok(());
        }

        // Execute each post-extract action.
        // We re-use the same JSON format that the Starlark engine produces so we
        // don't need to import vx-starlark types here (that would create a cycle).
        for action in &actions {
            let action_type = action
                .get("type")
                .and_then(|t| t.as_str())
                .unwrap_or("unknown");

            match action_type {
                "run_nsis_installer" => {
                    let executable = action
                        .get("executable")
                        .and_then(|value| value.as_str())
                        .ok_or_else(|| {
                            anyhow::anyhow!("post_install: NSIS action requires an executable")
                        })?;
                    let destination = action
                        .get("install_dir")
                        .and_then(|value| value.as_str())
                        .ok_or_else(|| {
                            anyhow::anyhow!("post_install: NSIS action requires an install_dir")
                        })?;
                    run_nsis_installer(executable, destination)?;
                }
                "create_shim" => {
                    let name = action.get("name").and_then(|v| v.as_str()).ok_or_else(|| {
                        anyhow::anyhow!("post_install: create_shim requires a name")
                    })?;
                    anyhow::ensure!(
                        !name.is_empty()
                            && name != "."
                            && name != ".."
                            && !name.contains(['/', '\\']),
                        "post_install: invalid shim name '{name}'"
                    );
                    let target =
                        action
                            .get("target")
                            .and_then(|v| v.as_str())
                            .ok_or_else(|| {
                                anyhow::anyhow!("post_install: create_shim requires a target")
                            })?;
                    anyhow::ensure!(!target.is_empty(), "post_install: shim target is empty");
                    // Path::join keeps absolute descriptor paths intact. Relative
                    // targets and output directories are rooted in this install.
                    let target = install_dir.join(target);
                    let shim_dir = action
                        .get("shim_dir")
                        .and_then(|v| v.as_str())
                        .map(|dir| install_dir.join(dir))
                        .or_else(|| target.parent().map(Path::to_path_buf))
                        .ok_or_else(|| {
                            anyhow::anyhow!("post_install: shim target has no parent")
                        })?;
                    let args: Vec<&str> = action
                        .get("args")
                        .and_then(|v| v.as_array())
                        .map(|values| {
                            values
                                .iter()
                                .map(|value| {
                                    value.as_str().ok_or_else(|| {
                                        anyhow::anyhow!(
                                            "post_install: shim arguments must be strings"
                                        )
                                    })
                                })
                                .collect::<Result<Vec<_>>>()
                        })
                        .transpose()?
                        .unwrap_or_default();
                    crate::Shim::new(name, target)
                        .with_args(&args)
                        .create_all(&shim_dir, &platform)?;
                }
                "set_permissions" => {
                    // Only meaningful on Unix; skip on Windows.
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if let Some(path_str) = action.get("path").and_then(|p| p.as_str()) {
                            let full = install_dir.join(path_str);
                            if let Some(mode_str) = action.get("mode").and_then(|m| m.as_str()) {
                                let mode = u32::from_str_radix(mode_str, 8).unwrap_or(0o755);
                                if let Err(e) = std::fs::set_permissions(
                                    &full,
                                    std::fs::Permissions::from_mode(mode),
                                ) {
                                    tracing::warn!(
                                        "post_install: set_permissions failed for {}: {}",
                                        full.display(),
                                        e
                                    );
                                }
                            }
                        }
                    }
                }
                "run_command" => {
                    if let Some(cmd_str) = action.get("command").and_then(|c| c.as_str()) {
                        let args: Vec<String> = action
                            .get("args")
                            .and_then(|a| a.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                    .collect()
                            })
                            .unwrap_or_default();

                        let env_map: std::collections::HashMap<String, String> = action
                            .get("env")
                            .and_then(|e| e.as_object())
                            .map(|obj| {
                                obj.iter()
                                    .filter_map(|(k, v)| {
                                        v.as_str().map(|s| (k.clone(), s.to_string()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();

                        let on_failure = action
                            .get("on_failure")
                            .and_then(|f| f.as_str())
                            .unwrap_or("ignore");

                        tracing::debug!(
                            "post_install: run_command {} {:?} (on_failure={})",
                            cmd_str,
                            args,
                            on_failure
                        );

                        let mut cmd = std::process::Command::new(cmd_str);
                        cmd.args(&args);
                        // Installation diagnostics must not corrupt structured
                        // command output. Forward both streams without buffering.
                        cmd.stdout(std::io::stderr());
                        cmd.stderr(std::process::Stdio::inherit());
                        if let Some(dir) = action.get("working_dir").and_then(|v| v.as_str()) {
                            cmd.current_dir(install_dir.join(dir));
                        }
                        for (k, v) in &env_map {
                            cmd.env(k, v);
                        }

                        match cmd.status() {
                            Ok(status) if status.success() => {}
                            Ok(status) => {
                                let msg = format!(
                                    "post_install: command '{}' exited with {}",
                                    cmd_str, status
                                );
                                if on_failure == "error" {
                                    return Err(anyhow::anyhow!("{}", msg));
                                } else {
                                    tracing::warn!("{}", msg);
                                }
                            }
                            Err(e) => {
                                let msg =
                                    format!("post_install: failed to run '{}': {}", cmd_str, e);
                                if on_failure == "error" {
                                    return Err(anyhow::anyhow!("{}", msg));
                                } else {
                                    tracing::warn!("{}", msg);
                                }
                            }
                        }
                    }
                }
                other => {
                    tracing::debug!("post_install: unknown action type '{}', skipping", other);
                }
            }
        }

        Ok(())
    }

    fn normalize_config(&self) -> Option<&NormalizeConfig> {
        self.normalize.as_ref()
    }

    fn get_shell_path(
        &self,
        shell_name: &str,
        version: &str,
        ctx: &RuntimeContext,
    ) -> Option<std::path::PathBuf> {
        shell::get_shell_path(
            shell_name,
            &self.shells,
            &self.executable,
            self.store_name(),
            version,
            self.detection.as_ref(),
            ctx,
        )
    }

    fn provided_shells(&self) -> Vec<&'static str> {
        vec![]
    }
}

// ============================================================================
// Private helpers
// ============================================================================

/// NSIS parses `/D=` from the raw tail rather than the normal Windows argv.
/// Keep that exception confined to this typed installer action.
fn run_nsis_installer(executable: &str, install_dir: &str) -> Result<()> {
    #[cfg(not(windows))]
    {
        let _ = (executable, install_dir);
        anyhow::bail!("post_install: NSIS installers are supported only on Windows");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        anyhow::ensure!(
            Path::new(install_dir).is_absolute() && !install_dir.contains(['"', '\0', '\r', '\n']),
            "post_install: NSIS install_dir must be absolute and contain no double quotes, NUL, CR, or LF"
        );
        anyhow::ensure!(
            Path::new(executable).is_absolute()
                && Path::new(executable)
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("exe")),
            "post_install: NSIS executable must be an absolute .exe path"
        );
        let status = std::process::Command::new(executable)
            .args(["/S", "/currentuser"])
            // This is native CreateProcess input, never shell source. NSIS
            // requires /D= to be last and unquoted even for paths with spaces.
            .raw_arg(format!("/D={install_dir}"))
            .status()
            .with_context(|| {
                format!("post_install: failed to run NSIS installer '{executable}'")
            })?;
        anyhow::ensure!(
            status.success(),
            "post_install: NSIS installer exited with {status}"
        );
        Ok(())
    }
}

/// Check if a package manager is available on the system.
async fn is_package_manager_available(manager: &str) -> bool {
    match manager {
        "choco" | "chocolatey" => which::which("choco").is_ok(),
        "winget" => which::which("winget").is_ok(),
        "scoop" => which::which("scoop").is_ok(),
        "brew" | "homebrew" => which::which("brew").is_ok(),
        "apt" | "apt-get" => which::which("apt").is_ok() || which::which("apt-get").is_ok(),
        "yum" => which::which("yum").is_ok(),
        "dnf" => which::which("dnf").is_ok(),
        "pacman" => which::which("pacman").is_ok(),
        "zypper" => which::which("zypper").is_ok(),
        "apk" => which::which("apk").is_ok(),
        _ => false,
    }
}

/// Fetch available versions from PyPI for a pip package.
async fn fetch_pypi_versions(pkg: &str, ctx: &RuntimeContext) -> Result<Vec<VersionInfo>> {
    let url = format!("https://pypi.org/pypi/{}/json", pkg);
    if let Ok(resp) = ctx.http.get_json_value(&url).await {
        let mut versions = Vec::new();
        if let Some(releases) = resp.get("releases").and_then(|v| v.as_object()) {
            for (ver, files) in releases {
                if files.as_array().map(|a| a.is_empty()).unwrap_or(true) {
                    continue;
                }
                let prerelease = ver.contains('a')
                    || ver.contains('b')
                    || ver.contains("rc")
                    || ver.contains("dev");
                versions.push(VersionInfo {
                    version: ver.clone(),
                    released_at: None,
                    prerelease,
                    lts: false,
                    download_url: None,
                    checksum: None,
                    metadata: HashMap::new(),
                });
            }
        }
        versions.sort_by(|a, b| {
            let parse = |v: &str| -> Vec<u64> {
                v.split(|c: char| !c.is_ascii_digit())
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.parse::<u64>().ok())
                    .collect()
            };
            parse(&b.version).cmp(&parse(&a.version))
        });
        return Ok(versions);
    }
    Ok(vec![])
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_install_strategy_priority() {
        let strategy = InstallStrategy::PackageManager {
            manager: "choco".to_string(),
            package: "git".to_string(),
            params: None,
            install_args: None,
            priority: 80,
            platforms: vec!["windows".to_string()],
        };
        assert_eq!(strategy.priority(), 80);
    }

    #[test]
    fn test_install_strategy_platform_filter() {
        let strategy = InstallStrategy::PackageManager {
            manager: "brew".to_string(),
            package: "git".to_string(),
            params: None,
            install_args: None,
            priority: 90,
            platforms: vec!["macos".to_string(), "linux".to_string()],
        };

        let macos = Platform::new(crate::Os::MacOS, crate::Arch::Aarch64);
        let windows = Platform::new(crate::Os::Windows, crate::Arch::X86_64);

        assert!(strategy.matches_platform(&macos));
        assert!(!strategy.matches_platform(&windows));
    }

    #[test]
    fn test_manifest_runtime_builder() {
        let runtime = ManifestDrivenRuntime::new("fd", "mytools", ProviderSource::BuiltIn)
            .with_description("A simple, fast alternative to find")
            .with_executable("fd")
            .with_alias("fd-find")
            .with_strategy(InstallStrategy::PackageManager {
                manager: "brew".to_string(),
                package: "fd".to_string(),
                params: None,
                install_args: None,
                priority: 90,
                platforms: vec![],
            });

        assert_eq!(runtime.name(), "fd");
        assert_eq!(runtime.description(), "A simple, fast alternative to find");
        assert_eq!(runtime.install_strategies.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn test_find_msvc_cl_prefers_spectre_toolchain() {
        let temp = tempfile::tempdir().expect("temp dir should be created");
        let root = temp.path();

        // Toolchain without Spectre-mitigated libraries.
        let old_cl = root
            .join("MSVC")
            .join("14.36.32532")
            .join("bin")
            .join("Hostx64")
            .join("x64")
            .join("cl.exe");
        std::fs::create_dir_all(old_cl.parent().expect("parent exists"))
            .expect("directories should be created");
        std::fs::write(&old_cl, b"").expect("cl.exe should be created");

        // Toolchain with Spectre-mitigated libraries.
        let new_cl = root
            .join("MSVC")
            .join("14.44.35207")
            .join("bin")
            .join("Hostx64")
            .join("x64")
            .join("cl.exe");
        std::fs::create_dir_all(new_cl.parent().expect("parent exists"))
            .expect("directories should be created");
        std::fs::write(&new_cl, b"").expect("cl.exe should be created");
        std::fs::create_dir_all(
            root.join("MSVC")
                .join("14.44.35207")
                .join("lib")
                .join("spectre")
                .join("x64"),
        )
        .expect("spectre lib directory should be created");

        let root_fwd = root
            .to_string_lossy()
            .to_string()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let pattern = format!("{root_fwd}/MSVC/*/bin/Hostx64/x64/cl.exe");
        let patterns = vec![pattern];

        // The Spectre-capable toolchain must be preferred over the spectre-less one.
        assert_eq!(
            find_msvc_cl(&patterns, false).as_deref(),
            Some(new_cl.as_path())
        );
        // Explicitly requiring Spectre still resolves the Spectre-capable toolchain.
        assert_eq!(
            find_msvc_cl(&patterns, true).as_deref(),
            Some(new_cl.as_path())
        );
    }

    #[cfg(windows)]
    #[test]
    fn test_find_msvc_cl_requires_spectre_when_none_available() {
        let temp = tempfile::tempdir().expect("temp dir should be created");
        let root = temp.path();

        let cl = root
            .join("MSVC")
            .join("14.36.32532")
            .join("bin")
            .join("Hostx64")
            .join("x64")
            .join("cl.exe");
        std::fs::create_dir_all(cl.parent().expect("parent exists"))
            .expect("directories should be created");
        std::fs::write(&cl, b"").expect("cl.exe should be created");

        let root_fwd = root
            .to_string_lossy()
            .to_string()
            .replace(std::path::MAIN_SEPARATOR, "/");
        let pattern = format!("{root_fwd}/MSVC/*/bin/Hostx64/x64/cl.exe");
        let patterns = vec![pattern];

        // Without a Spectre requirement the plain toolchain is still usable.
        assert_eq!(
            find_msvc_cl(&patterns, false).as_deref(),
            Some(cl.as_path())
        );
        // With a Spectre requirement and none available, resolution fails.
        assert!(find_msvc_cl(&patterns, true).is_none());
    }
}
