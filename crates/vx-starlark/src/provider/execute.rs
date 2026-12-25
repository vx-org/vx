//! Execution methods for Starlark provider functions.

use crate::context::{InstallResult, ProviderContext};
use crate::engine::StarlarkEngine;
use crate::error::{Error, Result};
use tracing::debug;

use super::StarlarkProvider;
use super::types::{EnvOp, InstallLayout, PostExtractAction, PreRunAction, VersionInfoResult};

/// Parse declared archive fields without silently discarding invalid types.
fn archive_layout_field<T: serde::de::DeserializeOwned + Default>(
    descriptor: &serde_json::Value,
    field: &str,
) -> Result<T> {
    match descriptor.get(field) {
        None => Ok(T::default()),
        Some(value) => serde_json::from_value(value.clone()).map_err(|error| {
            Error::EvalError(format!(
                "Invalid archive descriptor field '{field}': {error}"
            ))
        }),
    }
}

impl StarlarkProvider {
    fn call_with_rez_override(
        &self,
        engine: &StarlarkEngine,
        ctx: &ProviderContext,
        rez_fn: &str,
        default_fn: &str,
        args: &[serde_json::Value],
    ) -> Result<serde_json::Value> {
        if ctx.rez_source.is_some() {
            match engine.call_function(&self.script_path, &self.script_content, rez_fn, ctx, args) {
                Ok(value) => return Ok(value),
                Err(Error::FunctionNotFound { .. }) => {}
                Err(err) => return Err(err),
            }
        }
        engine.call_function(
            &self.script_path,
            &self.script_content,
            default_fn,
            ctx,
            args,
        )
    }

