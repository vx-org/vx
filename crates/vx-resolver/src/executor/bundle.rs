//! Offline Bundle Support
//!
//! This module provides functionality for executing tools from local bundles
//! when network connectivity is unavailable or when forced offline mode is enabled.

use crate::Result;
use std::collections::HashMap;
use std::path::{Component, PathBuf};
use std::process::Stdio;
use tokio::process::Command;
use tracing::{debug, info};
use vx_paths::project::{PROJECT_VX_DIR, find_vx_config};

use super::pipeline::error::ExecuteError;

// Re-export from vx_runtime_core for convenience
pub use vx_runtime_core::exit_code_from_status;

/// Bundle directory name within .vx
pub const BUNDLE_DIR: &str = "bundle";

/// Bundle manifest file name
pub const BUNDLE_MANIFEST: &str = "manifest.json";

/// Context for using a bundled tool
#[derive(Debug, Clone)]
pub struct BundleContext {
    /// Project root directory
    pub project_root: PathBuf,
    /// Tool name
    pub tool_name: String,
    /// Tool version
    pub version: String,
    /// Full path to executable
    pub executable: PathBuf,
}

/// Bundle manifest containing metadata about the bundled environment
#[derive(Debug, Clone, serde::Deserialize)]
pub struct BundleManifest {
    /// Manifest version (1 = legacy single-platform, 2 = multi-platform)
    #[serde(default = "default_manifest_version")]
    pub version: u32,
    /// All platforms included in this bundle
    #[serde(default)]
    pub platforms: Vec<String>,
    /// Bundled tools with their versions
    pub tools: HashMap<String, BundledToolInfo>,
}

fn default_manifest_version() -> u32 {
    1
}

/// Information about a bundled tool
#[derive(Debug, Clone, serde::Deserialize)]
pub struct BundledToolInfo {
    /// Resolved version
    pub version: String,
    /// Legacy path (for v1 manifests)
    #[serde(default)]
    pub path: String,
    /// Platform-specific paths (for v2 manifests)
    #[serde(default)]
    pub platform_paths: HashMap<String, String>,
    /// Platform-specific deterministic SHA-256 tree digests (`sha256:<hex>`)
    #[serde(default)]
    pub platform_digests: HashMap<String, String>,
    /// Locked/verified artifact SHA-256 checksum
    #[serde(default)]
    pub checksum: Option<String>,
    /// Immutable Rez build/release tag when bundled from a Rez source
    #[serde(default)]
    pub rez_build: Option<String>,
    /// Portable Rez source identity hash when bundled from a Rez source
    #[serde(default)]
    pub rez_source_id: Option<String>,
}

impl BundledToolInfo {
    /// Get the path for a specific platform
    pub fn path_for_platform(&self, platform: &str) -> Option<&str> {
        // First try platform-specific path
        if let Some(path) = self.platform_paths.get(platform) {
            return Some(path.as_str());
        }
        // Fall back to legacy single path (for v1 manifests)
        if !self.path.is_empty() {
            return Some(&self.path);
        }
        None
    }
}

impl BundleManifest {
    /// Check if this bundle supports a specific platform
    pub fn supports_platform(&self, platform: &str) -> bool {
        if self.platforms.is_empty() {
            // v1 manifest - assume it supports current platform
            true
        } else {
            self.platforms.contains(&platform.to_string())
        }
    }
}

/// Quick network connectivity check
///
/// Uses a fast DNS lookup to determine if the system has internet access.
/// Returns true if online, false if offline.
pub fn is_online() -> bool {
    use std::net::ToSocketAddrs;

    // Try multiple targets for reliability
    let targets = ["github.com:443", "nodejs.org:443", "pypi.org:443"];

    for target in targets {
        if let Ok(mut addrs) = target.to_socket_addrs()
            && addrs.next().is_some()
        {
            return true;
        }
    }

    false
}

/// Check if a bundle exists for the given project root
pub fn has_bundle(project_root: &std::path::Path) -> bool {
    let manifest_path = project_root
        .join(PROJECT_VX_DIR)
        .join(BUNDLE_DIR)
        .join(BUNDLE_MANIFEST);
    manifest_path.exists()
}

