//! Bundle command implementation for offline development environments
//!
//! This module provides the `vx bundle` command for creating portable,
//! offline-capable development environment bundles.
//!
//! # Use Cases
//!
//! - Air-gapped development environments
//! - Consistent tooling in restricted networks
//! - Quick environment setup without internet
//!
//! # Commands
//!
//! - `vx bundle create` - Create a bundle from vx.lock
//! - `vx bundle status` - Show bundle status
//! - `vx bundle clean` - Remove the bundle

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use vx_paths::VxPaths;
use vx_paths::project::{LOCK_FILE_NAME, PROJECT_VX_DIR, find_vx_config};
use vx_resolver::{LockFile, LockedTool};
use vx_runtime::ProviderRegistry;
use vx_runtime::manifest_runtime::integrity::REZ_ARTIFACT_RECEIPT_FILE;

// Re-export from vx_resolver for consistency
pub use vx_resolver::{
    BUNDLE_DIR, BUNDLE_MANIFEST, BundleContext, BundledRezMetadata, has_bundle, is_online,
    try_get_bundle_context,
};

/// Bundle manifest containing metadata about the bundled environment
/// Supports multi-platform bundles with platform-specific tool paths
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundleManifest {
    /// Manifest version (2 = multi-platform support)
    pub version: u32,
    /// Original on-disk manifest schema version before v1->v2 migration
    #[serde(skip)]
    raw_version: u32,
    /// When the bundle was created/updated
    pub created_at: String,
    /// vx version that created the bundle
    pub vx_version: String,
    /// Primary platform (platform that created the bundle)
    pub platform: String,
    /// All platforms included in this bundle
    #[serde(default)]
    pub platforms: Vec<String>,
    /// Bundled tools with their versions and platform info
    pub tools: HashMap<String, BundledTool>,
    /// Total bundle size in bytes
    pub total_size: u64,
}

/// Information about a bundled tool
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundledTool {
    /// Resolved version
    pub version: String,
    /// Path within bundle (legacy, for single-platform bundles)
    #[serde(default)]
    pub path: String,
    /// Platform-specific paths: platform -> path
    #[serde(default)]
    pub platform_paths: HashMap<String, String>,
    /// Platform-specific uncompressed sizes in bytes
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platform_sizes: BTreeMap<String, u64>,
    /// Platform-specific deterministic SHA-256 tree digests (`sha256:<hex>`)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platform_digests: BTreeMap<String, String>,
    /// Platform-specific ABI labels (e.g. `msvc`, `gnu`, `musl`)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platform_abis: BTreeMap<String, String>,
    /// Size in bytes (total across all platforms)
    pub size: u64,
    /// Portable source identity (never a machine-local store path)
    pub source: String,
    /// Locked/verified artifact SHA-256 checksum (`sha256:<hex>`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checksum: Option<String>,
    /// Immutable Rez build/release tag when bundled from a Rez source
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rez_build: Option<String>,
    /// Portable 16-hex Rez source identity hash when bundled from a Rez source
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rez_source_id: Option<String>,
    /// Safe non-secret metadata preserved from `vx.lock`
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub metadata: BTreeMap<String, String>,
    /// Platform-specific relocatable Rez activation metadata
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub platform_rez: BTreeMap<String, BundledRezMetadata>,
}

impl BundledTool {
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

    /// Get all available platforms for this tool
    pub fn available_platforms(&self) -> Vec<&str> {
        if self.platform_paths.is_empty() && !self.path.is_empty() {
            vec!["current"] // Legacy single-platform
        } else {
            self.platform_paths.keys().map(|s| s.as_str()).collect()
        }
    }
}

impl BundleManifest {
    /// Create a new empty manifest (v2 multi-platform)
    pub fn new() -> Self {
        let platform = current_platform();
        Self {
            version: 2,
            raw_version: 2,
            created_at: now_rfc3339(),
            vx_version: env!("CARGO_PKG_VERSION").to_string(),
            platform: platform.clone(),
            platforms: vec![platform],
            tools: HashMap::new(),
            total_size: 0,
        }
    }

    /// Load manifest from file
    pub fn load(path: &Path) -> Result<Self> {
        let content = fs::read_to_string(path)
            .with_context(|| format!("Failed to read bundle manifest: {}", path.display()))?;
        Self::parse(&content)
    }

    /// Parse and validate a manifest JSON string (supports v1 and v2).
    fn parse(content: &str) -> Result<Self> {
        let mut manifest: Self =
            serde_json::from_str(content).with_context(|| "Failed to parse bundle manifest")?;

        if manifest.version == 0 || manifest.version > 2 {
            return Err(anyhow::anyhow!(
                "Unsupported bundle manifest version: {} (supported: 1, 2)",
                manifest.version
            ));
        }

        manifest.raw_version = manifest.version;

        // Migrate v1 to v2 format if needed
        if manifest.version < 2 {
            manifest.migrate_to_v2();
        }

        // Validate digest format strings when present.
        for (tool_name, tool) in &manifest.tools {
            for (platform, digest) in &tool.platform_digests {
                if !is_valid_sha256_prefixed(digest) {
                    return Err(anyhow::anyhow!(
                        "Invalid digest format for {tool_name} [{platform}]: {digest}"
                    ));
                }
            }
            if let Some(ref checksum) = tool.checksum
                && !is_valid_sha256_prefixed(checksum)
            {
                return Err(anyhow::anyhow!(
                    "Invalid checksum format for {tool_name}: {checksum}"
                ));
            }
        }

        Ok(manifest)
    }

    /// Migrate v1 manifest to v2 format
    fn migrate_to_v2(&mut self) {
        self.version = 2;
        if self.platforms.is_empty() {
            self.platforms = vec![self.platform.clone()];
        }

        // Migrate tool paths to platform_paths
        for tool in self.tools.values_mut() {
            if tool.platform_paths.is_empty() && !tool.path.is_empty() {
                tool.platform_paths
                    .insert(self.platform.clone(), tool.path.clone());
            }
        }
    }

    /// Save manifest to file atomically (write sibling temp file, then rename)
    pub fn save(&self, path: &Path) -> Result<()> {
        let content = serde_json::to_string_pretty(self)?;
        let parent = path.parent().unwrap_or(Path::new("."));
        let tmp_path = staging_dir_path(parent, ".manifest-tmp");
        fs::write(&tmp_path, content)
            .with_context(|| format!("Failed to write bundle manifest: {}", tmp_path.display()))?;
        if let Err(err) = fs::rename(&tmp_path, path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(err)
                .with_context(|| format!("Failed to replace bundle manifest: {}", path.display()));
        }
        Ok(())
    }

    /// Add a bundled tool for the current platform
    pub fn add_tool(&mut self, name: String, tool: BundledTool) {
        self.total_size += tool.size;
        self.tools.insert(name, tool);
    }

    /// Add or update a tool for a specific platform
    pub fn add_tool_platform(
        &mut self,
        name: String,
        platform: &str,
        version: String,
        path: String,
        size: u64,
        source: String,
    ) {
        // Add platform to list if not present
        if !self.platforms.contains(&platform.to_string()) {
            self.platforms.push(platform.to_string());
        }

        let tool = self.tools.entry(name).or_insert_with(|| BundledTool {
            version: version.clone(),
            path: String::new(),
            platform_paths: HashMap::new(),
            platform_sizes: BTreeMap::new(),
            platform_digests: BTreeMap::new(),
            platform_abis: BTreeMap::new(),
            size: 0,
            source: source.clone(),
            checksum: None,
            rez_build: None,
            rez_source_id: None,
            metadata: BTreeMap::new(),
            platform_rez: BTreeMap::new(),
        });

        // Update version if different (should be same across platforms)
        tool.version = version;
        tool.platform_paths.insert(platform.to_string(), path);
        tool.platform_sizes.insert(platform.to_string(), size);
        tool.source = source;

        self.recalculate_totals();
    }

    /// Record full portable identity, digest, and platform metadata for a tool.
    /// Returns any other platforms invalidated by a cross-platform identity change.
    #[allow(clippy::too_many_arguments)]
    fn set_tool_platform_details(
        &mut self,
        name: String,
        platform: &str,
        version: String,
        path: String,
        size: u64,
        digest: String,
        abi: Option<String>,
        source: String,
        checksum: Option<String>,
        rez_build: Option<String>,
        rez_source_id: Option<String>,
        metadata: BTreeMap<String, String>,
        rez_metadata: Option<BundledRezMetadata>,
    ) -> Vec<String> {
        let mut invalidated_platforms = Vec::new();
        if let Some(existing) = self.tools.get_mut(&name) {
            let identity_changed = existing.version != version
                || existing.source != source
                || existing.rez_source_id != rez_source_id
                || existing.rez_build != rez_build
                || (checksum.is_some() && existing.checksum != checksum);
            if identity_changed {
                invalidated_platforms = existing
                    .platform_paths
                    .keys()
                    .filter(|p| p.as_str() != platform)
                    .cloned()
                    .collect();
                invalidated_platforms.sort();
                for stale in &invalidated_platforms {
                    existing.platform_paths.remove(stale);
                    existing.platform_sizes.remove(stale);
                    existing.platform_digests.remove(stale);
                    existing.platform_abis.remove(stale);
                    existing.platform_rez.remove(stale);
                }
            }
        }

        self.add_tool_platform(name.clone(), platform, version, path, size, source);
        if let Some(tool) = self.tools.get_mut(&name) {
            tool.platform_digests.insert(platform.to_string(), digest);
            if let Some(abi) = abi {
                tool.platform_abis.insert(platform.to_string(), abi);
            }
            if let Some(rez) = rez_metadata {
                tool.platform_rez.insert(platform.to_string(), rez);
            } else {
                tool.platform_rez.remove(platform);
            }
            tool.checksum = checksum;
            tool.rez_build = rez_build;
            tool.rez_source_id = rez_source_id;
            tool.metadata = metadata;
        }
        if !invalidated_platforms.is_empty() {
            self.platforms.retain(|p| {
                p == platform
                    || self
                        .tools
                        .values()
                        .any(|t| t.platform_paths.contains_key(p))
            });
        }
        invalidated_platforms
    }

