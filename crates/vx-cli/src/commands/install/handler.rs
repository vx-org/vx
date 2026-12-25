//! Install command handler

use super::Args;
use crate::commands::CommandContext;
use crate::commands::global::{GlobalCommand, InstallGlobalArgs};
use crate::ui::{ProgressSpinner, UI};
use anyhow::Result;
use std::env;
use std::path::PathBuf;
use vx_paths::project::{LOCK_FILE_NAME, find_vx_config};
use vx_resolver::{LockFile, LockedTool};
use vx_runtime::{InstallResult, Platform, ProviderRegistry, RuntimeContext};
use vx_starlark::provider::types::PackageAlias;

/// Parse tool specification in format "tool", "tool@version", or "tool@version::exe"
///
/// Returns (tool_name, version) — the executable override is ignored for install.
fn parse_tool_spec(spec: &str) -> (String, Option<String>) {
    let request = vx_resolver::RuntimeRequest::parse(spec);
    (request.name, request.version)
}

fn executable_lookup_candidates(runtime: &dyn vx_runtime::Runtime, tool_name: &str) -> Vec<String> {
    let mut candidates = Vec::new();
    let mut push = |candidate: &str| {
        if !candidate.is_empty() && !candidates.iter().any(|existing| existing == candidate) {
            candidates.push(candidate.to_string());
        }
    };

    push(runtime.executable_name());
    push(tool_name);
    for alias in runtime.aliases() {
        push(alias);
    }

    candidates
}

fn find_runtime_on_path(runtime: &dyn vx_runtime::Runtime, tool_name: &str) -> Option<PathBuf> {
    executable_lookup_candidates(runtime, tool_name)
        .into_iter()
        .find_map(|candidate| which::which(&candidate).ok())
}

/// Handle install command with Args
pub async fn handle(ctx: &CommandContext, args: &Args) -> Result<()> {
    let mut success_count = 0;
    let mut fail_count = 0;
    let total = args.tools.len();
    let is_multi = total > 1;

    for (idx, tool_spec) in args.tools.iter().enumerate() {
        let (tool_name, version) = parse_tool_spec(tool_spec);

        if is_multi {
            UI::section(&format!("[{}/{}] {}", idx + 1, total, tool_spec));
        }

        let result = if let Some(alias) = get_package_alias(&tool_name) {
            install_package_alias(ctx, &tool_name, version.as_deref(), args.force, alias).await
        } else {
            install_single(
                ctx.registry(),
                ctx.runtime_context(),
                &tool_name,
                version.as_deref(),
                args.force,
                is_multi,
            )
            .await
        };

        match result {
            Ok(()) => success_count += 1,
            Err(e) => {
                UI::error(&format!("Failed to install {}: {}", tool_spec, e));
                fail_count += 1;
            }
        }
    }

    if is_multi {
        println!();
        if fail_count == 0 {
            UI::success(&format!("Successfully installed {} tool(s)", success_count));
        } else {
            UI::warn(&format!(
                "Installed {} tool(s), {} failed",
                success_count, fail_count
            ));
        }
    }

    if fail_count > 0 {
        Err(anyhow::anyhow!("{} tool(s) failed to install", fail_count))
    } else {
        Ok(())
    }
}

/// Legacy handle function for backwards compatibility
pub async fn handle_install(
    registry: &ProviderRegistry,
    context: &RuntimeContext,
    tools: &[String],
    force: bool,
) -> Result<()> {
    let mut success_count = 0;
    let mut fail_count = 0;
    let total = tools.len();
    let is_multi = total > 1;

    for (idx, tool_spec) in tools.iter().enumerate() {
        let (tool_name, version) = parse_tool_spec(tool_spec);

        if is_multi {
            UI::section(&format!("[{}/{}] {}", idx + 1, total, tool_spec));
        }

        match install_single(
            registry,
            context,
            &tool_name,
            version.as_deref(),
            force,
            is_multi,
        )
        .await
        {
            Ok(()) => success_count += 1,
            Err(e) => {
                UI::error(&format!("Failed to install {}: {}", tool_spec, e));
                fail_count += 1;
            }
        }
    }

    // Summary for multiple tools
    if is_multi {
        println!();
        if fail_count == 0 {
            UI::success(&format!("Successfully installed {} tool(s)", success_count));
        } else {
            UI::warn(&format!(
                "Installed {} tool(s), {} failed",
                success_count, fail_count
            ));
        }
    }

    if fail_count > 0 {
        Err(anyhow::anyhow!("{} tool(s) failed to install", fail_count))
    } else {
        Ok(())
    }
}

