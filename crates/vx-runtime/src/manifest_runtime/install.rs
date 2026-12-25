//! Installation logic for manifest-driven runtimes.
//!
//! This module handles the `install()` method and all strategy dispatch:
//! - Starlark-driven install_layout (direct download with custom strip_prefix)
//! - Direct download URL (from `download_url_fn` or `InstallStrategy::DirectDownload`)
//! - System package managers (brew, choco, apt, etc.)
//! - Script-based installation
//! - ProvidedBy (executable from another runtime)

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tracing::{debug, info, warn};
use vx_system_pm::{PackageInstallSpec, PackageManagerRegistry};

use crate::runtime::install_impl::InstallLock;
use crate::{InstallResult, Runtime, RuntimeContext, platform::Platform};

use super::ManifestDrivenRuntime;
use super::integrity;
use super::rez_receipt_matches;
use super::types::InstallStrategy;

/// Marker written only after every install step succeeded (download, Rez
/// payload restore, receipt). Staging recovery promotes a directory only when
/// this marker is present, so a partially extracted tree is never mistaken
/// for a complete install.
const INSTALL_COMPLETE_MARKER: &str = ".vx-install-complete";

impl ManifestDrivenRuntime {
    /// Install the runtime using the best available strategy.
    ///
    /// Tries strategies in priority order:
    /// 1. pip package (`uv pip install <pkg>==<version>`)
    /// 2. Starlark-driven `install_layout` (URL + strip_prefix + exe paths)
    /// 3. Direct download URL (from `download_url_fn` or `DirectDownload` strategy)
    /// 4. System package managers (brew, choco, apt, etc.)
    /// 5. Script-based installation
    pub async fn install_impl(&self, version: &str, ctx: &RuntimeContext) -> Result<InstallResult> {
        let platform = Platform::current();
        let store_name = self.store_name();
        let base_path = ctx.paths.version_store_dir(store_name, version);
        // New layout: install directly to version dir (no platform subdirectory).
        // Old layout used base_path.join(platform.as_str()).
        let install_path = base_path;

        // pip package: install via uv pip install <package>==<version>
        if let Some(ref pkg) = self.pip_package {
            return crate::package_runtime::install_pip_package_for_manifest(
                pkg, &self.name, version, ctx,
            )
            .await;
        }

        // Protect the physical store shared by primary and bundled runtimes.
        // Keep the guard through cache checks, cleanup and archive processing.
        let _install_lock = InstallLock::acquire(&install_path).await?;

        // Try Starlark-driven install_layout first (provides URL + strip_prefix + exe paths)
        let layout_hint = self.resolve_layout_hint(version, &platform).await?;
        if let Some(ref layout) = layout_hint {
            let url = layout
                .get("url")
                .and_then(|u| u.as_str())
                .map(|s| s.to_string());

            if let Some(url) = url {
                info!(
                    "Installing {} via Starlark install_layout from {}",
                    self.name, url
                );

                if ctx.fs.exists(&install_path)
                    && self.layout_executable_exists(&install_path, layout, ctx)
                {
                    let exe_path = self.resolve_exe_path_from_layout(&install_path, layout);
                    return Ok(InstallResult::already_installed(
                        install_path,
                        exe_path,
                        version.to_string(),
                    ));
                }
                if ctx.fs.exists(&install_path) {
                    ctx.fs.remove_dir_all(&install_path)?;
                }

                let source = self
                    .download_layout_sources(
                        &url,
                        &install_path,
                        Some(layout),
                        &HashMap::new(),
                        ctx,
                    )
                    .await?;
                self.write_artifact_receipt(&install_path, Some(layout), &source, ctx)?;

                let exe_path = self.resolve_exe_path_from_layout(&install_path, layout);
                return Ok(InstallResult::success(
                    install_path,
                    exe_path,
                    version.to_string(),
                ));
            }
        }

        // Try direct download URL
        if let Some(descriptor) = self.download_descriptor(version, &platform).await? {
            return self
                .install_via_direct_download(
                    version,
                    &descriptor,
                    &install_path,
                    layout_hint.as_ref(),
                    ctx,
                )
                .await;
        }

        // No direct download — try system package managers and scripts
        self.install_via_system_strategies(version, &platform, &install_path, ctx)
            .await
    }

