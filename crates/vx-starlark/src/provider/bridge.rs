//! Bridge functions that wire Starlark provider scripts into the vx-runtime
//! function-pointer API (`FetchVersionsFn`, `DownloadUrlFn`, `InstallLayoutFn`).
//!
//! The three public functions (`make_fetch_versions_fn`, `make_download_url_fn`,
//! `make_install_layout_fn`) are the canonical entry-points for single-runtime
//! providers.  The three `*_owned` variants are used internally by
//! [`super::builder`] when building multi-runtime providers.

use std::path::Path;
use std::sync::Arc;

use super::StarlarkProvider;

/// Boxed, `Send` future returned by the closures built in this module.
///
/// Named to keep `clippy::type_complexity` off the `impl Fn(..)` return types
/// below without changing what callers receive.
pub type StarlarkHookFuture<T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<T>> + Send>>;

// ---------------------------------------------------------------------------
// Public single-runtime variants
// ---------------------------------------------------------------------------

/// Create a `FetchVersionsFn` closure backed by an embedded `provider.star`.
pub fn make_fetch_versions_fn(
    name: impl Into<String>,
    content: impl Into<String>,
) -> impl Fn() -> std::pin::Pin<
    Box<dyn std::future::Future<Output = anyhow::Result<Vec<vx_runtime::VersionInfo>>> + Send>,
> + Send
+ Sync
+ 'static {
    make_fetch_versions_fn_with_source(name, content, None)
}

pub(super) fn make_fetch_versions_fn_with_source(
    name: impl Into<String>,
    content: impl Into<String>,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> impl Fn() -> std::pin::Pin<
    Box<dyn std::future::Future<Output = anyhow::Result<Vec<vx_runtime::VersionInfo>>> + Send>,
> + Send
+ Sync
+ 'static {
    let name: Arc<str> = Arc::from(name.into());
    let content: Arc<str> = Arc::from(content.into());
    move || {
        let name = Arc::clone(&name);
        let content = Arc::clone(&content);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*name, &*content)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load {} provider.star: {e}", name))?
                .with_rez_source_opt(rez_source);

            let versions = provider
                .fetch_versions()
                .await
                .map_err(|e| anyhow::anyhow!("{} fetch_versions failed: {e}", name))?;

            Ok(versions_to_runtime(versions))
        })
    }
}

/// Create a `DownloadUrlFn` closure backed by an embedded `provider.star`.
pub fn make_download_url_fn(
    name: impl Into<String>,
    content: impl Into<String>,
) -> impl Fn(String, vx_runtime::Platform) -> StarlarkHookFuture<Option<String>> + Send + Sync + 'static
{
    make_download_url_fn_with_source(name, content, None)
}

pub(super) fn make_download_url_fn_with_source(
    name: impl Into<String>,
    content: impl Into<String>,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> impl Fn(String, vx_runtime::Platform) -> StarlarkHookFuture<Option<String>> + Send + Sync + 'static
{
    let name: Arc<str> = Arc::from(name.into());
    let content: Arc<str> = Arc::from(content.into());
    move |version: String, platform: vx_runtime::Platform| {
        let name = Arc::clone(&name);
        let content = Arc::clone(&content);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*name, &*content)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load {} provider.star: {e}", name))?
                .with_rez_source_opt(rez_source);

            let platform_info = crate::context::PlatformInfo::from_runtime_platform(&platform);
            provider
                .download_url_for_runtime(&version, None, Some(&platform_info))
                .await
                .map_err(|e| anyhow::anyhow!("{} download_url failed: {e}", name))
        })
    }
}

pub fn make_download_descriptor_fn(
    name: impl Into<String>,
    content: impl Into<String>,
) -> vx_runtime::manifest_runtime::DownloadDescriptorFn {
    make_download_descriptor_fn_with_source(name, content, None)
}

pub(super) fn make_download_descriptor_fn_with_source(
    name: impl Into<String>,
    content: impl Into<String>,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> vx_runtime::manifest_runtime::DownloadDescriptorFn {
    let name: Arc<str> = Arc::from(name.into());
    let content: Arc<str> = Arc::from(content.into());
    Arc::new(move |version, platform| {
        let name = Arc::clone(&name);
        let content = Arc::clone(&content);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*name, &*content)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load {} provider.star: {e}", name))?
                .with_rez_source_opt(rez_source);
            let platform_info = crate::context::PlatformInfo::from_runtime_platform(&platform);
            provider
                .download_descriptor_for_runtime(&version, None, Some(&platform_info))
                .await
                .map_err(|e| anyhow::anyhow!("{} download descriptor failed: {e}", name))
        })
    })
}

