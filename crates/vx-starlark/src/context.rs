//! ProviderContext - The API bridge between Starlark scripts and vx
//!
//! This module provides the `ProviderContext` struct that is injected into
//! Starlark scripts, giving them access to vx capabilities through a
//! sandboxed API.

use crate::error::{Error, Result};
use crate::sandbox::SandboxConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Platform information exposed to Starlark scripts
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlatformInfo {
    /// Operating system: "windows", "macos", "linux"
    pub os: String,
    /// Architecture: "x64", "arm64", "x86"
    pub arch: String,
    /// Full target triple: "x86_64-pc-windows-msvc"
    pub target: String,
}

impl PlatformInfo {
    /// Create platform info from the current system
    pub fn current() -> Self {
        Self {
            os: Self::detect_os(),
            arch: Self::detect_arch(),
            target: Self::detect_target(),
        }
    }

    /// Create platform info from a [`vx_runtime::Platform`].
    ///
    /// Maps the runtime platform enums to the string values expected by
    /// `provider.star` scripts (`ctx.platform.os` / `ctx.platform.arch`), e.g.
    /// `Os::MacOS` maps to `"macos"` (not `"darwin"`).
    ///
    /// Used by `vx lock` to generate per-platform download URLs: the download
    /// URL closure overrides `ctx.platform` with the requested target platform
    /// before evaluating the script's `download_url(ctx, version)` function.
    pub fn from_runtime_platform(platform: &vx_runtime::Platform) -> Self {
        let os = match platform.os {
            vx_runtime::Os::Windows => "windows",
            vx_runtime::Os::MacOS => "macos",
            vx_runtime::Os::Linux => "linux",
            vx_runtime::Os::FreeBSD => "freebsd",
            vx_runtime::Os::Unknown => "unknown",
        };
        let arch = match platform.arch {
            vx_runtime::Arch::X86_64 => "x64",
            vx_runtime::Arch::Aarch64 => "arm64",
            vx_runtime::Arch::Arm => "arm",
            vx_runtime::Arch::Armv7 => "armv7",
            vx_runtime::Arch::X86 => "x86",
            vx_runtime::Arch::PowerPC64 => "ppc64",
            vx_runtime::Arch::PowerPC64LE => "ppc64le",
            vx_runtime::Arch::S390x => "s390x",
            vx_runtime::Arch::Riscv64 => "riscv64",
            vx_runtime::Arch::Unknown => "unknown",
        };
        let arch_triple = match platform.arch {
            vx_runtime::Arch::X86_64 => "x86_64",
            vx_runtime::Arch::Aarch64 => "aarch64",
            vx_runtime::Arch::Arm => "arm",
            vx_runtime::Arch::Armv7 => "armv7",
            vx_runtime::Arch::X86 => "i686",
            vx_runtime::Arch::PowerPC64 => "powerpc64",
            vx_runtime::Arch::PowerPC64LE => "powerpc64le",
            vx_runtime::Arch::S390x => "s390x",
            vx_runtime::Arch::Riscv64 => "riscv64",
            vx_runtime::Arch::Unknown => "unknown",
        };
        let os_triple = match platform.os {
            vx_runtime::Os::Windows => "pc-windows-msvc",
            vx_runtime::Os::MacOS => "apple-darwin",
            vx_runtime::Os::Linux => {
                if platform.libc.is_musl() {
                    "unknown-linux-musl"
                } else {
                    "unknown-linux-gnu"
                }
            }
            vx_runtime::Os::FreeBSD => "unknown-freebsd",
            vx_runtime::Os::Unknown => "unknown",
        };
        Self {
            os: os.to_string(),
            arch: arch.to_string(),
            target: format!("{}-{}", arch_triple, os_triple),
        }
    }

    fn detect_os() -> String {
        if cfg!(target_os = "windows") {
            "windows".to_string()
        } else if cfg!(target_os = "macos") {
            "macos".to_string()
        } else if cfg!(target_os = "linux") {
            "linux".to_string()
        } else {
            "unknown".to_string()
        }
    }

    fn detect_arch() -> String {
        if cfg!(target_arch = "x86_64") {
            "x64".to_string()
        } else if cfg!(target_arch = "aarch64") {
            "arm64".to_string()
        } else if cfg!(target_arch = "x86") {
            "x86".to_string()
        } else {
            "unknown".to_string()
        }
    }

    fn detect_target() -> String {
        // Get target at runtime
        std::env::var("TARGET").unwrap_or_else(|_| {
            // Fallback to compile-time target triple
            if cfg!(target_arch = "x86_64") {
                if cfg!(target_os = "windows") {
                    "x86_64-pc-windows-msvc".to_string()
                } else if cfg!(target_os = "macos") {
                    "x86_64-apple-darwin".to_string()
                } else {
                    "x86_64-unknown-linux-gnu".to_string()
                }
            } else if cfg!(target_arch = "aarch64") {
                if cfg!(target_os = "macos") {
                    "aarch64-apple-darwin".to_string()
                } else {
                    "aarch64-unknown-linux-gnu".to_string()
                }
            } else {
                "unknown".to_string()
            }
        })
    }
}

