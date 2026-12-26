//! Tool path resolution shared by the dev / run / export commands
//!
//! Builds [`vx_env::RuntimeSpec`] values for the tools declared in `vx.toml`.
//! A tool's bin directory can come from two different places:
//!
//! 1. **vx-managed install** — `Runtime::get_executable_path_for_version()`
//!    resolves the executable inside the vx store.
//! 2. **System-detected install** — providers that vx never installs into its
//!    own store (MSVC's `cl.exe`, LLVM's `clang-cl.exe`, …) declare well-known
//!    locations through `runtimes[].system_paths` glob patterns in
//!    `provider.star`.
//!
//! Case 2 is what makes `cl` / `clang-cl` reachable: those directories are
//! deliberately absent from the system PATH (MSVC needs `vcvarsall.bat`, LLVM
//! installs side-by-side), so a plain `which` lookup fails and the tool never
//! makes it into the dev shell's PATH even though `vx cl` runs it fine.
//!
//! See <https://github.com/vx-org/vx/issues/1083>.

use crate::commands::common::find_system_tool;
use std::collections::HashMap;
use std::path::PathBuf;
use vx_env::RuntimeSpec;
use vx_runtime::{ProviderRegistry, Runtime, RuntimeContext};
use vx_starlark::{RuntimeMeta, global_registry};

/// Resolve a project-local bundle context for `tool` matching `version`,
/// using the owning runtime's executable name when available and validating
/// active explicit Rez source identity before accepting the bundle entry.
pub fn resolve_project_bundle(
    registry: &ProviderRegistry,
    tool: &str,
    version: &str,
) -> Option<vx_resolver::BundleContext> {
    let active_rez = match crate::registry::active_rez_source_for_tool(tool) {
        Some(Ok(source)) => Some(source),
        Some(Err(err)) => {
            tracing::warn!("Rejecting bundle for '{tool}' due to invalid Rez source config: {err}");
            return None;
        }
        None => None,
    };

    let exe_name = registry
        .get_runtime(tool)
        .map(|rt| rt.executable_name().to_string())
        .unwrap_or_else(|| tool.to_string());
    let ctx = vx_resolver::try_get_bundle_context_for_version(tool, &exe_name, version)
        .or_else(|| vx_resolver::try_get_bundle_context_for_version(tool, tool, version))?;

    match active_rez {
        Some(rez_source) => {
            if ctx.source.as_deref() != Some(rez_source.source_id.as_str())
                || ctx.rez_source_id.as_deref() != Some(rez_source.identity_hash.as_str())
            {
                tracing::warn!(
                    "Rejecting bundle for '{tool}@{}': active Rez source is '{}' (id={}), bundle has {:?} (id={:?})",
                    ctx.version,
                    rez_source.source_id,
                    rez_source.identity_hash,
                    ctx.source,
                    ctx.rez_source_id
                );
                return None;
            }
        }
        None => {
            if let Some(ref bundled_id) = ctx.rez_source_id {
                tracing::warn!(
                    "Rejecting bundle for '{tool}@{}': bundle is locked to explicit Rez source id '{bundled_id}', which is not configured",
                    ctx.version
                );
                return None;
            }
        }
    }

    Some(ctx)
}

/// Collect relocated toolchain environment overrides (`CARGO_HOME`, `RUSTUP_HOME`, `GOROOT`)
/// for any tools resolved from the project bundle.
pub fn bundle_toolchain_env(
    registry: &ProviderRegistry,
    tools: &[(String, String)],
) -> HashMap<String, String> {
    let mut overrides = HashMap::new();
    for (tool_name, version) in tools {
        if let Some(bundle_ctx) = resolve_project_bundle(registry, tool_name, version) {
            overrides.extend(vx_resolver::bundle_env_overrides(&bundle_ctx));
        }
    }
    overrides
}