pub fn make_offline_rez_descriptor_fn(
    name: impl Into<String>,
    content: impl Into<String>,
) -> vx_runtime::manifest_runtime::DownloadDescriptorFn {
    make_offline_rez_descriptor_fn_with_source(name, content, None)
}

pub(super) fn make_offline_rez_descriptor_fn_with_source(
    name: impl Into<String>,
    content: impl Into<String>,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> vx_runtime::manifest_runtime::DownloadDescriptorFn {
    let name: Arc<str> = Arc::from(name.into());
    let content: Arc<str> = Arc::from(content.into());
    Arc::new(move |version, platform| {
        let name = Arc::clone(&name);
        let content = Arc::clone(&content);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*name, &*content)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load {} provider.star: {e}", name))?
                .with_rez_source_opt(rez_source);
            let platform_info = crate::context::PlatformInfo::from_runtime_platform(&platform);
            provider
                .offline_rez_descriptor_for_runtime(&version, None, Some(&platform_info))
                .await
                .map_err(|e| anyhow::anyhow!("{} offline Rez descriptor failed: {e}", name))
        })
    })
}

/// Create an `InstallLayoutFn` closure backed by an embedded `provider.star`.
pub fn make_install_layout_fn(
    name: impl Into<String>,
    content: impl Into<String>,
) -> impl Fn(String, vx_runtime::Platform) -> StarlarkHookFuture<Option<serde_json::Value>>
+ Send
+ Sync
+ 'static {
    make_install_layout_fn_with_source(name, content, None)
}

pub(super) fn make_install_layout_fn_with_source(
    name: impl Into<String>,
    content: impl Into<String>,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> impl Fn(String, vx_runtime::Platform) -> StarlarkHookFuture<Option<serde_json::Value>>
+ Send
+ Sync
+ 'static {
    let name: Arc<str> = Arc::from(name.into());
    let content: Arc<str> = Arc::from(content.into());
    move |version: String, platform: vx_runtime::Platform| {
        let name = Arc::clone(&name);
        let content = Arc::clone(&content);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*name, &*content)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load {} provider.star: {e}", name))?
                .with_rez_source_opt(rez_source);

            let layout = provider
                .install_layout_for_platform(&version, None, &platform)
                .await
                .map_err(|e| anyhow::anyhow!("{} install_layout failed: {e}", name))?;

            if let Some(l) = layout {
                return Ok(Some(l.to_flat_json()));
            }

            let raw = provider
                .install_layout_raw_for_platform(&version, None, &platform)
                .await
                .map_err(|e| anyhow::anyhow!("{} install_layout (raw) failed: {e}", name))?;

            Ok(raw)
        })
    }
}

/// Build the Rez bundle activation bridge for one runtime of a provider.
///
/// Providers that do not define `rez_bundle()` yield `None`, which keeps the
/// ordinary archive path untouched.
pub fn make_rez_bundle_fn(
    name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
) -> vx_runtime::RezBundleFn {
    make_rez_bundle_fn_with_source(name, content, runtime_name, None)
}

pub(super) fn make_rez_bundle_fn_with_source(
    name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> vx_runtime::RezBundleFn {
    let runtime_name: Arc<str> = Arc::from(runtime_name);
    Arc::new(move |version: String| {
        let name = Arc::clone(&name);
        let content = Arc::clone(&content);
        let runtime_name = Arc::clone(&runtime_name);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*name, &*content)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load {} provider.star: {e}", name))?
                .with_rez_source_opt(rez_source);

            provider
                .rez_bundle_for_runtime(&version, &runtime_name)
                .await
                .map_err(|e| anyhow::anyhow!("{} rez_bundle failed: {e}", name))
        })
    })
}

// ---------------------------------------------------------------------------
// Owned-string variants for multi-runtime providers (used by builder.rs)
// ---------------------------------------------------------------------------

pub(super) fn make_fetch_versions_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> impl Fn() -> std::pin::Pin<
    Box<dyn std::future::Future<Output = anyhow::Result<Vec<vx_runtime::VersionInfo>>> + Send>,
> + Send
+ Sync
+ 'static {
    move || {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let rt_name = runtime_name.clone();
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);

            let versions = provider
                .fetch_versions_for_runtime(Some(&rt_name))
                .await
                .map_err(|e| anyhow::anyhow!("{} fetch_versions failed: {e}", provider_name))?;

            Ok(versions_to_runtime(versions))
        })
    }
}