/// Return true if `version` is a supported bundle manifest schema version.
fn is_supported_manifest_version(version: u32) -> bool {
    version == 1 || version == 2
}

/// Reject absolute paths, drive prefixes, and parent-directory traversal in manifest paths.
fn is_safe_relative_bundle_path(rel: &str) -> bool {
    if rel.is_empty() || rel.contains(':') {
        return false;
    }
    if rel.split(['/', '\\']).any(|seg| seg == ".." || seg == ".") {
        return false;
    }
    let path = std::path::Path::new(rel);
    if path.is_absolute() {
        return false;
    }
    path.components().all(|c| matches!(c, Component::Normal(_)))
}

/// Load bundle manifest from the project
fn load_bundle_manifest(project_root: &std::path::Path) -> Option<BundleManifest> {
    let manifest_path = project_root
        .join(PROJECT_VX_DIR)
        .join(BUNDLE_DIR)
        .join(BUNDLE_MANIFEST);

    let content = std::fs::read_to_string(&manifest_path).ok()?;
    let manifest: BundleManifest = serde_json::from_str(&content).ok()?;
    if !is_supported_manifest_version(manifest.version) {
        debug!(
            "Unsupported bundle manifest version {} at {}",
            manifest.version,
            manifest_path.display()
        );
        return None;
    }
    Some(manifest)
}

/// Get current platform string (same format as bundle.rs)
fn current_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Get bundle store path for a tool, honoring manifest platform metadata and rejecting traversal.
/// Supports both v1 (single platform) and v2 (multi-platform) bundle structures.
fn get_bundle_tool_path(
    project_root: &std::path::Path,
    manifest: &BundleManifest,
    tool_name: &str,
    bundled_tool: &BundledToolInfo,
) -> Option<PathBuf> {
    let platform = current_platform();
    if !manifest.supports_platform(&platform) {
        debug!(
            "Bundle does not support current platform '{}' (available: {:?})",
            platform, manifest.platforms
        );
        return None;
    }

    let bundle_dir = project_root.join(PROJECT_VX_DIR).join(BUNDLE_DIR);

    // Prefer explicit manifest path for this platform.
    if let Some(rel_path) = bundled_tool.path_for_platform(&platform) {
        if !is_safe_relative_bundle_path(rel_path) {
            debug!(
                "Rejecting unsafe bundle path '{}' for tool '{}'",
                rel_path, tool_name
            );
            return None;
        }
        let candidate = bundle_dir.join(rel_path);
        return candidate.is_dir().then_some(candidate);
    }

    // For v2 manifests with platform metadata, refuse implicit fallback when the
    // requested tool has no entry for the current platform.
    if manifest.version >= 2 && !manifest.platforms.is_empty() {
        return None;
    }

    let base_path = bundle_dir
        .join("store")
        .join(tool_name)
        .join(&bundled_tool.version);

    // v2 structure: store/{tool}/{version}/{platform}/
    let platform_path = base_path.join(&platform);
    if platform_path.exists() {
        return Some(platform_path);
    }

    // v1 structure (legacy): store/{tool}/{version}/
    if base_path.exists()
        && let Ok(entries) = std::fs::read_dir(&base_path)
    {
        let subdirs: Vec<_> = entries
            .filter_map(|e| e.ok())
            .filter(|e| e.path().is_dir())
            .collect();

        let has_platform_subdirs = subdirs.iter().any(|d| {
            let name = d.file_name().to_string_lossy().to_string();
            name.contains('-')
                && (name.contains("windows") || name.contains("linux") || name.contains("macos"))
        });

        if has_platform_subdirs {
            debug!(
                "Bundle has platform-specific subdirectories but not for current platform: {}",
                platform
            );
            return None;
        }

        return Some(base_path);
    }

    None
}

