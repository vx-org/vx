//! Store path query functions for Starlark providers.
//!
//! Implements the RFC-0037 path query interface: store_root(),
//! get_execute_path(), and post_install().

use crate::engine::StarlarkEngine;
use crate::error::{Error, Result};
use tracing::debug;

use super::StarlarkProvider;
use super::types::PostExtractAction;

impl StarlarkProvider {
    /// Call `store_root(ctx)` from provider.star
    ///
    /// Returns the raw template string (e.g. `"{vx_home}/store/7zip"`),
    /// or `None` if the function is not defined.
    pub async fn call_store_root(&self) -> Result<Option<String>> {
        if let Some(ref source) = self.rez_source {
            return Ok(Some(format!(
                "{}/store/{}",
                self.vx_home.to_string_lossy().trim_end_matches(['/', '\\']),
                source.store_name
            )));
        }
        let ctx = self.base_context();

        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "store_root",
            &ctx,
            &[],
        );

        match result {
            Ok(json) => {
                if json.is_null() {
                    Ok(None)
                } else if let Some(s) = json.as_str() {
                    Ok(Some(s.to_string()))
                } else {
                    Ok(None)
                }
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "store_root() not found in provider script, using convention");
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Call `get_execute_path(ctx, version)` from provider.star
    ///
    /// Returns the raw template string (e.g. `"{install_dir}/7z.exe"`),
    /// or `None` if the function returns `None` or is not defined.
    pub async fn call_get_execute_path(&self, version: &str) -> Result<Option<String>> {
        self.call_get_execute_path_for_runtime(version, None).await
    }

    /// Call `get_execute_path(ctx, version)` and return the path relative to the
    /// version install directory.
    ///
    /// Providers build their answer from `ctx.install_dir`, which is derived from
    /// the process-wide vx home. Callers that operate on a different store (tests,
    /// or a relocated `VX_HOME`) must re-anchor the result on the install directory
    /// they are actually using, so this returns `cargo/bin/rustup` instead of
    /// `/home/u/.vx/store/rust/1.93.1/cargo/bin/rustup`.
    ///
    /// When the declared path is not under the install directory it is returned
    /// unchanged (still absolute), so the caller can use it when it exists.
    pub async fn call_get_execute_path_relative(
        &self,
        version: &str,
        runtime_name: Option<&str>,
    ) -> Result<Option<std::path::PathBuf>> {
        let Some(declared) = self
            .call_get_execute_path_for_runtime(version, runtime_name)
            .await?
        else {
            return Ok(None);
        };

        let declared = std::path::PathBuf::from(declared);
        let store_name = self
            .rez_source
            .as_ref()
            .map(|s| s.store_name.as_str())
            .unwrap_or(&self.meta.name);
        let install_dir =
            crate::context::PathManager::new(store_name, self.vx_home.clone()).install_dir(version);

        Ok(Some(match declared.strip_prefix(&install_dir) {
            Ok(relative) => relative.to_path_buf(),
            Err(_) => declared,
        }))
    }

    /// Call `get_execute_path(ctx, version)` for a specific runtime.
    ///
    /// Multi-runtime providers dispatch on `ctx.runtime_name`; pass the runtime
    /// name so the script resolves the right executable.
    pub async fn call_get_execute_path_for_runtime(
        &self,
        version: &str,
        runtime_name: Option<&str>,
    ) -> Result<Option<String>> {
        self.evaluate_execute_path(version, runtime_name)
    }

    pub(crate) fn evaluate_execute_path(
        &self,
        version: &str,
        runtime_name: Option<&str>,
    ) -> Result<Option<String>> {
        if self.rez_source.is_some() {
            // Custom Rez bundles resolve executables through package activation rather
            // than the portable provider's get_execute_path() layout.
            return Ok(None);
        }
        let mut ctx = self.base_context().with_version(version);
        if let Some(runtime_name) = runtime_name {
            ctx = ctx.with_runtime_name(runtime_name);
        }

        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "get_execute_path",
            &ctx,
            &[serde_json::Value::String(version.to_string())],
        );

        match result {
            Ok(json) => {
                if json.is_null() {
                    Ok(None)
                } else if let Some(s) = json.as_str() {
                    Ok(Some(s.to_string()))
                } else {
                    Ok(None)
                }
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "get_execute_path() not found in provider script, using convention");
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    /// Call `deps(ctx, version)` from provider.star
    ///
    /// Returns a list of runtime dependency names (e.g. `["git"]`),
    /// or an empty list if the function is not defined or returns nothing.
    ///
    /// Each entry in the returned list from Starlark is a dict:
    /// ```python
    /// {"runtime": "git", "version": "*", "optional": False, "reason": "..."}
    /// ```
    /// This method returns only the `runtime` field of each entry.
    pub async fn call_deps(&self, version: &str) -> Result<Vec<String>> {
        let ctx = self.base_context().with_version(version);

        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "deps",
            &ctx,
            &[serde_json::Value::String(version.to_string())],
        );

        match result {
            Ok(json) => {
                if json.is_null() {
                    return Ok(vec![]);
                }
                // Expected: list of dicts with "runtime" key
                if let Some(arr) = json.as_array() {
                    let deps = arr
                        .iter()
                        .filter_map(|item| {
                            item.get("runtime")
                                .and_then(|r| r.as_str())
                                .map(|s| s.to_string())
                        })
                        .collect();
                    return Ok(deps);
                }
                Ok(vec![])
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "deps() not found in provider script");
                Ok(vec![])
            }
            Err(e) => Err(e),
        }
    }

    /// Call `post_install(ctx, version, install_dir)` from provider.star
    ///
    /// Returns a list of [`PostExtractAction`]s to execute after installation,
    /// or an empty list if the function returns `None` / is not defined.
    pub async fn call_post_install(
        &self,
        version: &str,
        install_dir: &std::path::Path,
    ) -> Result<Vec<PostExtractAction>> {
        let ctx = self.base_context().with_version(version);

        let engine = StarlarkEngine::new();
        let result = engine.call_function(
            &self.script_path,
            &self.script_content,
            "post_install",
            &ctx,
            &[
                serde_json::Value::String(version.to_string()),
                serde_json::Value::String(install_dir.to_string_lossy().to_string()),
            ],
        );

        match result {
            Ok(json) => {
                let actions = self.parse_hook_actions(&json, "post_install")?;
                Ok(actions
                    .into_iter()
                    .filter_map(|a| self.json_to_post_extract_action(&a))
                    .collect())
            }
            Err(Error::FunctionNotFound { .. }) => {
                debug!(provider = %self.meta.name, "post_install() not found in provider script");
                Ok(vec![])
            }
            Err(e) => Err(e),
        }
    }
}