/// Version information returned by fetch_versions
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionInfo {
    /// Version string (e.g., "20.0.0")
    pub version: String,
    /// Whether this is an LTS version
    pub lts: bool,
    /// Whether this is a stable version
    pub stable: bool,
    /// Release date (optional)
    pub date: Option<String>,
}

impl VersionInfo {
    /// Create a new version info
    pub fn new(version: impl Into<String>) -> Self {
        Self {
            version: version.into(),
            lts: false,
            stable: true,
            date: None,
        }
    }

    /// Mark as LTS version
    pub fn with_lts(mut self, lts: bool) -> Self {
        self.lts = lts;
        self
    }

    /// Mark as stable version
    pub fn with_stable(mut self, stable: bool) -> Self {
        self.stable = stable;
        self
    }

    /// Set release date
    pub fn with_date(mut self, date: impl Into<String>) -> Self {
        self.date = Some(date.into());
        self
    }
}

/// Installation result returned by install function
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstallResult {
    /// Whether installation was successful
    pub success: bool,
    /// Path to the installed runtime
    pub install_path: PathBuf,
    /// Path to the executable
    pub executable_path: Option<PathBuf>,
    /// Optional message
    pub message: Option<String>,
}

impl InstallResult {
    /// Create a successful install result
    pub fn success(install_path: PathBuf) -> Self {
        Self {
            success: true,
            install_path,
            executable_path: None,
            message: None,
        }
    }

    /// Create a failed install result
    pub fn failure(message: impl Into<String>) -> Self {
        Self {
            success: false,
            install_path: PathBuf::new(),
            executable_path: None,
            message: Some(message.into()),
        }
    }

    /// Set executable path
    pub fn with_executable(mut self, path: PathBuf) -> Self {
        self.executable_path = Some(path);
        self
    }

    /// Set message
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }
}

/// Execution preparation result
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExecutionPrep {
    /// Override the executable path
    pub executable_override: Option<PathBuf>,
    /// Whether the runtime is ready for execution
    pub ready: bool,
    /// Optional message
    pub message: Option<String>,
    /// Environment variables to set
    pub env: HashMap<String, String>,
    /// Paths to prepend to PATH
    pub path_prepend: Vec<PathBuf>,
}

impl ExecutionPrep {
    /// Create a ready execution prep
    pub fn ready() -> Self {
        Self {
            ready: true,
            ..Default::default()
        }
    }

    /// Create a not-ready execution prep
    pub fn not_ready(message: impl Into<String>) -> Self {
        Self {
            ready: false,
            message: Some(message.into()),
            ..Default::default()
        }
    }
}

/// Path management for provider context
#[derive(Debug, Clone)]
pub struct PathManager {
    /// Provider name
    pub provider_name: String,
    /// Version being processed
    pub version: Option<String>,
    /// VX home directory
    pub vx_home: PathBuf,
    /// Store directory
    pub store_dir: PathBuf,
    /// Cache directory
    pub cache_dir: PathBuf,
    /// Temp directory
    pub temp_dir: PathBuf,
}

impl PathManager {
    /// Create a new path manager
    pub fn new(provider_name: &str, vx_home: PathBuf) -> Self {
        let store_dir = vx_home.join("store");
        let cache_dir = vx_home.join("cache");
        let temp_dir = vx_home.join("tmp");

        Self {
            provider_name: provider_name.to_string(),
            version: None,
            vx_home,
            store_dir,
            cache_dir,
            temp_dir,
        }
    }

    /// Set the current version
    pub fn with_version(mut self, version: &str) -> Self {
        self.version = Some(version.to_string());
        self
    }

    /// Get the install directory for a specific version
    pub fn install_dir(&self, version: &str) -> PathBuf {
        self.store_dir.join(&self.provider_name).join(version)
    }

    /// Get the current install directory
    pub fn current_install_dir(&self) -> Option<PathBuf> {
        self.version.as_ref().map(|v| self.install_dir(v))
    }

    /// Get the cache directory for downloads
    pub fn download_cache(&self) -> PathBuf {
        self.cache_dir.join("downloads")
    }

    /// Get a temp directory for this provider
    pub fn provider_temp(&self) -> PathBuf {
        self.temp_dir.join(&self.provider_name)
    }
}

/// The main context object exposed to Starlark scripts
///
/// This provides the `ctx` object that scripts use to interact with vx.
/// All methods are sandboxed according to the configured `SandboxConfig`.
#[derive(Debug)]
pub struct ProviderContext {
    /// Platform information
    pub platform: PlatformInfo,

