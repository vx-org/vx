//! Builder functions that construct `Provider` and `Runtime` instances from
//! embedded `provider.star` content.
//!
//! - [`create_provider`] — build a single `Arc<dyn Provider>` from a star file.
//! - [`build_runtimes`]  — build a `Vec<Arc<dyn Runtime>>` from a star file.

use std::path::Path;
use std::sync::Arc;

use vx_star_metadata::StarMetadata;

use super::bridge::{
    make_deps_fn_owned, make_download_descriptor_fn_owned, make_download_descriptor_fn_with_source,
    make_download_url_fn_owned, make_download_url_fn_with_source, make_execute_path_fn_owned,
    make_execute_path_fn_with_source, make_fetch_versions_fn_owned,
    make_fetch_versions_fn_with_source, make_install_layout_fn_owned,
    make_install_layout_fn_with_source, make_offline_rez_descriptor_fn_owned,
    make_offline_rez_descriptor_fn_with_source, make_post_extract_fn_owned,
    make_rez_bundle_fn_with_source, make_version_info_fn_with_source,
};

use crate::context::ProviderContext;
use crate::engine::StarlarkEngine;

/// Create an `Arc<dyn Provider>` from embedded `provider.star` content.
///
/// This is the canonical way to register a star-only provider into the
/// `ProviderRegistry` without any hand-written Rust `Provider` impl.
///
/// # Example
///
/// ```rust,ignore
/// use vx_starlark::create_provider;
///
/// registry.register(create_provider("cmake", vx_provider_cmake::PROVIDER_STAR));
/// ```
pub fn create_provider(
    provider_name: impl Into<String>,
    content: impl Into<String>,
) -> Arc<dyn vx_runtime::Provider> {
    create_provider_with_rez_source(provider_name, content, None)
}