fn get_package_alias(tool_name: &str) -> Option<PackageAlias> {
    crate::registry::find_package_alias(tool_name)
}

async fn install_package_alias(
    ctx: &CommandContext,
    tool_name: &str,
    version: Option<&str>,
    force: bool,
    alias: PackageAlias,
) -> Result<()> {
    let package = match version {
        Some(version) => format!("{}:{}@{}", alias.ecosystem, alias.package, version),
        None => format!("{}:{}", alias.ecosystem, alias.package),
    };

    UI::info(&format!(
        "'{}' 通过 package_alias 路由到 '{}'",
        tool_name, package
    ));

    crate::commands::global::handle(
        ctx,
        &GlobalCommand::Install(InstallGlobalArgs {
            package,
            force,
            verbose: ctx.verbose(),
            extra_args: vec![],
        }),
    )
    .await
}

async fn install_single(
    registry: &ProviderRegistry,
    context: &RuntimeContext,
    tool_name: &str,
    version: Option<&str>,
    force: bool,
    is_multi: bool,
) -> Result<()> {
    // Get the runtime from registry
    let runtime = match registry.get_runtime(tool_name) {
        Some(r) => r,
        None => {
            // Show friendly error with suggestions
            let available_tools = registry.runtime_names();
            UI::tool_not_found(tool_name, &available_tools);
            return Err(anyhow::anyhow!("Tool not found: {}", tool_name));
        }
    };

    // Check if this runtime is bundled with another
    // If so, redirect installation to the parent runtime
    if let Some(bundled_with) = runtime.metadata().get("bundled_with")
        && bundled_with != tool_name
    {
        UI::info(&format!(
            "'{}' is bundled with '{}'. Installing '{}' instead...",
            tool_name, bundled_with, bundled_with
        ));
        // Recursively install the parent runtime
        return Box::pin(install_single(
            registry,
            context,
            bundled_with,
            version,
            force,
            is_multi,
        ))
        .await;
    }

    // Determine version to install
    let requested_version = version.unwrap_or("latest");

    // Try to load lock file and get download URL
    let mut context_with_cache = context.clone();
    if let Some((locked_version, download_url)) =
        get_download_url_from_lock(tool_name, requested_version)
    {
        if context.config.verbose {
            UI::detail(&format!(
                "Using locked version {} from {} (download URL cached)",
                locked_version, LOCK_FILE_NAME
            ));
        }
        // Cache the download URL
        let mut cache = std::collections::HashMap::new();
        cache.insert(tool_name.to_string(), download_url);
        context_with_cache.set_download_url_cache(cache);
    }

    // Resolve version (handles "latest", partial versions like "3.11", etc.)
    let resolve_msg = if is_multi {
        format!("Resolving {}...", requested_version)
    } else {
        format!(
            "Resolving version {} for {}...",
            requested_version, tool_name
        )
    };
    let spinner = ProgressSpinner::new(&resolve_msg);

    // Update spinner message to show network activity
    spinner.set_message(&format!("{} (fetching versions...)", resolve_msg));
    let target_version = runtime
        .resolve_version(requested_version, &context_with_cache)
        .await?;
    spinner.finish_and_clear();

    if requested_version != target_version {
        UI::detail(&format!(
            "Resolved {} → {}",
            requested_version, target_version
        ));
    }

    // Check if already installed
    if !force
        && runtime
            .is_installed(&target_version, &context_with_cache)
            .await?
    {
        UI::success(&format!(
            "{} {} is already installed",
            tool_name, target_version
        ));
        UI::hint("Use --force to reinstall");
        return Ok(());
    }

    // Run pre-install hook
    runtime
        .pre_install(&target_version, &context_with_cache)
        .await?;

    // Install the version
    let install_result = if is_multi {
        // In multi-tool mode, use simpler output without spinner
        // to avoid visual clutter
        runtime.install(&target_version, &context_with_cache).await
    } else {
        // In single-tool mode, show spinner
        // Note: new_install template already includes "Installing" prefix
        let spinner = ProgressSpinner::new_install(&format!("{} {}...", tool_name, target_version));
        let result = runtime.install(&target_version, &context_with_cache).await;
        match &result {
            Ok(_) => spinner.finish_with_message(&format!(
                "✓ Successfully installed {} {}",
                tool_name, target_version
            )),
            Err(e) => spinner.finish_with_error(&format!(
                "Failed to install {} {}: {}",
                tool_name, target_version, e
            )),
        }
        result
    };

    match install_result {
        Ok(result) => {
            if is_multi {
                UI::success(&format!("Installed {} {}", tool_name, target_version));
            }

            // Run post-install hook
            runtime
                .post_install(&target_version, &context_with_cache)
                .await?;

            // Invalidate exec path caches so stale entries are not used
            invalidate_caches_for_runtime(runtime.store_name(), context);

            // Show installation path
            UI::detail(&format!("Installed to: {}", result.install_path.display()));

            // Update lock file if it exists
            update_lockfile_if_exists(
                tool_name,
                &target_version,
                requested_version,
                runtime.ecosystem(),
            );

            // Show usage hint
            if !is_multi {
                UI::hint(&format!(
                    "Use 'vx {} --version' to verify installation",
                    tool_name
                ));
            }
        }
        Err(e) => {
            if is_multi {
                UI::error(&format!(
                    "Failed to install {} {}: {}",
                    tool_name, target_version, e
                ));
            }
            return Err(e);
        }
    }

    Ok(())
}

