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

/// Relocatable Rez package activation metadata persisted in bundle manifests.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BundledRezMetadata {
    /// Rez bundle schema version (must be 1).
    pub bundle_schema_version: u64,
    /// Relative repository path inside the bundled tool's platform directory (e.g. `"."`).
    pub repository: String,
    /// Rez requirements to resolve when activating this bundled tool.
    pub requirements: Vec<String>,
    /// Target Rez platform name (`windows`, `linux`, or `osx`).
    pub platform: String,
    /// Target Rez architecture name (`x86_64` or `arm_64`).
    pub architecture: String,
    /// Program to resolve from the activated Rez environment (relative name/path).
    pub program: String,
    /// Fixed leading arguments passed to `program` (e.g. `["-m", "pip"]`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub program_args: Vec<String>,
    /// Optional package definition path relative to `repository`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_package_path: Option<String>,
    /// Optional integrity checksum URL recorded in the install receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checksum_url: Option<String>,
    /// Optional integrity index URL recorded in the install receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_url: Option<String>,
}

impl BundledRezMetadata {
    /// Build a concrete [`vx_runtime::RezBundleRequest`] rooted inside `tool_root`.
    /// Rejects unsupported schema versions and unsafe/escaping relative paths.
    pub fn to_request(
        &self,
        tool_root: &std::path::Path,
    ) -> anyhow::Result<vx_runtime::RezBundleRequest> {
        anyhow::ensure!(
            self.bundle_schema_version == 1,
            "unsupported Rez bundle schema version: {}",
            self.bundle_schema_version
        );
        let repo_path = resolve_safe_subdir(tool_root, &self.repository)?;
        if let Some(ref req_pkg) = self.required_package_path {
            anyhow::ensure!(
                is_safe_relative_bundle_path(req_pkg),
                "unsafe required_package_path in Rez bundle metadata: {req_pkg}"
            );
        }
        let program_path = PathBuf::from(&self.program);
        anyhow::ensure!(
            !self.program.is_empty()
                && !program_path.is_absolute()
                && !self.program.contains(':')
                && !self.program.split(['/', '\\']).any(|seg| seg == ".."),
            "unsafe program in Rez bundle metadata: {}",
            self.program
        );
        let mut req = vx_runtime::RezBundleRequest::new(
            repo_path,
            self.requirements.clone(),
            self.platform.clone(),
            self.architecture.clone(),
            program_path,
        )
        .with_program_args(self.program_args.clone())
        .with_integrity_urls(self.checksum_url.clone(), self.index_url.clone());
        if let Some(ref req_pkg) = self.required_package_path {
            req = req.with_required_package_path(req_pkg);
        }
        Ok(req)
    }
}

