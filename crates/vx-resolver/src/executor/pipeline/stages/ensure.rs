//! Ensure Stage - install missing runtimes
//!
//! The second stage of the execution pipeline. Takes an `ExecutionPlan` and ensures
//! all runtimes marked as `NeedsInstall` are installed. The plan is updated in-place
//! with resolved executable paths.
//!
//! This stage wraps the existing `InstallationManager` to maintain backward compatibility.

use async_trait::async_trait;
use tracing::{debug, info};

use crate::executor::installation::InstallationManager;
use crate::executor::pipeline::error::EnsureError;
use crate::executor::pipeline::plan::{ExecutionPlan, InstallStatus, VersionResolution};
use crate::executor::pipeline::stage::Stage;
use crate::executor::project_config::ProjectToolsConfig;
use crate::{Resolver, ResolverConfig};
use vx_runtime::{ProviderRegistry, RuntimeContext};

/// The Ensure stage: `ExecutionPlan` → `ExecutionPlan` (with installations completed)
///
/// Iterates over all runtimes in the plan and installs any that are missing.
/// After installation, the plan's `PlannedRuntime` entries are updated with
/// their executable paths and `InstallStatus::Installed`.
pub struct EnsureStage<'a> {
    /// Resolver (used by InstallationManager for dependency resolution)
    resolver: &'a Resolver,

    /// Resolver config
    config: &'a ResolverConfig,

    /// Provider registry for runtime installation
    registry: Option<&'a ProviderRegistry>,

    /// Runtime context for installation
    context: Option<&'a RuntimeContext>,

    /// Project configuration (for install_options injection)
    project_config: Option<&'a ProjectToolsConfig>,
}

impl<'a> EnsureStage<'a> {
    /// Create a new EnsureStage
    pub fn new(
        resolver: &'a Resolver,
        config: &'a ResolverConfig,
        registry: Option<&'a ProviderRegistry>,
        context: Option<&'a RuntimeContext>,
    ) -> Self {
        Self {
            resolver,
            config,
            registry,
            context,
            project_config: None,
        }
    }

    /// Set the project configuration for install options injection
    pub fn with_project_config(mut self, project_config: &'a ProjectToolsConfig) -> Self {
        self.project_config = Some(project_config);
        self
    }

    /// Create an InstallationManager (delegates to existing logic)
    fn installation_manager(&self) -> InstallationManager<'_> {
        let mut mgr =
            InstallationManager::new(self.config, self.resolver, self.registry, self.context);
        if let Some(project_config) = self.project_config {
            mgr = mgr.with_project_config(project_config);
        }
        mgr
    }

    async fn mark_incomplete_primary_for_install(&self, plan: &mut ExecutionPlan) -> bool {
        if plan.primary.status != InstallStatus::Installed {
            return false;
        }
        // A `SystemAvailable` primary is owned by something other than vx — currently
        // rustup, via `rust-toolchain.toml` / `RUSTUP_TOOLCHAIN`. Being absent from the
        // vx store is the expected state, not a damaged installation to repair. Flagging
        // it for install is exactly the bug this guards: it made vx install its own
        // toolchain and repoint rustup over the channel the project pinned.
        if matches!(
            plan.primary.version,
            VersionResolution::SystemAvailable { .. }
        ) {
            debug!(
                "[EnsureStage] {} is externally managed; skipping repair install",
                plan.primary.name
            );
            return false;
        }
        let (Some(registry), Some(context)) = (self.registry, self.context) else {
            return false;
        };
        let Some(runtime) = registry.get_runtime(&plan.primary.name) else {
            return false;
        };
        let version = match plan.primary.version_string() {
            Some("unknown") | None => "latest".to_string(),
            Some(version) => version.to_string(),
        };

        if matches!(runtime.is_installed(&version, context).await, Ok(false)) {
            debug!(
                "[EnsureStage] {}@{} is incomplete; repairing installation",
                plan.primary.name, version
            );
            plan.primary.status = InstallStatus::NeedsInstall;
            plan.primary.version = VersionResolution::NeedsInstall { version };
            plan.primary.executable = None;
            plan.primary.install_dir = None;
            return true;
        }

        false
    }
}

