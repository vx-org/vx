//! Abstract traits for dependency injection
//!
//! These traits allow mocking external dependencies for testing.

use anyhow::Result;
use async_trait::async_trait;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// HTTP client abstraction for testability
#[async_trait]
#[allow(async_fn_in_trait)]
pub trait HttpClient: Send + Sync {
    /// Perform a GET request and return the response body as string
    async fn get(&self, url: &str) -> Result<String>;

    /// Perform a GET request and return the response body as JSON Value
    async fn get_json_value(&self, url: &str) -> Result<serde_json::Value>;

    /// Download a file to the specified path
    async fn download(&self, url: &str, dest: &Path) -> Result<()>;

    /// Download a file with progress callback (total_bytes, downloaded_bytes)
    async fn download_with_progress(
        &self,
        url: &str,
        dest: &Path,
        on_progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> Result<()>;

    /// Download a file with caching support
    ///
    /// If the file is already cached, it will be copied from cache.
    /// Otherwise, downloads and stores in cache for future use.
    ///
    /// Returns true if served from cache, false if downloaded.
    async fn download_cached(&self, url: &str, dest: &Path) -> Result<bool> {
        // Default implementation: just download without caching
        self.download(url, dest).await?;
        Ok(false)
    }

    /// Check if a URL is cached
    fn is_cached(&self, _url: &str) -> bool {
        false
    }
}

/// File system abstraction for testability
pub trait FileSystem: Send + Sync {
    /// Check if a path exists
    fn exists(&self, path: &Path) -> bool;

    /// Check if a path is a directory
    fn is_dir(&self, path: &Path) -> bool;

    /// Check if a path is a file
    fn is_file(&self, path: &Path) -> bool;

    /// Create a directory and all parent directories
    fn create_dir_all(&self, path: &Path) -> Result<()>;

    /// Remove a directory and all its contents
    fn remove_dir_all(&self, path: &Path) -> Result<()>;

    /// Remove a file
    fn remove_file(&self, path: &Path) -> Result<()>;

    /// Read directory contents
    fn read_dir(&self, path: &Path) -> Result<Vec<PathBuf>>;

    /// Read file contents as string
    fn read_to_string(&self, path: &Path) -> Result<String>;

    /// Read file contents as bytes
    fn read(&self, path: &Path) -> Result<Vec<u8>>;

    /// Write string to file
    fn write(&self, path: &Path, content: &str) -> Result<()>;

    /// Write bytes to file
    fn write_bytes(&self, path: &Path, content: &[u8]) -> Result<()>;

    /// Copy a file
    fn copy(&self, from: &Path, to: &Path) -> Result<()>;

    /// Create a hard link
    fn hard_link(&self, src: &Path, dst: &Path) -> Result<()>;

    /// Create a symbolic link
    fn symlink(&self, src: &Path, dst: &Path) -> Result<()>;

    /// Set file permissions (Unix only)
    #[cfg(unix)]
    fn set_permissions(&self, path: &Path, mode: u32) -> Result<()>;
}

/// Command executor abstraction for testability
#[async_trait]
#[allow(async_fn_in_trait)]
pub trait CommandExecutor: Send + Sync {
    /// Execute a command and return the result
    async fn execute(
        &self,
        program: &str,
        args: &[String],
        working_dir: Option<&Path>,
        env: &HashMap<String, String>,
        capture_output: bool,
    ) -> Result<crate::types::ExecutionResult>;

    /// Check if a program exists in PATH
    fn which(&self, program: &str) -> Option<PathBuf>;
}

/// Core path provider with essential vx directory paths.
///
/// This trait contains only the fundamental paths needed by most components.
/// Implement this when you don't need ecosystem-specific paths (e.g., in unit
/// tests that only touch the store or cache directories).
pub trait CorePathProvider: Send + Sync {
    /// Get the VX home directory (~/.vx)
    fn vx_home(&self) -> PathBuf;

    /// Get the store directory (~/.vx/store)
    fn store_dir(&self) -> PathBuf;

    /// Get the environments directory (~/.vx/envs)
    fn envs_dir(&self) -> PathBuf;

