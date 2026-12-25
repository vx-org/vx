//! Lock command implementation
//!
//! This module provides the `vx lock` command for generating and managing
//! the `vx.lock` file for reproducible environments.

use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashSet};
use vx_config::{ToolVersion, VxConfig, parse_config};
use vx_paths::PathManager;
use vx_paths::project::{LOCK_FILE_NAME, find_vx_config};
use vx_resolver::{
    Ecosystem, LockFile, LockedTool, ResolvedVersion, Version, VersionRequest, VersionSolver,
};
use vx_runtime::{Arch, Libc, Os, Platform, ProviderRegistry, RuntimeContext, VersionInfo};

/// Common platforms to generate download URLs for in the lock file.
/// These are the primary supported platforms for most tools.
pub fn common_platforms() -> Vec<Platform> {
    vec![
        Platform::new(Os::Windows, Arch::X86_64),
        Platform::new(Os::Windows, Arch::Aarch64),
        Platform::new(Os::MacOS, Arch::X86_64),
        Platform::new(Os::MacOS, Arch::Aarch64),
        Platform::new(Os::Linux, Arch::X86_64),
        Platform::new(Os::Linux, Arch::Aarch64),
        Platform::with_libc(Os::Linux, Arch::X86_64, Libc::Musl),
        Platform::with_libc(Os::Linux, Arch::Aarch64, Libc::Musl),
    ]
}

/// Resolve ABI-aware `platform_urls` entries for the common lock targets.
pub async fn resolve_platform_urls_for_lock(
    runtime: &dyn vx_runtime::Runtime,
    version: &str,
) -> Vec<(Platform, String, String)> {
    let mut entries = Vec::new();
    for platform in common_platforms() {
        let platform_key = platform.lock_key();
        if let Ok(Some(url)) = runtime.download_url(version, &platform).await {
            entries.push((platform, platform_key, url));
        }
    }
    entries
}