#[async_trait]
impl<'a> Stage<ExecutionPlan, ExecutionPlan> for EnsureStage<'a> {
    type Error = EnsureError;

    async fn execute(&self, mut plan: ExecutionPlan) -> Result<ExecutionPlan, EnsureError> {
        let repair_primary = self.mark_incomplete_primary_for_install(&mut plan).await;

        let is_bundled = plan.primary.status == InstallStatus::NeedsInstall
            && self
                .registry
                .and_then(|registry| registry.get_runtime(&plan.primary.name))
                .is_some_and(|runtime| !runtime.is_version_installable("latest"));

        // Check if auto-install is enabled
        if !plan.config.auto_install && plan.needs_install() {
            let missing: Vec<String> = plan
                .runtimes_needing_install()
                .iter()
                .map(|r| r.name.clone())
                .collect();
            // A bundled primary is prepared from its already-installed parent below.
            if !is_bundled || missing.len() > 1 {
                if matches!(
                    self.config.resolution_cache_mode,
                    vx_runtime::CacheMode::Offline
                ) {
                    return Err(EnsureError::NotInstalled {
                        runtime: missing.join(", "),
                        hint: "Offline cache miss. Install the required runtime while online."
                            .into(),
                    });
                }
                return Err(EnsureError::AutoInstallDisabled {
                    runtime: missing.join(", "),
                    version: "required".to_string(),
                });
            }
        }

        // Check for platform-unsupported runtimes first
        let unsupported = plan.unsupported_runtimes();
        if !unsupported.is_empty() {
            let reasons: Vec<String> = unsupported
                .iter()
                .filter_map(|r| {
                    if let InstallStatus::PlatformUnsupported { reason } = &r.status {
                        Some(format!("{}: {}", r.name, reason))
                    } else {
                        None
                    }
                })
                .collect();
            // Log as warning but don't fail — unsupported deps might be optional
            for reason in &reasons {
                tracing::warn!("Platform unsupported: {}", reason);
            }
        }

        if !plan.needs_install() {
            debug!("[EnsureStage] All runtimes already installed");
            return Ok(plan);
        }

        let install_mgr = self.installation_manager();

        // Install dependencies first (they're in topological order)
        for dep in &mut plan.dependencies {
            if dep.status == InstallStatus::NeedsInstall {
                debug!("[EnsureStage] Installing dependency: {}", dep.name);
                let version = dep.version_string().map(|s| s.to_string());

                let install_result = if let Some(ver) = &version {
                    install_mgr
                        .install_runtime_with_version(&dep.name, ver)
                        .await
                        .map_err(|e| EnsureError::DependencyInstallFailed {
                            runtime: plan.primary.name.clone(),
                            dep: dep.name.clone(),
                            reason: e.to_string(),
                        })?
                } else {
                    install_mgr.install_runtime(&dep.name).await.map_err(|e| {
                        EnsureError::DependencyInstallFailed {
                            runtime: plan.primary.name.clone(),
                            dep: dep.name.clone(),
                            reason: e.to_string(),
                        }
                    })?
                };

                if let Some(result) = install_result {
                    let exe = if result.executable_path.is_absolute() {
                        Some(result.executable_path)
                    } else {
                        None
                    };
                    dep.mark_installed_with_version(result.version.clone(), exe);
                    info!(
                        "[EnsureStage] Dependency {} installed (version: {})",
                        dep.name, result.version
                    );
                }
            }
        }

        // Install the primary runtime
        if plan.primary.status == InstallStatus::NeedsInstall {
            debug!("[EnsureStage] Installing primary: {}", plan.primary.name);

            // ── Unified bundled-runtime handling ──────────────────────────
            //
            // Bundled runtimes (e.g., npm/npx bundled with node, cargo/rustc
            // bundled with rust) are NOT independently installable.  Their
            // parent runtime should already have been installed as a
            // dependency above.
            //
            // We detect this ONCE here, skip every install method, and leave
            // executable = None so PrepareStage uses proxy execution (RFC 0028)
            // to locate the correct binary inside the parent's install dir.
            //
            // This replaces the scattered is_version_installable() checks
            // that previously lived inside ensure_version_installed(),
            // install_runtime(), and the post-install result handling.
            if is_bundled {
                let version = plan
                    .primary
                    .version_string()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "latest".to_string());
                debug!(
                    "[EnsureStage] {} is bundled — skipping install, proxy will resolve executable (version: {})",
                    plan.primary.name, version
                );

                // Ensure the parent runtime is installed when auto-install is
                // enabled. In offline / auto-install-disabled mode the parent
                // must already be present in plan.dependencies; calling
                // ensure_proxy_runtime_installed() here would resolve versions
                // online before checking the store. PrepareStage locates the
                // bundled executable from the installed parent.
                if plan.config.auto_install
                    && let Err(e) = install_mgr
                        .ensure_proxy_runtime_installed(&plan.primary.name, &version)
                        .await
                {
                    debug!(
                        "[EnsureStage] Failed to ensure parent for bundled {}: {}",
                        plan.primary.name, e
                    );
                    // Non-fatal: the parent might already be installed via deps
                }

                plan.primary.mark_installed_with_version(version, None);
                info!(
                    "[EnsureStage] Primary {} (bundled) ready for proxy execution",
                    plan.primary.name
                );
            } else {
                // ── Normal (non-bundled) runtime installation ─────────────
                let version = plan.primary.version_string().map(|s| s.to_string());

                let install_result = if repair_primary && version.as_deref() != Some("latest") {
                    install_mgr
                        .install_runtime_with_version(
                            &plan.primary.name,
                            version.as_deref().unwrap_or("latest"),
                        )
                        .await
                        .map_err(|e| EnsureError::InstallFailed {
                            runtime: plan.primary.name.clone(),
                            version: version.clone().unwrap_or_else(|| "latest".to_string()),
                            reason: e.to_string(),
                        })?
                } else if let Some(ver) = &version {
                    install_mgr
                        .ensure_version_installed(&plan.primary.name, ver)
                        .await
                        .map_err(|e| EnsureError::InstallFailed {
                            runtime: plan.primary.name.clone(),
                            version: ver.clone(),
                            reason: e.to_string(),
                        })?
                } else {
                    install_mgr
                        .install_runtime(&plan.primary.name)
                        .await
                        .map_err(|e| EnsureError::InstallFailed {
                            runtime: plan.primary.name.clone(),
                            version: "latest".to_string(),
                            reason: e.to_string(),
                        })?
                };

                if let Some(result) = install_result {
                    let exe = if result.executable_path.is_absolute() {
                        Some(result.executable_path)
                    } else {
                        None
                    };
                    plan.primary
                        .mark_installed_with_version(result.version.clone(), exe);
                    info!(
                        "[EnsureStage] Primary {} installed (version: {})",
                        plan.primary.name, result.version
                    );
                }
            }
        }