    /// Get the bin directory (~/.vx/bin)
    fn bin_dir(&self) -> PathBuf;

    /// Get the cache directory (~/.vx/cache)
    fn cache_dir(&self) -> PathBuf;

    /// Get the config directory (~/.vx/config)
    fn config_dir(&self) -> PathBuf;

    /// Get the directory for a specific runtime in the store
    fn runtime_store_dir(&self, name: &str) -> PathBuf;

    /// Get the directory for a specific version of a runtime in the store
    fn version_store_dir(&self, name: &str, version: &str) -> PathBuf;

    /// Get the executable path for a specific version of a runtime
    fn executable_path(&self, name: &str, version: &str) -> PathBuf;

    /// Get the environment directory
    fn env_dir(&self, env_name: &str) -> PathBuf;
}

/// Full path provider extending [`CorePathProvider`] with ecosystem-specific paths.
///
/// Implement this for production path providers. Components that only need core
/// paths should accept `impl CorePathProvider` to avoid coupling to ecosystem
/// details (npm, pip, global packages).
pub trait PathProvider: CorePathProvider {
    // ========== npm-tools paths ==========

    /// Get the npm-tools directory (~/.vx/npm-tools)
    fn npm_tools_dir(&self) -> PathBuf;

    /// Get the npm-tools directory for a specific package
    fn npm_tool_dir(&self, package_name: &str) -> PathBuf;

    /// Get the npm-tools directory for a specific package version
    fn npm_tool_version_dir(&self, package_name: &str, version: &str) -> PathBuf;

    /// Get the bin directory for an npm tool
    fn npm_tool_bin_dir(&self, package_name: &str, version: &str) -> PathBuf;

    // ========== pip-tools paths ==========

    /// Get the pip-tools directory (~/.vx/pip-tools)
    fn pip_tools_dir(&self) -> PathBuf;

    /// Get the pip-tools directory for a specific package
    fn pip_tool_dir(&self, package_name: &str) -> PathBuf;

    /// Get the pip-tools directory for a specific package version
    fn pip_tool_version_dir(&self, package_name: &str, version: &str) -> PathBuf;

    /// Get the venv directory for a pip tool
    fn pip_tool_venv_dir(&self, package_name: &str, version: &str) -> PathBuf;

    /// Get the bin directory for a pip tool
    fn pip_tool_bin_dir(&self, package_name: &str, version: &str) -> PathBuf;

    // ========== RFC 0025: Global Package Isolation ==========

    /// Get the global packages directory (~/.vx/packages)
    fn packages_dir(&self) -> PathBuf;

    /// Get the global shims directory (~/.vx/shims)
    fn shims_dir(&self) -> PathBuf;

    /// Get the packages registry file path (~/.vx/config/global-packages.json)
    fn packages_registry_file(&self) -> PathBuf;

    /// Get the package directory for a specific ecosystem
    fn ecosystem_packages_dir(&self, ecosystem: &str) -> PathBuf;

    /// Get the package directory for a specific global package
    fn global_package_dir(&self, ecosystem: &str, package: &str, version: &str) -> PathBuf;

    /// Get the bin directory for a global package
    fn global_package_bin_dir(&self, ecosystem: &str, package: &str, version: &str) -> PathBuf;
}

/// Installer abstraction for testability
#[async_trait]
#[allow(async_fn_in_trait)]
pub trait Installer: Send + Sync {
    /// Extract an archive to a directory
    async fn extract(&self, archive: &Path, dest: &Path) -> Result<()>;

    /// Download and extract in one operation
    async fn download_and_extract(&self, url: &str, dest: &Path) -> Result<()>;