    /// Recompute per-tool and manifest total sizes from `platform_sizes` when available.
    fn recalculate_totals(&mut self) {
        let mut total = 0u64;
        for tool in self.tools.values_mut() {
            if !tool.platform_sizes.is_empty() {
                tool.size = tool.platform_sizes.values().sum();
            }
            total += tool.size;
        }
        self.total_size = total;
    }

    /// Check if this bundle supports a specific platform
    pub fn supports_platform(&self, platform: &str) -> bool {
        self.platforms.contains(&platform.to_string())
    }

    /// Get tools available for a specific platform
    pub fn tools_for_platform(&self, platform: &str) -> Vec<(&String, &BundledTool)> {
        self.tools
            .iter()
            .filter(|(_, tool)| tool.path_for_platform(platform).is_some())
            .collect()
    }
}

impl Default for BundleManifest {
    fn default() -> Self {
        Self::new()
    }
}

/// Get current platform string
fn current_platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// Get current target ABI label when known.
fn current_abi() -> Option<String> {
    #[cfg(target_env = "msvc")]
    {
        Some("msvc".to_string())
    }
    #[cfg(target_env = "gnu")]
    {
        Some("gnu".to_string())
    }
    #[cfg(target_env = "musl")]
    {
        Some("musl".to_string())
    }
    #[cfg(not(any(target_env = "msvc", target_env = "gnu", target_env = "musl")))]
    {
        None
    }
}

/// Resolved store location and portable identity for a locked tool.
struct ResolvedToolSource {
    store_path: PathBuf,
    portable_source: String,
    rez_source_id: Option<String>,
    rez_build: Option<String>,
    checksum: Option<String>,
    metadata: BTreeMap<String, String>,
    rez_metadata: Option<BundledRezMetadata>,
}

fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_sha256_prefixed(value: &str) -> bool {
    value
        .strip_prefix("sha256:")
        .is_some_and(is_valid_sha256_hex)
}

fn normalize_sha256(value: &str) -> Result<String> {
    let hex = value.strip_prefix("sha256:").unwrap_or(value).trim();
    if !is_valid_sha256_hex(hex) {
        return Err(anyhow::anyhow!(
            "Invalid SHA-256 digest '{value}': expected 64 hexadecimal characters"
        ));
    }
    Ok(format!("sha256:{}", hex.to_ascii_lowercase()))
}