/// Collect project bundles in stable order before the specs are consumed by
/// the PATH builder. Project `.vx/bundle` entries take precedence over the global
/// store so isolated offline environments keep the bundled Rez identity.
pub async fn installed_rez_bundles(
    registry: &ProviderRegistry,
    context: &RuntimeContext,
    specs: &[RuntimeSpec],
) -> anyhow::Result<Vec<vx_runtime::RezBundleRequest>> {
    let mut ordered: Vec<_> = specs.iter().collect();
    ordered.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    let mut bundles = Vec::new();
    for spec in ordered {
        if let Some(bundle_ctx) = resolve_project_bundle(registry, &spec.name, &spec.version) {
            if let Some(req) = bundle_ctx.rez_request {
                bundles.push(req);
            }
            continue;
        }
        let runtime = registry.get_runtime(&spec.name).or_else(|| {
            registry
                .providers()
                .into_iter()
                .flat_map(|p| p.runtimes())
                .find(|rt| rt.store_name() == spec.name)
        });
        let Some(runtime) = runtime else {
            crate::registry::ensure_valid_rez_source(&spec.name)?;
            continue;
        };
        crate::registry::ensure_valid_rez_source(&spec.name)?;
        crate::registry::ensure_valid_rez_source(runtime.name())?;
        // Use the project resolver for partial and wildcard pins just as dev
        // does for provider hooks. Only activate an exact installed directory.
        let version =
            resolve_installed_version_for_runtime(runtime.as_ref(), context, &spec.version).await;
        if let Some(bundle) = runtime.installed_rez_bundle(&version, context).await? {
            bundles.push(bundle);
        }
    }
    Ok(bundles)
}

async fn resolve_installed_version_for_runtime(
    runtime: &dyn Runtime,
    ctx: &RuntimeContext,
    version: &str,
) -> String {
    if let Some(resolved) = global_registry()
        .await
        .get(runtime.store_name())
        .and_then(|handle| handle.resolve_installed_version(version).ok())
    {
        return resolved;
    }
    if version == "latest" || version == "*" {
        return runtime
            .installed_versions(ctx)
            .await
            .ok()
            .and_then(|v| v.into_iter().next())
            .unwrap_or_else(|| version.to_string());
    }
    if let Ok(installed) = runtime.installed_versions(ctx).await
        && !installed.iter().any(|v| v == version)
        && let Some(matched) = installed
            .into_iter()
            .find(|v| v.starts_with(&format!("{version}.")))
    {
        return matched;
    }
    version.to_string()
}

/// Build the [`RuntimeSpec`] used to place one declared tool on the PATH.
///
/// Falls back to `provider.star`'s `system_paths` globs when the tool has no
/// vx-managed install and cannot be found on the system PATH either.
pub async fn build_runtime_spec(
    registry: &ProviderRegistry,
    ctx: &RuntimeContext,
    tool: &str,
    version: &str,
) -> anyhow::Result<RuntimeSpec> {
    crate::registry::ensure_valid_rez_source(tool)?;
    let mut bin_dirs: Vec<String> = vec!["bin".to_string()];

    // Prefer a matching project-local bundle before touching global store or host PATH.
    if let Some(bundle_ctx) = resolve_project_bundle(registry, tool, version)
        && let Some(bin_dir) = bundle_ctx.executable.parent()
    {
        return Ok(
            RuntimeSpec::with_bin_dirs(tool, &bundle_ctx.version, bin_dirs)
                .set_resolved_bin_dir(bin_dir.to_path_buf()),
        );
    }

    let providers = registry.providers();
    if let Some(provider) = providers.iter().find(|p| p.supports(tool))
        && let Some(runtime) = provider.get_runtime(tool)
    {
        bin_dirs = runtime
            .possible_bin_dirs()
            .into_iter()
            .map(|s| s.to_string())
            .collect();

        let store_name = runtime.store_name();
        if let Some(bin_dir) = resolve_bin_dir(runtime.as_ref(), ctx, tool, version).await? {
            return Ok(RuntimeSpec::with_bin_dirs(store_name, version, bin_dirs)
                .set_resolved_bin_dir(bin_dir));
        }
        if crate::registry::active_rez_source_for_tool(tool).is_some() {
            return Ok(RuntimeSpec::with_bin_dirs(store_name, version, bin_dirs));
        }
    }

    Ok(RuntimeSpec::with_bin_dirs(tool, version, bin_dirs))
}

/// Resolve the directory that should be prepended to PATH for one tool.
async fn resolve_bin_dir(
    runtime: &dyn Runtime,
    ctx: &RuntimeContext,
    tool: &str,
    version: &str,
) -> anyhow::Result<Option<PathBuf>> {
    let custom_source = match crate::registry::active_rez_source_for_tool(tool) {
        Some(Ok(source)) => Some(source),
        Some(Err(err)) => return Err(anyhow::anyhow!("{err}")),
        None => None,
    };
    let effective_version = resolve_installed_version_for_runtime(runtime, ctx, version).await;

    // 1. vx-managed install inside the store.
    match runtime
        .get_executable_path_for_version(&effective_version, ctx)
        .await
    {
        Ok(Some(exe_path)) => {
            if let Some(bin_dir) = exe_path.parent() {
                return Ok(Some(bin_dir.to_path_buf()));
            }
        }
        Ok(None) => {}
        Err(err) if custom_source.is_some() => return Err(err),
        Err(_) => {}
    }

    // Explicit custom Rez sources never fall back to host PATH or system_paths globs.
    if custom_source.is_some() {
        return Ok(None);
    }

    // 2. System-detected install. Only reached when the tool would otherwise be
    //    missing: `find_system_tool()` performs the same lookup `ToolEnvironment`
    //    does, so a tool that is already reachable via the store or the system
    //    PATH keeps its existing resolution. This prevents a system copy from
    //    shadowing the version pinned in vx.toml.
    if find_system_tool(tool).is_some() {
        return Ok(None);
    }

    let Some(executable) = find_system_executable(tool).await else {
        return Ok(None);
    };
    Ok(executable.parent().map(|dir| dir.to_path_buf()))
}