    /// Download and install with layout configuration (RFC 0019)
    ///
    /// This method accepts layout metadata to handle file renaming, moving, and permissions.
    /// Implementations accepting `sha256` must verify downloaded and cached bytes
    /// before extraction. The default implementation rejects that contract.
    /// If not implemented, falls back to `download_and_extract`.
    async fn download_with_layout(
        &self,
        url: &str,
        dest: &Path,
        metadata: &std::collections::HashMap<String, String>,
    ) -> Result<()> {
        if crate::manifest_runtime::integrity::has_integrity_metadata(metadata) {
            anyhow::bail!("This installer does not support fixed artifact integrity verification");
        }
        // Default implementation - use metadata for post-processing
        self.download_and_extract(url, dest).await?;

        // Handle strip_prefix for archive extraction
        // This moves contents from a nested directory to the root of dest.
        //
        // When strip_prefix is a non-empty string, strip that exact prefix.
        // When strip_prefix is an empty string "", auto-detect: if there is exactly
        // one top-level directory in dest, strip it (this is the common case for
        // GitHub release archives like `tool-x86_64-linux-gnu/tool`).
        if let Some(strip_prefix) = metadata.get("strip_prefix") {
            let prefix_dir = if strip_prefix.is_empty() {
                // Auto-detect: check if dest contains exactly one directory and nothing else
                let entries: Vec<_> = std::fs::read_dir(dest)?.filter_map(|e| e.ok()).collect();
                if entries.len() == 1 && entries[0].path().is_dir() {
                    Some(entries[0].path())
                } else {
                    None
                }
            } else {
                let p = dest.join(strip_prefix);
                if p.exists() && p.is_dir() {
                    Some(p)
                } else {
                    None
                }
            };

            if let Some(prefix_dir) = prefix_dir {
                // Move all contents from prefix_dir to dest
                for entry in std::fs::read_dir(&prefix_dir)? {
                    let entry = entry?;
                    let source = entry.path();
                    let target = dest.join(entry.file_name());

                    // Remove target if it exists (shouldn't normally happen)
                    if target.exists() {
                        if target.is_dir() {
                            let _ = std::fs::remove_dir_all(&target);
                        } else {
                            let _ = std::fs::remove_file(&target);
                        }
                    }

                    // Move (rename) the entry
                    std::fs::rename(&source, &target)?;
                }

                // Remove the now-empty prefix directory
                let _ = std::fs::remove_dir(&prefix_dir);
            }
        }

        // Apply layout transformations if metadata is provided
        if let (Some(target_name), Some(target_dir)) =
            (metadata.get("target_name"), metadata.get("target_dir"))
        {
            let target_path = dest.join(target_dir).join(target_name);

            // Determine the source file path.
            //
            // Case 1: explicit source_name (e.g. rust provider: rustup-init-1.29.0-...)
            // Case 2: no source_name — single-binary download where the downloaded file
            //   was placed in target_dir with its original name (e.g. kind-darwin-arm64).
            //   In that case we look for ANY file in target_dir that is not target_name.
            let source_path = if let Some(source_name) = metadata.get("source_name") {
                Some(dest.join(target_dir).join(source_name))
            } else if !target_path.exists() {
                // Scan target_dir for the single file placed there by download_and_extract
                std::fs::read_dir(dest.join(target_dir))
                    .ok()
                    .and_then(|entries| {
                        entries
                            .filter_map(|e| e.ok())
                            .filter(|e| e.path().is_file())
                            .find(|e| {
                                e.file_name().to_string_lossy().as_ref() != target_name.as_str()
                            })
                            .map(|e| e.path())
                    })
            } else {
                None
            };

            if let Some(source_path) = source_path
                && source_path.exists()
                && source_path != target_path
            {
                // On Windows, rename might fail if target exists, so remove target first
                if target_path.exists() {
                    let _ = std::fs::remove_file(&target_path);
                }

                // Try rename first (atomic on same filesystem)
                if std::fs::rename(&source_path, &target_path).is_err() {
                    // Fallback to copy + delete
                    std::fs::copy(&source_path, &target_path)?;
                    let _ = std::fs::remove_file(&source_path);
                }

                // Set permissions if specified
                #[cfg(unix)]
                if let Some(perm_str) = metadata.get("target_permissions") {
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(mode) = u32::from_str_radix(perm_str, 8) {
                        let mut perms = std::fs::metadata(&target_path)?.permissions();
                        perms.set_mode(mode);
                        std::fs::set_permissions(&target_path, perms)?;
                    }
                }
            }
        }

        Ok(())
    }
}