pub(super) fn make_download_url_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> impl Fn(String, vx_runtime::Platform) -> StarlarkHookFuture<Option<String>> + Send + Sync + 'static
{
    move |version: String, platform: vx_runtime::Platform| {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let rt_name = runtime_name.clone();
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);

            let platform_info = crate::context::PlatformInfo::from_runtime_platform(&platform);
            provider
                .download_url_for_runtime(&version, Some(&rt_name), Some(&platform_info))
                .await
                .map_err(|e| anyhow::anyhow!("{} download_url failed: {e}", provider_name))
        })
    }
}

pub(super) fn make_download_descriptor_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> vx_runtime::manifest_runtime::DownloadDescriptorFn {
    let runtime_name: Arc<str> = Arc::from(runtime_name);
    Arc::new(move |version, platform| {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let runtime_name = Arc::clone(&runtime_name);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);
            let platform_info = crate::context::PlatformInfo::from_runtime_platform(&platform);
            provider
                .download_descriptor_for_runtime(
                    &version,
                    Some(&runtime_name),
                    Some(&platform_info),
                )
                .await
                .map_err(|e| anyhow::anyhow!("{} download descriptor failed: {e}", provider_name))
        })
    })
}

pub(super) fn make_offline_rez_descriptor_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> vx_runtime::manifest_runtime::DownloadDescriptorFn {
    let runtime_name: Arc<str> = Arc::from(runtime_name);
    Arc::new(move |version, platform| {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let runtime_name = Arc::clone(&runtime_name);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);
            let platform_info = crate::context::PlatformInfo::from_runtime_platform(&platform);
            provider
                .offline_rez_descriptor_for_runtime(
                    &version,
                    Some(&runtime_name),
                    Some(&platform_info),
                )
                .await
                .map_err(|e| {
                    anyhow::anyhow!("{} offline Rez descriptor failed: {e}", provider_name)
                })
        })
    })
}

pub(super) fn make_install_layout_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> impl Fn(String, vx_runtime::Platform) -> StarlarkHookFuture<Option<serde_json::Value>>
+ Send
+ Sync
+ 'static {
    move |version: String, platform: vx_runtime::Platform| {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let rt_name = runtime_name.clone();
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);

            let layout = provider
                .install_layout_for_platform(&version, Some(&rt_name), &platform)
                .await
                .map_err(|e| anyhow::anyhow!("{} install_layout failed: {e}", provider_name))?;

            if let Some(l) = layout {
                return Ok(Some(l.to_flat_json()));
            }

            let raw = provider
                .install_layout_raw_for_platform(&version, Some(&rt_name), &platform)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("{} install_layout (raw) failed: {e}", provider_name)
                })?;

            Ok(raw)
        })
    }
}

pub(super) fn make_deps_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> impl Fn(
    String,
) -> std::pin::Pin<
    Box<
        dyn std::future::Future<Output = anyhow::Result<Vec<vx_runtime::RuntimeDependency>>> + Send,
    >,
> + Send
+ Sync
+ 'static {
    move |version: String| {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let rt_name = runtime_name.clone();
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);

            let raw = provider
                .deps_for_runtime(&version, Some(&rt_name))
                .await
                .map_err(|e| {
                    anyhow::anyhow!("{} deps failed for {}: {e}", provider_name, rt_name)
                })?;

            Ok(raw_deps_to_runtime(raw))
        })
    }
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn raw_deps_to_runtime(raw: Vec<serde_json::Value>) -> Vec<vx_runtime::RuntimeDependency> {
    raw.into_iter()
        .filter_map(|item| {
            let name = item.get("runtime").and_then(|v| v.as_str())?.to_string();
            let version_req = item
                .get("version")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty() && s != "*");
            let optional = item
                .get("optional")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let reason = item
                .get("reason")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());

            let mut dep = if optional {
                vx_runtime::RuntimeDependency::optional(name)
            } else {
                vx_runtime::RuntimeDependency::required(name)
            };

            if let Some(ref version_req) = version_req {
                dep = dep.with_version(version_req.clone());
                if let Some(min) = extract_min_version(version_req) {
                    dep = dep.with_min_version(min);
                }
                if let Some(max) = extract_max_version(version_req) {
                    dep = dep.with_max_version(max);
                }
            }

            if let Some(reason) = reason {
                dep = dep.with_reason(reason);
            }

            Some(dep)
        })
        .collect()
}