        // Install injected (--with) runtimes
        for injected in &mut plan.injected {
            if injected.status == InstallStatus::NeedsInstall {
                debug!("[EnsureStage] Installing --with dep: {}", injected.name);
                let version = injected.version_string().map(|s| s.to_string());

                let install_result = if let Some(ver) = &version {
                    install_mgr
                        .install_runtime_with_version(&injected.name, ver)
                        .await
                        .map_err(|e| EnsureError::InstallFailed {
                            runtime: injected.name.clone(),
                            version: ver.clone(),
                            reason: e.to_string(),
                        })?
                } else {
                    install_mgr
                        .install_runtime(&injected.name)
                        .await
                        .map_err(|e| EnsureError::InstallFailed {
                            runtime: injected.name.clone(),
                            version: "latest".to_string(),
                            reason: e.to_string(),
                        })?
                };

                if let Some(result) = install_result {
                    let exe = if result.executable_path.is_absolute() {
                        Some(result.executable_path)
                    } else {
                        None
                    };
                    injected.mark_installed_with_version(result.version.clone(), exe);
                    info!(
                        "[EnsureStage] --with dep {} installed (version: {})",
                        injected.name, result.version
                    );
                }
            }
        }

        debug!(
            "[EnsureStage] Complete. primary={:?}, needs_install={}",
            plan.primary.executable,
            plan.needs_install()
        );

        Ok(plan)
    }
}