/// Find the lock file path for the current project, if any.
///
/// Searches from `current_dir` upwards for `vx.toml` and returns the path to
/// `vx.lock` next to it. Returns `None` if no project config can be located.
fn find_lock_path() -> Option<std::path::PathBuf> {
    let current_dir = env::current_dir().ok()?;
    let config_path = find_vx_config(&current_dir).ok()?;
    let project_root = config_path.parent()?;
    Some(project_root.join(LOCK_FILE_NAME))
}

/// Update lock file if it exists in the current project
fn update_lockfile_if_exists(
    tool_name: &str,
    version: &str,
    resolved_from: &str,
    ecosystem: vx_runtime::Ecosystem,
) {
    let lock_path = match find_lock_path() {
        Some(p) => p,
        None => return,
    };

    // Only update if lock file already exists
    if !lock_path.exists() {
        return;
    }

    // Load existing lock file
    let mut lockfile = match LockFile::load(&lock_path) {
        Ok(lf) => lf,
        Err(_) => return,
    };

    // Convert ecosystem
    let resolver_ecosystem = match ecosystem {
        vx_runtime::Ecosystem::NodeJs => vx_resolver::Ecosystem::NodeJs,
        vx_runtime::Ecosystem::Python => vx_resolver::Ecosystem::Python,
        vx_runtime::Ecosystem::Rust => vx_resolver::Ecosystem::Rust,
        vx_runtime::Ecosystem::Go => vx_resolver::Ecosystem::Go,
        _ => vx_resolver::Ecosystem::Generic,
    };

    // Create locked tool entry, preserving active Rez source identity when present
    let locked_tool =
        if let Some(Ok(rez_source)) = crate::registry::active_rez_source_for_tool(tool_name) {
            if let Some(existing) = lockfile.get_tool(tool_name)
                && existing.version == version
                && existing.source == rez_source.source_id
                && existing.metadata.get("rez_source_id") == Some(&rez_source.identity_hash)
            {
                return;
            }
            let provider_name = crate::registry::provider_name_for_tool(tool_name);
            let mut entry = LockedTool::new(version, rez_source.source_id.clone())
                .with_resolved_from(resolved_from)
                .with_ecosystem(resolver_ecosystem)
                .with_metadata("rez_source_id", rez_source.identity_hash.clone());
            if let Ok(release_tag) = rez_source.resolve_release_tag(&provider_name, version) {
                entry = entry.with_metadata("rez_build", release_tag);
            }
            entry
        } else {
            LockedTool::new(version, "vx install")
                .with_resolved_from(resolved_from)
                .with_ecosystem(resolver_ecosystem)
        };

    // Update lock file
    lockfile.lock_tool(tool_name, locked_tool);

    // Save lock file
    if let Err(e) = lockfile.save(&lock_path) {
        UI::warn(&format!("Failed to update {}: {}", LOCK_FILE_NAME, e));
    } else {
        UI::detail(&format!(
            "Updated {} with {} = {}",
            LOCK_FILE_NAME, tool_name, version
        ));
    }
}