    pub(super) async fn execute_install(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<InstallResult> {
        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "install",
            ctx,
            &[serde_json::Value::String(version.to_string())],
        );
        match result {
            Ok(json) => {
                let success = json
                    .get("success")
                    .and_then(|s| s.as_bool())
                    .unwrap_or(false);
                let install_path = json
                    .get("path")
                    .and_then(|p| p.as_str())
                    .map(std::path::PathBuf::from)
                    .unwrap_or_else(|| ctx.paths.install_dir(version));
                if success {
                    Ok(InstallResult::success(install_path))
                } else {
                    let msg = json
                        .get("error")
                        .and_then(|e| e.as_str())
                        .unwrap_or("Installation failed")
                        .to_string();
                    Ok(InstallResult::failure(msg))
                }
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "install() not found, using default installer");
                Ok(InstallResult::failure("No install() function defined"))
            }
            Err(e) => Err(e),
        }
    }

    /// Call `environment(ctx, version)` from provider.star.
    ///
    /// Returns a list of [`EnvOp`]s that describe how to set up the environment
    /// for this provider. The caller applies them in order via [`EnvOp::apply`].
    ///
    /// Supports two return formats from Starlark:
    ///
    /// **New format** (recommended) — list of `EnvOp` structs from `@vx//stdlib:env.star`:
    /// ```python
    /// load("@vx//stdlib:env.star", "env_set", "env_prepend")
    /// def environment(ctx, version):
    ///     return [
    ///         env_set("GOROOT", ctx.install_dir),
    ///         env_prepend("PATH", ctx.install_dir + "/bin"),
    ///     ]
    /// ```
    ///
    /// **Legacy format** (still supported) — plain dict:
    /// ```python
    /// def environment(ctx, version):
    ///     return {"PATH": ctx.install_dir + "/bin"}
    /// ```
    pub(super) async fn execute_prepare_environment(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<Vec<EnvOp>> {
        if ctx.rez_source.is_some() {
            // Custom Rez bundles supply their own environment via package.py activation;
            // skip portable environment() hooks so vars like GOROOT/JAVA_HOME never point
            // at the Rez repository root.
            return Ok(vec![]);
        }
        let engine = StarlarkEngine::new();

        // Try 'environment' first — this is the canonical name used in all provider.star files.
        // Fall back to 'prepare_environment' for forward compatibility with any future scripts.
        let result = engine
            .call_function(
                &self.script_path,
                &self.script_content,
                "environment",
                ctx,
                &[serde_json::Value::String(version.to_string())],
            )
            .or_else(|e| match e {
                Error::FunctionNotFound { .. } => engine.call_function(
                    &self.script_path,
                    &self.script_content,
                    "prepare_environment",
                    ctx,
                    &[serde_json::Value::String(version.to_string())],
                ),
                other => Err(other),
            });

        match result {
            Ok(json) => Ok(Self::parse_env_ops(&json)),
            Err(Error::FunctionNotFound { .. }) => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    /// Parse the return value of `environment()` into a list of [`EnvOp`]s.
    ///
    /// Handles both:
    /// - New format: `[{"op": "set", "key": "K", "value": "V"}, ...]`
    /// - Legacy format: `{"KEY": "value", ...}` → converted to `EnvOp::Set`
    fn parse_env_ops(json: &serde_json::Value) -> Vec<EnvOp> {
        // New format: list of EnvOp dicts
        if let Some(arr) = json.as_array() {
            return arr
                .iter()
                .filter_map(|item| {
                    // Each item must have an "op" field
                    let op = item.get("op").and_then(|o| o.as_str())?;
                    let key = item.get("key").and_then(|k| k.as_str())?.to_string();
                    match op {
                        "set" => {
                            let value = item.get("value").and_then(|v| v.as_str())?.to_string();
                            Some(EnvOp::Set { key, value })
                        }
                        "prepend" => {
                            let value = item.get("value").and_then(|v| v.as_str())?.to_string();
                            let sep = item
                                .get("sep")
                                .and_then(|s| s.as_str())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| {
                                    if cfg!(windows) {
                                        ";".to_string()
                                    } else {
                                        ":".to_string()
                                    }
                                });
                            Some(EnvOp::Prepend { key, value, sep })
                        }
                        "append" => {
                            let value = item.get("value").and_then(|v| v.as_str())?.to_string();
                            let sep = item
                                .get("sep")
                                .and_then(|s| s.as_str())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| {
                                    if cfg!(windows) {
                                        ";".to_string()
                                    } else {
                                        ":".to_string()
                                    }
                                });
                            Some(EnvOp::Append { key, value, sep })
                        }
                        "unset" => Some(EnvOp::Unset { key }),
                        other => {
                            tracing::warn!("Unknown EnvOp type '{}', skipping", other);
                            None
                        }
                    }
                })
                .collect();
        }

        // Legacy format: plain dict {"KEY": "value"} → EnvOp::Set
        if let Some(obj) = json.as_object() {
            return obj
                .iter()
                .filter_map(|(k, v)| {
                    v.as_str().map(|s| EnvOp::Set {
                        key: k.clone(),
                        value: s.to_string(),
                    })
                })
                .collect();
        }

        vec![]
    }

    pub(super) async fn execute_download_url(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<Option<String>> {
        let engine = StarlarkEngine::new();
        let result = self.call_with_rez_override(
            &engine,
            ctx,
            "rez_download_url",
            "download_url",
            &[serde_json::Value::String(version.to_string())],
        );
        match result {
            Ok(json) => {
                if json.is_null() {
                    Ok(None)
                } else if let Some(type_str) = json.get("__type").and_then(|t| t.as_str())
                    && type_str == "rez_bundle_asset"
                    && json.get("supported").and_then(|s| s.as_bool()) == Some(false)
                {
                    // An unsupported official target must fail with the reason the
                    // recipe declares rather than silently resolving to no URL.
                    Err(Error::EvalError(
                        json.get("reason")
                            .and_then(|reason| reason.as_str())
                            .unwrap_or("no official Rez bundle is available")
                            .to_string(),
                    ))
                } else if let Some(type_str) = json.get("__type").and_then(|t| t.as_str())
                    && type_str == "rez_bundle_asset"
                {
                    // A supported bundle carries its asset, checksum, and index
                    // URLs, so return the installable asset rather than letting
                    // the object fall through as "no URL".
                    let url = json.get("url").and_then(|url| url.as_str());
                    match url {
                        Some(url) if !url.is_empty() => Ok(Some(url.to_string())),
                        _ => Err(Error::EvalError(
                            "rez_bundle_asset is missing a download url".to_string(),
                        )),
                    }
                } else if let Some(type_str) = json.get("__type").and_then(|t| t.as_str())
                    && type_str == "github_smart_detect"
                {
                    Box::pin(self.resolve_smart_detect_descriptor(ctx, &json)).await
                } else if let Some(url) = json.as_str() {
                    Ok(Some(url.to_string()))
                } else {
                    Ok(None)
                }
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "download_url() not found in provider script");
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    pub(super) async fn execute_download_descriptor(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<Option<vx_runtime::manifest_runtime::DownloadDescriptor>> {
        let engine = StarlarkEngine::new();
        let json = match self.call_with_rez_override(
            &engine,
            ctx,
            "rez_download_url",
            "download_url",
            &[serde_json::Value::String(version.to_string())],
        ) {
            Ok(json) => json,
            Err(Error::FunctionNotFound { .. }) => return Ok(None),
            Err(error) => return Err(error),
        };
        if json.is_null() {
            return Ok(None);
        }
        if let Some(descriptor) = Self::parse_rez_bundle_asset_descriptor(&json)? {
            return Ok(Some(descriptor));
        }
        let url = if json.get("__type").and_then(|t| t.as_str()) == Some("github_smart_detect") {
            Box::pin(self.resolve_smart_detect_descriptor(ctx, &json)).await?
        } else {
            json.as_str().map(str::to_string)
        };
        Ok(
            url.map(|url| vx_runtime::manifest_runtime::DownloadDescriptor {
                url,
                ..Default::default()
            }),
        )
    }

    pub(super) fn execute_offline_rez_descriptor(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<Option<vx_runtime::manifest_runtime::DownloadDescriptor>> {
        let engine = StarlarkEngine::new();
        let json = match self.call_with_rez_override(
            &engine,
            ctx,
            "rez_download_url",
            "download_url",
            &[serde_json::Value::String(version.to_string())],
        ) {
            Ok(json) => json,
            Err(Error::FunctionNotFound { .. }) => return Ok(None),
            Err(error) => return Err(error),
        };
        if json.is_null() {
            return Ok(None);
        }
        Self::parse_rez_bundle_asset_descriptor(&json)
    }

    fn parse_rez_bundle_asset_descriptor(
        json: &serde_json::Value,
    ) -> Result<Option<vx_runtime::manifest_runtime::DownloadDescriptor>> {
        if json.get("__type").and_then(|t| t.as_str()) != Some("rez_bundle_asset") {
            return Ok(None);
        }
        if json.get("supported").and_then(|s| s.as_bool()) == Some(false) {
            return Err(Error::EvalError(
                json.get("reason")
                    .and_then(|r| r.as_str())
                    .unwrap_or("no official Rez bundle is available")
                    .to_string(),
            ));
        }
        let url = json
            .get("url")
            .and_then(|u| u.as_str())
            .filter(|u| !u.is_empty())
            .ok_or_else(|| Error::EvalError("rez_bundle_asset is missing a download url".into()))?;
        Ok(Some(vx_runtime::manifest_runtime::DownloadDescriptor {
            url: url.to_string(),
            checksum_url: json
                .get("checksum_url")
                .and_then(|u| u.as_str())
                .map(str::to_string),
            index_url: json
                .get("index_url")
                .and_then(|u| u.as_str())
                .map(str::to_string),
        }))
    }

    pub(super) async fn execute_install_layout(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<Option<InstallLayout>> {
        let engine = StarlarkEngine::new();
        let result = self.call_with_rez_override(
            &engine,
            ctx,
            "rez_install_layout",
            "install_layout",
            &[serde_json::Value::String(version.to_string())],
        );
        match result {
            Ok(json) => {
                if json.is_null() {
                    return Ok(None);
                }
                let type_str = json
                    .get("__type")
                    .or_else(|| json.get("type"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("");
                match type_str {
                    "msi_install" => {
                        let url = json
                            .get("url")
                            .and_then(|u| u.as_str())
                            .ok_or_else(|| {
                                Error::EvalError("msi_install descriptor missing 'url'".into())
                            })?
                            .to_string();
                        let executable_paths = json
                            .get("executable_paths")
                            .and_then(|p| p.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let strip_prefix = json
                            .get("strip_prefix")
                            .and_then(|s| s.as_str())
                            .map(|s| s.to_string());
                        let extra_args = json
                            .get("extra_args")
                            .and_then(|a| a.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                    .collect()
                            })
                            .unwrap_or_default();
                        debug!(provider = %self.meta.name, url = %url, "Resolved msi_install descriptor");
                        Ok(Some(InstallLayout::Msi {
                            url,
                            executable_paths,
                            strip_prefix,
                            extra_args,
                        }))
                    }
                    "archive_install" | "archive" => {
                        // "archive" is the legacy format (no URL, just layout hints)
                        // "archive_install" includes the URL for complete install info
                        let url = archive_layout_field(&json, "url")?;
                        let strip_prefix = archive_layout_field(&json, "strip_prefix")?;
                        let executable_paths = archive_layout_field(&json, "executable_paths")?;
                        let required_paths = archive_layout_field(&json, "required_paths")?;
                        let sha256 = if json.get("sha256").is_some() {
                            Some(archive_layout_field::<String>(&json, "sha256")?)
                        } else {
                            None
                        };
                        let mirror_urls = archive_layout_field(&json, "mirror_urls")?;
                        debug!(provider = %self.meta.name, url = ?url, strip_prefix = ?strip_prefix, "Resolved archive_install/archive descriptor");
                        Ok(Some(InstallLayout::Archive {
                            url,
                            strip_prefix,
                            executable_paths,
                            required_paths,
                            sha256,
                            mirror_urls,
                        }))
                    }
                    "binary_install" | "binary" => {
                        // "binary" is the layout-only format (no URL, used by templates)
                        // "binary_install" includes the URL for complete install info
                        let url = json
                            .get("url")
                            .and_then(|u| u.as_str())
                            .map(|s| s.to_string());
                        let executable_name = json
                            .get("executable_name")
                            .or_else(|| json.get("target_name"))
                            .and_then(|n| n.as_str())
                            .map(|s| s.to_string());
                        let permissions = json
                            .get("permissions")
                            .and_then(|p| p.as_str())
                            .unwrap_or("755")
                            .to_string();
                        if let Some(url) = url {
                            debug!(provider = %self.meta.name, url = %url, "Resolved binary_install descriptor");
                            Ok(Some(InstallLayout::Binary {
                                url,
                                executable_name,
                                permissions,
                            }))
                        } else {
                            // No URL — return None so the bridge layer falls through
                            // to install_layout_raw(), which preserves all fields
                            // (source_name, target_name, target_dir, executable_paths)
                            // that build_layout_meta() needs for binary rename operations.
                            debug!(provider = %self.meta.name, "binary_install without URL — deferring to raw layout");
                            Ok(None)
                        }
                    }
                    "system_find" => {
                        let executable = json
                            .get("executable")
                            .and_then(|e| e.as_str())
                            .ok_or_else(|| {
                                Error::EvalError(
                                    "system_find descriptor missing 'executable'".into(),
                                )
                            })?
                            .to_string();
                        let system_paths = json
                            .get("system_paths")
                            .and_then(|p| p.as_array())
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                    .collect()
                            })
                            .unwrap_or_default();
                        let hint = json
                            .get("hint")
                            .and_then(|h| h.as_str())
                            .map(|s| s.to_string());
                        debug!(provider = %self.meta.name, executable = %executable, "Resolved system_find descriptor");
                        Ok(Some(InstallLayout::SystemFind {
                            executable,
                            system_paths,
                            hint,
                        }))
                    }
                    other => {
                        tracing::warn!(provider = %self.meta.name, type_ = %other, "Unknown install_layout descriptor type, ignoring");
                        Ok(None)
                    }
                }
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "install_layout() not found in provider script");
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Call `install_layout` and return the raw JSON value without type-parsing.
    ///
    /// Used as a fallback when the Starlark function returns a plain dict
    /// without a `__type` field (e.g. `{ "source_name": ..., "target_name": ... }`).
    pub(super) async fn execute_install_layout_raw(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<Option<serde_json::Value>> {
        let engine = StarlarkEngine::new();
        let result = self.call_with_rez_override(
            &engine,
            ctx,
            "rez_install_layout",
            "install_layout",
            &[serde_json::Value::String(version.to_string())],
        );
        match result {
            Ok(json) => {
                if json.is_null() {
                    return Ok(None);
                }
                // Check for __type field
                let type_str = json
                    .get("__type")
                    .or_else(|| json.get("type"))
                    .and_then(|t| t.as_str())
                    .unwrap_or("");

                // For binary_install/binary types that were deferred from the typed
                // path (no URL), strip __type/type and return the raw dict so that
                // build_layout_meta() can read source_name/target_name/target_dir.
                if type_str == "binary_install" || type_str == "binary" {
                    let mut obj = json;
                    if let Some(map) = obj.as_object_mut() {
                        map.remove("__type");
                        map.remove("type");
                    }
                    debug!(provider = %self.meta.name, "binary layout deferred from typed path — returning raw dict");
                    return Ok(Some(obj));
                }

                // For other types with __type, they were already handled by
                // execute_install_layout — skip them here.
                if !type_str.is_empty() {
                    return Ok(None);
                }

                let has_useful_fields = json.get("source_name").is_some()
                    || json.get("target_name").is_some()
                    || json.get("target_dir").is_some()
                    || json.get("executable_paths").is_some()
                    || json.get("strip_prefix").is_some();
                if has_useful_fields {
                    debug!(provider = %self.meta.name, "install_layout returned raw dict (no __type)");
                    Ok(Some(json))
                } else {
                    Ok(None)
                }
            }
            Err(Error::FunctionNotFound { .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(super) async fn execute_post_extract(
        &self,
        ctx: &ProviderContext,
        version: &str,
        install_dir: &std::path::Path,
    ) -> Result<Vec<PostExtractAction>> {
        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "post_extract",
            ctx,
            &[
                serde_json::Value::String(version.to_string()),
                serde_json::Value::String(install_dir.to_string_lossy().to_string()),
            ],
        );
        match result {
            Ok(json) => {
                let actions = self.parse_hook_actions(&json, "post_extract")?;
                Ok(actions
                    .into_iter()
                    .filter_map(|a| self.json_to_post_extract_action(&a))
                    .collect())
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "post_extract() not found in provider script");
                Ok(vec![])
            }
            Err(e) => Err(e),
        }
    }

    /// Call the `uninstall` function in provider.star (if defined).
    ///
    /// Returns:
    /// - `Ok(true)`  — provider.star handled the uninstall
    /// - `Ok(false)` — function not found; caller should use default logic
    /// - `Err(_)`    — provider.star returned an error
    pub(super) async fn execute_uninstall(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<bool> {
        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "uninstall",
            ctx,
            &[serde_json::Value::String(version.to_string())],
        );
        match result {
            Ok(json) => {
                // If the function returns false explicitly, treat as "not handled"
                if json.as_bool() == Some(false) {
                    debug!(provider = %self.meta.name, version = %version, "uninstall() returned false, falling back to default");
                    return Ok(false);
                }

                // If the function returns a system_uninstall descriptor, execute it
                if let Some(type_str) = json.get("type").and_then(|t| t.as_str())
                    && type_str == "system_uninstall"
                {
                    return self.execute_system_uninstall(&json, version);
                }

                debug!(provider = %self.meta.name, version = %version, "uninstall() handled by provider.star");
                Ok(true)
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "uninstall() not defined in provider.star, using default");
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    /// Execute a system_uninstall descriptor returned by provider.star::uninstall().
    ///
    /// Tries each strategy in priority order until one succeeds.
    /// Returns `Ok(true)` if a package manager successfully uninstalled the tool,
    /// `Ok(false)` if no strategy succeeded (caller should warn the user).
    fn execute_system_uninstall(&self, json: &serde_json::Value, version: &str) -> Result<bool> {
        let strategies = match json.get("strategies").and_then(|s| s.as_array()) {
            Some(s) => s.clone(),
            None => {
                debug!(provider = %self.meta.name, "system_uninstall has no strategies");
                return Ok(false);
            }
        };

        // Sort strategies by priority (descending)
        let mut sorted: Vec<&serde_json::Value> = strategies.iter().collect();
        sorted.sort_by(|a, b| {
            let pa = a.get("priority").and_then(|p| p.as_i64()).unwrap_or(0);
            let pb = b.get("priority").and_then(|p| p.as_i64()).unwrap_or(0);
            pb.cmp(&pa)
        });

        for strategy in sorted {
            let manager = match strategy.get("manager").and_then(|m| m.as_str()) {
                Some(m) => m,
                None => continue,
            };
            let package = match strategy.get("package").and_then(|p| p.as_str()) {
                Some(p) => p,
                None => continue,
            };

            // Check if the package manager is available
            if which::which(manager).is_err() {
                debug!(provider = %self.meta.name, manager = %manager, "Package manager not found, skipping");
                continue;
            }

            // Build the uninstall command for each package manager
            let (cmd, args) = match manager {
                "winget" => (manager, vec!["uninstall", "--id", package, "--silent"]),
                "choco" => (manager, vec!["uninstall", package, "-y"]),
                "scoop" => (manager, vec!["uninstall", package]),
                "brew" => (manager, vec!["uninstall", package]),
                "apt" => ("sudo", vec!["apt", "remove", "-y", package]),
                "dnf" => ("sudo", vec!["dnf", "remove", "-y", package]),
                other => {
                    debug!(provider = %self.meta.name, manager = %other, "Unknown package manager, skipping");
                    continue;
                }
            };

            tracing::info!(
                provider = %self.meta.name,
                version  = %version,
                manager  = %manager,
                package  = %package,
                "Uninstalling via system package manager"
            );

            let status = std::process::Command::new(cmd).args(&args).status();

            match status {
                Ok(s) if s.success() => {
                    debug!(provider = %self.meta.name, manager = %manager, "System uninstall succeeded");
                    return Ok(true);
                }
                Ok(s) => {
                    tracing::warn!(
                        provider = %self.meta.name,
                        manager  = %manager,
                        code     = ?s.code(),
                        "Package manager uninstall failed, trying next strategy"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        provider = %self.meta.name,
                        manager  = %manager,
                        error    = %e,
                        "Failed to run package manager, trying next strategy"
                    );
                }
            }
        }

        // No strategy succeeded
        tracing::warn!(
            provider = %self.meta.name,
            version  = %version,
            "All system_uninstall strategies failed"
        );
        Ok(false)
    }

    /// Call `deps(ctx, version)` from provider.star.
    ///
    /// Returns a list of dependency descriptors, each with:
    /// - `runtime`: the runtime name (e.g. "git")
    /// - `version`: version constraint (e.g. "*", ">=2.0")
    /// - `optional`: whether the dependency is optional
    /// - `reason`: human-readable reason for the dependency
    pub(super) async fn execute_deps(
        &self,
        ctx: &ProviderContext,
        version: &str,
    ) -> Result<Vec<serde_json::Value>> {
        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "deps",
            ctx,
            &[serde_json::Value::String(version.to_string())],
        );
        match result {
            Ok(json) => {
                if let Some(arr) = json.as_array() {
                    Ok(arr.clone())
                } else {
                    Ok(vec![])
                }
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "deps() not found in provider script");
                Ok(vec![])
            }
            Err(e) => Err(e),
        }
    }

    pub(super) async fn execute_pre_run(
        &self,
        ctx: &ProviderContext,
        args: &[String],
        executable: &std::path::Path,
    ) -> Result<Vec<PreRunAction>> {
        let engine = StarlarkEngine::new();
        let args_json: Vec<serde_json::Value> = args
            .iter()
            .map(|a| serde_json::Value::String(a.clone()))
            .collect();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "pre_run",
            ctx,
            &[
                serde_json::Value::Array(args_json),
                serde_json::Value::String(executable.to_string_lossy().to_string()),
            ],
        );
        match result {
            Ok(json) => {
                let actions = self.parse_hook_actions(&json, "pre_run")?;
                Ok(actions
                    .into_iter()
                    .filter_map(|a| self.json_to_pre_run_action(&a))
                    .collect())
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "pre_run() not found in provider script");
                Ok(vec![])
            }
            Err(e) => Err(e),
        }
    }

    // -----------------------------------------------------------------------
    // RFC 0040: Toolchain Version Indirection
    // -----------------------------------------------------------------------

    /// Call `version_info(ctx, user_version)` from provider.star (optional).
    ///
    /// Allows providers to declare how a user-facing version (e.g., rustc 1.93.1)
    /// maps to the actual store layout and download strategy.
    ///
    /// Returns `None` if:
    /// - The provider does not define `version_info()` (most tools: 1:1 mapping)
    /// - The function returns `None` explicitly
    ///
    /// Returns `Some(VersionInfoResult)` when the provider needs version indirection.
    pub(super) async fn execute_version_info(
        &self,
        ctx: &ProviderContext,
        user_version: &str,
    ) -> Result<Option<VersionInfoResult>> {
        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "version_info",
            ctx,
            &[serde_json::Value::String(user_version.to_string())],
        );
        match result {
            Ok(json) => {
                if json.is_null() {
                    return Ok(None);
                }
                Ok(VersionInfoResult::from_json(&json))
            }
            Err(Error::FunctionNotFound { .. }) => {
                // Most providers don't define version_info — that's fine
                debug!(
                    provider = %self.meta.name,
                    "version_info() not defined in provider.star (using 1:1 version mapping)"
                );
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    // ──────────────────────────────────────────────────────────────────
    // RFC 0041: github_smart_provider asset scoring & fallback resolution
    // ──────────────────────────────────────────────────────────────────

    /// Resolve a `github_smart_detect` descriptor: fetch release assets from
    /// GitHub API, score them via Starlark `detect_best_asset`, return the
    /// best asset URL or fallback.
    async fn resolve_smart_detect_descriptor(
        &self,
        core_ctx: &ProviderContext,
        descriptor: &serde_json::Value,
    ) -> Result<Option<String>> {
        use tracing::{debug, warn};
        use vx_version_fetcher::GitHubReleasesFetcher;

        let owner = descriptor
            .get("owner")
            .and_then(|o| o.as_str())
            .unwrap_or("");
        let repo = descriptor
            .get("repo")
            .and_then(|r| r.as_str())
            .unwrap_or("");
        let tag = descriptor.get("tag").and_then(|t| t.as_str()).unwrap_or("");
        let version = descriptor
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let linux_libc = descriptor
            .get("linux_libc")
            .and_then(|l| l.as_str())
            .unwrap_or("musl");
        let threshold = descriptor
            .get("score_threshold")
            .and_then(|t| t.as_u64())
            .unwrap_or(40);
        let extra_excludes: Vec<String> = descriptor
            .get("extra_excludes")
            .and_then(|e| e.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();

        // Step 1: Fetch assets from GitHub API
        let runtime_ctx = super::versions::build_minimal_runtime_ctx();

        let assets =
            match GitHubReleasesFetcher::fetch_release_assets(owner, repo, tag, &runtime_ctx).await
            {
                Ok(assets) => {
                    debug!(
                        provider = %self.meta.name,
                        tag = %tag,
                        count = %assets.len(),
                        "Fetched release assets for smart detect"
                    );
                    assets
                }
                Err(e) => {
                    warn!(
                        provider = %self.meta.name,
                        tag = %tag,
                        error = %e,
                        "Failed to fetch release assets, trying fallback"
                    );
                    return self.try_fallback_asset_url(core_ctx, descriptor).await;
                }
            };

        if assets.is_empty() {
            debug!(provider = %self.meta.name, tag = %tag, "No assets found for release");
            return self.try_fallback_asset_url(core_ctx, descriptor).await;
        }

        // Step 2: Build assets JSON array for Starlark
        let assets_json: Vec<serde_json::Value> = assets
            .iter()
            .map(|a| {
                serde_json::json!({
                    "name": a.name,
                    "size": a.size,
                    "browser_download_url": a.browser_download_url,
                })
            })
            .collect();

        // Step 3: Build platform ctx dict for Starlark scoring
        let platform_ctx = serde_json::json!({
            "platform": {
                "os": core_ctx.platform.os,
                "arch": core_ctx.platform.arch,
                "libc": core_ctx.platform.libc,
                "target": core_ctx.platform.target,
            },
        });

        // Step 4: Call Starlark scoring
        let engine = StarlarkEngine::new();
        let scoring_result = engine.call_stdlib_function(
            "@vx//stdlib:smart_detect.star",
            "detect_best_asset",
            &[
                serde_json::json!(assets_json),
                platform_ctx,
                serde_json::json!(version),
                serde_json::json!(threshold),
                serde_json::json!(linux_libc),
                serde_json::json!(extra_excludes),
            ],
        );

        match scoring_result {
            Ok(json) => {
                if json.is_null() {
                    debug!(
                        provider = %self.meta.name,
                        tag = %tag,
                        "Smart detect: no asset above threshold"
                    );
                    return self.try_fallback_asset_url(core_ctx, descriptor).await;
                }
                let url = json.get("browser_download_url").and_then(|u| u.as_str());
                if let Some(url) = url {
                    let name = json.get("name").and_then(|n| n.as_str()).unwrap_or("");
                    let score = json.get("score").and_then(|s| s.as_i64()).unwrap_or(0);
                    debug!(
                        provider = %self.meta.name,
                        asset = %name,
                        score = %score,
                        "Smart detect selected best asset"
                    );
                    return Ok(Some(url.to_string()));
                }
                debug!(provider = %self.meta.name, "Smart detect result missing URL");
                self.try_fallback_asset_url(core_ctx, descriptor).await
            }
            Err(e) => {
                warn!(
                    provider = %self.meta.name,
                    error = %e,
                    "Starlark scoring failed, trying fallback"
                );
                self.try_fallback_asset_url(core_ctx, descriptor).await
            }
        }
    }

    /// Try the fallback asset template when smart detect fails.
    async fn try_fallback_asset_url(
        &self,
        core_ctx: &ProviderContext,
        descriptor: &serde_json::Value,
    ) -> Result<Option<String>> {
        use tracing::debug;

        let fallback_asset = descriptor
            .get("fallback_asset")
            .and_then(|a| a.as_str())
            .filter(|s| !s.is_empty());

        let template = match fallback_asset {
            Some(t) => t,
            None => {
                debug!(
                    provider = %self.meta.name,
                    "No fallback asset template — returning None"
                );
                return Ok(None);
            }
        };

        let owner = descriptor
            .get("owner")
            .and_then(|o| o.as_str())
            .unwrap_or("");
        let repo = descriptor
            .get("repo")
            .and_then(|r| r.as_str())
            .unwrap_or("");
        let tag = descriptor.get("tag").and_then(|t| t.as_str()).unwrap_or("");
        let version = descriptor
            .get("version")
            .and_then(|v| v.as_str())
            .unwrap_or("");

        let fname = expand_asset_template(template, core_ctx, version);

        let url = format!(
            "https://github.com/{}/{}/releases/download/{}/{}",
            owner, repo, tag, fname
        );

        debug!(
            provider = %self.meta.name,
            template = %template,
            filename = %fname,
            "Smart detect fallback: using explicit asset template"
        );

        Ok(Some(url))
    }
}

/// Expand an asset filename template with platform-specific values.
///
/// Mirrors `expand_asset()` from `platform.star` for use in the Rust
/// fallback path (so we don't need another Starlark roundtrip).
///
/// Supported placeholders: `{version}`, `{vversion}`, `{triple}`, `{os}`,
/// `{arch}`, `{ext}`, `{exe}`.
fn expand_asset_template(template: &str, ctx: &ProviderContext, version: &str) -> String {
    let triple = ctx.platform.target.as_str();
    let ext = if ctx.platform.os == "windows" {
        "zip"
    } else {
        "tar.gz"
    };
    let exe = if ctx.platform.os == "windows" {
        ".exe"
    } else {
        ""
    };

    let go_os = match ctx.platform.os.as_str() {
        "windows" => "windows",
        "macos" => "darwin",
        "linux" => "linux",
        _ => "linux",
    };
    let go_arch = match ctx.platform.arch.as_str() {
        "x64" => "amd64",
        "arm64" => "arm64",
        "x86" => "386",
        _ => "amd64",
    };

    template
        .replace("{version}", version)
        .replace("{vversion}", &format!("v{}", version))
        .replace("{triple}", triple)
        .replace("{os}", go_os)
        .replace("{arch}", go_arch)
        .replace("{ext}", ext)
        .replace("{exe}", exe)
}