/// Handle the lock command
pub async fn handle(
    registry: &ProviderRegistry,
    ctx: &RuntimeContext,
    update: bool,
    update_tool: Option<&str>,
    dry_run: bool,
    verbose: bool,
) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config_path =
        find_vx_config(&current_dir).map_err(|e| anyhow::anyhow!("No vx.toml found: {}", e))?;

    let project_root = config_path.parent().unwrap_or(&current_dir);
    let lock_path = project_root.join(LOCK_FILE_NAME);

    // Load vx.toml
    let config = parse_config(&config_path)
        .with_context(|| format!("Failed to load {}", config_path.display()))?;

    // Load existing lock file if present
    let mut existing_lock = if lock_path.exists() {
        Some(LockFile::load(&lock_path).with_context(|| {
            format!("Failed to load existing lock file: {}", lock_path.display())
        })?)
    } else {
        None
    };

    // Determine which tools to resolve
    let tools_to_resolve = get_tools_to_resolve(&config, &existing_lock, update, update_tool);

    if tools_to_resolve.is_empty() {
        if let Some(ref mut existing) = existing_lock {
            // Even when no tools need resolving, we may need to prune
            // stale entries (tools removed from vx.toml but still in lock)
            let keep_tools: HashSet<String> = config.tools.keys().cloned().collect();
            let removed = existing.prune(&keep_tools);

            if removed.is_empty() {
                println!("✓ Lock file is up to date");
                return Ok(());
            }

            // Save the pruned lock file
            if dry_run {
                println!("\n--- vx.lock (dry run) ---\n");
                println!("Would remove {} stale tool(s):", removed.len());
                for name in &removed {
                    println!("  - {}", name);
                }
                return Ok(());
            }

            existing.save(&lock_path)?;
            println!(
                "✓ Pruned {} stale tool(s) from {}",
                removed.len(),
                LOCK_FILE_NAME
            );
            if verbose {
                for name in &removed {
                    println!("  - removed {}", name);
                }
            }
            return Ok(());
        } else {
            println!("No tools configured in vx.toml");
            return Ok(());
        }
    }

    if verbose {
        println!("Resolving versions for {} tools...", tools_to_resolve.len());
    }

    // Create solver and resolve versions
    let solver = VersionSolver::new();
    let mut new_lock = existing_lock.clone().unwrap_or_default();
    let mut resolved_tools: HashSet<String> = HashSet::new();
    let mut failed_tools: Vec<(String, String)> = Vec::new();

    // Resolve all tools and their dependencies recursively
    for (tool_name, version_str) in &tools_to_resolve {
        let success = resolve_tool_with_dependencies(
            registry,
            ctx,
            &solver,
            tool_name,
            version_str,
            &mut new_lock,
            &mut resolved_tools,
            &existing_lock,
            update,
            verbose,
        )
        .await;

        if !success {
            failed_tools.push((tool_name.clone(), version_str.clone()));
        }
    }

    // Prune tools from lock file that were not resolved in this run
    // and are not in vx.toml. This removes stale entries (e.g., tools
    // removed from vx.toml) while preserving auto-resolved dependencies.
    //
    // Build the set of tools to keep: config tools + resolved dependencies
    let keep_tools: HashSet<String> = {
        let mut keep: HashSet<String> = config.tools.keys().cloned().collect();
        keep.extend(resolved_tools.iter().cloned());
        keep
    };
    new_lock.prune(&keep_tools);

    // Add dependency relationships to lock file
    add_dependencies(&mut new_lock, registry);

    if dry_run {
        println!("\n--- vx.lock (dry run) ---\n");
        println!("{}", new_lock.to_string()?);
        if !failed_tools.is_empty() {
            return Err(anyhow::anyhow!(
                "Failed to resolve {} tool(s): {}",
                failed_tools.len(),
                failed_tools
                    .iter()
                    .map(|(name, _)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        return Ok(());
    }

    // If any tools failed to resolve, don't save the lock file
    if !failed_tools.is_empty() {
        println!("\n✗ Failed to resolve {} tool(s):", failed_tools.len());
        for (name, version) in &failed_tools {
            println!("  - {}@{}", name, version);
        }
        println!("\n💡 Fix the tool configuration in vx.toml before generating the lock file");
        return Err(anyhow::anyhow!(
            "Cannot generate lock file: {} tool(s) failed to resolve",
            failed_tools.len()
        ));
    }

    // Save lock file
    new_lock.save(&lock_path)?;

    let action = if existing_lock.is_some() {
        "Updated"
    } else {
        "Created"
    };
    println!(
        "✓ {} {} with {} tools",
        action,
        LOCK_FILE_NAME,
        new_lock.tools.len()
    );

    if verbose {
        for (name, tool) in &new_lock.tools {
            println!(
                "  {} = {} (from {})",
                name, tool.version, tool.resolved_from
            );
        }
    }

    Ok(())
}

/// Get version string from ToolVersion
fn get_version_string(version: &ToolVersion) -> String {
    match version {
        ToolVersion::Simple(s) => s.clone(),
        ToolVersion::Detailed(d) => d.version.clone(),
    }
}

/// Recursively resolve a tool and all its dependencies
///
/// This function:
/// 1. Resolves the tool's version
/// 2. Gets its dependencies from the runtime
/// 3. Recursively resolves each dependency
/// 4. Locks all resolved tools
///
/// Returns `true` if the tool was resolved successfully, `false` otherwise.
#[allow(clippy::too_many_arguments)]
async fn resolve_tool_with_dependencies(
    registry: &ProviderRegistry,
    ctx: &RuntimeContext,
    solver: &VersionSolver,
    tool_name: &str,
    version_str: &str,
    lock: &mut LockFile,
    resolved: &mut HashSet<String>,
    existing_lock: &Option<LockFile>,
    update: bool,
    verbose: bool,
) -> bool {
    // Avoid circular dependencies
    if resolved.contains(tool_name) {
        return true; // Already resolved
    }
    resolved.insert(tool_name.to_string());

    if verbose {
        println!("  Resolving {} @ {}...", tool_name, version_str);
    }

    // Resolve the tool's version
    match resolve_tool_version(registry, ctx, solver, tool_name, version_str, verbose).await {
        Ok(locked) => {
            if verbose {
                println!("    → {} (from {})", locked.version, locked.resolved_from);
            }
            lock.lock_tool(tool_name.to_string(), locked);

            // Get and resolve dependencies
            if let Some(provider) = registry.get_provider(tool_name)
                && let Some(runtime) = provider.get_runtime(tool_name)
            {
                let deps = runtime.dependencies();
                if verbose && !deps.is_empty() {
                    println!("    Found {} dependencies for {}", deps.len(), tool_name);
                }
                for dep in deps {
                    if !resolved.contains(&dep.name) {
                        // Use the dependency's version constraint, or "latest" if not specified
                        let dep_version = dep
                            .min_version
                            .as_ref()
                            .map(|v| format!(">={}", v))
                            .unwrap_or_else(|| "latest".to_string());

                        if verbose {
                            println!(
                                "    └─ Dependency: {} (required by {})",
                                dep.name, tool_name
                            );
                        }

                        // Recursively resolve the dependency
                        // Note: Dependency resolution failures don't fail the parent tool
                        Box::pin(resolve_tool_with_dependencies(
                            registry,
                            ctx,
                            solver,
                            &dep.name,
                            &dep_version,
                            lock,
                            resolved,
                            existing_lock,
                            update,
                            verbose,
                        ))
                        .await;
                    }
                }
            }
            true
        }
        Err(e) => {
            eprintln!("  ✗ Failed to resolve {}: {}", tool_name, e);
            let has_custom_source =
                crate::registry::active_rez_source_for_tool(tool_name).is_some();
            if !update && !has_custom_source {
                // Keep existing lock entry if not updating (except when a custom source
                // failed validation/resolution, which must fail closed).
                if let Some(existing) = existing_lock
                    && let Some(existing_tool) = existing.get_tool(tool_name)
                    && !existing_tool.metadata.contains_key("rez_source_id")
                {
                    lock.lock_tool(tool_name.to_string(), existing_tool.clone());
                    return true; // Kept existing, so not a failure
                }
            }
            false
        }
    }
}

/// Get tools that need to be resolved
fn get_tools_to_resolve(
    config: &VxConfig,
    existing_lock: &Option<LockFile>,
    update: bool,
    update_tool: Option<&str>,
) -> Vec<(String, String)> {
    let mut tools = Vec::new();

    for (name, version) in &config.tools {
        let version_str = get_version_string(version);

        // If updating specific tool, only include that tool
        if let Some(target) = update_tool {
            if name == target {
                tools.push((name.clone(), version_str));
            }
            continue;
        }

        // If updating all, include all tools
        if update {
            tools.push((name.clone(), version_str));
            continue;
        }

        let source_changed = match (
            existing_lock,
            crate::registry::active_rez_source_for_tool(name),
        ) {
            (_, Some(Err(_))) => true,
            (Some(lock), Some(Ok(source))) => lock.get_tool(name).is_none_or(|locked| {
                locked.source != source.source_id
                    || locked.metadata.get("rez_source_id").map(String::as_str)
                        != Some(source.identity_hash.as_str())
            }),
            (Some(lock), None) => lock
                .get_tool(name)
                .is_some_and(|locked| locked.metadata.contains_key("rez_source_id")),
            (None, _) => true,
        };

        // Otherwise, only include tools not in lock file or with changed version/source
        match existing_lock {
            Some(lock) => {
                if let Some(locked) = lock.get_tool(name) {
                    if locked.resolved_from != version_str || source_changed {
                        tools.push((name.clone(), version_str));
                    }
                } else {
                    tools.push((name.clone(), version_str));
                }
            }
            None => {
                tools.push((name.clone(), version_str));
            }
        }
    }

    tools
}

fn collect_expected_rez_sources(config: &VxConfig) -> Result<BTreeMap<String, (String, String)>> {
    let mut expected = BTreeMap::new();
    for name in config.tools.keys() {
        match crate::registry::active_rez_source_for_tool(name) {
            Some(Ok(source)) => {
                expected.insert(name.clone(), (source.source_id, source.identity_hash));
            }
            Some(Err(err)) => return Err(anyhow::anyhow!("{err}")),
            None => {}
        }
    }
    Ok(expected)
}

/// Resolve a single tool's version
async fn resolve_tool_version(
    registry: &ProviderRegistry,
    ctx: &RuntimeContext,
    solver: &VersionSolver,
    tool_name: &str,
    version_str: &str,
    verbose: bool,
) -> Result<LockedTool> {
    let active_rez_source = match crate::registry::active_rez_source_for_tool(tool_name) {
        Some(Ok(source)) => Some(source),
        Some(Err(err)) => return Err(anyhow::anyhow!("{err}")),
        None => None,
    };

    // Find provider for this tool
    let provider = registry
        .get_provider(tool_name)
        .ok_or_else(|| anyhow::anyhow!("Unknown tool: {}", tool_name))?;

    // Get runtime for this tool
    let runtime = provider
        .get_runtime(tool_name)
        .ok_or_else(|| anyhow::anyhow!("No runtime found for: {}", tool_name))?;

    // RFC 0040: Check version_info() for toolchain-managed tools (e.g., Rust).
    // When version_info() returns Some, the provider handles version mapping:
    // - store_as: the version string to record in the lock file
    // - download_version: None = use latest available from fetch_versions()
    if let Ok(Some(ref info)) = runtime.version_info(version_str, ctx).await {
        let locked_version = info.store_as.as_deref().unwrap_or(version_str).to_string();

        if verbose {
            println!(
                "    ℹ version_info: store_as={}, download_version={:?}",
                locked_version, info.download_version
            );
        }

        // Get download URL: use info.download_version if specified, else latest
        let current_platform = vx_runtime::Platform::current();
        let dl_version = if let Some(ref dv) = info.download_version {
            dv.clone()
        } else {
            // Download latest available installer version
            let versions = runtime.fetch_versions(ctx).await.unwrap_or_default();
            versions
                .first()
                .map(|v| v.version.clone())
                .unwrap_or_else(|| locked_version.clone())
        };

        let download_url = runtime
            .download_url(&dl_version, &current_platform)
            .await
            .ok()
            .flatten();

        let mut locked = LockedTool::new(locked_version, "provider".to_string())
            .with_resolved_from(version_str)
            .with_ecosystem(Ecosystem::Generic);
        if let Some(url) = download_url {
            locked = locked.with_download_url(url);
        }

        // Generate platform-specific URLs for cross-platform reproducibility
        for (_platform, platform_key, url) in
            resolve_platform_urls_for_lock(runtime.as_ref(), &dl_version).await
        {
            locked = locked.with_platform_url(platform_key, url);
        }

        return Ok(locked);
    }

    // Standard path: fetch versions and resolve via solver
    let versions = runtime.fetch_versions(ctx).await?;

    if versions.is_empty() {
        if active_rez_source.is_none()
            && let Some(locked) =
                try_lock_from_store(tool_name, version_str, &Ecosystem::Generic, verbose)?
        {
            return Ok(locked);
        }
        return Err(anyhow::anyhow!("No versions available for {}", tool_name));
    }

    // ── System-only providers ────────────────────────────────────────────
    // Some providers (msvc/cl, msbuild, curl, podman, systemctl, xcodebuild)
    // cannot be downloaded: `fetch_versions()` reports a single `system`
    // pseudo-version meaning "use whatever the host provides". There is no
    // version to pin, so only an explicit `system` request can be locked.
    if is_system_only(&versions) {
        return lock_system_only_tool(tool_name, version_str, verbose);
    }

    // Get ecosystem from runtime and convert to vx_resolver::Ecosystem
    let runtime_ecosystem = runtime.ecosystem();
    let ecosystem = match runtime_ecosystem {
        vx_runtime::Ecosystem::NodeJs => Ecosystem::NodeJs,
        vx_runtime::Ecosystem::Python => Ecosystem::Python,
        vx_runtime::Ecosystem::Rust => Ecosystem::Rust,
        vx_runtime::Ecosystem::Go => Ecosystem::Go,
        _ => Ecosystem::Generic,
    };

    // Check if this tool supports passthrough versions via metadata flag.
    // Note: Rust ecosystem passthrough is now handled by version_info() above.
    let is_passthrough = versions.iter().any(|v| {
        v.metadata
            .get("passthrough")
            .map(|s| s == "true")
            .unwrap_or(false)
    });

    // Parse version request
    let request = VersionRequest::parse(version_str);

    // For passthrough tools, use version directly
    let resolved = if is_passthrough {
        // Check if version matches a known channel
        if let Some(channel_version) = versions.iter().find(|v| v.version == version_str) {
            ResolvedVersion {
                version: Version::parse(&channel_version.version)
                    .unwrap_or_else(|| Version::new(0, 0, 0)),
                original_version: None,
                source: ecosystem.to_string(),
                metadata: channel_version.metadata.clone(),
                resolved_from: version_str.to_string(),
            }
        } else {
            if verbose {
                println!("    ℹ Using passthrough version: {}", version_str);
            }
            ResolvedVersion {
                version: Version::parse(version_str).unwrap_or_else(|| Version::new(0, 0, 0)),
                original_version: Some(version_str.to_string()),
                source: ecosystem.to_string(),
                metadata: std::collections::HashMap::new(),
                resolved_from: version_str.to_string(),
            }
        }
    } else {
        // Normal resolution through version solver
        match solver.resolve(tool_name, &request, &versions, &ecosystem) {
            Ok(resolved) => resolved,
            Err(e) => {
                // Fallback: lock from installed store version (disabled for explicit custom sources)
                if active_rez_source.is_none()
                    && let Some(locked) =
                        try_lock_from_store(tool_name, version_str, &ecosystem, verbose)?
                {
                    return Ok(locked);
                }
                return Err(anyhow::anyhow!("{}", e));
            }
        }
    };

    // Determine the download version string
    let download_version = if is_passthrough && resolved.original_version.is_some() {
        versions
            .first()
            .map(|v| v.version.clone())
            .unwrap_or_else(|| resolved.version.to_string())
    } else {
        resolved.version_string()
    };

    // Create locked tool entry
    //
    // `version_string()` keeps the upstream tag for version schemes that do not
    // round-trip through a normalized `Version` (e.g. vcpkg's "2025-12-16").
    let locked_source = active_rez_source
        .as_ref()
        .map(|s| s.source_id.clone())
        .unwrap_or_else(|| resolved.source.clone());
    let mut locked = LockedTool::new(resolved.version_string(), locked_source)
        .with_resolved_from(version_str)
        .with_ecosystem(ecosystem);

    // Generate platform-specific download URLs for cross-platform reproducibility.
    // This allows vx.lock to be used on any platform without re-resolving versions.
    let mut found_any_url = false;
    let mut current_raw_url: Option<String> = None;
    let current_platform = vx_runtime::Platform::current();
    for (platform, platform_key, url) in
        resolve_platform_urls_for_lock(runtime.as_ref(), &download_version).await
    {
        let portable_url = active_rez_source
            .as_ref()
            .map(|s| s.portable_lock_url(&url))
            .unwrap_or_else(|| url.clone());
        // Also set the current platform URL as the primary download_url
        if platform == current_platform {
            current_raw_url = Some(url);
            locked = locked.with_download_url(portable_url.clone());
        }
        locked = locked.with_platform_url(platform_key, portable_url);
        found_any_url = true;
    }

    if !found_any_url && verbose {
        eprintln!("    ⚠ Warning: No download URL available for {}", tool_name);
    }

    // Copy metadata
    for (key, value) in &resolved.metadata {
        locked = locked.with_metadata(key.clone(), value.clone());
    }

    if let Some(ref rez_source) = active_rez_source {
        let release_tag = rez_source.resolve_release_tag(provider.name(), &download_version)?;
        locked = locked
            .with_metadata("rez_build", release_tag)
            .with_metadata("rez_source_id", rez_source.identity_hash.clone());

        if let Some(ref raw_url) = current_raw_url
            && let Ok(sidecar) = ctx.http.get(&format!("{raw_url}.sha256")).await
            && let Some(first_token) = sidecar.split_whitespace().next()
            && first_token.len() == 64
            && first_token.chars().all(|c| c.is_ascii_hexdigit())
        {
            locked = locked.with_checksum(format!("sha256:{}", first_token.to_ascii_lowercase()));
        }
    }

    Ok(locked)
}

/// The pseudo-version reported by providers that only use the host's copy of a tool.
///
/// See [`is_system_only`].
pub(crate) const SYSTEM_VERSION: &str = "system";

/// Whether `fetch_versions()` reports only the `system` pseudo-version.
///
/// Providers such as `msvc` (`cl`), `msbuild`, `curl`, `podman`, `systemctl` and
/// `xcodebuild` cannot be downloaded — the tool comes from the host, so the only
/// entry they report is `system`.
fn is_system_only(versions: &[VersionInfo]) -> bool {
    !versions.is_empty() && versions.iter().all(|v| v.version == SYSTEM_VERSION)
}

/// Lock a system-only tool.
///
/// Only an explicit `system` request is lockable: it records that the tool is
/// taken from the host. Any other request (`latest`, `*`, a version number)
/// fails instead, because a lock entry that names a version while silently
/// depending on the host environment is a false reproducibility guarantee.
fn lock_system_only_tool(tool_name: &str, version_str: &str, verbose: bool) -> Result<LockedTool> {
    if version_str != SYSTEM_VERSION {
        return Err(anyhow::anyhow!(
            "{} is provided by the host system and has no installable versions. \
             Request it as `{} = \"system\"` in vx.toml (got \"{}\").",
            tool_name,
            tool_name,
            version_str
        ));
    }

    if verbose {
        println!(
            "    ℹ {} is host-provided, locking the system version",
            tool_name
        );
    }

    Ok(
        LockedTool::new(SYSTEM_VERSION.to_string(), "system".to_string())
            .with_resolved_from(version_str)
            .with_ecosystem(Ecosystem::Generic),
    )
}

/// Try to create a LockedTool entry from a version already installed in the vx store.
///
/// This is a fallback mechanism for when remote version resolution fails but the tool
/// is confirmed to be installed locally. This handles cases like:
/// - Python: pinned version is installed but version_date is unavailable for remote resolution
/// - Any tool where the version is installed but no longer available upstream
fn try_lock_from_store(
    tool_name: &str,
    version_str: &str,
    ecosystem: &Ecosystem,
    verbose: bool,
) -> Result<Option<LockedTool>> {
    let path_manager = PathManager::new()?;

    // Check if the exact version exists in the store
    if path_manager.is_version_in_store(tool_name, version_str) {
        if verbose {
            println!(
                "    ℹ {} {} found in local store, locking from installed version",
                tool_name, version_str
            );
        }

        let locked = LockedTool::new(
            version_str.to_string(),
            format!("{} (installed)", ecosystem),
        )
        .with_resolved_from(version_str)
        .with_ecosystem(*ecosystem);

        return Ok(Some(locked));
    }

    // For tools with partial version matching (e.g., "3.11" matches "3.11.13"),
    // check if any installed version matches
    let installed_versions = path_manager.list_store_versions(tool_name)?;
    for installed in &installed_versions {
        if version_matches_request(installed, version_str) {
            if verbose {
                println!(
                    "    ℹ {} {} matches installed version {}, locking from store",
                    tool_name, version_str, installed
                );
            }

            let locked =
                LockedTool::new(installed.to_string(), format!("{} (installed)", ecosystem))
                    .with_resolved_from(version_str)
                    .with_ecosystem(*ecosystem);

            return Ok(Some(locked));
        }
    }

    Ok(None)
}

/// Check if an installed version matches a version request string.
///
/// Handles exact matches, partial matches, and range-like expressions.
fn version_matches_request(installed: &str, requested: &str) -> bool {
    // Exact match
    if installed == requested {
        return true;
    }

    // Partial match: "3.11" matches "3.11.13"
    let inst_parts: Vec<&str> = installed.split('.').collect();
    let req_parts: Vec<&str> = requested.split('.').collect();

    if req_parts.len() < inst_parts.len() {
        return req_parts.iter().zip(inst_parts.iter()).all(|(r, i)| r == i);
    }

    false
}

/// Add dependency relationships to lock file
///
/// This function dynamically retrieves dependencies from the ProviderRegistry
/// instead of using hardcoded mappings. This ensures that:
/// 1. New tools with dependencies are automatically handled
/// 2. Dependencies declared in provider manifests are respected
/// 3. The lock file accurately reflects the dependency graph
fn add_dependencies(lock: &mut LockFile, registry: &ProviderRegistry) {
    // Collect all locked tool names first to avoid borrow issues
    let locked_tools: Vec<String> = lock.tool_names().iter().map(|s| s.to_string()).collect();

    for tool_name in &locked_tools {
        // Get the runtime from registry to access its dependencies
        if let Some(provider) = registry.get_provider(tool_name)
            && let Some(runtime) = provider.get_runtime(tool_name)
        {
            // Get dependencies from the runtime
            let deps: Vec<String> = runtime
                .dependencies()
                .iter()
                .map(|d| d.name.clone())
                .filter(|dep_name| {
                    // Only include dependencies that are also locked
                    // or that we need to auto-lock
                    lock.is_locked(dep_name)
                })
                .collect();

            if !deps.is_empty() {
                lock.add_dependency(tool_name.clone(), deps);
            }
        }
    }
}

/// Handle the check command - verify lock file consistency
pub async fn handle_check(verbose: bool) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    let config_path =
        find_vx_config(&current_dir).map_err(|e| anyhow::anyhow!("No vx.toml found: {}", e))?;

    let project_root = config_path.parent().unwrap_or(&current_dir);
    let lock_path = project_root.join(LOCK_FILE_NAME);

    // Load vx.toml
    let config = parse_config(&config_path)
        .with_context(|| format!("Failed to load {}", config_path.display()))?;

    // Check if lock file exists
    if !lock_path.exists() {
        println!("✗ No {} found", LOCK_FILE_NAME);
        println!("  Run 'vx lock' to generate one");
        return Ok(());
    }

    // Load lock file
    let lock = LockFile::load(&lock_path)
        .with_context(|| format!("Failed to load {}", lock_path.display()))?;

    // Build config tools map (use BTreeMap for deterministic ordering)
    let config_tools: BTreeMap<String, String> = config
        .tools
        .iter()
        .map(|(k, v)| (k.clone(), get_version_string(v)))
        .collect();

    // Check consistency (including configured Rez artifact sources and builds)
    let expected_rez_sources = collect_expected_rez_sources(&config)?;
    let inconsistencies = lock.check_consistency_with_sources(&config_tools, &expected_rez_sources);

    if inconsistencies.is_empty() {
        println!("✓ {} is consistent with vx.toml", LOCK_FILE_NAME);
        if verbose {
            println!("\nLocked tools:");
            for (name, tool) in &lock.tools {
                println!(
                    "  {} = {} (from {})",
                    name, tool.version, tool.resolved_from
                );
            }
        }
        return Ok(());
    }

    println!("✗ {} is inconsistent with vx.toml:", LOCK_FILE_NAME);
    for issue in &inconsistencies {
        println!("  • {}", issue);
    }
    println!("\nRun 'vx lock' to update the lock file");

    // Return error to indicate inconsistency (useful for CI)
    Err(anyhow::anyhow!(
        "Lock file has {} inconsistencies",
        inconsistencies.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::{SYSTEM_VERSION, is_system_only, lock_system_only_tool, resolve_tool_version};
    use crate::registry::create_registry;
    use vx_resolver::VersionSolver;
    use vx_runtime::{ProviderRegistry, VersionInfo, mock_context};

    fn version_info(version: &str) -> VersionInfo {
        VersionInfo::new(version)
    }

    fn registry() -> ProviderRegistry {
        create_registry()
    }

    #[test]
    fn system_only_detection() {
        assert!(!is_system_only(&[]), "no versions is not system-only");

        let only_system = vec![version_info(SYSTEM_VERSION)];
        assert!(is_system_only(&only_system));

        let mixed = vec![version_info(SYSTEM_VERSION), version_info("1.2.3")];
        assert!(!is_system_only(&mixed));

        let normal = vec![version_info("1.2.3"), version_info("1.2.4")];
        assert!(!is_system_only(&normal));
    }

    #[test]
    fn system_only_tool_locks_explicit_system_request() {
        let locked = lock_system_only_tool("cl", SYSTEM_VERSION, false)
            .expect("an explicit `system` request must lock");
        assert_eq!(locked.version, SYSTEM_VERSION);
        assert_eq!(locked.source, "system");
        assert_eq!(locked.resolved_from, SYSTEM_VERSION);
    }

    #[test]
    fn system_only_tool_rejects_any_other_request() {
        for request in ["latest", "*", "1.2.3", ""] {
            let err = lock_system_only_tool("cl", request, false)
                .expect_err("only `system` may be locked");
            let message = err.to_string();
            assert!(
                message.contains("system"),
                "error for request {request:?} must point at the `system` pseudo-version, got: {message}"
            );
        }
    }

    /// End-to-end through `resolve_tool_version`: `cl` (msvc) reports only the
    /// `system` pseudo-version, so `vx lock` must accept `system` and reject
    /// `latest` with a message that names `system`.
    #[tokio::test]
    async fn resolve_tool_version_locks_system_only_providers() {
        let registry = registry();
        let ctx = mock_context();
        let solver = VersionSolver::new();

        let locked = resolve_tool_version(&registry, &ctx, &solver, "cl", "system", false)
            .await
            .expect("cl@system should resolve");
        assert_eq!(locked.version, SYSTEM_VERSION);

        let err = resolve_tool_version(&registry, &ctx, &solver, "cl", "latest", false)
            .await
            .expect_err("cl@latest must not resolve");
        assert!(
            err.to_string().contains("system"),
            "the error must tell the user to request `system`, got: {err}"
        );
    }
}