    /// Install via a direct download URL, using install_layout hints for strip_prefix.
    async fn install_via_direct_download(
        &self,
        version: &str,
        descriptor: &super::DownloadDescriptor,
        install_path: &std::path::Path,
        layout_hint: Option<&serde_json::Value>,
        ctx: &RuntimeContext,
    ) -> Result<InstallResult> {
        info!(
            "Installing {} via direct download from {}",
            self.name, descriptor.url
        );

        // A published Rez bundle and a portable build can share one store
        // directory. Build the complete install in a staging directory and
        // commit it with a single rename: if the portable download or a Rez
        // payload copy fails, the original directory (including its Rez
        // packages) is untouched and a retry starts from a clean state. No
        // partial install or portable receipt is ever published at the real
        // install path.
        // Keep the staging directory out of the version store itself:
        // `is_installed("latest")` enumerates that directory and would mistake
        // a complete staging tree for an installed version during a concurrent
        // install. A sibling of the store stays on the same filesystem so the
        // final rename remains atomic.
        let staging_root = install_path
            .parent()
            .and_then(|runtime_store| runtime_store.parent())
            .unwrap_or(install_path)
            .join(format!(
                ".vx-install-stage-{}-{}",
                self.store_name(),
                version
            ));

        // Recover a fully staged install if a previous run crashed after
        // removing the old directory but before committing the staging one;
        // otherwise discard a stale, incomplete staging directory.
        // Only the completion marker, written after every install step, may
        // authorize recovery. Finding just an executable (or even a receipt)
        // is not enough: an interrupted extraction can leave those behind
        // while later files are still missing, and promoting it would skip a
        // fresh install.
        let staged_is_complete = ctx.fs.is_dir(&staging_root)
            && ctx.fs.is_file(&staging_root.join(INSTALL_COMPLETE_MARKER));
        if staged_is_complete {
            // The staged tree is the authoritative complete install: it was
            // built from the original directory before any removal plus the
            // freshly downloaded portable payload. Always prefer it over a
            // leftover install directory, which may be partial (e.g. a prior
            // removal failed after deleting some Rez packages). If removing
            // the leftover fails, keep the staged tree intact for a retry.
            if ctx.fs.exists(install_path) {
                ctx.fs
                    .remove_dir_all(install_path)
                    .with_context(|| {
                        format!(
                            "Failed to remove partial install at {}; complete staged install preserved at {} for retry",
                            install_path.display(),
                            staging_root.display()
                        )
                    })?;
            }
            std::fs::rename(&staging_root, install_path)?;
        } else if ctx.fs.exists(&staging_root) {
            ctx.fs.remove_dir_all(&staging_root)?;
        }

        if ctx.fs.exists(install_path)
            && layout_hint
                .is_none_or(|layout| self.layout_executable_exists(install_path, layout, ctx))
            && rez_receipt_matches(
                install_path,
                descriptor.checksum_url.as_deref(),
                descriptor.index_url.as_deref(),
                ctx,
            )
        {
            let exe_path = if let Ok(Some(resolved)) =
                self.get_executable_path_for_version(version, ctx).await
            {
                resolved
            } else if let Some(layout) = layout_hint {
                self.resolve_exe_path_from_layout(install_path, layout)
            } else {
                install_path.join(vx_paths::with_executable_extension(&self.executable))
            };
            return Ok(InstallResult::already_installed(
                install_path.to_path_buf(),
                exe_path,
                version.to_string(),
            ));
        }

        // Only preserve existing Rez payloads during non-Rez portable
        // reinstalls in a shared store directory. Reinstalling a Rez asset
        // itself must replace the directory with the freshly verified archive
        // instead of copying stale or tampered packages back over it and
        // stamping them with a new valid receipt.
        let is_rez_asset = descriptor.checksum_url.is_some() || descriptor.index_url.is_some();
        let rez_paths = if is_rez_asset {
            Vec::new()
        } else {
            // A directory read failure must abort the reinstall. Treating it as
            // "no Rez package" would let a later deletion discard the only copy
            // of an existing Rez repository.
            rez_payload_paths(install_path, ctx)?
        };

        let mut extra_metadata = HashMap::new();
        let layout_sha256 = layout_hint
            .and_then(|layout| layout.get("sha256"))
            .map(|value| {
                value
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("sha256 must be a string"))
            })
            .transpose()?;
        let rez_integrity = if descriptor.checksum_url.is_some() || descriptor.index_url.is_some() {
            let checksum_digest = if let Some(checksum_url) = &descriptor.checksum_url {
                let checksum_text = ctx.http.get(checksum_url).await.with_context(|| {
                    format!("failed to fetch checksum metadata from {checksum_url}")
                })?;
                Some(integrity::parse_checksum_text(
                    &checksum_text,
                    &descriptor.url,
                )?)
            } else {
                None
            };
            let index_digest = if let Some(index_url) = &descriptor.index_url {
                let index_value =
                    ctx.http.get_json_value(index_url).await.with_context(|| {
                        format!("failed to fetch artifact index from {index_url}")
                    })?;
                Some(integrity::find_index_digest(&index_value, &descriptor.url)?)
            } else {
                None
            };
            let resolved_digest = integrity::merge_expected_sha256(
                layout_sha256,
                checksum_digest.as_deref(),
                index_digest.as_deref(),
                &descriptor.url,
            )?
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Rez integrity metadata did not resolve a SHA-256 digest for {}",
                    descriptor.url
                )
            })?;
            extra_metadata.insert("sha256".to_string(), resolved_digest.clone());
            Some((
                resolved_digest,
                descriptor.checksum_url.as_deref(),
                descriptor.index_url.as_deref(),
            ))
        } else {
            None
        };
        ctx.fs.create_dir_all(&staging_root)?;
        let download_result = self
            .download_layout_sources(
                &descriptor.url,
                &staging_root,
                layout_hint,
                &extra_metadata,
                ctx,
            )
            .await;
        let source = match download_result {
            Ok(source) => source,
            Err(error) => {
                cleanup_failed_staging(&staging_root, ctx);
                return Err(error);
            }
        };

        // For Rez bundle assets with an active rez_bundle() contract, verify
        // that the target platform/arch/ABI solves and resolves the program
        // inside staging_root before committing to the store.
        #[cfg(feature = "rez-bundles")]
        if is_rez_asset && let Some(ref rez_bundle_fn) = self.rez_bundle_fn {
            let validate_rez = async {
                let Some(request) = rez_bundle_fn(version.to_string()).await? else {
                    return Ok::<(), anyhow::Error>(());
                };
                if request.bundle_schema_version != 1 {
                    anyhow::bail!(
                        "unsupported Rez bundle schema version: {}",
                        request.bundle_schema_version
                    );
                }
                let staging_repo = if request.repository.is_absolute() {
                    if request.repository == install_path {
                        staging_root.clone()
                    } else if let Ok(rel) = request.repository.strip_prefix(install_path) {
                        staging_root.join(rel)
                    } else {
                        staging_root.clone()
                    }
                } else {
                    staging_root.join(&request.repository)
                };
                if let Some(ref required) = request.required_package_path
                    && !staging_repo.join(required).is_file()
                {
                    anyhow::bail!(
                        "Rez bundle archive is missing required package definition {}",
                        required.display()
                    );
                }
                let resolve_request = vx_rez_adapter::ResolveRequest::new(
                    request.requirements.iter().map(String::as_str),
                )
                .package_paths([staging_repo])
                .target(&request.platform, &request.architecture);
                let resolved = vx_rez_adapter::RezAdapter::new()
                    .resolve_env_async(&resolve_request)
                    .await
                    .map_err(|error| anyhow::anyhow!("Rez bundle activation failed: {error}"))?;
                let resolved_env: HashMap<String, String> =
                    resolved.environment.into_iter().collect();
                if super::resolve_on_environment_path(&request.program, &resolved_env).is_none() {
                    anyhow::bail!(
                        "Rez bundle program was not found for target {}/{}: {}",
                        request.platform,
                        request.architecture,
                        request.program.display()
                    );
                }
                Ok(())
            }
            .await;
            if let Err(error) = validate_rez {
                cleanup_failed_staging(&staging_root, ctx);
                return Err(error);
            }
        }

        // Carry Rez payloads into the staged install before publishing the
        // portable receipt, so a partial copy never leaves a valid completion
        // marker behind.
        let staged = (|| -> Result<()> {
            for relative in &rez_paths {
                let from = install_path.join(relative);
                let to = staging_root.join(relative);
                copy_tree(&from, &to, ctx).with_context(|| {
                    format!(
                        "Failed to preserve existing Rez payloads; aborting reinstall of {}",
                        from.display()
                    )
                })?;
            }
            self.write_artifact_receipt(&staging_root, layout_hint, &source, ctx)?;
            if let Some((ref digest, checksum_url, index_url)) = rez_integrity {
                write_rez_artifact_receipt(
                    &staging_root,
                    digest,
                    &source,
                    checksum_url,
                    index_url,
                    ctx,
                )?;
            }
            // The marker is written last, after every step succeeded. Only a
            // tree with this marker is eligible for staging recovery.
            ctx.fs
                .write(&staging_root.join(INSTALL_COMPLETE_MARKER), "1")
        })();
        if let Err(error) = staged {
            cleanup_failed_staging(&staging_root, ctx);
            return Err(error);
        }

        // Commit only the fully built install. If removing the old directory
        // fails partway through, keep the complete staged tree (with its
        // marker) so a retry can promote it instead of rebuilding from a
        // partially deleted original and permanently losing Rez packages.
        if ctx.fs.exists(install_path)
            && let Err(error) = ctx.fs.remove_dir_all(install_path)
        {
            warn!(
                %error,
                "Failed to remove old install directory; keeping the complete staged install for retry"
            );
            return Err(error).with_context(|| {
                format!(
                    "Failed to remove old install directory at {}; staged install preserved at {} for retry",
                    install_path.display(),
                    staging_root.display()
                )
            });
        }
        std::fs::rename(&staging_root, install_path).with_context(|| {
            format!(
                "Failed to commit staged installation at {}",
                install_path.display()
            )
        })?;

        let exe_path =
            if let Ok(Some(resolved)) = self.get_executable_path_for_version(version, ctx).await {
                resolved
            } else if let Some(layout) = layout_hint {
                self.resolve_exe_path_from_layout(install_path, layout)
            } else {
                install_path.join(vx_paths::with_executable_extension(&self.executable))
            };
        Ok(InstallResult::success(
            install_path.to_path_buf(),
            exe_path,
            version.to_string(),
        ))
    }

    /// Resolve the install_layout hint (strip_prefix, executable_paths) for a version.
    ///
    /// Calls `install_layout_fn` once. Returns `None` if
    /// no layout function is set or the function returns `None`.
    async fn resolve_layout_hint(
        &self,
        version: &str,
        platform: &Platform,
    ) -> Result<Option<serde_json::Value>> {
        let Some(layout_fn) = self.install_layout_fn.as_ref() else {
            return Ok(None);
        };
        // A malformed integrity contract must never degrade to an unchecked download.
        layout_fn(version.to_string(), platform.clone()).await
    }

    /// Download and extract a layout into `install_path`, returning the source
    /// that succeeded. The artifact receipt is intentionally not written here:
    /// callers publish it only after every install step (including Rez payload
    /// restoration) has completed, so a partial install never looks complete.
    async fn download_layout_sources(
        &self,
        origin: &str,
        install_path: &std::path::Path,
        layout: Option<&serde_json::Value>,
        extra_metadata: &HashMap<String, String>,
        ctx: &RuntimeContext,
    ) -> Result<String> {
        let mut metadata = build_layout_meta(layout)?;
        if let Some(merged_sha256) = integrity::merge_expected_sha256(
            metadata.get("sha256").map(String::as_str),
            extra_metadata.get("sha256").map(String::as_str),
            None,
            origin,
        )? {
            metadata.insert("sha256".to_string(), merged_sha256);
        }
        for (key, value) in extra_metadata {
            if key != "sha256" {
                metadata.insert(key.clone(), value.clone());
            }
        }
        let mut sources = Vec::new();
        if let Some(mirrors) = layout.and_then(|value| value.get("mirror_urls")) {
            let mirrors = mirrors
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("mirror_urls must be a list"))?;
            if !mirrors.is_empty() && !metadata.contains_key("sha256") {
                anyhow::bail!("Artifact mirrors require a fixed SHA256 digest");
            }
            for mirror in mirrors {
                let mirror = mirror
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("mirror_urls must contain strings"))?;
                if !sources.iter().any(|source| source == mirror) {
                    sources.push(mirror.to_string());
                }
            }
        }
        if !sources.iter().any(|source| source == origin) {
            sources.push(origin.to_string());
        }
        let mut last_error = None;
        for source in sources {
            let result = ctx
                .installer
                .download_with_layout(&source, install_path, &metadata)
                .await
                .and_then(|()| {
                    if metadata.contains_key("sha256")
                        && let Some(layout) = layout
                        && !self.layout_files_exist(install_path, layout, ctx)
                    {
                        anyhow::bail!(
                            "Verified artifact is missing its executable or required build files"
                        );
                    }
                    Ok(())
                });
            match result {
                Ok(()) => return Ok(source),
                Err(error) => {
                    warn!(%source, %error, "Artifact source failed; retaining the fixed digest for fallback");
                    if ctx.fs.exists(install_path) {
                        ctx.fs.remove_dir_all(install_path)?;
                    }
                    last_error = Some(error);
                }
            }
        }
        Err(last_error.expect("the origin always supplies one source"))
    }

    /// Publish the portable artifact receipt only after the full install is in
    /// place. A digest-bound layout needs this receipt to validate later starts.
    fn write_artifact_receipt(
        &self,
        install_path: &Path,
        layout: Option<&serde_json::Value>,
        source: &str,
        ctx: &crate::RuntimeContext,
    ) -> Result<()> {
        let Some(digest) = layout.and_then(|layout| layout.get("sha256")) else {
            return Ok(());
        };
        let Some(digest) = digest.as_str() else {
            anyhow::bail!("sha256 must be a string");
        };
        ctx.fs.write(
            &install_path.join(integrity::ARTIFACT_RECEIPT_FILE),
            &serde_json::json!({
                "schema_version": 1,
                "sha256": digest,
                "source": source,
            })
            .to_string(),
        )
    }

    /// Install via system package managers and script strategies.
    async fn install_via_system_strategies(
        &self,
        _version: &str,
        platform: &Platform,
        _install_path: &std::path::Path,
        _ctx: &RuntimeContext,
    ) -> Result<InstallResult> {
        info!(
            "No direct download for {} on {:?}, trying system package managers",
            self.name, platform.os
        );

        let mut strategies: Vec<_> = self
            .install_strategies
            .iter()
            .filter(|s| s.matches_platform(platform))
            .collect();
        strategies.sort_by_key(|s| std::cmp::Reverse(s.priority()));

        let registry = PackageManagerRegistry::new();
        let available_managers = registry.get_available().await;

        for strategy in strategies {
            match strategy {
                InstallStrategy::PackageManager {
                    manager,
                    package,
                    params,
                    install_args,
                    ..
                } => {
                    let pm = available_managers
                        .iter()
                        .find(|pm| pm.name().eq_ignore_ascii_case(manager));

                    if let Some(pm) = pm {
                        debug!(
                            "Trying to install {} via {} (package: {})",
                            self.name, manager, package
                        );

                        let mut spec = PackageInstallSpec::new(package.clone());
                        spec.params = params.clone();
                        spec.install_args = install_args.clone();

                        match pm.install_package(&spec).await {
                            Ok(_) => {
                                info!("Successfully installed {} via {}", self.name, manager);
                                // For tools like MSVC cl.exe that are not on PATH,
                                // search system_paths glob patterns first, then fall back to which.
                                let exe_path = if !self.system_paths.is_empty() {
                                    super::find_first_glob_match(&self.system_paths)
                                        .or_else(|| which::which(&self.executable).ok())
                                } else {
                                    which::which(&self.executable).ok()
                                };
                                return Ok(InstallResult::system_installed(
                                    format!("system ({})", manager),
                                    exe_path,
                                ));
                            }
                            Err(e) => {
                                warn!("Failed to install {} via {}: {}", self.name, manager, e);
                                continue;
                            }
                        }
                    } else {
                        debug!("Package manager {} not available, skipping", manager);
                    }
                }
                InstallStrategy::Script {
                    url,
                    script_type,
                    args,
                    ..
                } => {
                    debug!("Script installation not yet implemented for {}", self.name);
                    // TODO: Implement script-based installation
                    let _ = (url, script_type, args);
                }
                InstallStrategy::ProvidedBy {
                    provider,
                    relative_path,
                    ..
                } => {
                    if which::which(provider).is_ok() {
                        debug!("{} is provided by {}", self.name, provider);
                        let exe_path = PathBuf::from(relative_path);
                        return Ok(InstallResult::system_installed(
                            format!("provided by {}", provider),
                            Some(exe_path),
                        ));
                    }
                }
                InstallStrategy::DirectDownload { .. } => {
                    // Already tried above
                }
            }
        }

        // All strategies failed
        let tried_managers: Vec<_> = self
            .install_strategies
            .iter()
            .filter_map(|s| match s {
                InstallStrategy::PackageManager { manager, .. } => Some(manager.as_str()),
                _ => None,
            })
            .collect();

        if tried_managers.is_empty() {
            Err(anyhow::anyhow!(
                "No installation strategy available for {} on this platform",
                self.name
            ))
        } else {
            Err(anyhow::anyhow!(
                "Failed to install {}. Tried package managers: {}.\n\
                 Please ensure a package manager is installed (brew, choco, scoop, apt, etc.) \
                 and try again.",
                self.name,
                tried_managers.join(", ")
            ))
        }
    }
}