    /// Path management
    pub paths: PathManager,

    /// Sandbox configuration
    pub sandbox: SandboxConfig,

    /// Environment variables
    pub env: HashMap<String, String>,

    /// Whether this is a dry run (no actual changes)
    pub dry_run: bool,

    /// Whether verbose logging is enabled
    pub verbose: bool,

    /// Provider description (exposed as ctx.description)
    pub description: String,

    /// Build tag / release date for the resolved version (e.g. "20240107" for python-build-standalone).
    /// Set by the Rust runtime when it resolves a version that has a `date` field.
    /// Exposed to Starlark as `vx_ctx.version_date`.
    pub version_date: Option<String>,

    /// Runtime name within a multi-runtime provider (e.g. "yazi" within "shell-tools").
    /// Exposed to Starlark as `ctx.runtime_name` so that providers can dispatch
    /// on the specific runtime being queried (e.g. fetch different GitHub repos).
    pub runtime_name: Option<String>,

    /// Optional explicit Rez bundle artifact source configured for this provider.
    pub rez_source: Option<vx_runtime::RezSourceInfo>,
}

impl ProviderContext {
    /// Create a new provider context
    pub fn new(provider_name: &str, vx_home: PathBuf) -> Self {
        Self {
            platform: PlatformInfo::current(),
            paths: PathManager::new(provider_name, vx_home),
            sandbox: SandboxConfig::default(),
            env: HashMap::new(),
            dry_run: false,
            verbose: false,
            description: String::new(),
            version_date: None,
            runtime_name: None,
            rez_source: None,
        }
    }

    /// Attach an explicit Rez bundle artifact source to this provider context.
    pub fn with_rez_source(mut self, source: vx_runtime::RezSourceInfo) -> Self {
        self.paths.provider_name = source.store_name.clone();
        self.rez_source = Some(source);
        self
    }

    /// Attach an optional Rez bundle artifact source to this provider context.
    pub fn with_rez_source_opt(mut self, source: Option<vx_runtime::RezSourceInfo>) -> Self {
        if let Some(source) = source {
            self = self.with_rez_source(source);
        }
        self
    }

    /// Set provider description
    pub fn with_description(mut self, description: &str) -> Self {
        self.description = description.to_string();
        self
    }

    /// Set sandbox configuration
    pub fn with_sandbox(mut self, sandbox: SandboxConfig) -> Self {
        self.sandbox = sandbox;
        self
    }

    /// Set version
    pub fn with_version(mut self, version: &str) -> Self {
        self.paths = self.paths.with_version(version);
        self
    }

    /// Set the build tag / release date for the resolved version.
    /// Used by providers like python-build-standalone where the download URL
    /// requires a date-based release tag (e.g. "20240107").
    pub fn with_version_date(mut self, date: impl Into<String>) -> Self {
        self.version_date = Some(date.into());
        self
    }

    /// Set the runtime name for multi-runtime providers.
    /// This allows providers like shell-tools to dispatch on the specific
    /// runtime being queried (e.g. fetch different GitHub repos for yazi vs starship).
    pub fn with_runtime_name(mut self, name: impl Into<String>) -> Self {
        self.runtime_name = Some(name.into());
        self
    }

    /// Override the platform exposed to scripts.
    ///
    /// Used when generating download URLs for a target platform other than
    /// the host (see [`PlatformInfo::from_runtime_platform`]).
    pub fn with_platform(mut self, platform: &PlatformInfo) -> Self {
        self.platform = platform.clone();
        self
    }

    /// Set environment variables
    pub fn with_env(mut self, env: HashMap<String, String>) -> Self {
        self.env = env;
        self
    }

    /// Set dry run mode
    pub fn with_dry_run(mut self, dry_run: bool) -> Self {
        self.dry_run = dry_run;
        self
    }

    /// Set verbose mode
    pub fn with_verbose(mut self, verbose: bool) -> Self {
        self.verbose = verbose;
        self
    }

    // === File System API ===

    /// Check if a path exists
    pub fn file_exists(&self, path: &PathBuf) -> Result<bool> {
        if !self.sandbox.is_path_allowed(path) {
            return Err(Error::FsAccessDenied { path: path.clone() });
        }
        Ok(path.exists())
    }

    /// Check if a directory exists
    pub fn dir_exists(&self, path: &PathBuf) -> Result<bool> {
        if !self.sandbox.is_path_allowed(path) {
            return Err(Error::FsAccessDenied { path: path.clone() });
        }
        Ok(path.exists() && path.is_dir())
    }