fn is_sensitive_metadata_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    [
        "token",
        "secret",
        "password",
        "credential",
        "authorization",
        "cookie",
        "api_key",
        "private_key",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

fn strip_url_userinfo(value: &str) -> String {
    let Some(scheme_end) = value.find("://") else {
        return value.to_string();
    };
    let rest_start = scheme_end + 3;
    let rest = &value[rest_start..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let Some(at_pos) = authority.rfind('@') else {
        return value.to_string();
    };
    format!(
        "{}{}{}",
        &value[..rest_start],
        &authority[at_pos + 1..],
        &rest[authority_end..]
    )
}

fn sanitize_metadata(meta: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    meta.iter()
        .filter(|(k, _)| !is_sensitive_metadata_key(k))
        .map(|(k, v)| (k.clone(), strip_url_userinfo(v)))
        .collect()
}

fn sanitize_source_string(source: &str) -> String {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        "vx-store".to_string()
    } else {
        strip_url_userinfo(trimmed)
    }
}

fn read_and_verify_rez_receipt(
    store_path: &Path,
    locked_checksum: Option<&str>,
) -> Result<Option<String>> {
    let locked_norm = locked_checksum.map(normalize_sha256).transpose()?;
    let receipt_path = store_path.join(REZ_ARTIFACT_RECEIPT_FILE);
    if !receipt_path.is_file() {
        return Ok(locked_norm);
    }

    let raw = fs::read_to_string(&receipt_path)
        .with_context(|| format!("Failed to read Rez receipt: {}", receipt_path.display()))?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .with_context(|| format!("Failed to parse Rez receipt: {}", receipt_path.display()))?;
    let receipt_norm = value
        .get("sha256")
        .and_then(|v| v.as_str())
        .map(normalize_sha256)
        .transpose()?;

    match (locked_norm, receipt_norm) {
        (Some(locked_sha), Some(receipt_sha)) if locked_sha != receipt_sha => Err(anyhow::anyhow!(
            "Checksum mismatch for {}: vx.lock expects {locked_sha}, receipt records {receipt_sha}",
            store_path.display()
        )),
        (Some(locked_sha), _) => Ok(Some(locked_sha)),
        (None, Some(receipt_sha)) => Ok(Some(receipt_sha)),
        (None, None) => Ok(None),
    }
}

async fn capture_rez_metadata(
    runtime: Option<&dyn vx_runtime::Runtime>,
    version: &str,
    store_path: &Path,
    ctx: &vx_runtime::RuntimeContext,
    explicit_rez: bool,
) -> Result<Option<BundledRezMetadata>> {
    let Some(runtime) = runtime else {
        return Ok(None);
    };
    let req = match runtime.installed_rez_bundle(version, ctx).await {
        Ok(Some(req)) => req,
        Ok(None) => return Ok(None),
        Err(err) if explicit_rez => return Err(err),
        Err(err) => {
            tracing::debug!(
                "Skipping optional Rez bundle metadata for {} {}: {err}",
                runtime.name(),
                version
            );
            return Ok(None);
        }
    };

    let rel_repo = if req.repository.is_absolute() {
        let stripped = req.repository.strip_prefix(store_path).map_err(|_| {
            anyhow::anyhow!(
                "Rez repository '{}' is outside tool store '{}'",
                req.repository.display(),
                store_path.display()
            )
        })?;
        let text = stripped.to_string_lossy().replace('\\', "/");
        if text.is_empty() {
            ".".to_string()
        } else {
            text
        }
    } else {
        let text = req.repository.to_string_lossy().replace('\\', "/");
        if text.is_empty() {
            ".".to_string()
        } else {
            text
        }
    };

    let required_package_path = req
        .required_package_path
        .map(|p| p.to_string_lossy().replace('\\', "/"));

    Ok(Some(BundledRezMetadata {
        bundle_schema_version: req.bundle_schema_version,
        repository: rel_repo,
        requirements: req.requirements,
        platform: req.platform,
        architecture: req.architecture,
        program: req.program.to_string_lossy().replace('\\', "/"),
        program_args: req.program_args,
        required_package_path,
        checksum_url: req.checksum_url.map(|u| strip_url_userinfo(&u)),
        index_url: req.index_url.map(|u| strip_url_userinfo(&u)),
    }))
}

async fn resolve_locked_tool_source(
    registry: &ProviderRegistry,
    ctx: &vx_runtime::RuntimeContext,
    store_dir: &Path,
    tool_name: &str,
    locked: &LockedTool,
) -> Result<ResolvedToolSource> {
    let provider_name = registry
        .providers()
        .into_iter()
        .find(|p| p.supports(tool_name))
        .map(|p| p.name().to_string())
        .unwrap_or_else(|| crate::registry::provider_name_for_tool(tool_name));
    let runtime = registry.get_runtime(tool_name);
    let active_rez = crate::registry::active_rez_source_for_tool(tool_name);
    let explicit_rez = matches!(active_rez, Some(Ok(_)));
    let (store_path, portable_source, rez_source_id, rez_build) = match active_rez {
        Some(Err(err)) => {
            return Err(anyhow::anyhow!(
                "Invalid explicit Rez source for '{tool_name}': {err}"
            ));
        }
        Some(Ok(rez_source)) => {
            let locked_hash = locked.metadata.get("rez_source_id").map(String::as_str);
            if locked.source != rez_source.source_id
                || locked_hash != Some(rez_source.identity_hash.as_str())
            {
                return Err(anyhow::anyhow!(
                    "Rez source mismatch for '{tool_name}@{}': vx.lock expects source='{}' (id={}), active config resolves source='{}' (id={}). Run 'vx lock' to refresh.",
                    locked.version,
                    locked.source,
                    locked_hash.unwrap_or("<none>"),
                    rez_source.source_id,
                    rez_source.identity_hash
                ));
            }
            let build = locked.metadata.get("rez_build").cloned().or_else(|| {
                rez_source
                    .resolve_release_tag(&provider_name, &locked.version)
                    .ok()
            });
            (
                store_dir.join(&rez_source.store_name).join(&locked.version),
                sanitize_source_string(&rez_source.source_id),
                Some(rez_source.identity_hash),
                build,
            )
        }
        None => {
            if let Some(locked_hash) = locked.metadata.get("rez_source_id") {
                return Err(anyhow::anyhow!(
                    "Tool '{tool_name}@{}' is locked to explicit Rez source '{}' (id={locked_hash}), which is no longer configured. Refusing to fall back to the default public store.",
                    locked.version,
                    locked.source
                ));
            }
            let store_name = runtime
                .as_ref()
                .map(|rt| rt.store_name().to_string())
                .unwrap_or_else(|| tool_name.to_string());
            (
                store_dir.join(store_name).join(&locked.version),
                sanitize_source_string(&locked.source),
                None,
                locked.metadata.get("rez_build").cloned(),
            )
        }
    };

    if !store_path.is_dir() {
        return Err(anyhow::anyhow!(
            "Tool '{tool_name}@{}' (source: '{portable_source}') is not installed in the expected store. Run 'vx install {tool_name}@{}' first.",
            locked.version,
            locked.version
        ));
    }

    let checksum = read_and_verify_rez_receipt(&store_path, locked.checksum.as_deref())?;
    let metadata = sanitize_metadata(&locked.metadata);
    let rez_metadata = capture_rez_metadata(
        runtime.as_deref(),
        &locked.version,
        &store_path,
        ctx,
        explicit_rez,
    )
    .await?;

    Ok(ResolvedToolSource {
        store_path,
        portable_source,
        rez_source_id,
        rez_build,
        checksum,
        metadata,
        rez_metadata,
    })
}

/// Expand requested tools with their transitive locked dependencies in deterministic order.
fn expand_locked_dependencies(lockfile: &LockFile, roots: Vec<String>) -> Vec<String> {
    let mut visited = BTreeSet::new();
    let mut queue: VecDeque<String> = roots.into_iter().collect();

    while let Some(name) = queue.pop_front() {
        if !visited.insert(name.clone()) {
            continue;
        }
        if let Some(deps) = lockfile.dependencies.get(&name) {
            for dep in deps {
                if !visited.contains(dep) {
                    queue.push_back(dep.clone());
                }
            }
        }
    }

    visited.into_iter().collect()
}

enum CollectedEntry {
    File(PathBuf),
    Symlink(PathBuf),
}

fn is_safe_relative_symlink(entry_rel: &Path, target: &Path) -> bool {
    let raw = target.to_string_lossy();
    if raw.is_empty() || raw.contains(':') || target.is_absolute() {
        return false;
    }
    let mut depth: isize = 0;
    if let Some(parent) = entry_rel.parent() {
        for comp in parent.components() {
            match comp {
                Component::Normal(_) => depth += 1,
                Component::CurDir => {}
                _ => return false,
            }
        }
    }
    for comp in target.components() {
        match comp {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

fn collect_relative_entries(
    base: &Path,
    current: &Path,
    out: &mut Vec<(String, CollectedEntry)>,
) -> Result<()> {
    let mut entries = fs::read_dir(current)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        let ft = meta.file_type();
        if ft.is_symlink() {
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            let target = fs::read_link(&path)?;
            out.push((rel, CollectedEntry::Symlink(target)));
        } else if ft.is_dir() {
            collect_relative_entries(base, &path, out)?;
        } else if ft.is_file() {
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, CollectedEntry::File(path)));
        }
    }
    Ok(())
}

/// Compute a deterministic SHA-256 tree digest (`sha256:<hex>`), total byte size, and entry count.
fn compute_dir_digest(dir: &Path) -> Result<(String, u64, usize)> {
    compute_dir_digest_with_virtual_symlinks(dir, &[])
}

/// Compute a deterministic SHA-256 tree digest including optional virtual symlink entries
/// (used on non-Unix hosts to verify foreign Unix platform entries in multi-platform archives).
fn compute_dir_digest_with_virtual_symlinks(
    dir: &Path,
    virtual_symlinks: &[(String, PathBuf)],
) -> Result<(String, u64, usize)> {
    let mut entries = Vec::new();
    if dir.is_dir() {
        collect_relative_entries(dir, dir, &mut entries)?;
    }
    for (rel, target) in virtual_symlinks {
        entries.push((rel.clone(), CollectedEntry::Symlink(target.clone())));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hasher = Sha256::new();
    let mut total_bytes = 0u64;
    let mut buf = [0u8; 16 * 1024];

    for (rel, item) in &entries {
        match item {
            CollectedEntry::File(path) => {
                let len = fs::metadata(path)?.len();
                total_bytes += len;
                hasher.update(b"F\0");
                hasher.update(rel.as_bytes());
                hasher.update(b"\0");
                hasher.update(len.to_le_bytes());
                hasher.update(b"\0");

                let mut file = fs::File::open(path)?;
                loop {
                    let n = file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                }
            }
            CollectedEntry::Symlink(target) => {
                let target_str = target.to_string_lossy().replace('\\', "/");
                hasher.update(b"L\0");
                hasher.update(rel.as_bytes());
                hasher.update(b"\0");
                hasher.update(target_str.as_bytes());
                hasher.update(b"\0");
            }
        }
    }

    let hex: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let digest = format!("sha256:{hex}");
    Ok((digest, total_bytes, entries.len()))
}

fn is_safe_archive_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    if raw.is_empty() || raw.contains(':') {
        return false;
    }
    if raw.split(['/', '\\']).any(|seg| seg == "..") {
        return false;
    }
    for component in path.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

fn staging_dir_path(parent: &Path, prefix: &str) -> PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    parent.join(format!("{prefix}-{}-{nanos}", std::process::id()))
}

fn replace_dir(staged: &Path, dest: &Path) -> Result<()> {
    let backup = if dest.exists() {
        let b = staging_dir_path(dest.parent().unwrap_or(Path::new(".")), ".bundle-old");
        fs::rename(dest, &b)?;
        Some(b)
    } else {
        None
    };

    if let Err(err) = fs::rename(staged, dest) {
        if let Some(ref b) = backup {
            let _ = fs::rename(b, dest);
        }
        return Err(err).with_context(|| format!("Failed to move bundle into {}", dest.display()));
    }

    if let Some(b) = backup {
        let _ = fs::remove_dir_all(&b);
    }
    Ok(())
}

/// Get current time as RFC3339 string
fn now_rfc3339() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let duration = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    // Simple ISO 8601 format without chrono dependency
    let secs = duration.as_secs();
    let days = secs / 86400;
    let time_of_day = secs % 86400;
    let hours = time_of_day / 3600;
    let minutes = (time_of_day % 3600) / 60;
    let seconds = time_of_day % 60;

    // Calculate year, month, day from days since epoch (1970-01-01)
    let mut year = 1970i32;
    let mut remaining_days = days as i32;

    loop {
        let days_in_year = if is_leap_year(year) { 366 } else { 365 };
        if remaining_days < days_in_year {
            break;
        }
        remaining_days -= days_in_year;
        year += 1;
    }

    let is_leap = is_leap_year(year);
    let days_in_months: [i32; 12] = [
        31,
        if is_leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];

    let mut month = 1;
    for &days_in_month in &days_in_months {
        if remaining_days < days_in_month {
            break;
        }
        remaining_days -= days_in_month;
        month += 1;
    }
    let day = remaining_days + 1;

    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        year, month, day, hours, minutes, seconds
    )
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// Handle bundle create command
pub async fn handle_create(
    registry: &ProviderRegistry,
    ctx: &vx_runtime::RuntimeContext,
    tools: Option<Vec<String>>,
    verbose: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config_path =
        find_vx_config(&current_dir).map_err(|e| anyhow::anyhow!("No vx.toml found: {}", e))?;

    let project_root = config_path.parent().unwrap_or(&current_dir);
    let lock_path = project_root.join(LOCK_FILE_NAME);
    let bundle_dir = project_root.join(PROJECT_VX_DIR).join(BUNDLE_DIR);
    let manifest_path = bundle_dir.join(BUNDLE_MANIFEST);

    // Load lock file
    if !lock_path.exists() {
        return Err(anyhow::anyhow!(
            "No {} found. Run 'vx lock' first to generate one.",
            LOCK_FILE_NAME
        ));
    }

    let lockfile = LockFile::load(&lock_path)
        .with_context(|| format!("Failed to load {}", lock_path.display()))?;

    // Determine which tools to bundle (expanding transitive dependencies from vx.lock)
    let requested_roots: Vec<String> = match tools {
        Some(t) => t,
        None => lockfile
            .tool_names()
            .iter()
            .map(|s| s.to_string())
            .collect(),
    };
    let tools_to_bundle = expand_locked_dependencies(&lockfile, requested_roots);

    if tools_to_bundle.is_empty() {
        println!("No tools to bundle");
        return Ok(());
    }

    // Validate all locked sources before writing anything.
    let vx_paths = VxPaths::default();
    let mut resolved_tools = Vec::with_capacity(tools_to_bundle.len());
    for tool_name in &tools_to_bundle {
        let locked = lockfile.get_tool(tool_name).ok_or_else(|| {
            anyhow::anyhow!(
                "Tool '{}' not found in {}. Run 'vx lock' first.",
                tool_name,
                LOCK_FILE_NAME
            )
        })?;
        let resolved =
            resolve_locked_tool_source(registry, ctx, &vx_paths.store_dir, tool_name, locked)
                .await?;
        resolved_tools.push((tool_name.clone(), locked.clone(), resolved));
    }

    println!("Creating bundle for {} tools...", resolved_tools.len());

    let vx_dir = project_root.join(PROJECT_VX_DIR);
    fs::create_dir_all(&vx_dir)?;
    let staged_dir = staging_dir_path(&vx_dir, ".bundle-create");
    let staged_store = staged_dir.join("store");
    let staged_manifest_path = staged_dir.join(BUNDLE_MANIFEST);
    fs::create_dir_all(&staged_store)?;

    let create_result: Result<BundleManifest> = (|| {
        let mut manifest = BundleManifest::new();
        let platform = current_platform();
        let abi = current_abi();

        for (tool_name, locked, resolved) in &resolved_tools {
            if verbose {
                println!(
                    "  Bundling {} {} (source: {})...",
                    tool_name, locked.version, resolved.portable_source
                );
            }

            // Copy to bundle with platform subdirectory: store/{tool}/{version}/{platform}/
            let dest_path = staged_store
                .join(tool_name)
                .join(&locked.version)
                .join(&platform);
            copy_dir_recursive(&resolved.store_path, &dest_path)?;

            let (digest, size, file_count) = compute_dir_digest(&dest_path)?;
            if file_count == 0 {
                return Err(anyhow::anyhow!(
                    "Tool '{}@{}' store directory is empty (source: '{}')",
                    tool_name,
                    locked.version,
                    resolved.portable_source
                ));
            }

            manifest.set_tool_platform_details(
                tool_name.clone(),
                &platform,
                locked.version.clone(),
                format!("store/{}/{}/{}", tool_name, locked.version, platform),
                size,
                digest,
                abi.clone(),
                resolved.portable_source.clone(),
                resolved.checksum.clone(),
                resolved.rez_build.clone(),
                resolved.rez_source_id.clone(),
                resolved.metadata.clone(),
                resolved.rez_metadata.clone(),
            );

            println!(
                "  ✓ {} {} [{}] ({} MB)",
                tool_name,
                locked.version,
                platform,
                size / 1024 / 1024
            );
        }

        manifest.save(&staged_manifest_path)?;
        Ok(manifest)
    })();

    let manifest = match create_result {
        Ok(m) => m,
        Err(err) => {
            let _ = fs::remove_dir_all(&staged_dir);
            return Err(err);
        }
    };

    if let Err(err) = replace_dir(&staged_dir, &bundle_dir) {
        let _ = fs::remove_dir_all(&staged_dir);
        return Err(err);
    }

    let _ = manifest_path;
    let platform = current_platform();
    println!(
        "\n✓ Bundle created: {} tools for {}, {} MB total",
        manifest.tools.len(),
        platform,
        manifest.total_size / 1024 / 1024
    );
    println!("  Location: {}", bundle_dir.display());
    println!("\nThe bundle will be used automatically when offline.");
    println!("Use 'vx bundle update' on other platforms to add their binaries.");

    Ok(())
}

