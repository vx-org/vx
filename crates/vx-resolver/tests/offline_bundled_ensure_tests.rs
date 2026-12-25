//! Regression test for offline bundled-runtime execution in EnsureStage.
//!
//! Verifies that a bundled runtime with auto-install disabled does not trigger
//! online version resolution via ensure_proxy_runtime_installed(), even when
//! the RuntimeMap declares a required parent runtime in the provider registry.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use async_trait::async_trait;
use vx_resolver::{
    EnsureStage, ExecutionConfig, ExecutionPlan, InstallStatus, PlannedRuntime, Resolver,
    ResolverConfig, RuntimeDependency, RuntimeMap, RuntimeSpec, Stage,
};
use vx_runtime::{
    CacheMode, HttpClient, ManifestDrivenRuntime, MockFileSystem, MockInstaller, MockPathProvider,
    Provider, ProviderRegistry, ProviderSource, Runtime, RuntimeContext,
};

struct NoNetworkHttpClient {
    requests: Arc<AtomicUsize>,
}

#[async_trait]
impl HttpClient for NoNetworkHttpClient {
    async fn get(&self, url: &str) -> anyhow::Result<String> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected online version lookup in offline mode: {url}")
    }

    async fn get_json_value(&self, url: &str) -> anyhow::Result<serde_json::Value> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected online JSON lookup in offline mode: {url}")
    }

    async fn download(&self, url: &str, _dest: &std::path::Path) -> anyhow::Result<()> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected download in offline mode: {url}")
    }

    async fn download_with_progress(
        &self,
        url: &str,
        _dest: &std::path::Path,
        _on_progress: &(dyn Fn(u64, u64) + Send + Sync),
    ) -> anyhow::Result<()> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("unexpected download in offline mode: {url}")
    }
}

struct TestProvider {
    name: &'static str,
    runtimes: Vec<Arc<dyn Runtime>>,
}

impl Provider for TestProvider {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "provider for offline bundled-runtime regression"
    }

    fn runtimes(&self) -> Vec<Arc<dyn Runtime>> {
        self.runtimes.clone()
    }
}

#[tokio::test]
async fn offline_bundled_runtime_does_not_resolve_versions_online() {
    let temp = tempfile::tempdir().unwrap();
    let requests = Arc::new(AtomicUsize::new(0));

    let mut bundled = ManifestDrivenRuntime::new("bundled-tool", "test", ProviderSource::BuiltIn)
        .with_bundled_with("parent-runtime");
    let bundled_versions = Arc::new(AtomicUsize::new(0));
    let bundled_versions_clone = bundled_versions.clone();
    bundled.fetch_versions_fn = Some(Arc::new(move || {
        bundled_versions_clone.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { anyhow::bail!("fetch_versions must not run in offline mode") })
    }));

    let mut parent = ManifestDrivenRuntime::new("parent-runtime", "test", ProviderSource::BuiltIn);
    let parent_versions = Arc::new(AtomicUsize::new(0));
    let parent_versions_clone = parent_versions.clone();
    parent.fetch_versions_fn = Some(Arc::new(move || {
        parent_versions_clone.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { anyhow::bail!("parent fetch_versions must not run in offline mode") })
    }));

    let fs = Arc::new(MockFileSystem::new());
    let context = RuntimeContext::new(
        Arc::new(MockPathProvider::new(temp.path())),
        Arc::new(NoNetworkHttpClient {
            requests: requests.clone(),
        }),
        fs.clone(),
        Arc::new(MockInstaller::with_fs(fs)),
    );
    let registry = ProviderRegistry::new();
    registry.register(Arc::new(TestProvider {
        name: "offline-bundled-test",
        runtimes: vec![Arc::new(bundled), Arc::new(parent)],
    }));

    // Populate a real spec with a required provided_by dependency so that
    // ensure_proxy_runtime_installed() would traverse into
    // ensure_version_installed("parent-runtime", "1.0.0") and call
    // resolve_version() if EnsureStage failed to guard the call.
    let mut runtime_map = RuntimeMap::empty();
    runtime_map.register(
        RuntimeSpec::new("bundled-tool", "bundled runtime under test").with_dependency(
            RuntimeDependency::required("parent-runtime", "bundled-tool is bundled with parent")
                .provided_by("parent-runtime"),
        ),
    );

    let config = ResolverConfig::default().with_resolution_cache_mode(CacheMode::Offline);
    let resolver = Resolver::new(config.clone(), runtime_map).unwrap();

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
    assert_eq!(
        bundled_versions.load(Ordering::SeqCst),
        0,
        "bundled runtime must not resolve versions online"
    );
    assert_eq!(
        parent_versions.load(Ordering::SeqCst),
        0,
        "parent runtime must not resolve versions online"
    );
    assert_eq!(
        requests.load(Ordering::SeqCst),
        0,
        "no HTTP request should be issued in offline mode"
    );
}