fn extract_min_version(constraint: &str) -> Option<String> {
    for part in constraint.split(',') {
        let part = part.trim();
        if let Some(version) = part.strip_prefix(">=") {
            return Some(version.trim().to_string());
        }
        if let Some(version) = part.strip_prefix('=') {
            return Some(version.trim().to_string());
        }
        if part.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return Some(part.to_string());
        }
    }
    None
}

fn extract_max_version(constraint: &str) -> Option<String> {
    for part in constraint.split(',') {
        let part = part.trim();
        if let Some(version) = part.strip_prefix("<=") {
            return Some(version.trim().to_string());
        }
        if let Some(version) = part.strip_prefix('=') {
            return Some(version.trim().to_string());
        }
    }
    None
}

fn versions_to_runtime(versions: Vec<crate::context::VersionInfo>) -> Vec<vx_runtime::VersionInfo> {
    versions
        .into_iter()
        .map(|v| vx_runtime::VersionInfo {
            version: v.version,
            released_at: v.date.and_then(|d| {
                chrono::DateTime::parse_from_rfc3339(&d)
                    .ok()
                    .map(|dt| dt.with_timezone(&chrono::Utc))
            }),
            prerelease: !v.stable,
            lts: v.lts,
            download_url: None,
            checksum: None,
            metadata: std::collections::HashMap::new(),
        })
        .collect()
}

// ---------------------------------------------------------------------------
// RFC 0040: Toolchain Version Indirection
// ---------------------------------------------------------------------------

/// Type alias for the `version_info(user_version)` function pointer.
///
/// See `make_version_info_fn_owned` for the canonical way to create this.
pub type VersionInfoFn = Arc<
    dyn Fn(
            String,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = anyhow::Result<Option<vx_runtime::VersionInfoResult>>,
                    > + Send,
            >,
        > + Send
        + Sync,
>;

/// Create a `VersionInfoFn` closure backed by an embedded `provider.star`.
///
/// The closure calls `version_info(ctx, user_version)` in Starlark and converts
/// the result to `vx_runtime::VersionInfoResult`.
pub fn make_version_info_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
) -> VersionInfoFn {
    make_version_info_fn_with_source(provider_name, content, runtime_name, None)
}

pub(super) fn make_version_info_fn_with_source(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> VersionInfoFn {
    Arc::new(move |user_version: String| {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let runtime_name = runtime_name.clone();
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);

            let starlark_result = provider.version_info(&user_version).await.map_err(|e| {
                anyhow::anyhow!(
                    "{} version_info({}) failed: {e}",
                    runtime_name,
                    user_version
                )
            })?;

            // Convert from vx-starlark VersionInfoResult to vx-runtime VersionInfoResult
            Ok(starlark_result.map(|sr| vx_runtime::VersionInfoResult {
                store_as: sr.store_as,
                download_version: sr.download_version,
                install_params: sr.install_params,
            }))
        })
    })
}

/// Create a `PostExtractFn` closure backed by an embedded `provider.star`.
///
/// The returned function calls `post_extract(ctx, version, install_dir)` in the
/// Starlark script and returns the raw action descriptors as JSON values.
/// `ManifestDrivenRuntime::post_install` iterates over those descriptors and
/// executes each one (SetPermissions / RunCommand / CreateShim).
///
/// This is the type alias used in `vx-runtime` for the post_extract function pointer.
/// It must exactly match `vx_runtime::PostExtractFn`.
type PostExtractFn = Arc<
    dyn Fn(
            String, // version
            String, // install_dir
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = anyhow::Result<Vec<serde_json::Value>>> + Send>,
        > + Send
        + Sync,
>;

pub(super) fn make_post_extract_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    _runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> PostExtractFn {
    Arc::new(move |version: String, install_dir: String| {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);

            let install_path = Path::new(&install_dir);
            let actions = provider.post_extract(&version, install_path).await?;

            // Convert PostExtractAction → serde_json::Value so vx-runtime does not
            // need to import vx-starlark types (that would create a dependency cycle).
            let json_actions = actions
                .into_iter()
                .map(|a| match a {
                    crate::provider::types::PostExtractAction::SetPermissions { path, mode } => {
                        serde_json::json!({
                            "type": "set_permissions",
                            "path": path,
                            "mode": mode,
                        })
                    }
                    crate::provider::types::PostExtractAction::RunCommand {
                        executable,
                        args,
                        env,
                        on_failure,
                        working_dir,
                    } => {
                        serde_json::json!({
                            "type": "run_command",
                            "command": executable,
                            "args": args,
                            "env": env,
                            "on_failure": on_failure,
                            "working_dir": working_dir,
                        })
                    }
                    crate::provider::types::PostExtractAction::CreateShim {
                        name,
                        target,
                        args,
                        shim_dir,
                    } => serde_json::json!({
                        "type": "create_shim",
                        "name": name,
                        "target": target,
                        "args": args,
                        "shim_dir": shim_dir,
                    }),
                    crate::provider::types::PostExtractAction::RunNsisInstaller {
                        executable,
                        install_dir,
                    } => serde_json::json!({
                        "type": "run_nsis_installer",
                        "executable": executable,
                        "install_dir": install_dir,
                    }),
                    crate::provider::types::PostExtractAction::FlattenDir { .. } => {
                        // Flatten-dir is not yet handled in the manifest-driven post_install path.
                        serde_json::json!({"type": "skip"})
                    }
                })
                .filter(|v| v.get("type").and_then(|t| t.as_str()) != Some("skip"))
                .collect();

            Ok(json_actions)
        })
    })
}