/// Handle bundle update command (incremental and atomic)
pub async fn handle_update(
    registry: &ProviderRegistry,
    ctx: &vx_runtime::RuntimeContext,
    tools: Option<Vec<String>>,
    verbose: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config_path =
        find_vx_config(&current_dir).map_err(|e| anyhow::anyhow!("No vx.toml found: {}", e))?;

    let project_root = config_path.parent().unwrap_or(&current_dir);
    let lock_path = project_root.join(LOCK_FILE_NAME);
    let bundle_dir = project_root.join(PROJECT_VX_DIR).join(BUNDLE_DIR);
    let bundle_store = bundle_dir.join("store");
    let manifest_path = bundle_dir.join(BUNDLE_MANIFEST);

    // Load existing manifest
    if !manifest_path.exists() {
        return Err(anyhow::anyhow!(
            "No bundle found. Run 'vx bundle create' first."
        ));
    }

    let mut manifest = BundleManifest::load(&manifest_path)?;
    let platform = current_platform();

    // Load lock file
    if !lock_path.exists() {
        return Err(anyhow::anyhow!(
            "No {} found. Run 'vx lock' first to generate one.",
            LOCK_FILE_NAME
        ));
    }

    let lockfile = LockFile::load(&lock_path)
        .with_context(|| format!("Failed to load {}", lock_path.display()))?;

    // Determine which tools to check (expanding transitive dependencies from vx.lock)
    let requested_roots: Vec<String> = match tools {
        Some(t) => t,
        None => lockfile
            .tool_names()
            .iter()
            .map(|s| s.to_string())
            .collect(),
    };
    let tools_to_check = expand_locked_dependencies(&lockfile, requested_roots);

    let vx_paths = VxPaths::default();
    let abi = current_abi();
    let mut updated = 0;
    let mut added = 0;
    let mut platform_added = 0;

    let is_new_platform = !manifest.supports_platform(&platform);
    if is_new_platform {
        println!("Adding platform {} to bundle...", platform);
    } else {
        println!("Updating bundle for platform {}...", platform);
    }

    // Validate all requested/locked entries before mutating the bundle.
    let mut pending_updates = Vec::new();
    for tool_name in &tools_to_check {
        let locked = lockfile.get_tool(tool_name).ok_or_else(|| {
            anyhow::anyhow!(
                "Tool '{}' not found in {}. Run 'vx lock' first.",
                tool_name,
                LOCK_FILE_NAME
            )
        })?;
        let resolved =
            resolve_locked_tool_source(registry, ctx, &vx_paths.store_dir, tool_name, locked)
                .await?;

        let existing_tool = manifest.tools.get(tool_name);
        let identity_changed = existing_tool.is_some_and(|bundled| {
            bundled.version != locked.version
                || bundled.source != resolved.portable_source
                || bundled.rez_source_id != resolved.rez_source_id
                || bundled.rez_build != resolved.rez_build
                || bundled.platform_rez.get(&platform) != resolved.rez_metadata.as_ref()
                || (resolved.checksum.is_some() && bundled.checksum != resolved.checksum)
        });
        let platform_missing =
            existing_tool.is_some_and(|bundled| bundled.path_for_platform(&platform).is_none());

        if existing_tool.is_some() && !identity_changed && !platform_missing {
            if verbose {
                println!(
                    "  ○ {} {} [{}] (unchanged)",
                    tool_name, locked.version, platform
                );
            }
            continue;
        }

        pending_updates.push((
            tool_name.clone(),
            locked.clone(),
            resolved,
            existing_tool.map(|t| t.version.clone()),
            identity_changed,
            platform_missing,
        ));
    }

    // Phase 2: stage and verify ALL pending tool payloads before mutating the bundle.
    struct StagedUpdate {
        tool_name: String,
        locked: LockedTool,
        resolved: ResolvedToolSource,
        old_version: Option<String>,
        identity_changed: bool,
        platform_missing: bool,
        staged_dir: PathBuf,
        dest_path: PathBuf,
        digest: String,
        size: u64,
    }

    let mut staged_updates: Vec<StagedUpdate> = Vec::with_capacity(pending_updates.len());
    let stage_result: Result<()> = (|| {
        for (tool_name, locked, resolved, old_version, identity_changed, platform_missing) in
            pending_updates
        {
            let dest_path = bundle_store
                .join(&tool_name)
                .join(&locked.version)
                .join(&platform);
            let staged_tool_dir = staging_dir_path(&bundle_dir, ".bundle-tool-tmp");
            if let Err(err) = copy_dir_recursive(&resolved.store_path, &staged_tool_dir) {
                let _ = fs::remove_dir_all(&staged_tool_dir);
                return Err(err);
            }

            let (digest, size, file_count) = match compute_dir_digest(&staged_tool_dir) {
                Ok(v) => v,
                Err(err) => {
                    let _ = fs::remove_dir_all(&staged_tool_dir);
                    return Err(err);
                }
            };
            if file_count == 0 {
                let _ = fs::remove_dir_all(&staged_tool_dir);
                return Err(anyhow::anyhow!(
                    "Tool '{}@{}' store directory is empty (source: '{}')",
                    tool_name,
                    locked.version,
                    resolved.portable_source
                ));
            }

            staged_updates.push(StagedUpdate {
                tool_name,
                locked,
                resolved,
                old_version,
                identity_changed,
                platform_missing,
                staged_dir: staged_tool_dir,
                dest_path,
                digest,
                size,
            });
        }
        Ok(())
    })();

    if let Err(err) = stage_result {
        for item in &staged_updates {
            let _ = fs::remove_dir_all(&item.staged_dir);
        }
        return Err(err);
    }

    // Phase 3: swap all staged directories into place with rollback until manifest is saved.
    let mut swapped: Vec<(PathBuf, Option<PathBuf>)> = Vec::with_capacity(staged_updates.len());
    let mut obsolete_dirs: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut update_lines: Vec<String> = Vec::with_capacity(staged_updates.len());

    let commit_result: Result<()> = (|| {
        for (idx, item) in staged_updates.iter().enumerate() {
            if let Some(parent) = item.dest_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let backup = if item.dest_path.exists() {
                let b = staging_dir_path(
                    item.dest_path.parent().unwrap_or(Path::new(".")),
                    ".bundle-old",
                );
                if let Err(err) = fs::rename(&item.dest_path, &b) {
                    for leftover in &staged_updates[idx..] {
                        let _ = fs::remove_dir_all(&leftover.staged_dir);
                    }
                    return Err(err).with_context(|| {
                        format!(
                            "Failed to back up existing bundle dir {}",
                            item.dest_path.display()
                        )
                    });
                }
                Some(b)
            } else {
                None
            };

            if let Err(err) = fs::rename(&item.staged_dir, &item.dest_path) {
                if let Some(ref b) = backup {
                    let _ = fs::rename(b, &item.dest_path);
                }
                for leftover in &staged_updates[idx..] {
                    let _ = fs::remove_dir_all(&leftover.staged_dir);
                }
                return Err(err).with_context(|| {
                    format!(
                        "Failed to move staged bundle into {}",
                        item.dest_path.display()
                    )
                });
            }
            swapped.push((item.dest_path.clone(), backup));

            let action = if item.identity_changed {
                if let Some(ref old_ver) = item.old_version
                    && old_ver != &item.locked.version
                {
                    let version_dir = bundle_store.join(&item.tool_name).join(old_ver);
                    let old_path = version_dir.join(&platform);
                    obsolete_dirs.push((old_path, version_dir));
                }
                updated += 1;
                "↑"
            } else if item.platform_missing {
                platform_added += 1;
                "⊕"
            } else {
                added += 1;
                "+"
            };

            let invalidated = manifest.set_tool_platform_details(
                item.tool_name.clone(),
                &platform,
                item.locked.version.clone(),
                format!(
                    "store/{}/{}/{}",
                    item.tool_name, item.locked.version, platform
                ),
                item.size,
                item.digest.clone(),
                abi.clone(),
                item.resolved.portable_source.clone(),
                item.resolved.checksum.clone(),
                item.resolved.rez_build.clone(),
                item.resolved.rez_source_id.clone(),
                item.resolved.metadata.clone(),
                item.resolved.rez_metadata.clone(),
            );
            if !invalidated.is_empty() {
                update_lines.push(format!(
                    "  ⚠ {} identity changed; invalidated stale platform entries [{}]. Re-run 'vx bundle update' on those platforms.",
                    item.tool_name,
                    invalidated.join(", ")
                ));
            }

            update_lines.push(format!(
                "  {} {} {} [{}] ({} MB)",
                action,
                item.tool_name,
                item.locked.version,
                platform,
                item.size / 1024 / 1024
            ));
        }

        // Atomically save manifest before removing backups or obsolete version dirs.
        manifest.created_at = now_rfc3339();
        manifest.save(&manifest_path)?;
        Ok(())
    })();

    if let Err(err) = commit_result {
        for (dest, backup) in swapped.into_iter().rev() {
            let _ = fs::remove_dir_all(&dest);
            if let Some(b) = backup {
                let _ = fs::rename(b, dest);
            }
        }
        return Err(err);
    }

    for (_, backup) in swapped {
        if let Some(b) = backup {
            let _ = fs::remove_dir_all(b);
        }
    }
    for (old_path, version_dir) in obsolete_dirs {
        if old_path.exists() {
            let _ = fs::remove_dir_all(&old_path);
        }
        if version_dir.exists()
            && let Ok(mut entries) = fs::read_dir(&version_dir)
            && entries.next().is_none()
        {
            let _ = fs::remove_dir_all(&version_dir);
        }
    }
    for line in update_lines {
        println!("{line}");
    }

    if updated == 0 && added == 0 && platform_added == 0 {
        println!("✓ Bundle is up to date for {}", platform);
    } else {
        println!(
            "\n✓ Bundle updated: {} version updates, {} new tools, {} platform additions",
            updated, added, platform_added
        );
        println!("  Platforms: {}", manifest.platforms.join(", "));
        println!(
            "  Total: {} tools, {} MB",
            manifest.tools.len(),
            manifest.total_size / 1024 / 1024
        );
    }

    Ok(())
}