    /// Create a directory
    pub fn create_dir(&self, path: &PathBuf) -> Result<()> {
        if self.dry_run {
            return Ok(());
        }
        if !self.sandbox.is_path_allowed(path) {
            return Err(Error::FsAccessDenied { path: path.clone() });
        }
        std::fs::create_dir_all(path)?;
        Ok(())
    }

    /// Read a file
    pub fn read_file(&self, path: &PathBuf) -> Result<String> {
        if !self.sandbox.is_path_allowed(path) {
            return Err(Error::FsAccessDenied { path: path.clone() });
        }
        Ok(std::fs::read_to_string(path)?)
    }

    /// Write a file
    pub fn write_file(&self, path: &PathBuf, content: &str) -> Result<()> {
        if self.dry_run {
            return Ok(());
        }
        if !self.sandbox.is_path_allowed(path) {
            return Err(Error::FsAccessDenied { path: path.clone() });
        }
        std::fs::write(path, content)?;
        Ok(())
    }

    /// List directory contents
    pub fn list_dir(&self, path: &PathBuf) -> Result<Vec<PathBuf>> {
        if !self.sandbox.is_path_allowed(path) {
            return Err(Error::FsAccessDenied { path: path.clone() });
        }
        let entries = std::fs::read_dir(path)?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .collect();
        Ok(entries)
    }

    /// Remove a file or directory
    pub fn remove(&self, path: &PathBuf) -> Result<()> {
        if self.dry_run {
            return Ok(());
        }
        if !self.sandbox.is_path_allowed(path) {
            return Err(Error::FsAccessDenied { path: path.clone() });
        }
        if path.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
        Ok(())
    }

    // === Path Utilities ===

    /// Join path components
    pub fn path_join(&self, base: &Path, name: &str) -> PathBuf {
        base.join(name)
    }

    /// Get the parent directory
    pub fn path_parent(&self, path: &Path) -> Option<PathBuf> {
        path.parent().map(|p| p.to_path_buf())
    }

    /// Get the file name
    pub fn path_filename(&self, path: &Path) -> Option<String> {
        path.file_name()
            .and_then(|n| n.to_str().map(|s| s.to_string()))
    }

    /// Get the file extension
    pub fn path_extension(&self, path: &Path) -> Option<String> {
        path.extension()
            .and_then(|e| e.to_str().map(|s| s.to_string()))
    }

    // === String Utilities ===

    /// Join strings with a separator
    pub fn join_strings(&self, strings: &[String], separator: &str) -> String {
        strings.join(separator)
    }

    /// Split a string by separator
    pub fn split_string(&self, s: &str, separator: &str) -> Vec<String> {
        s.split(separator).map(|s| s.to_string()).collect()
    }

    /// Check if string matches a pattern
    pub fn matches(&self, s: &str, pattern: &str) -> bool {
        // Simple glob-like matching
        if pattern.contains('*') {
            let parts: Vec<&str> = pattern.split('*').collect();
            if parts.len() == 2 {
                let prefix = parts[0];
                let suffix = parts[1];
                s.starts_with(prefix) && s.ends_with(suffix)
            } else {
                s.contains(&pattern.replace('*', ""))
            }
        } else {
            s == pattern
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_platform_info_from_runtime_platform() {
        let macos = vx_runtime::Platform::new(vx_runtime::Os::MacOS, vx_runtime::Arch::Aarch64);
        let info = PlatformInfo::from_runtime_platform(&macos);
        assert_eq!(info.os, "macos");
        assert_eq!(info.arch, "arm64");
        assert_eq!(info.target, "aarch64-apple-darwin");

        let windows = vx_runtime::Platform::new(vx_runtime::Os::Windows, vx_runtime::Arch::X86_64);
        let info = PlatformInfo::from_runtime_platform(&windows);
        assert_eq!(info.os, "windows");
        assert_eq!(info.arch, "x64");
        assert_eq!(info.target, "x86_64-pc-windows-msvc");

        let linux = vx_runtime::Platform::new(vx_runtime::Os::Linux, vx_runtime::Arch::X86);
        let info = PlatformInfo::from_runtime_platform(&linux);
        assert_eq!(info.os, "linux");
        assert_eq!(info.arch, "x86");
        assert_eq!(info.target, "i686-unknown-linux-gnu");

        let musl = vx_runtime::Platform::with_libc(
            vx_runtime::Os::Linux,
            vx_runtime::Arch::X86_64,
            vx_runtime::Libc::Musl,
        );
        let info = PlatformInfo::from_runtime_platform(&musl);
        assert_eq!(info.target, "x86_64-unknown-linux-musl");

        let gnu = vx_runtime::Platform::with_libc(
            vx_runtime::Os::Linux,
            vx_runtime::Arch::X86_64,
            vx_runtime::Libc::Gnu,
        );
        let info = PlatformInfo::from_runtime_platform(&gnu);
        assert_eq!(info.target, "x86_64-unknown-linux-gnu");
    }
}