fn candidate_exe_names(exe_name: &str) -> Vec<String> {
    #[cfg(windows)]
    {
        vec![
            format!("{exe_name}.exe"),
            format!("{exe_name}.cmd"),
            format!("{exe_name}.bat"),
            exe_name.to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        vec![exe_name.to_string()]
    }
}

fn find_exe_in_dir(base: &std::path::Path, exe_names: &[String]) -> Option<PathBuf> {
    for exe_name in exe_names {
        let exe_path = base.join(exe_name);
        if exe_path.exists() && exe_path.is_file() {
            return Some(exe_path);
        }
    }
    None
}

/// Find executable in bundle for a tool
///
/// Returns the full path to the executable if found in the bundle.
fn find_bundle_executable(
    project_root: &std::path::Path,
    manifest: &BundleManifest,
    bundle_entry_name: &str,
    bundled_tool: &BundledToolInfo,
    exe_name: &str,
) -> Option<PathBuf> {
    let bundle_tool_path =
        get_bundle_tool_path(project_root, manifest, bundle_entry_name, bundled_tool)?;
    let exe_names = candidate_exe_names(exe_name);

    // 1. Common top-level executable directories (including rustup cargo/bin and go/bin).
    let search_paths = ["bin", "Scripts", "cargo/bin", "go/bin", ""];
    for search_path in &search_paths {
        let base = if search_path.is_empty() {
            bundle_tool_path.clone()
        } else {
            bundle_tool_path.join(search_path)
        };
        if let Some(found) = find_exe_in_dir(&base, &exe_names) {
            return Some(found);
        }
    }

    // 2. Nested Rez package payload layout: {entry}/{version}/[bin|Scripts|payload/bin|payload].
    let rez_root = bundle_tool_path
        .join(bundle_entry_name)
        .join(&bundled_tool.version);
    if rez_root.is_dir() {
        for search_path in ["bin", "Scripts", "payload/bin", "payload", ""] {
            let base = if search_path.is_empty() {
                rez_root.clone()
            } else {
                rez_root.join(search_path)
            };
            if let Some(found) = find_exe_in_dir(&base, &exe_names) {
                return Some(found);
            }
        }
    }

    // 3. Single-level extracted archive subdirectories (e.g., node-v20.0.0-win-x64/).
    if let Ok(entries) = std::fs::read_dir(&bundle_tool_path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                for search_path in ["bin", "Scripts", "cargo/bin", "go/bin", ""] {
                    let base = if search_path.is_empty() {
                        path.clone()
                    } else {
                        path.join(search_path)
                    };
                    if let Some(found) = find_exe_in_dir(&base, &exe_names) {
                        return Some(found);
                    }
                }
            }
        }
    }

    None
}

/// Parent bundle package lookup for commonly bundled sub-executables.
fn bundled_parent_entry(tool_name: &str) -> Option<&'static str> {
    match tool_name {
        "rustc" | "cargo" | "rustup" | "rustfmt" | "clippy-driver" => Some("rust"),
        "gofmt" => Some("go"),
        "pip" | "pip3" => Some("python"),
        _ => None,
    }
}

/// Derive the relocated bundle tool root directory from a resolved executable path.
fn derive_bundle_tool_root(
    executable: &std::path::Path,
    project_root: &std::path::Path,
) -> Option<PathBuf> {
    let store_root = project_root
        .join(PROJECT_VX_DIR)
        .join(BUNDLE_DIR)
        .join("store");
    let rel = executable.strip_prefix(&store_root).ok()?;
    let parts: Vec<_> = rel.components().collect();
    // v2 layout: store/{tool}/{version}/{platform}/...
    if parts.len() >= 4 {
        let mut root = store_root.clone();
        root.push(parts[0]);
        root.push(parts[1]);
        root.push(parts[2]);
        if root.is_dir() {
            return Some(root);
        }
    }
    // v1 layout: store/{tool}/{version}/...
    if parts.len() >= 3 {
        let mut root = store_root;
        root.push(parts[0]);
        root.push(parts[1]);
        if root.is_dir() {
            return Some(root);
        }
    }
    None
}