/// Handle bundle status command
pub async fn handle_status(verbose: bool) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config_path =
        find_vx_config(&current_dir).map_err(|e| anyhow::anyhow!("No vx.toml found: {}", e))?;

    let project_root = config_path.parent().unwrap_or(&current_dir);
    let bundle_dir = project_root.join(PROJECT_VX_DIR).join(BUNDLE_DIR);
    let manifest_path = bundle_dir.join(BUNDLE_MANIFEST);

    if !manifest_path.exists() {
        println!("No bundle found");
        println!("Run 'vx bundle create' to create one");
        return Ok(());
    }

    let manifest = BundleManifest::load(&manifest_path)?;
    let current_platform = current_platform();

    println!("Bundle Status");
    println!("─────────────────────────────────────");
    println!("Version:   v{}", manifest.version);
    println!("Created:   {}", manifest.created_at);
    println!("vx:        {}", manifest.vx_version);
    println!("Size:      {} MB", manifest.total_size / 1024 / 1024);
    println!("Tools:     {}", manifest.tools.len());
    println!();
    println!("Platforms: {}", manifest.platforms.join(", "));

    let supports_current = manifest.supports_platform(&current_platform);
    if supports_current {
        println!(
            "           ✓ Current platform ({}) is supported",
            current_platform
        );
    } else {
        println!(
            "           ⚠ Current platform ({}) NOT in bundle",
            current_platform
        );
        println!("           Run 'vx bundle update' to add it");
    }

    if verbose || manifest.tools.len() <= 10 {
        println!("\nBundled tools:");
        for (name, tool) in &manifest.tools {
            let platforms: Vec<&str> = tool.available_platforms();
            let has_current = tool.path_for_platform(&current_platform).is_some();
            let status = if has_current { "✓" } else { "○" };
            println!(
                "  {} {} {} ({} MB) [{}]",
                status,
                name,
                tool.version,
                tool.size / 1024 / 1024,
                platforms.join(", ")
            );
            if verbose {
                if !tool.source.is_empty() {
                    println!("      source: {}", tool.source);
                }
                if let Some(ref build) = tool.rez_build {
                    println!("      rez_build: {build}");
                }
                if let Some(ref source_id) = tool.rez_source_id {
                    println!("      rez_source_id: {source_id}");
                }
                if let Some(ref checksum) = tool.checksum {
                    println!("      checksum: {checksum}");
                }
                if let Some(digest) = tool.platform_digests.get(&current_platform) {
                    println!("      digest[{current_platform}]: {digest}");
                }
            }
        }
    }

    // Check if online detection is working
    println!(
        "\nNetwork status: {}",
        if is_online() { "Online" } else { "Offline" }
    );

    Ok(())
}

/// Handle bundle clean command
pub async fn handle_clean(force: bool) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config_path =
        find_vx_config(&current_dir).map_err(|e| anyhow::anyhow!("No vx.toml found: {}", e))?;

    let project_root = config_path.parent().unwrap_or(&current_dir);
    let bundle_dir = project_root.join(PROJECT_VX_DIR).join(BUNDLE_DIR);

    if !bundle_dir.exists() {
        println!("No bundle to clean");
        return Ok(());
    }

    if !force {
        println!("This will remove the bundle at: {}", bundle_dir.display());
        println!("Use --force to confirm");
        return Ok(());
    }

    fs::remove_dir_all(&bundle_dir)?;
    println!("✓ Bundle removed");

    Ok(())
}