/// Create an `Arc<dyn Provider>` from embedded `provider.star` content with an
/// optional explicit Rez bundle artifact source override.
pub fn create_provider_with_rez_source(
    provider_name: impl Into<String>,
    content: impl Into<String>,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> Arc<dyn vx_runtime::Provider> {
    struct StarOnlyProvider {
        name: String,
        description: String,
        runtimes: Vec<Arc<dyn vx_runtime::Runtime>>,
    }

    impl vx_runtime::Provider for StarOnlyProvider {
        fn name(&self) -> &str {
            &self.name
        }

        fn description(&self) -> &str {
            &self.description
        }

        fn runtimes(&self) -> Vec<Arc<dyn vx_runtime::Runtime>> {
            self.runtimes.clone()
        }
    }

    let provider_name = provider_name.into();
    let content = content.into();
    let meta = StarMetadata::parse(&content);
    let description = meta
        .description
        .clone()
        .unwrap_or_else(|| format!("{} provider", provider_name));

    let runtimes =
        build_runtimes_with_rez_source(provider_name.clone(), content, None::<String>, rez_source);

    Arc::new(StarOnlyProvider {
        name: provider_name,
        description,
        runtimes,
    })
}

/// Create a fail-closed provider when an explicit Rez source configuration is invalid
/// (for example, embedded credentials in a URL). Unrelated CLI commands keep working,
/// while any resolution, installation, lock, or execution of this provider fails clearly.
pub fn create_invalid_source_provider(
    provider_name: impl Into<String>,
    content: impl Into<String>,
    error_message: impl Into<String>,
) -> Arc<dyn vx_runtime::Provider> {
    use vx_runtime::{ManifestDrivenRuntime, ProviderSource};

    struct InvalidSourceProvider {
        name: String,
        description: String,
        runtimes: Vec<Arc<dyn vx_runtime::Runtime>>,
    }

    impl vx_runtime::Provider for InvalidSourceProvider {
        fn name(&self) -> &str {
            &self.name
        }

        fn description(&self) -> &str {
            &self.description
        }

        fn runtimes(&self) -> Vec<Arc<dyn vx_runtime::Runtime>> {
            self.runtimes.clone()
        }
    }

    let provider_name = provider_name.into();
    let content = content.into();
    let err: Arc<str> = Arc::from(error_message.into());
    let meta = StarMetadata::parse(&content);
    let description = meta
        .description
        .clone()
        .unwrap_or_else(|| format!("{} provider", provider_name));
    let invalid_store = format!("{provider_name}-rez-invalid");

    let wire_fail_closed =
        |mut rt: ManifestDrivenRuntime, err: Arc<str>| -> ManifestDrivenRuntime {
            let e1 = Arc::clone(&err);
            let e2 = Arc::clone(&err);
            let e3 = Arc::clone(&err);
            let e4 = Arc::clone(&err);
            let e5 = Arc::clone(&err);
            let e6 = Arc::clone(&err);
            rt = rt
                .with_store_name(invalid_store.clone())
                .with_fetch_versions(move || {
                    let msg = e1.to_string();
                    Box::pin(async move { Err(anyhow::anyhow!("{msg}")) })
                })
                .with_download_url(move |_, _| {
                    let msg = e2.to_string();
                    Box::pin(async move { Err(anyhow::anyhow!("{msg}")) })
                })
                .with_download_descriptor_fn(Arc::new(move |_, _| {
                    let msg = e3.to_string();
                    Box::pin(async move { Err(anyhow::anyhow!("{msg}")) })
                }))
                .with_rez_integrity_descriptor_fn(Arc::new(move |_, _| {
                    let msg = e4.to_string();
                    Box::pin(async move { Err(anyhow::anyhow!("{msg}")) })
                }))
                .with_install_layout(move |_, _| {
                    let msg = e5.to_string();
                    Box::pin(async move { Err(anyhow::anyhow!("{msg}")) })
                })
                .with_rez_bundle_fn(Arc::new(move |_| {
                    let msg = e6.to_string();
                    Box::pin(async move { Err(anyhow::anyhow!("{msg}")) })
                }));
            rt
        };

    let runtimes: Vec<Arc<dyn vx_runtime::Runtime>> = if meta.runtimes.is_empty() {
        let rt =
            ManifestDrivenRuntime::new(&provider_name, &provider_name, ProviderSource::BuiltIn);
        vec![Arc::new(wire_fail_closed(rt, Arc::clone(&err)))]
    } else {
        meta.runtimes
            .iter()
            .map(|rt_meta| {
                let name = rt_meta
                    .name
                    .clone()
                    .unwrap_or_else(|| provider_name.clone());
                let executable = rt_meta.executable.clone().unwrap_or_else(|| name.clone());
                let mut rt =
                    ManifestDrivenRuntime::new(name, &provider_name, ProviderSource::BuiltIn)
                        .with_executable(executable)
                        .with_aliases(rt_meta.aliases.clone());
                if let Some(ref bundled) = rt_meta.bundled_with {
                    rt = rt.with_bundled_with(bundled.clone());
                }
                Arc::new(wire_fail_closed(rt, Arc::clone(&err))) as Arc<dyn vx_runtime::Runtime>
            })
            .collect()
    };

    Arc::new(InvalidSourceProvider {
        name: provider_name,
        description,
        runtimes,
    })
}

/// Build a list of `ManifestDrivenRuntime` instances from a `provider.star` file.
///
/// For the **primary** runtime (the first one in the list, or the one whose
/// name matches `primary_name`), `fetch_versions`, `download_url` and
/// `install_layout` functions are all wired in from the Starlark script.
///
/// # Example
///
/// ```rust,ignore
/// use vx_starlark::build_runtimes;
///
/// fn runtimes(&self) -> Vec<Arc<dyn Runtime>> {
///     build_runtimes("cmake", crate::PROVIDER_STAR, None)
/// }
/// ```
pub fn build_runtimes(
    provider_name: impl Into<String>,
    content: impl Into<String>,
    primary_name: Option<impl Into<String>>,
) -> Vec<Arc<dyn vx_runtime::Runtime>> {
    build_runtimes_with_rez_source(provider_name, content, primary_name, None)
}

/// Build a list of `ManifestDrivenRuntime` instances from a `provider.star` file
/// with an optional explicit Rez bundle artifact source override.
pub fn build_runtimes_with_rez_source(
    provider_name: impl Into<String>,
    content: impl Into<String>,
    primary_name: Option<impl Into<String>>,
    rez_source: Option<vx_runtime::RezSourceInfo>,
) -> Vec<Arc<dyn vx_runtime::Runtime>> {
    use vx_runtime::{Ecosystem, ManifestDrivenRuntime, ProviderSource};

    let provider_name: Arc<str> = Arc::from(provider_name.into());
    let content: Arc<str> = Arc::from(content.into());
    let _primary_name: Option<String> = primary_name.map(|s| s.into());
    let meta = StarMetadata::parse(&content);

    // Parse ecosystem from provider metadata
    let ecosystem = match meta.ecosystem.as_deref() {
        Some("nodejs") | Some("node") => Ecosystem::NodeJs,
        Some("python") => Ecosystem::Python,
        Some("rust") => Ecosystem::Rust,
        Some("go") => Ecosystem::Go,
        Some("git") => Ecosystem::Git,
        Some("dotnet") | Some(".net") => Ecosystem::DotNet,
        Some("java") => Ecosystem::Java,
        Some("ruby") => Ecosystem::Ruby,
        Some("devtools") => Ecosystem::DevTools,
        Some("container") => Ecosystem::Container,
        Some("cloud") => Ecosystem::Cloud,
        Some("ai") => Ecosystem::Ai,
        Some("cpp") | Some("c++") => Ecosystem::Cpp,
        Some("zig") => Ecosystem::Zig,
        Some("system") => Ecosystem::System,
        Some("generic") | Some("custom") | Some(_) => Ecosystem::Generic,
        None => Ecosystem::Unknown,
    };

    let pip_package = meta.pip_package.clone();

    if meta.runtimes.is_empty() {
        // Fallback: create a single runtime with the provider name
        let mut rt =
            ManifestDrivenRuntime::new(&*provider_name, &*provider_name, ProviderSource::BuiltIn)
                .with_ecosystem(ecosystem);
        if let Some(ref source) = rez_source {
            rt = rt.with_store_name(source.store_name.clone());
        }
        if let (Some(pkg), None) = (&pip_package, &rez_source) {
            rt = rt.with_pip_package(pkg.clone());
        } else {
            rt = rt
                .with_fetch_versions(make_fetch_versions_fn_with_source(
                    Arc::clone(&provider_name).to_string(),
                    Arc::clone(&content).to_string(),
                    rez_source.clone(),
                ))
                .with_download_url(make_download_url_fn_with_source(
                    Arc::clone(&provider_name).to_string(),
                    Arc::clone(&content).to_string(),
                    rez_source.clone(),
                ))
                .with_download_descriptor_fn(make_download_descriptor_fn_with_source(
                    Arc::clone(&provider_name).to_string(),
                    Arc::clone(&content).to_string(),
                    rez_source.clone(),
                ))
                .with_rez_integrity_descriptor_fn(make_offline_rez_descriptor_fn_with_source(
                    Arc::clone(&provider_name).to_string(),
                    Arc::clone(&content).to_string(),
                    rez_source.clone(),
                ))
                .with_install_layout(make_install_layout_fn_with_source(
                    Arc::clone(&provider_name).to_string(),
                    Arc::clone(&content).to_string(),
                    rez_source.clone(),
                ))
                .with_execute_path(Arc::from(make_execute_path_fn_with_source(
                    Arc::clone(&provider_name).to_string(),
                    Arc::clone(&content).to_string(),
                    rez_source.clone(),
                )));
        }
        rt = rt.with_deps_fn(make_deps_fn_owned(
            Arc::clone(&provider_name),
            Arc::clone(&content),
            provider_name.to_string(),
            rez_source.clone(),
        ));

        // Providers without an explicit runtimes list still expose the provider
        // name as their runtime. Keep the Rez bundle activation hook on this
        // compatibility path as well.
        rt = rt.with_rez_bundle_fn(make_rez_bundle_fn_with_source(
            Arc::clone(&provider_name),
            Arc::clone(&content),
            provider_name.to_string(),
            rez_source,
        ));

        return vec![Arc::new(rt)];
    }

    // Provider-level platform OS constraint
    let provider_platform_os: Vec<String> = meta.platforms.unwrap_or_default();

    let _primary = _primary_name.unwrap_or_else(|| {
        meta.runtimes
            .first()
            .and_then(|rt| rt.name.as_deref())
            .unwrap_or(&provider_name)
            .to_string()
    });

    meta.runtimes
        .iter()
        .map(|rt| {
            let name = rt.name.clone().unwrap_or_else(|| provider_name.to_string());
            let executable = rt.executable.clone().unwrap_or_else(|| name.clone());
            let description = rt.description.clone().unwrap_or_default();

            let mut runtime =
                ManifestDrivenRuntime::new(name.clone(), &*provider_name, ProviderSource::BuiltIn)
                    .with_executable(executable)
                    .with_description(description)
                    .with_aliases(rt.aliases.clone())
                    .with_ecosystem(ecosystem);

            if let Some(ref source) = rez_source {
                runtime = runtime.with_store_name(source.store_name.clone());
            }

            if !rt.command_prefix.is_empty() {
                runtime = runtime.with_command_prefix(rt.command_prefix.clone());
            }

            if let Some(ref bundled) = rt.bundled_with {
                runtime = runtime.with_bundled_with(bundled.clone());
            }

            // Runtime-level platform_os takes priority over provider-level
            let effective_platform_os = if !rt.platform_os.is_empty() {
                rt.platform_os.clone()
            } else {
                provider_platform_os.clone()
            };
            if !effective_platform_os.is_empty() {
                runtime = runtime.with_platform_os(effective_platform_os);
            }

            if !rt.install_deps.is_empty() {
                runtime = runtime.with_install_deps(rt.install_deps.clone());
            }

            if !rt.shells.is_empty() {
                use vx_runtime::manifest_runtime::ShellDefinition;
                let shells: Vec<ShellDefinition> = rt
                    .shells
                    .iter()
                    .map(|(name, path)| ShellDefinition {
                        name: name.clone(),
                        path: path.clone(),
                    })
                    .collect();
                runtime = runtime.with_shells(shells);
            }

            if let (Some(pkg), None) = (&pip_package, &rez_source) {
                runtime = runtime.with_pip_package(pkg.clone());
            } else {
                let rt_name_owned = name.clone();
                runtime = runtime
                    .with_fetch_versions(make_fetch_versions_fn_owned(
                        Arc::clone(&provider_name),
                        Arc::clone(&content),
                        rt_name_owned.clone(),
                        rez_source.clone(),
                    ))
                    .with_download_url(make_download_url_fn_owned(
                        Arc::clone(&provider_name),
                        Arc::clone(&content),
                        rt_name_owned.clone(),
                        rez_source.clone(),
                    ))
                    .with_download_descriptor_fn(make_download_descriptor_fn_owned(
                        Arc::clone(&provider_name),
                        Arc::clone(&content),
                        rt_name_owned.clone(),
                        rez_source.clone(),
                    ))
                    .with_rez_integrity_descriptor_fn(make_offline_rez_descriptor_fn_owned(
                        Arc::clone(&provider_name),
                        Arc::clone(&content),
                        rt_name_owned.clone(),
                        rez_source.clone(),
                    ))
                    .with_install_layout(make_install_layout_fn_owned(
                        Arc::clone(&provider_name),
                        Arc::clone(&content),
                        rt_name_owned.clone(),
                        rez_source.clone(),
                    ))
                    .with_execute_path(make_execute_path_fn_owned(
                        Arc::clone(&provider_name),
                        Arc::clone(&content),
                        rt_name_owned,
                        rez_source.clone(),
                    ));
            }

            runtime = runtime.with_deps_fn(make_deps_fn_owned(
                Arc::clone(&provider_name),
                Arc::clone(&content),
                name.clone(),
                rez_source.clone(),
            ));

            // RFC 0040: Wire up version_info for toolchain-managed tools (e.g., Rust)
            runtime = runtime.with_version_info(make_version_info_fn_with_source(
                Arc::clone(&provider_name),
                Arc::clone(&content),
                name.clone(),
                rez_source.clone(),
            ));

            // Wire up post_extract hook for providers that need a post-install step
            // (e.g., Rust: downloads rustup-init, then must run it to install cargo/rustc).
            // Only primary (non-bundled) runtimes need to run post_extract; bundled
            // runtimes share the parent's install directory.
            if rt.bundled_with.is_none() && rez_source.is_none() {
                runtime = runtime.with_post_extract(make_post_extract_fn_owned(
                    Arc::clone(&provider_name),
                    Arc::clone(&content),
                    name.clone(),
                    rez_source.clone(),
                ));
            }

            // Providers that declare rez_bundle() opt into immutable Rez bundle
            // activation; the bridge returns None for everyone else.
            runtime = runtime.with_rez_bundle_fn(make_rez_bundle_fn_with_source(
                Arc::clone(&provider_name),
                Arc::clone(&content),
                name.clone(),
                rez_source.clone(),
            ));

            // Custom Rez bundle sources must never fall back to host system paths
            // or system package managers.
            if rez_source.is_none() {
                if !rt.system_paths.is_empty() {
                    runtime = runtime.with_system_paths(rt.system_paths.clone());
                }

                let strategies = parse_system_install_strategies(&provider_name, &content);
                if !strategies.is_empty() {
                    runtime = runtime.with_install_strategies(strategies);
                }
            }

            Arc::new(runtime) as Arc<dyn vx_runtime::Runtime>
        })
        .collect()
}

/// Parse `system_install` from a provider.star script and return a list of
/// [`InstallStrategy`] values.
///
/// Handles two forms:
/// 1. **Static dict** — `system_install = system_install_strategies([...])`
///    The variable is a plain `{"strategies": [...]}` dict.
/// 2. **Function** — `system_install = cross_platform_install(...)` or
///    `def system_install(ctx): ...`
///    The variable is a callable; we call it with the current platform context.
fn parse_system_install_strategies(
    provider_name: &str,
    content: &str,
) -> Vec<vx_runtime::manifest_runtime::InstallStrategy> {
    let engine = StarlarkEngine::new();
    let script_path = Path::new(provider_name);

    // First try: read as a static variable (covers `system_install = system_install_strategies([...])`)
    let json = match engine.get_variable(script_path, content, "system_install") {
        Ok(Some(v)) => v,
        Ok(None) => return vec![],
        Err(e) => {
            tracing::debug!(provider = %provider_name, "system_install variable read failed: {}", e);
            return vec![];
        }
    };

    // If the value is a dict with "strategies" key, parse it directly
    if let Some(strategies_arr) = json.get("strategies").and_then(|s| s.as_array()) {
        return parse_strategies_array(strategies_arr);
    }

    // If the value is a callable (function), call it with the current platform context
    // The engine returns a string like "<function ...>" for callables — we need to call it
    if json
        .as_str()
        .map(|s| s.starts_with("<function"))
        .unwrap_or(false)
        || json.get("__type").and_then(|t| t.as_str()) == Some("function")
    {
        let vx_home = vx_paths::VxPaths::new()
            .map(|p| p.base_dir)
            .unwrap_or_else(|_| dirs::home_dir().unwrap_or_default().join(".vx"));
        let ctx = ProviderContext::new(provider_name, vx_home);
        let result = engine.call_function(script_path, content, "system_install", &ctx, &[]);
        match result {
            Ok(v) => {
                if let Some(strategies_arr) = v.get("strategies").and_then(|s| s.as_array()) {
                    return parse_strategies_array(strategies_arr);
                }
            }
            Err(e) => {
                tracing::debug!(provider = %provider_name, "system_install() call failed: {}", e);
            }
        }
    }

    vec![]
}

/// Parse a JSON array of strategy dicts into [`InstallStrategy`] values.
fn parse_strategies_array(
    arr: &[serde_json::Value],
) -> Vec<vx_runtime::manifest_runtime::InstallStrategy> {
    use vx_runtime::manifest_runtime::InstallStrategy;
    arr.iter()
        .filter_map(|s| {
            let manager = s.get("manager").and_then(|m| m.as_str())?.to_string();
            let package = s.get("package").and_then(|p| p.as_str())?.to_string();
            let priority = s.get("priority").and_then(|p| p.as_i64()).unwrap_or(80) as i32;
            let install_args = s
                .get("install_args")
                .and_then(|a| a.as_str())
                .map(|s| s.to_string());
            let params = s
                .get("params")
                .and_then(|p| p.as_str())
                .map(|s| s.to_string());
            let platforms: Vec<String> = s
                .get("platforms")
                .and_then(|p| p.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(|s| s.to_string()))
                        .collect()
                })
                .unwrap_or_default();

            Some(InstallStrategy::PackageManager {
                manager,
                package,
                params,
                install_args,
                priority,
                platforms,
            })
        })
        .collect()
}