// ---------------------------------------------------------------------------
// get_execute_path — authoritative "what to run" for a version
// ---------------------------------------------------------------------------

/// Return type of [`make_execute_path_fn`].
///
/// Named to keep `clippy::type_complexity` off the `impl Fn(..)` return type
/// without changing what callers receive; it matches `vx_runtime::ExecutePathFn`
/// once boxed into an `Arc`.
pub type ExecutePathClosure = Box<
    dyn Fn(
            String,
            String,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = anyhow::Result<Option<std::path::PathBuf>>> + Send,
            >,
        > + Send
        + Sync,
>;

/// Create an `ExecutePathFn` closure backed by an embedded `provider.star`.
///
/// The closure calls `get_execute_path(ctx, version)` and returns the declared
/// path **relative to the version install directory**, so the caller can anchor it
/// on whichever store it is using (providers compute the absolute path from the
/// process-wide vx home).
///
/// Providers that install a bootstrapper (Rust downloads `bin/rustup-init` and
/// only produces `cargo/bin/rustup` after `post_extract`) must declare the real
/// executable here so dispatch never targets the bootstrapper on a cold store.
///
/// See <https://github.com/vx-org/vx/issues/1152>.
pub fn make_execute_path_fn(
    name: impl Into<String>,
    content: impl Into<String>,
) -> ExecutePathClosure {
    make_execute_path_fn_with_source(name, content, None)
}

pub(super) fn make_execute_path_fn_with_source(
    name: impl Into<String>,
    content: impl Into<String>,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> ExecutePathClosure {
    let name: Arc<str> = Arc::from(name.into());
    let content: Arc<str> = Arc::from(content.into());
    Box::new(move |version: String, _install_dir: String| {
        let name = Arc::clone(&name);
        let content = Arc::clone(&content);
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*name, &*content)
                .await
                .map_err(|e| anyhow::anyhow!("Failed to load {} provider.star: {e}", name))?
                .with_rez_source_opt(rez_source);

            provider
                .call_get_execute_path_relative(&version, None)
                .await
                .map_err(|e| anyhow::anyhow!("{} get_execute_path failed: {e}", name))
        })
    })
}

/// Owned-string variant of [`make_execute_path_fn`] for multi-runtime providers.
pub(super) fn make_execute_path_fn_owned(
    provider_name: Arc<str>,
    content: Arc<str>,
    runtime_name: String,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> vx_runtime::ExecutePathFn {
    Arc::new(move |version: String, _install_dir: String| {
        let provider_name = Arc::clone(&provider_name);
        let content = Arc::clone(&content);
        let runtime_name = runtime_name.clone();
        let rez_source = rez_source.clone();
        Box::pin(async move {
            let provider = StarlarkProvider::from_content(&*provider_name, &*content)
                .await
                .map_err(|e| {
                    anyhow::anyhow!("Failed to load {} provider.star: {e}", provider_name)
                })?
                .with_rez_source_opt(rez_source);

            provider
                .call_get_execute_path_relative(&version, Some(&runtime_name))
                .await
                .map_err(|e| {
                    anyhow::anyhow!("{} get_execute_path({}) failed: {e}", runtime_name, version)
                })
        })
    })
}