/// Handle bundle export command - create a portable tar.gz archive
/// Supports exporting specific tools and/or platforms
pub async fn handle_export(
    output: Option<PathBuf>,
    tools: Option<Vec<String>>,
    platforms: Option<Vec<String>>,
    verbose: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config_path =
        find_vx_config(&current_dir).map_err(|e| anyhow::anyhow!("No vx.toml found: {}", e))?;

    let project_root = config_path.parent().unwrap_or(&current_dir);
    let bundle_dir = project_root.join(PROJECT_VX_DIR).join(BUNDLE_DIR);
    let manifest_path = bundle_dir.join(BUNDLE_MANIFEST);

    if !manifest_path.exists() {
        return Err(anyhow::anyhow!(
            "No bundle found. Run 'vx bundle create' first."
        ));
    }

    let manifest = BundleManifest::load(&manifest_path)?;

    // Determine which platforms to export (fail closed on unknown requested platforms)
    let platforms_to_export: Vec<String> = match &platforms {
        Some(requested) => {
            for plat in requested {
                if !manifest.platforms.contains(plat) {
                    return Err(anyhow::anyhow!(
                        "Requested platform '{}' is not in bundle. Available: {}",
                        plat,
                        manifest.platforms.join(", ")
                    ));
                }
            }
            let dedup: BTreeSet<String> = requested.iter().cloned().collect();
            dedup.into_iter().collect()
        }
        None => manifest.platforms.clone(),
    };

    if platforms_to_export.is_empty() {
        return Err(anyhow::anyhow!(
            "No matching platforms. Available: {}",
            manifest.platforms.join(", ")
        ));
    }

    // Determine output path (include platforms in name if filtered)
    let output_path = output.unwrap_or_else(|| {
        let platform_suffix = if platforms_to_export.len() == 1 {
            platforms_to_export[0].clone()
        } else if platforms_to_export.len() == manifest.platforms.len() {
            "multi".to_string()
        } else {
            format!("{}-platforms", platforms_to_export.len())
        };
        current_dir.join(format!("vx-bundle-{}.tar.gz", platform_suffix))
    });

    // Filter tools if specified (fail closed on unknown requested tools)
    let mut tools_to_export: Vec<String> = match &tools {
        Some(requested) => {
            for name in requested {
                if !manifest.tools.contains_key(name) {
                    return Err(anyhow::anyhow!(
                        "Requested tool '{}' is not in bundle manifest",
                        name
                    ));
                }
            }
            let set: BTreeSet<String> = requested.iter().cloned().collect();
            set.into_iter().collect()
        }
        None => manifest.tools.keys().cloned().collect(),
    };
    tools_to_export.sort();

    if tools_to_export.is_empty() {
        return Err(anyhow::anyhow!("No tools to export"));
    }

    // When vx.lock exists, fail closed if any locked tool/dependency is missing or drifted.
    let lock_path = project_root.join(LOCK_FILE_NAME);
    if lock_path.exists() {
        let lockfile = LockFile::load(&lock_path)
            .with_context(|| format!("Failed to load {}", lock_path.display()))?;
        let required_roots: Vec<String> = match &tools {
            Some(requested) => requested.clone(),
            None => lockfile
                .tool_names()
                .iter()
                .map(|s| s.to_string())
                .collect(),
        };
        let required_tools = expand_locked_dependencies(&lockfile, required_roots);
        for tool_name in &required_tools {
            let locked = lockfile.get_tool(tool_name).ok_or_else(|| {
                anyhow::anyhow!(
                    "Tool '{}' is not present in {}. Run 'vx lock' first.",
                    tool_name,
                    LOCK_FILE_NAME
                )
            })?;
            let bundled = manifest.tools.get(tool_name).ok_or_else(|| {
                anyhow::anyhow!(
                    "Bundle is missing locked tool '{}@{}' from {}. Run 'vx bundle create' or 'vx bundle update'.",
                    tool_name,
                    locked.version,
                    LOCK_FILE_NAME
                )
            })?;
            verify_bundled_tool_matches_lock(tool_name, bundled, locked)?;
            if tools.is_some() && !tools_to_export.contains(tool_name) {
                return Err(anyhow::anyhow!(
                    "Export selection is missing locked dependency '{}@{}' from {}.",
                    tool_name,
                    locked.version,
                    LOCK_FILE_NAME
                ));
            }
        }
        // Also validate any active explicit Rez source configuration for exported tools.
        for tool_name in &tools_to_export {
            let bundled = &manifest.tools[tool_name];
            match crate::registry::active_rez_source_for_tool(tool_name) {
                Some(Err(err)) => {
                    return Err(anyhow::anyhow!(
                        "Invalid explicit Rez source for '{tool_name}': {err}"
                    ));
                }
                Some(Ok(rez_source)) => {
                    if bundled.source != rez_source.source_id
                        || bundled.rez_source_id.as_deref()
                            != Some(rez_source.identity_hash.as_str())
                    {
                        return Err(anyhow::anyhow!(
                            "Rez source drift for '{}@{}': bundle has source='{}' (id={}), active config has source='{}' (id={}).",
                            tool_name,
                            bundled.version,
                            bundled.source,
                            bundled.rez_source_id.as_deref().unwrap_or("<none>"),
                            rez_source.source_id,
                            rez_source.identity_hash
                        ));
                    }
                }
                None => {
                    if let Some(ref bundled_id) = bundled.rez_source_id {
                        return Err(anyhow::anyhow!(
                            "Bundle tool '{}@{}' is locked to explicit Rez source id '{bundled_id}', which is no longer configured.",
                            tool_name,
                            bundled.version
                        ));
                    }
                }
            }
        }
    }

    let bundle_store = bundle_dir.join("store");
    let mut export_manifest = manifest.clone();
    export_manifest
        .tools
        .retain(|k, _| tools_to_export.contains(k));
    export_manifest.platforms = platforms_to_export.clone();

    // Verify all payloads exist and match recorded digests before creating archive.
    let mut archive_dirs: Vec<(PathBuf, String)> = Vec::new();
    for tool_name in &tools_to_export {
        let tool_info = &manifest.tools[tool_name];
        let tool_version_path = bundle_store.join(tool_name).join(&tool_info.version);

        if !tool_version_path.exists() {
            return Err(anyhow::anyhow!(
                "Tool '{}@{}' payload directory is missing from bundle store",
                tool_name,
                tool_info.version
            ));
        }

        if let Some(exported_tool) = export_manifest.tools.get_mut(tool_name) {
            exported_tool
                .platform_paths
                .retain(|k, _| platforms_to_export.contains(k));
            exported_tool
                .platform_sizes
                .retain(|k, _| platforms_to_export.contains(k));
            exported_tool
                .platform_digests
                .retain(|k, _| platforms_to_export.contains(k));
            exported_tool
                .platform_abis
                .retain(|k, _| platforms_to_export.contains(k));
            exported_tool
                .platform_rez
                .retain(|k, _| platforms_to_export.contains(k));
        }

        let mut added_legacy = false;
        for platform in &platforms_to_export {
            let platform_path = tool_version_path.join(platform);
            let (source_dir, tar_prefix) = if platform_path.is_dir() {
                (
                    platform_path,
                    format!("store/{}/{}/{}", tool_name, tool_info.version, platform),
                )
            } else {
                let has_platform_subdirs = tool_version_path
                    .read_dir()
                    .map(|d| {
                        d.filter_map(|e| e.ok())
                            .filter(|e| e.path().is_dir())
                            .any(|e| {
                                let name = e.file_name().to_string_lossy().to_string();
                                name.contains('-')
                                    && (name.contains("windows")
                                        || name.contains("linux")
                                        || name.contains("macos"))
                            })
                    })
                    .unwrap_or(false);

                if !has_platform_subdirs && !added_legacy {
                    added_legacy = true;
                    (
                        tool_version_path.clone(),
                        format!("store/{}/{}", tool_name, tool_info.version),
                    )
                } else {
                    return Err(anyhow::anyhow!(
                        "Tool '{}@{}' is missing payload for platform '{platform}'",
                        tool_name,
                        tool_info.version
                    ));
                }
            };

            let (actual_digest, actual_size, file_count) = compute_dir_digest(&source_dir)?;
            if file_count == 0 {
                return Err(anyhow::anyhow!(
                    "Tool '{}@{}' [{platform}] payload directory is empty",
                    tool_name,
                    tool_info.version
                ));
            }
            if manifest.raw_version >= 2 {
                let expected_digest = tool_info.platform_digests.get(platform).ok_or_else(|| {
                    anyhow::anyhow!(
                        "Bundle manifest v2 is missing required platform digest for '{}@{}' [{platform}]",
                        tool_name,
                        tool_info.version
                    )
                })?;
                if expected_digest != &actual_digest {
                    return Err(anyhow::anyhow!(
                        "Bundle payload digest mismatch for '{}@{}' [{platform}]: expected {expected_digest}, found {actual_digest}",
                        tool_name,
                        tool_info.version
                    ));
                }
            } else if let Some(expected_digest) = tool_info.platform_digests.get(platform)
                && expected_digest != &actual_digest
            {
                return Err(anyhow::anyhow!(
                    "Bundle payload digest mismatch for '{}@{}' [{platform}]: expected {expected_digest}, found {actual_digest}",
                    tool_name,
                    tool_info.version
                ));
            }
            read_and_verify_rez_receipt(&source_dir, tool_info.checksum.as_deref())?;
            if let Some(exported_tool) = export_manifest.tools.get_mut(tool_name) {
                exported_tool
                    .platform_sizes
                    .insert(platform.clone(), actual_size);
            }
            archive_dirs.push((source_dir, tar_prefix));
        }
    }

    export_manifest.recalculate_totals();

    println!("Exporting bundle to {}...", output_path.display());
    if platforms_to_export.len() < manifest.platforms.len() {
        println!("  Platforms: {}", platforms_to_export.join(", "));
    }

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let tmp_output = staging_dir_path(
        output_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
        ".bundle-export",
    );

    let write_result: Result<()> = (|| {
        let file = fs::File::create(&tmp_output)
            .with_context(|| format!("Failed to create {}", tmp_output.display()))?;

        let enc = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut tar = tar::Builder::new(enc);

        let manifest_json = serde_json::to_string_pretty(&export_manifest)?;
        let manifest_bytes = manifest_json.as_bytes();
        let mut header = tar::Header::new_gnu();
        header.set_path(BUNDLE_MANIFEST)?;
        header.set_size(manifest_bytes.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        );
        header.set_cksum();
        tar.append(&header, manifest_bytes)?;

        for (source_dir, tar_prefix) in &archive_dirs {
            if verbose {
                println!("  Adding {tar_prefix}...");
            }
            add_dir_to_tar(&mut tar, source_dir, tar_prefix)?;
        }

        tar.finish()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_output);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_output, &output_path) {
        let _ = fs::remove_file(&tmp_output);
        return Err(err).with_context(|| format!("Failed to write {}", output_path.display()));
    }

    let file_size = fs::metadata(&output_path)?.len();
    println!(
        "\n✓ Bundle exported: {} tools × {} platforms, {} MB compressed",
        tools_to_export.len(),
        platforms_to_export.len(),
        file_size / 1024 / 1024
    );
    println!("  Archive: {}", output_path.display());

    Ok(())
}