/// Build layout metadata HashMap from an optional Starlark layout descriptor.
fn build_layout_meta(layout: Option<&serde_json::Value>) -> Result<HashMap<String, String>> {
    let mut meta = HashMap::new();
    let Some(layout) = layout else {
        return Ok(meta);
    };

    if let Some(prefix) = layout.get("strip_prefix").and_then(|s| s.as_str()) {
        debug!("Using strip_prefix: {}", prefix);
        meta.insert("strip_prefix".to_string(), prefix.to_string());
    }
    if let Some(source) = layout.get("source_name").and_then(|s| s.as_str()) {
        meta.insert("source_name".to_string(), source.to_string());
    }
    if let Some(target) = layout.get("target_name").and_then(|s| s.as_str()) {
        meta.insert("target_name".to_string(), target.to_string());
    }
    if let Some(dir) = layout.get("target_dir").and_then(|s| s.as_str()) {
        meta.insert("target_dir".to_string(), dir.to_string());
    }
    if let Some(digest) = layout.get("sha256") {
        let digest = digest
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("sha256 must be a string"))?;
        if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            anyhow::bail!("Invalid artifact SHA256: expected exactly 64 hexadecimal characters");
        }
        meta.insert("sha256".to_string(), digest.to_string());
    }
    Ok(meta)
}

