//! Regression test for offline bundled-runtime execution in EnsureStage.
//!
//! Verifies that a bundled runtime with auto-install disabled does not trigger
//! online version resolution via ensure_proxy_runtime_installed().

use std::sync::Arc;

use async_trait::async_trait;
use vx_resolver::{
    EnsureStage, ExecutionConfig, ExecutionPlan, InstallStatus, PlannedRuntime, Resolver,
    ResolverConfig, RuntimeMap, Stage,
};
use vx_runtime::{
    CacheMode, HttpClient, ManifestDrivenRuntime, MockFileSystem, MockInstaller, MockPathProvider,
    Provider, ProviderRegistry, ProviderSource, RuntimeContext,
};

struct NoNetworkHttpClient;

#[async_trait]
impl HttpClient for NoNetworkHttpClient {
    async fn get(&self, url: &str) -> anyhow::Result<String> {
        anyhow::bail!("unexpected online version lookup in offline mode: {url}")
    }

    async fn get_json_value(&self, url: &str) -> anyhow::Result<serde_json::Value> {
        anyhow::bail!("unexpected online JSON lookup in offline mode: {url}")
    }

    async fn download(&self, url: &str, _dest: &std::path::Path) -> anyhow::Result<()> {
        anyhow::bail!("unexpected download in offline mode: {url}")
    }

    async fn download_with_progress(
        &self,
        url: &str,
        _dest: &std::path::Path,
        _on_progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> anyhow::Result<()> {
        anyhow::bail!("unexpected download in offline mode: {url}")
    }
}

struct SingleRuntimeProvider(Arc<dyn vx_runtime::Runtime>);

impl Provider for SingleRuntimeProvider {
    fn name(&self) -> &str {
        "offline-bundled-test"
    }

    fn description(&self) -> &str {
        "provider for offline bundled-runtime regression"
    }

    fn runtimes(&self) -> Vec<Arc<dyn vx_runtime::Runtime>> {
        vec![self.0.clone()]
    }
}

#[tokio::test]
async fn offline_bundled_runtime_does_not_resolve_versions_online() {
    let temp = tempfile::tempdir().unwrap();
    let mut runtime = ManifestDrivenRuntime::new("bundled-tool", "test", ProviderSource::BuiltIn)
        .with_bundled_with("parent-runtime");
    runtime.fetch_versions_fn = Some(Arc::new(|| {
        Box::pin(async { anyhow::bail!("fetch_versions must not run in offline mode") })
    }));

    let fs = Arc::new(MockFileSystem::new());
    let context = RuntimeContext::new(
        Arc::new(MockPathProvider::new(temp.path())),
        Arc::new(NoNetworkHttpClient),
        fs.clone(),
        Arc::new(MockInstaller::with_fs(fs)),
    );
    let registry = ProviderRegistry::new();
    registry.register(Arc::new(SingleRuntimeProvider(Arc::new(runtime))));

    let config = ResolverConfig::default().with_resolution_cache_mode(CacheMode::Offline);
    let resolver = Resolver::new(config.clone(), RuntimeMap::empty()).unwrap();

    let plan = ExecutionPlan::new(
        PlannedRuntime::needs_install("bundled-tool", "1.0.0".to_string()),
        ExecutionConfig {
            auto_install: false,
            ..ExecutionConfig::default()
        },
    );
    let stage = EnsureStage::new(&resolver, &config, Some(&registry), Some(&context));

    let plan = stage
        .execute(plan)
        .await
        .expect("offline bundled primary succeeds");
    assert_eq!(plan.primary.status, InstallStatus::Installed);
    assert_eq!(
        plan.primary.version_string(),
        Some("1.0.0"),
        "bundled primary should keep its pinned version for PrepareStage"
    );
}