/// Context for using a bundled tool
#[derive(Debug, Clone)]
pub struct BundleContext {
    /// Project root directory
    pub project_root: PathBuf,
    /// Tool name
    pub tool_name: String,
    /// Tool version
    pub version: String,
    /// Portable source identity recorded in the bundle manifest
    pub source: Option<String>,
    /// Portable Rez source identity hash when bundled from a Rez source
    pub rez_source_id: Option<String>,
    /// Immutable Rez build/release tag when bundled from a Rez source
    pub rez_build: Option<String>,
    /// Locked/verified artifact SHA-256 checksum (`sha256:<hex>`)
    pub checksum: Option<String>,
    /// Resolved platform tool root directory inside the bundle
    pub tool_root: PathBuf,
    /// Full path to executable
    pub executable: PathBuf,
    /// Optional relocatable Rez activation request rooted at `tool_root`
    pub rez_request: Option<vx_runtime::RezBundleRequest>,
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
    /// Portable source identity (never a machine-local store path)
    #[serde(default)]
    pub source: Option<String>,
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
    /// Platform-specific relocatable Rez activation metadata
    #[serde(default)]
    pub platform_rez: HashMap<String, BundledRezMetadata>,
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

/// Resolve a safe relative subdirectory under `base`, allowing `""` or `"."` to mean `base`.
fn resolve_safe_subdir(base: &std::path::Path, rel: &str) -> anyhow::Result<PathBuf> {
    if rel.is_empty() || rel == "." {
        return Ok(base.to_path_buf());
    }
    anyhow::ensure!(
        is_safe_relative_bundle_path(rel),
        "unsafe relative bundle path: {rel}"
    );
    Ok(base.join(rel))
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
        let candidate = rel_path
            .split(['/', '\\'])
            .filter(|seg| !seg.is_empty())
            .fold(bundle_dir, |acc, seg| acc.join(seg));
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

fn join_relative_path(base: &std::path::Path, rel: &str) -> PathBuf {
    rel.split('/')
        .filter(|seg| !seg.is_empty())
        .fold(base.to_path_buf(), |acc, seg| acc.join(seg))
}

/// Find executable and resolved tool root in bundle for a tool.
///
/// Returns `(tool_root, executable)` if found in the bundle.
fn find_bundle_executable(
    project_root: &std::path::Path,
    manifest: &BundleManifest,
    bundle_entry_name: &str,
    bundled_tool: &BundledToolInfo,
    exe_name: &str,
) -> Option<(PathBuf, PathBuf)> {
    let bundle_tool_path =
        get_bundle_tool_path(project_root, manifest, bundle_entry_name, bundled_tool)?;
    let exe_names = candidate_exe_names(exe_name);

    // 1. Common top-level executable directories (including rustup cargo/bin and go/bin).
    let search_paths = ["bin", "Scripts", "cargo/bin", "go/bin", ""];
    for search_path in &search_paths {
        let base = join_relative_path(&bundle_tool_path, search_path);
        if let Some(found) = find_exe_in_dir(&base, &exe_names) {
            return Some((bundle_tool_path, found));
        }
    }

    // 2. Nested Rez package payload layout: {entry}/{version}/[bin|Scripts|payload/bin|payload].
    let rez_root = bundle_tool_path
        .join(bundle_entry_name)
        .join(&bundled_tool.version);
    if rez_root.is_dir() {
        for search_path in ["bin", "Scripts", "payload/bin", "payload", ""] {
            let base = join_relative_path(&rez_root, search_path);
            if let Some(found) = find_exe_in_dir(&base, &exe_names) {
                return Some((bundle_tool_path, found));
            }
        }
    }

    // 3. Single-level extracted archive subdirectories (e.g., node-v20.0.0-win-x64/).
    if let Ok(entries) = std::fs::read_dir(&bundle_tool_path) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                for search_path in ["bin", "Scripts", "cargo/bin", "go/bin", ""] {
                    let base = join_relative_path(&path, search_path);
                    if let Some(found) = find_exe_in_dir(&base, &exe_names) {
                        return Some((bundle_tool_path, found));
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

/// Check whether a bundled version satisfies a project version requirement.
fn bundle_version_matches(bundled_version: &str, version_req: &str) -> bool {
    let req = version_req.trim();
    if req.is_empty() || req == "latest" || req == "*" || bundled_version == req {
        return true;
    }
    bundled_version.starts_with(&format!("{req}."))
}

/// Resolve the Go root directory inside a relocated bundle tool root.
/// Supports both flat (`tool_root/bin/go`) and nested (`tool_root/go/bin/go`) layouts.
fn resolve_bundle_go_root(tool_root: &std::path::Path) -> Option<PathBuf> {
    [tool_root.to_path_buf(), tool_root.join("go")]
        .into_iter()
        .find(|candidate| {
            candidate.join("bin").is_dir()
                && (candidate.join("VERSION").is_file() || candidate.join("src").is_dir())
        })
}

/// Compute relocated toolchain environment overrides (`CARGO_HOME`, `RUSTUP_HOME`, `GOROOT`)
/// scoped strictly to `bundle.tool_root` so host caches never leak into isolated execution.
pub fn bundle_env_overrides(bundle: &BundleContext) -> HashMap<String, String> {
    let mut overrides = HashMap::new();
    let cargo_dir = bundle.tool_root.join("cargo");
    let rustup_dir = bundle.tool_root.join("rustup");
    if cargo_dir.is_dir() && rustup_dir.is_dir() {
        overrides.insert("CARGO_HOME".to_string(), cargo_dir.display().to_string());
        overrides.insert("RUSTUP_HOME".to_string(), rustup_dir.display().to_string());
    }
    if matches!(bundle.tool_name.as_str(), "go" | "gofmt")
        && let Some(go_root) = resolve_bundle_go_root(&bundle.tool_root)
    {
        overrides.insert("GOROOT".to_string(), go_root.display().to_string());
    }
    overrides
}

/// Resolve a relative program name against `PATH` in `env`.
fn resolve_program_in_env(
    program: &std::path::Path,
    env: &HashMap<String, String>,
) -> Option<PathBuf> {
    if program.is_absolute() {
        return program.is_file().then(|| program.to_path_buf());
    }
    let sep = if cfg!(windows) { ';' } else { ':' };
    let path_var = env
        .iter()
        .find(|(k, _)| {
            if cfg!(windows) {
                k.eq_ignore_ascii_case("PATH")
            } else {
                k.as_str() == "PATH"
            }
        })
        .map(|(_, v)| v.as_str())?;
    let exe_str = program.to_string_lossy();
    let exe_names = if program.extension().is_some() {
        vec![exe_str.to_string()]
    } else {
        candidate_exe_names(&exe_str)
    };
    for dir in path_var.split(sep).filter(|d| !d.is_empty()) {
        if let Some(found) = find_exe_in_dir(std::path::Path::new(dir), &exe_names) {
            return Some(found);
        }
    }
    None
}

/// Apply bundle PATH, relocated toolchain env vars, and optional Rez `package.py` activation.
pub async fn activate_bundle_environment(
    bundle: &BundleContext,
    mut base_env: HashMap<String, String>,
) -> Result<HashMap<String, String>> {
    if let Some(bin_dir) = bundle.executable.parent() {
        let current_path = base_env.get("PATH").cloned().unwrap_or_default();
        let new_path = vx_paths::prepend_to_path(&current_path, &[bin_dir.display().to_string()]);
        base_env.insert("PATH".to_string(), new_path);
    }
    for (k, v) in bundle_env_overrides(bundle) {
        base_env.insert(k, v);
    }
    if let Some(ref req) = bundle.rez_request {
        base_env =
            vx_runtime::manifest_runtime::activate_rez_bundles(std::slice::from_ref(req), base_env)
                .await
                .map_err(|e| ExecuteError::BundleExecutionFailed {
                    tool: bundle.tool_name.clone(),
                    reason: format!("Rez activation failed: {e}"),
                })?;
    }
    Ok(base_env)
}

/// Try to get bundle context for offline execution
///
/// Returns bundle information if:
/// 1. Network is offline (or force_offline is true)
/// 2. Bundle exists in the project
/// 3. The requested tool (or its bundled parent package) is available in the bundle
pub fn try_get_bundle_context(tool_name: &str, force_offline: bool) -> Option<BundleContext> {
    try_get_bundle_context_for_exe(tool_name, tool_name, None, force_offline)
}

/// Resolve a project bundle context for `tool_name` matching `version_req`, using `exe_name`
/// to locate the executable inside the bundle (used by `vx run` / `vx dev` / `vx dev --export`).
pub fn try_get_bundle_context_for_version(
    tool_name: &str,
    exe_name: &str,
    version_req: &str,
) -> Option<BundleContext> {
    try_get_bundle_context_for_exe(tool_name, exe_name, Some(version_req), true)
}

fn normalize_sha256_str(value: &str) -> Option<String> {
    let hex = value.strip_prefix("sha256:").unwrap_or(value).trim();
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("sha256:{}", hex.to_ascii_lowercase()))
}

fn validate_bundle_against_lock(
    project_root: &std::path::Path,
    entry_name: &str,
    tool_name: &str,
    bundled: &BundledToolInfo,
) -> std::result::Result<(), String> {
    let lock_path = project_root.join(vx_paths::project::LOCK_FILE_NAME);
    if !lock_path.exists() {
        return Ok(());
    }
    let lockfile = crate::LockFile::load(&lock_path)
        .map_err(|e| format!("failed to parse {}: {e}", lock_path.display()))?;
    let Some(locked) = lockfile
        .get_tool(entry_name)
        .or_else(|| lockfile.get_tool(tool_name))
    else {
        return Ok(());
    };

    if bundled.version != locked.version {
        return Err(format!(
            "version mismatch for '{tool_name}': bundle has '{}', vx.lock expects '{}'",
            bundled.version, locked.version
        ));
    }

    let locked_rez_id = locked.metadata.get("rez_source_id").map(String::as_str);
    match locked_rez_id {
        Some(expected_id) => {
            if bundled.rez_source_id.as_deref() != Some(expected_id) {
                return Err(format!(
                    "rez_source_id mismatch for '{tool_name}': bundle has {:?}, vx.lock expects '{expected_id}'",
                    bundled.rez_source_id
                ));
            }
            if bundled.source.as_deref() != Some(locked.source.as_str()) {
                return Err(format!(
                    "source mismatch for '{tool_name}': bundle has {:?}, vx.lock expects '{}'",
                    bundled.source, locked.source
                ));
            }
        }
        None => {
            if bundled.rez_source_id.is_some() {
                return Err(format!(
                    "unexpected rez_source_id {:?} for '{tool_name}': vx.lock expects non-Rez source '{}'",
                    bundled.rez_source_id, locked.source
                ));
            }
            if !locked.source.is_empty()
                && let Some(ref bundled_source) = bundled.source
                && bundled_source != &locked.source
            {
                return Err(format!(
                    "source mismatch for '{tool_name}': bundle has '{bundled_source}', vx.lock expects '{}'",
                    locked.source
                ));
            }
        }
    }

    let locked_build = locked.metadata.get("rez_build").map(String::as_str);
    if bundled.rez_build.as_deref() != locked_build {
        return Err(format!(
            "rez_build mismatch for '{tool_name}': bundle has {:?}, vx.lock expects {:?}",
            bundled.rez_build, locked_build
        ));
    }

    if let Some(locked_checksum) = locked.checksum.as_deref() {
        let expected = normalize_sha256_str(locked_checksum).ok_or_else(|| {
            format!("invalid checksum in vx.lock for '{tool_name}': {locked_checksum}")
        })?;
        let actual = bundled
            .checksum
            .as_deref()
            .and_then(normalize_sha256_str)
            .ok_or_else(|| {
                format!(
                    "bundle missing or invalid checksum for '{tool_name}'; vx.lock expects {expected}"
                )
            })?;
        if actual != expected {
            return Err(format!(
                "checksum mismatch for '{tool_name}': bundle has {actual}, vx.lock expects {expected}"
            ));
        }
    }

    Ok(())
}

fn verify_rez_receipt_checksum(
    tool_root: &std::path::Path,
    expected_checksum: Option<&str>,
) -> std::result::Result<(), String> {
    let receipt_path =
        tool_root.join(vx_runtime::manifest_runtime::integrity::REZ_ARTIFACT_RECEIPT_FILE);
    if !receipt_path.is_file() {
        return Ok(());
    }
    let raw = std::fs::read_to_string(&receipt_path)
        .map_err(|e| format!("failed to read {}: {e}", receipt_path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| format!("failed to parse {}: {e}", receipt_path.display()))?;
    let receipt_norm = match value.get("sha256").and_then(|v| v.as_str()) {
        Some(s) => Some(
            normalize_sha256_str(s)
                .ok_or_else(|| format!("invalid sha256 in {}: {s}", receipt_path.display()))?,
        ),
        None => None,
    };
    if let (Some(expected), Some(receipt_sha)) = (expected_checksum, receipt_norm) {
        let expected_norm = normalize_sha256_str(expected)
            .ok_or_else(|| format!("invalid checksum in bundle manifest: {expected}"))?;
        if expected_norm != receipt_sha {
            return Err(format!(
                "receipt checksum mismatch at {}: expected {expected_norm}, found {receipt_sha}",
                receipt_path.display()
            ));
        }
    }
    Ok(())
}

fn try_get_bundle_context_for_exe(
    tool_name: &str,
    exe_name: &str,
    version_req: Option<&str>,
    force_offline: bool,
) -> Option<BundleContext> {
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

    if let Some(req) = version_req
        && !bundle_version_matches(&bundled_tool.version, req)
    {
        return None;
    }

    // Fail closed when vx.lock exists and disagrees with the bundled tool identity.
    if let Err(err) =
        validate_bundle_against_lock(project_root, entry_name, tool_name, bundled_tool)
    {
        tracing::warn!("Rejecting mismatched bundle entry for '{tool_name}': {err}");
        return None;
    }

    // Find executable inside the resolved platform bundle directory.
    let (tool_root, executable) =
        find_bundle_executable(project_root, &manifest, entry_name, bundled_tool, exe_name)?;

    // Verify Rez artifact receipt against bundle manifest checksum when present.
    if let Err(err) = verify_rez_receipt_checksum(&tool_root, bundled_tool.checksum.as_deref()) {
        tracing::warn!("Rejecting tampered bundle receipt for '{tool_name}': {err}");
        return None;
    }

    // Build relocatable Rez activation request when metadata is present for this platform.
    let platform = current_platform();
    let rez_request = match bundled_tool.platform_rez.get(&platform) {
        Some(meta) => match meta.to_request(&tool_root) {
            Ok(req) => Some(req),
            Err(err) => {
                tracing::warn!(
                    "Rejecting invalid Rez metadata in bundle for '{}' [{}]: {err}",
                    tool_name,
                    platform
                );
                return None;
            }
        },
        None => None,
    };

    info!(
        "Using bundled {} {} (offline mode)",
        tool_name, bundled_tool.version
    );

    Some(BundleContext {
        project_root: project_root.to_path_buf(),
        tool_name: tool_name.to_string(),
        version: bundled_tool.version.clone(),
        source: bundled_tool.source.clone(),
        rez_source_id: bundled_tool.rez_source_id.clone(),
        rez_build: bundled_tool.rez_build.clone(),
        checksum: bundled_tool.checksum.clone(),
        tool_root,
        executable,
        rez_request,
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

    let (executable, prefix_args, activated_env) = if let Some(ref req) = bundle.rez_request {
        let base_env: HashMap<String, String> = std::env::vars().collect();
        let env = activate_bundle_environment(bundle, base_env).await?;
        let exe =
            resolve_program_in_env(&req.program, &env).unwrap_or_else(|| bundle.executable.clone());
        (exe, req.program_args.clone(), Some(env))
    } else {
        (bundle.executable.clone(), Vec::new(), None)
    };

    // On Windows, .cmd and .bat files need to be executed via cmd.exe
    #[cfg(windows)]
    let mut cmd = {
        let ext = executable
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if ext == "cmd" || ext == "bat" {
            let mut c = Command::new("cmd.exe");
            c.arg("/c").arg(&executable);
            c
        } else {
            Command::new(&executable)
        }
    };

    #[cfg(not(windows))]
    let mut cmd = Command::new(&executable);

    cmd.args(&prefix_args);
    cmd.args(args);

    if let Some(env) = activated_env {
        cmd.env_clear();
        cmd.envs(env);
    } else {
        // Set up environment with bundle bin directories in PATH
        if let Some(bin_dir) = executable.parent() {
            let current_path = std::env::var("PATH").unwrap_or_default();
            let new_path =
                vx_paths::prepend_to_path(&current_path, &[bin_dir.display().to_string()]);
            cmd.env("PATH", new_path);
        }

        // Scope relocated toolchain homes to the bundle so host caches never leak in.
        for (key, value) in bundle_env_overrides(bundle) {
            cmd.env(key, value);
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