fn write_rez_artifact_receipt(
    install_path: &Path,
    digest: &str,
    source: &str,
    checksum_url: Option<&str>,
    index_url: Option<&str>,
    ctx: &crate::RuntimeContext,
) -> Result<()> {
    ctx.fs.write(
        &install_path.join(integrity::REZ_ARTIFACT_RECEIPT_FILE),
        &serde_json::json!({
            "schema_version": 1,
            "sha256": digest,
            "source": source,
            "checksum_url": checksum_url,
            "index_url": index_url,
        })
        .to_string(),
    )
}

/// Detect Rez-only paths in an existing install that must be carried into a
/// portable reinstall. Any directory read failure is returned as an error: an
/// unreadable directory must never be mistaken for "no Rez package", because
/// the subsequent delete would then discard the only copy of the bundle.
fn rez_payload_paths(install_path: &Path, ctx: &crate::RuntimeContext) -> Result<Vec<String>> {
    if !ctx.fs.is_dir(install_path) {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    // Rez package roots are either `platform/<name>/package.py` or
    // `<name>/<version>/package.py`. Both live one or two levels below the
    // install root; portable archives never ship a `package.py` at those
    // depths.
    let top_level = ctx.fs.read_dir(install_path)?;
    for top_dir in top_level {
        let Some(name) = top_dir.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !ctx.fs.is_dir(&top_dir) {
            continue;
        }
        let has_direct_package = ctx.fs.is_file(&top_dir.join("package.py"));
        let has_versioned_package = ctx
            .fs
            .read_dir(&top_dir)?
            .iter()
            .any(|entry| ctx.fs.is_file(&entry.join("package.py")));
        if has_direct_package || has_versioned_package {
            paths.push(name.to_string());
        }
    }
    let rez_receipt = install_path.join(integrity::REZ_ARTIFACT_RECEIPT_FILE);
    if ctx.fs.is_file(&rez_receipt) {
        paths.push(integrity::REZ_ARTIFACT_RECEIPT_FILE.to_string());
    }
    Ok(paths)
}

fn cleanup_failed_staging(staging_root: &Path, ctx: &crate::RuntimeContext) {
    let _ = ctx.fs.remove_dir_all(staging_root);
    if let Some(runtime_store) = staging_root.parent() {
        let _ = std::fs::remove_dir(runtime_store);
        if let Some(store_root) = runtime_store.parent() {
            let _ = std::fs::remove_dir(store_root);
        }
    }
}

fn copy_tree(source: &Path, target: &Path, ctx: &crate::RuntimeContext) -> Result<()> {
    if ctx.fs.is_dir(source) {
        ctx.fs.create_dir_all(target)?;
        for entry in ctx.fs.read_dir(source)? {
            let file_name = entry
                .file_name()
                .ok_or_else(|| anyhow::anyhow!("invalid Rez payload entry: {}", entry.display()))?;
            copy_tree(&entry, &target.join(file_name), ctx)?;
        }
    } else {
        if let Some(parent) = target.parent() {
            ctx.fs.create_dir_all(parent)?;
        }
        ctx.fs.copy(source, target)?;
    }
    Ok(())
}