/// Locate a system-installed executable via `provider.star::runtimes[].system_paths`.
///
/// Returns the executable itself — callers usually want its parent directory.
pub async fn find_system_executable(tool: &str) -> Option<PathBuf> {
    // Release the registry lock before doing any further async work.
    let metas = {
        let reg = global_registry().await;
        let handle = reg.get(tool)?;
        handle.runtime_metas().to_vec()
    };

    // A multi-runtime provider exposes the metadata of *every* runtime it owns,
    // so prefer the one matching the requested tool (e.g. `clang-cl` inside the
    // `llvm` provider) before trying any runtime that happens to match a glob.
    let preferred = metas.iter().find(|meta| runtime_matches(meta, tool));

    for meta in preferred.into_iter().chain(metas.iter()) {
        if let Some(path) = first_glob_match(&meta.system_paths) {
            return Some(path);
        }
    }

    None
}

/// Whether a runtime definition declares `tool` as its name or alias.
fn runtime_matches(meta: &RuntimeMeta, tool: &str) -> bool {
    meta.name.eq_ignore_ascii_case(tool)
        || meta.aliases.iter().any(|a| a.eq_ignore_ascii_case(tool))
}

/// First existing path matching any of the glob patterns (newest first).
///
/// Patterns are evaluated in declaration order so providers control priority;
/// within a pattern, paths are sorted descending so that newer toolsets win
/// (e.g. Visual Studio 2022 over 2019).
fn first_glob_match(patterns: &[String]) -> Option<PathBuf> {
    for pattern in patterns {
        let Ok(paths) = glob::glob(pattern) else {
            continue;
        };
        let mut found: Vec<PathBuf> = paths
            .filter_map(|p| p.ok())
            .filter(|p| p.exists())
            .collect();
        #[allow(clippy::unnecessary_sort_by)]
        found.sort_by(|a, b| b.cmp(a));
        if let Some(path) = found.into_iter().next() {
            return Some(path);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_first_glob_match_returns_newest_match() {
        // Two entries share a pattern; the lexicographically larger one wins so
        // that newer toolset versions take precedence.
        let dir = tempfile::tempdir().unwrap();
        let newer = dir.path().join("14.44.35207");
        let older = dir.path().join("14.36.32532");
        std::fs::create_dir_all(&newer).unwrap();
        std::fs::create_dir_all(&older).unwrap();
        std::fs::write(newer.join("cl.exe"), b"").unwrap();
        std::fs::write(older.join("cl.exe"), b"").unwrap();

        let pattern = dir.path().join("*/cl.exe");
        let found = first_glob_match(&[pattern.to_string_lossy().to_string()]).unwrap();

        assert_eq!(found, newer.join("cl.exe"));
    }

    #[test]
    fn test_first_glob_match_ignores_missing_patterns() {
        assert_eq!(
            first_glob_match(&[
                "/nonexistent-vx-tool/1.0/bin/tool.exe".to_string(),
                "not a glob [".to_string(),
            ]),
            None
        );
    }

    #[test]
    fn test_runtime_matches_name_and_aliases() {
        let meta = RuntimeMeta {
            name: "msvc".to_string(),
            description: String::new(),
            executable: "cl".to_string(),
            aliases: vec!["cl".to_string(), "vs-build-tools".to_string()],
            priority: 100,
            command_prefix: vec![],
            system_paths: vec![],
            test_commands: vec![],
            install_deps: vec![],
            bundled_with: None,
        };

        assert!(runtime_matches(&meta, "msvc"));
        assert!(runtime_matches(&meta, "cl"));
        assert!(runtime_matches(&meta, "CL"));
        assert!(!runtime_matches(&meta, "nmake"));
    }
}