/// Try to get bundle context for offline execution
///
/// Returns bundle information if:
/// 1. Network is offline (or force_offline is true)
/// 2. Bundle exists in the project
/// 3. The requested tool (or its bundled parent package) is available in the bundle
pub fn try_get_bundle_context(tool_name: &str, force_offline: bool) -> Option<BundleContext> {
    // Check if we should use bundle
    if !force_offline && is_online() {
        return None;
    }

    // Find project root
    let cwd = std::env::current_dir().ok()?;
    let config_path = find_vx_config(&cwd).ok()?;
    let project_root = config_path.parent()?;

    // Load and validate bundle manifest
    let manifest = load_bundle_manifest(project_root)?;

    // Check direct entry first, then known bundled parent package.
    let (entry_name, bundled_tool) = if let Some(tool) = manifest.tools.get(tool_name) {
        (tool_name, tool)
    } else if let Some(parent) = bundled_parent_entry(tool_name)
        && let Some(tool) = manifest.tools.get(parent)
    {
        (parent, tool)
    } else {
        return None;
    };

    // Find executable inside the resolved platform bundle directory.
    let executable =
        find_bundle_executable(project_root, &manifest, entry_name, bundled_tool, tool_name)?;

    info!(
        "Using bundled {} {} (offline mode)",
        tool_name, bundled_tool.version
    );

    Some(BundleContext {
        project_root: project_root.to_path_buf(),
        tool_name: tool_name.to_string(),
        version: bundled_tool.version.clone(),
        executable,
    })
}

/// Execute a bundled tool directly
///
/// This bypasses the normal resolution/installation flow and runs
/// the executable directly from the bundle.
pub async fn execute_bundle(bundle: &BundleContext, args: &[String]) -> Result<i32> {
    debug!(
        "Executing bundled tool: {} {} ({})",
        bundle.tool_name,
        bundle.version,
        bundle.executable.display()
    );

    // On Windows, .cmd and .bat files need to be executed via cmd.exe
    #[cfg(windows)]
    let mut cmd = {
        let ext = bundle
            .executable
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if ext == "cmd" || ext == "bat" {
            let mut c = Command::new("cmd.exe");
            c.arg("/c").arg(&bundle.executable);
            c
        } else {
            Command::new(&bundle.executable)
        }
    };

    #[cfg(not(windows))]
    let mut cmd = Command::new(&bundle.executable);

    cmd.args(args);

    // Set up environment with bundle bin directories in PATH
    let bundle_bin = bundle.executable.parent().map(|p| p.to_path_buf());
    if let Some(bin_dir) = bundle_bin {
        let current_path = std::env::var("PATH").unwrap_or_default();
        let new_path = vx_paths::prepend_to_path(&current_path, &[bin_dir.display().to_string()]);
        cmd.env("PATH", new_path);
    }

    // Scope relocated toolchain homes to the bundle so host caches never leak in.
    if let Some(tool_root) = derive_bundle_tool_root(&bundle.executable, &bundle.project_root) {
        let cargo_dir = tool_root.join("cargo");
        let rustup_dir = tool_root.join("rustup");
        if cargo_dir.is_dir() && rustup_dir.is_dir() {
            cmd.env("CARGO_HOME", cargo_dir);
            cmd.env("RUSTUP_HOME", rustup_dir);
        }
        if matches!(bundle.tool_name.as_str(), "go" | "gofmt")
            && tool_root.join("bin").is_dir()
            && (tool_root.join("VERSION").is_file() || tool_root.join("src").is_dir())
        {
            cmd.env("GOROOT", &tool_root);
        }
    }

    // Inherit stdio
    cmd.stdin(Stdio::inherit());
    cmd.stdout(Stdio::inherit());
    cmd.stderr(Stdio::inherit());

    let status = cmd
        .status()
        .await
        .map_err(|e| ExecuteError::BundleExecutionFailed {
            tool: bundle.tool_name.clone(),
            reason: e.to_string(),
        })?;

    Ok(exit_code_from_status(&status))
}

/// Execute a runtime directly using system PATH (simple fallback)
pub async fn execute_system_runtime(runtime_name: &str, args: &[String]) -> Result<i32> {
    debug!(
        "Executing system runtime: {} {}",
        runtime_name,
        args.join(" ")
    );

    let status = Command::new(runtime_name)
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .await
        .map_err(|e| ExecuteError::SpawnFailed {
            executable: PathBuf::from(runtime_name),
            reason: e.to_string(),
        })?;

    Ok(exit_code_from_status(&status))
}