/// Handle bundle import command - restore from a tar.gz archive
pub async fn handle_import(archive: &Path, force: bool, verbose: bool) -> Result<()> {
    if !archive.exists() {
        return Err(anyhow::anyhow!("Archive not found: {}", archive.display()));
    }

    let current_dir = std::env::current_dir()?;
    let config_path =
        find_vx_config(&current_dir).map_err(|e| anyhow::anyhow!("No vx.toml found: {}", e))?;

    let project_root = config_path.parent().unwrap_or(&current_dir);
    let bundle_dir = project_root.join(PROJECT_VX_DIR).join(BUNDLE_DIR);
    let manifest_path = bundle_dir.join(BUNDLE_MANIFEST);

    // Check if bundle already exists
    if manifest_path.exists() && !force {
        return Err(anyhow::anyhow!(
            "Bundle already exists. Use --force to overwrite."
        ));
    }

    println!("Importing bundle from {}...", archive.display());

    let vx_dir = project_root.join(PROJECT_VX_DIR);
    fs::create_dir_all(&vx_dir)?;
    let staged_dir = staging_dir_path(&vx_dir, ".bundle-import");
    fs::create_dir_all(&staged_dir)?;

    let import_result: Result<BundleManifest> = (|| {
        // Extract tar.gz archive into staging directory
        let file = fs::File::open(archive)
            .with_context(|| format!("Failed to open {}", archive.display()))?;

        let dec = flate2::read::GzDecoder::new(file);
        let mut tar = tar::Archive::new(dec);

        let mut manifest: Option<BundleManifest> = None;
        let mut pending_symlinks: Vec<(PathBuf, PathBuf)> = Vec::new();

        for entry in tar.entries()? {
            let mut entry = entry?;
            let path = entry.path()?.to_path_buf();

            if !is_safe_archive_path(&path) {
                return Err(anyhow::anyhow!(
                    "Refusing unsafe path in bundle archive: {}",
                    path.display()
                ));
            }

            if path.to_string_lossy() == BUNDLE_MANIFEST {
                let mut content = String::new();
                entry.read_to_string(&mut content)?;
                manifest = Some(BundleManifest::parse(&content)?);
                if verbose {
                    println!("  Found manifest");
                }
            } else if path.starts_with("store/") {
                let entry_type = entry.header().entry_type();
                if entry_type.is_symlink() {
                    let target = entry
                        .link_name()?
                        .ok_or_else(|| {
                            anyhow::anyhow!(
                                "Symlink entry in bundle archive missing link target: {}",
                                path.display()
                            )
                        })?
                        .into_owned();
                    pending_symlinks.push((path, target));
                    continue;
                }
                if !entry_type.is_file() {
                    if entry_type.is_dir() {
                        fs::create_dir_all(staged_dir.join(&path))?;
                    }
                    continue;
                }

                let dest_path = staged_dir.join(&path);

                if let Some(parent) = dest_path.parent() {
                    fs::create_dir_all(parent)?;
                }

                let mut file = fs::File::create(&dest_path)?;
                std::io::copy(&mut entry, &mut file)?;

                // Preserve permissions
                if let Ok(mode) = entry.header().mode() {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::set_permissions(&dest_path, fs::Permissions::from_mode(mode))?;
                    }
                    let _ = mode; // Suppress unused warning on Windows
                }

                if verbose && path.components().count() == 4 {
                    let parts: Vec<_> = path.components().collect();
                    if parts.len() >= 3 {
                        println!(
                            "  Extracting {}/{}",
                            parts[1].as_os_str().to_string_lossy(),
                            parts[2].as_os_str().to_string_lossy()
                        );
                    }
                }
            }
        }

        let mut manifest =
            manifest.ok_or_else(|| anyhow::anyhow!("Archive does not contain a valid manifest"))?;

        // Build exact manifest tool roots so symlink validation never guesses by path depth.
        let tool_roots = collect_manifest_tool_roots(&manifest);
        #[cfg(not(unix))]
        let host_platform = current_platform();
        let mut virtual_symlinks: HashMap<String, Vec<(String, PathBuf)>> = HashMap::new();

        for (sym_path, target) in pending_symlinks {
            let (platform, root_rel, rel_in_tool) =
                strip_bundle_tool_prefix(&sym_path, &tool_roots).ok_or_else(|| {
                    anyhow::anyhow!(
                        "Refusing symlink outside declared bundle tool roots: {}",
                        sym_path.display()
                    )
                })?;
            if !is_safe_relative_symlink(&rel_in_tool, &target) {
                return Err(anyhow::anyhow!(
                    "Refusing unsafe symlink in bundle archive: {} -> {}",
                    sym_path.display(),
                    target.display()
                ));
            }
            #[cfg(unix)]
            {
                let dest_path = staged_dir.join(&sym_path);
                if let Some(parent) = dest_path.parent() {
                    fs::create_dir_all(parent)?;
                }
                std::os::unix::fs::symlink(&target, &dest_path)?;
                let _ = (platform, root_rel, &mut virtual_symlinks);
            }
            #[cfg(not(unix))]
            {
                if platform == host_platform {
                    return Err(anyhow::anyhow!(
                        "Cannot materialize symlink '{}' for current platform '{}' on non-Unix host",
                        sym_path.display(),
                        host_platform
                    ));
                }
                let rel_key = rel_in_tool.to_string_lossy().replace('\\', "/");
                virtual_symlinks
                    .entry(root_rel)
                    .or_default()
                    .push((rel_key, target));
            }
        }

        // Verify every declared tool payload exists and matches recorded digests and receipts.
        for (tool_name, tool) in &manifest.tools {
            if tool.platform_paths.is_empty() {
                let rel = normalize_rel_prefix(if !tool.path.is_empty() {
                    tool.path.as_str()
                } else {
                    ""
                });
                let rel = if rel.is_empty() {
                    format!("store/{}/{}", tool_name, tool.version)
                } else {
                    rel
                };
                if !is_safe_archive_path(Path::new(&rel)) {
                    return Err(anyhow::anyhow!(
                        "Unsafe path in manifest for tool '{tool_name}': {rel}"
                    ));
                }
                let target_dir = staged_dir.join(&rel);
                let extras = virtual_symlinks.get(&rel).map(Vec::as_slice).unwrap_or(&[]);
                if !target_dir.is_dir() && extras.is_empty() {
                    return Err(anyhow::anyhow!(
                        "Archive is missing payload for tool '{}@{}' at '{}'",
                        tool_name,
                        tool.version,
                        rel
                    ));
                }
                let (actual_digest, _, entry_count) =
                    compute_dir_digest_with_virtual_symlinks(&target_dir, extras)?;
                if entry_count == 0 {
                    return Err(anyhow::anyhow!(
                        "Archive payload for tool '{}@{}' at '{}' is empty",
                        tool_name,
                        tool.version,
                        rel
                    ));
                }
                let expected = tool
                    .platform_digests
                    .get(&manifest.platform)
                    .or_else(|| tool.platform_digests.values().next());
                if manifest.raw_version >= 2 && expected.is_none() {
                    return Err(anyhow::anyhow!(
                        "Archive manifest v2 is missing required platform digest for '{}@{}'",
                        tool_name,
                        tool.version
                    ));
                }
                if let Some(expected_digest) = expected
                    && &actual_digest != expected_digest
                {
                    return Err(anyhow::anyhow!(
                        "Archive payload digest mismatch for '{}@{}': expected {expected_digest}, found {actual_digest}",
                        tool_name,
                        tool.version
                    ));
                }
                if target_dir.is_dir() {
                    read_and_verify_rez_receipt(&target_dir, tool.checksum.as_deref())?;
                }
            } else {
                for (platform, raw_rel) in &tool.platform_paths {
                    let rel = normalize_rel_prefix(raw_rel);
                    if !is_safe_archive_path(Path::new(&rel)) {
                        return Err(anyhow::anyhow!(
                            "Unsafe path in manifest for tool '{tool_name}' [{platform}]: {rel}"
                        ));
                    }
                    let target_dir = staged_dir.join(&rel);
                    let extras = virtual_symlinks.get(&rel).map(Vec::as_slice).unwrap_or(&[]);
                    if !target_dir.is_dir() && extras.is_empty() {
                        return Err(anyhow::anyhow!(
                            "Archive is missing payload for tool '{}@{}' [{platform}] at '{rel}'",
                            tool_name,
                            tool.version
                        ));
                    }
                    let (actual_digest, _, entry_count) =
                        compute_dir_digest_with_virtual_symlinks(&target_dir, extras)?;
                    if entry_count == 0 {
                        return Err(anyhow::anyhow!(
                            "Archive payload for tool '{}@{}' [{platform}] at '{rel}' is empty",
                            tool_name,
                            tool.version
                        ));
                    }
                    if manifest.raw_version >= 2 {
                        let expected_digest =
                            tool.platform_digests.get(platform).ok_or_else(|| {
                                anyhow::anyhow!(
                                    "Archive manifest v2 is missing required platform digest for '{}@{}' [{platform}]",
                                    tool_name,
                                    tool.version
                                )
                            })?;
                        if &actual_digest != expected_digest {
                            return Err(anyhow::anyhow!(
                                "Archive payload digest mismatch for '{}@{}' [{platform}]: expected {expected_digest}, found {actual_digest}",
                                tool_name,
                                tool.version
                            ));
                        }
                    } else if let Some(expected_digest) = tool.platform_digests.get(platform)
                        && &actual_digest != expected_digest
                    {
                        return Err(anyhow::anyhow!(
                            "Archive payload digest mismatch for '{}@{}' [{platform}]: expected {expected_digest}, found {actual_digest}",
                            tool_name,
                            tool.version
                        ));
                    }
                    if target_dir.is_dir() {
                        read_and_verify_rez_receipt(&target_dir, tool.checksum.as_deref())?;
                    }
                }
            }
        }

        if manifest.created_at.trim().is_empty() {
            manifest.created_at = now_rfc3339();
        }
        manifest.save(&staged_dir.join(BUNDLE_MANIFEST))?;
        Ok(manifest)
    })();

    let manifest = match import_result {
        Ok(m) => m,
        Err(err) => {
            let _ = fs::remove_dir_all(&staged_dir);
            return Err(err);
        }
    };

    if let Err(err) = replace_dir(&staged_dir, &bundle_dir) {
        let _ = fs::remove_dir_all(&staged_dir);
        return Err(err);
    }

    println!("\n✓ Bundle imported: {} tools", manifest.tools.len());
    println!("  Location: {}", bundle_dir.display());

    Ok(())
}

fn normalize_rel_prefix(raw: &str) -> String {
    raw.replace('\\', "/").trim_matches('/').to_string()
}