/// Get download URL from lock file for a tool
///
/// Returns (locked_version, download_url) if found, None otherwise.
/// This allows install commands to use pre-resolved URLs from vx.lock
/// instead of re-fetching them from providers.
///
/// NOTE: The lock file's `download_url` field is platform-specific (recorded
/// when the lock file was generated). If the current platform differs from
/// the lock file's platform, we skip the cached URL so the runtime can
/// generate the correct platform-specific URL at install time.
fn get_download_url_from_lock(
    tool_name: &str,
    _requested_version: &str,
) -> Option<(String, String)> {
    let lock_path = find_lock_path()?;
    let project_root = lock_path.parent()?;

    // Load lock file
    let lockfile = LockFile::load(&lock_path).ok()?;

    // Get locked tool
    let locked_tool = lockfile.get_tool(tool_name)?;

    // Ensure lock entry matches the active Rez source configuration (never use stale lock URLs).
    match crate::registry::active_rez_source_for_tool(tool_name) {
        Some(Err(_)) => return None,
        Some(Ok(source)) => {
            if locked_tool.source != source.source_id
                || locked_tool.metadata.get("rez_source_id") != Some(&source.identity_hash)
            {
                return None;
            }
        }
        None => {
            if locked_tool.metadata.contains_key("rez_source_id") {
                return None;
            }
        }
    }

    resolve_locked_download_url_for_platform(
        &lockfile,
        locked_tool,
        tool_name,
        project_root,
        &Platform::current(),
    )
}

/// Resolve a locked tool download URL for an explicit target platform.
///
/// Legacy non-ABI Linux keys (e.g. `linux-x64`) were historically written for
/// glibc hosts, so musl hosts must not fall back to them when an explicit
/// `linux-<arch>-musl` entry is absent.
pub fn resolve_locked_download_url_for_platform(
    lockfile: &LockFile,
    locked_tool: &LockedTool,
    tool_name: &str,
    project_root: &std::path::Path,
    current_platform: &Platform,
) -> Option<(String, String)> {
    // Use locked version
    let locked_version = locked_tool.version.clone();

    // Get the current platform string (ABI-aware lock key on Linux)
    let current_plat = current_platform.lock_key();
    let current_triple = current_platform.rust_target_triple();
    let lock_plat = &lockfile.metadata.platform;

    let expand_url = |raw: &str| -> Option<String> {
        vx_runtime::manifest_runtime::rez_source::expand_portable_lock_url(raw, project_root).ok()
    };

    // Try platform-specific URLs first (works cross-platform). Legacy non-ABI
    // Linux keys belong to glibc hosts, so never serve them to musl targets.
    if let Some(url) = locked_tool.platform_urls.get(&current_plat).or_else(|| {
        if current_platform.is_musl() {
            None
        } else {
            locked_tool.platform_urls.get(&current_platform.as_str())
        }
    }) && let Some(expanded) = expand_url(url)
    {
        return Some((locked_version, expanded));
    }

    // Only use the generic download_url if it was recorded on the same platform.
    // The download_url is platform-specific (e.g., a Windows .zip URL recorded on
    // Windows), so using it on Linux would download the wrong archive.
    if let Some(download_url) = &locked_tool.download_url {
        if (*lock_plat == current_triple || *lock_plat == current_plat)
            && let Some(expanded) = expand_url(download_url)
        {
            return Some((locked_version, expanded));
        }
        tracing::debug!(
            "Skipping lock file download URL for {} (lock platform: {}, current: {})",
            tool_name,
            lock_plat,
            current_triple,
        );
    }

    // No matching URL — return version only so the runtime generates the correct URL
    None
}