fn verify_bundled_tool_matches_lock(
    tool_name: &str,
    bundled: &BundledTool,
    locked: &LockedTool,
) -> Result<()> {
    if bundled.version != locked.version {
        return Err(anyhow::anyhow!(
            "Bundle version drift for '{tool_name}': bundle has '{}', vx.lock expects '{}'.",
            bundled.version,
            locked.version
        ));
    }

    let locked_rez_id = locked.metadata.get("rez_source_id").map(String::as_str);
    let expected_source = sanitize_source_string(&locked.source);
    match locked_rez_id {
        Some(expected_id) => {
            if bundled.rez_source_id.as_deref() != Some(expected_id)
                || bundled.source != expected_source
            {
                return Err(anyhow::anyhow!(
                    "Bundle Rez source drift for '{tool_name}@{}': bundle has source='{}' (id={}), vx.lock expects source='{}' (id={}).",
                    bundled.version,
                    bundled.source,
                    bundled.rez_source_id.as_deref().unwrap_or("<none>"),
                    expected_source,
                    expected_id
                ));
            }
        }
        None => {
            if bundled.rez_source_id.is_some() {
                return Err(anyhow::anyhow!(
                    "Bundle Rez source drift for '{tool_name}@{}': bundle has unexpected rez_source_id '{}', vx.lock expects non-Rez source '{}'.",
                    bundled.version,
                    bundled.rez_source_id.as_deref().unwrap_or(""),
                    expected_source
                ));
            }
            if !locked.source.trim().is_empty() && bundled.source != expected_source {
                return Err(anyhow::anyhow!(
                    "Bundle source drift for '{tool_name}@{}': bundle has '{}', vx.lock expects '{}'.",
                    bundled.version,
                    bundled.source,
                    expected_source
                ));
            }
        }
    }

    let locked_build = locked.metadata.get("rez_build").map(String::as_str);
    if bundled.rez_build.as_deref() != locked_build {
        return Err(anyhow::anyhow!(
            "Bundle rez_build drift for '{tool_name}@{}': bundle has {:?}, vx.lock expects {:?}.",
            bundled.version,
            bundled.rez_build,
            locked_build
        ));
    }

    if let Some(locked_checksum) = locked.checksum.as_deref() {
        let expected = normalize_sha256(locked_checksum)?;
        let actual = bundled
            .checksum
            .as_deref()
            .map(normalize_sha256)
            .transpose()?
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Bundle is missing checksum for '{tool_name}@{}'; vx.lock expects {expected}.",
                    bundled.version
                )
            })?;
        if actual != expected {
            return Err(anyhow::anyhow!(
                "Bundle checksum mismatch for '{tool_name}@{}': bundle has {actual}, vx.lock expects {expected}.",
                bundled.version
            ));
        }
    }

    Ok(())
}

/// Collect `(platform, normalized_tool_root_rel)` pairs from a manifest for exact prefix matching.
fn collect_manifest_tool_roots(manifest: &BundleManifest) -> Vec<(String, String)> {
    let mut roots = Vec::new();
    for (tool_name, tool) in &manifest.tools {
        if tool.platform_paths.is_empty() {
            let rel = if !tool.path.is_empty() {
                normalize_rel_prefix(&tool.path)
            } else {
                format!("store/{}/{}", tool_name, tool.version)
            };
            roots.push((manifest.platform.clone(), rel));
        } else {
            for (platform, rel) in &tool.platform_paths {
                roots.push((platform.clone(), normalize_rel_prefix(rel)));
            }
        }
    }
    roots.sort_by_key(|(_, r)| std::cmp::Reverse(r.len()));
    roots
}

/// Match an archive entry against declared manifest tool roots (longest prefix wins)
/// and return `(platform, root_rel, rel_path_inside_tool_root)`.
fn strip_bundle_tool_prefix(
    path: &Path,
    tool_roots: &[(String, String)],
) -> Option<(String, String, PathBuf)> {
    let norm = normalize_rel_prefix(&path.to_string_lossy());
    for (platform, root_rel) in tool_roots {
        if let Some(rest) = norm.strip_prefix(root_rel)
            && let Some(rel) = rest.strip_prefix('/')
        {
            return Some((platform.clone(), root_rel.clone(), PathBuf::from(rel)));
        }
    }
    None
}

/// Add a directory recursively to a tar archive in deterministic sorted order.
/// Uses append_path_with_name for PAX extension support (long paths) and preserves safe relative symlinks.
fn add_dir_to_tar<W: Write>(tar: &mut tar::Builder<W>, src: &Path, prefix: &str) -> Result<()> {
    add_dir_to_tar_inner(tar, src, src, prefix)
}

fn add_dir_to_tar_inner<W: Write>(
    tar: &mut tar::Builder<W>,
    root: &Path,
    src: &Path,
    prefix: &str,
) -> Result<()> {
    let mut entries = fs::read_dir(src)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name();
        let tar_path = format!("{}/{}", prefix, name.to_string_lossy());
        let meta = fs::symlink_metadata(&path)?;
        let ft = meta.file_type();

        if ft.is_symlink() {
            let target = fs::read_link(&path)?;
            let rel = path.strip_prefix(root).unwrap_or(&path);
            if !is_safe_relative_symlink(rel, &target) {
                return Err(anyhow::anyhow!(
                    "Refusing unsafe symlink outside bundle root: {} -> {}",
                    path.display(),
                    target.display()
                ));
            }
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o777);
            header.set_cksum();
            tar.append_link(&mut header, &tar_path, &target)
                .with_context(|| format!("Failed to add symlink {} to archive", tar_path))?;
        } else if ft.is_dir() {
            add_dir_to_tar_inner(tar, root, &path, &tar_path)?;
        } else {
            // Use append_path_with_name which handles long paths automatically
            // by using PAX extensions when necessary
            tar.append_path_with_name(&path, &tar_path)
                .with_context(|| format!("Failed to add {} to archive", tar_path))?;
        }
    }

    Ok(())
}

/// Copy directory recursively (preserving safe relative symlinks on Unix) and return total size
fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<u64> {
    copy_dir_recursive_inner(src, src, dst)
}

fn copy_dir_recursive_inner(root: &Path, src: &Path, dst: &Path) -> Result<u64> {
    let mut total_size = 0u64;

    if !dst.exists() {
        fs::create_dir_all(dst)?;
    }

    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let meta = fs::symlink_metadata(&src_path)?;
        let ft = meta.file_type();

        if ft.is_symlink() {
            let target = fs::read_link(&src_path)?;
            let rel = src_path.strip_prefix(root).unwrap_or(&src_path);
            if !is_safe_relative_symlink(rel, &target) {
                return Err(anyhow::anyhow!(
                    "Refusing unsafe symlink outside tool store root: {} -> {}",
                    src_path.display(),
                    target.display()
                ));
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&target, &dst_path).with_context(|| {
                    format!(
                        "Failed to preserve symlink {} -> {}",
                        dst_path.display(),
                        target.display()
                    )
                })?;
            }
            #[cfg(not(unix))]
            {
                let resolved = src_path.parent().unwrap_or(root).join(&target);
                let canon_root = fs::canonicalize(root).with_context(|| {
                    format!("Failed to resolve root directory {}", root.display())
                })?;
                let canon_target = fs::canonicalize(&resolved).with_context(|| {
                    format!(
                        "Cannot dereference symlink {} -> {}: target missing",
                        src_path.display(),
                        target.display()
                    )
                })?;
                if !canon_target.starts_with(&canon_root) {
                    return Err(anyhow::anyhow!(
                        "Refusing symlink whose resolved target escapes bundle root: {} -> {}",
                        src_path.display(),
                        canon_target.display()
                    ));
                }
                if canon_target.is_dir() {
                    total_size += copy_dir_recursive_inner(root, &canon_target, &dst_path)?;
                } else {
                    total_size += fs::metadata(&canon_target)?.len();
                    fs::copy(&canon_target, &dst_path)?;
                }
            }
        } else if ft.is_dir() {
            total_size += copy_dir_recursive_inner(root, &src_path, &dst_path)?;
        } else {
            total_size += meta.len();
            fs::copy(&src_path, &dst_path)?;

            // Preserve executable permissions on Unix
            #[cfg(unix)]
            {
                let perms = meta.permissions();
                fs::set_permissions(&dst_path, perms)?;
            }
        }
    }

    Ok(total_size)
}

/// Check if a bundle exists for the current project
pub fn has_bundle_at(project_root: &Path) -> bool {
    let manifest_path = project_root
        .join(PROJECT_VX_DIR)
        .join(BUNDLE_DIR)
        .join(BUNDLE_MANIFEST);
    manifest_path.exists()
}

/// Load bundle manifest for the project (local version for CLI status display)
pub fn load_bundle_manifest_local(project_root: &Path) -> Option<BundleManifest> {
    let manifest_path = project_root
        .join(PROJECT_VX_DIR)
        .join(BUNDLE_DIR)
        .join(BUNDLE_MANIFEST);

    BundleManifest::load(&manifest_path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_bundle_manifest_serialization() {
        let mut manifest = BundleManifest::new();
        manifest.add_tool(
            "python".to_string(),
            BundledTool {
                version: "3.12.12".to_string(),
                path: "store/python/3.12.12".to_string(),
                platform_paths: HashMap::new(),
                platform_sizes: BTreeMap::new(),
                platform_digests: BTreeMap::new(),
                platform_abis: BTreeMap::new(),
                size: 100_000_000,
                source: "python-build-standalone".to_string(),
                checksum: None,
                rez_build: None,
                rez_source_id: None,
                metadata: BTreeMap::new(),
                platform_rez: BTreeMap::new(),
            },
        );

        let json = serde_json::to_string(&manifest).unwrap();
        let parsed: BundleManifest = serde_json::from_str(&json).unwrap();

        assert_eq!(parsed.tools.len(), 1);
        assert!(parsed.tools.contains_key("python"));
    }

    #[test]
    fn test_has_bundle() {
        let temp = TempDir::new().unwrap();
        let project = temp.path();

        assert!(!has_bundle(project));

        // Create bundle structure
        let bundle_dir = project.join(PROJECT_VX_DIR).join(BUNDLE_DIR);
        fs::create_dir_all(&bundle_dir).unwrap();

        let manifest = BundleManifest::new();
        manifest.save(&bundle_dir.join(BUNDLE_MANIFEST)).unwrap();

        assert!(has_bundle(project));
    }
}