/// Install a runtime quietly (for CI testing)
/// Returns the InstallResult on success, including executable path
pub async fn install_quiet(
    registry: &ProviderRegistry,
    context: &RuntimeContext,
    tool_name: &str,
) -> Result<InstallResult> {
    // Get the runtime from registry
    let runtime = match registry.get_runtime(tool_name) {
        Some(r) => r,
        None => {
            return Err(anyhow::anyhow!("Tool not found: {}", tool_name));
        }
    };

    // Check if this runtime is bundled with another
    if let Some(bundled_with) = runtime.metadata().get("bundled_with")
        && bundled_with != tool_name
    {
        // Ensure parent runtime is installed first
        let parent_result = Box::pin(install_quiet(registry, context, bundled_with)).await?;
        let parent_version = parent_result.version.clone();

        // Resolve bundled executable using the normal execution path.
        // This preserves provider-specific bundled lookup logic instead of
        // guessing from the parent's install layout.
        let exec_ctx = vx_runtime::ExecutionContext {
            working_dir: env::current_dir().ok(),
            env: std::collections::HashMap::new(),
            capture_output: false,
            timeout: None,
            executor: std::sync::Arc::new(vx_runtime::RealCommandExecutor),
        };

        if let Ok(prep) = runtime.prepare_execution(&parent_version, &exec_ctx).await {
            if let Some(exe_path) = prep.executable_override {
                return Ok(InstallResult::already_installed(
                    parent_result.install_path,
                    exe_path,
                    parent_version,
                ));
            }

            if prep.use_system_path
                && let Some(exe_path) = find_runtime_on_path(runtime.as_ref(), tool_name)
            {
                return Ok(InstallResult::system_installed(
                    parent_version,
                    Some(exe_path),
                ));
            }
        }

        // Fall back to direct executable lookup in the runtime store.
        if let Ok(Some(exe_path)) = runtime
            .get_executable_path_for_version(&parent_version, context)
            .await
        {
            return Ok(InstallResult::already_installed(
                parent_result.install_path,
                exe_path,
                parent_version,
            ));
        }

        // Fall back to system PATH for the bundled executable
        if let Some(exe_path) = find_runtime_on_path(runtime.as_ref(), tool_name) {
            return Ok(InstallResult::system_installed(
                parent_version,
                Some(exe_path),
            ));
        }

        // Last resort: compute the expected path in the parent's store directory
        let platform = vx_runtime::Platform::current();
        let base_dir = context
            .paths
            .version_store_dir(runtime.store_name(), &parent_version);
        // New layout: install directly to version dir; fallback to platform dir for old installs.
        let platform_dir = base_dir.join(platform.as_str());
        let install_dir = if base_dir.exists() {
            base_dir
        } else {
            platform_dir
        };
        let exe_relative = runtime.executable_relative_path(&parent_version, &platform);
        let exe_path = install_dir.join(exe_relative);
        return Ok(InstallResult::already_installed(
            install_dir,
            exe_path,
            parent_version,
        ));
    }

    // Resolve latest version
    let target_version = runtime.resolve_version("latest", context).await?;

    // Try to use lock file URL
    let mut context_with_cache = context.clone();
    if let Some((_locked_version, download_url)) = get_download_url_from_lock(tool_name, "latest") {
        let mut cache = std::collections::HashMap::new();
        cache.insert(tool_name.to_string(), download_url);
        context_with_cache.set_download_url_cache(cache);
    }

    // Check if already installed in vx-managed store (CI tests should not
    // short-circuit on system PATH)
    let store_name = runtime.store_name();
    let runtime_dir = context.paths.runtime_store_dir(store_name);
    let installed_in_store = if runtime_dir.exists() {
        if target_version == "latest" {
            std::fs::read_dir(&runtime_dir)
                .ok()
                .map(|entries| entries.filter_map(|e| e.ok()).any(|e| e.path().is_dir()))
                .unwrap_or(false)
        } else {
            runtime_dir.join(&target_version).is_dir()
        }
    } else {
        false
    };

    if installed_in_store {
        // For already installed, use the runtime's method to get the correct executable path
        // This handles different directory structures (e.g., node-v24.13.0-win-x64/node.exe)
        let install_path = context.paths.version_store_dir(store_name, &target_version);

        // Use get_executable_path_for_version which properly handles each runtime's layout
        if let Ok(Some(exe_path)) = runtime
            .get_executable_path_for_version(&target_version, context)
            .await
        {
            return Ok(InstallResult::already_installed(
                install_path,
                exe_path,
                target_version,
            ));
        }

        // Fall back to system PATH if store path not found
        if let Some(exe_path) = find_runtime_on_path(runtime.as_ref(), tool_name) {
            return Ok(InstallResult::system_installed(
                target_version,
                Some(exe_path),
            ));
        }

        // Last resort: return a reasonable default (may not exist)
        // New layout: install_path from version_store_dir is the actual install dir.
        // Fallback: check old platform-specific subdirectory.
        let platform = vx_runtime::Platform::current();
        let platform_install_path = install_path.join(platform.as_str());
        let actual_install_path = if install_path.exists() {
            install_path
        } else {
            platform_install_path
        };
        let exe_relative = runtime.executable_relative_path(&target_version, &platform);
        let exe_path = actual_install_path.join(&exe_relative);
        return Ok(InstallResult::already_installed(
            actual_install_path,
            exe_path,
            target_version,
        ));
    }

    // Run pre-install hook
    runtime
        .pre_install(&target_version, &context_with_cache)
        .await?;

    // Install the version
    let mut install_result = runtime
        .install(&target_version, &context_with_cache)
        .await?;

    // Run post-install hook
    runtime.post_install(&target_version, context).await?;

    // Hooks may replace a downloaded bootstrap with the final executable.
    // Preserve the install result when runtime lookup is unavailable.
    if let Ok(Some(executable_path)) = runtime
        .get_executable_path_for_version(&install_result.version, context)
        .await
    {
        install_result.executable_path = executable_path;
    }

    Ok(install_result)
}

/// Invalidate exec path caches after install/uninstall.
///
/// Clears the process-level bin-dir cache and the on-disk exec-path cache
/// for the given runtime so that subsequent lookups re-discover executables.
fn invalidate_caches_for_runtime(tool_name: &str, context: &RuntimeContext) {
    // 1. Process-level BIN_DIR_CACHE (used by build_vx_tools_path)
    let runtime_store_dir = context.paths.runtime_store_dir(tool_name);
    let prefix = runtime_store_dir.to_string_lossy().to_string();
    vx_resolver::invalidate_bin_dir_cache(&prefix);

    // 2. On-disk exec path cache (used by PathResolver::find_executable_in_dir)
    let cache_dir = context.paths.cache_dir();
    let mut exec_cache = vx_cache::ExecPathCache::load(&cache_dir);
    exec_cache.invalidate_runtime(&runtime_store_dir);
    if let Err(e) = exec_cache.save(&cache_dir) {
        tracing::debug!("Failed to save exec path cache after invalidation: {}", e);
    }
}
