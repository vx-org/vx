//! VX Runtime System
//!
//! This crate provides the core runtime system for vx, including:
//!
//! - `Runtime` trait: Core abstraction for executable runtimes (node, go, uv, etc.)
//! - `Provider` trait: Container for related runtimes
//! - `ProviderRegistry`: Registry for all providers
//! - Dependency injection via `RuntimeContext` and `ExecutionContext`
//! - Mock implementations for testing
//!
//! # Architecture (RFC 0032 - Functional Domain Split)
//!
//! This crate is the **lightweight interface layer** (~8-12s compile time).
//! Heavy implementations are in separate functional-domain crates:
//! - `vx-runtime-http`: HTTP client, download manager, installer (~25-35s compile time)
//! - `vx-runtime-archive`: Archive extraction utilities (~30-40s compile time)
//! - `vx-rez-adapter`: optional Rez bundle activation (`rez-bundles` feature)
//!
//! Providers only need this crate. Only `vx-cli` needs `vx-runtime-http`.
//!
//! ```text
//! Provider (e.g., NodeProvider)
//!    ├── Runtime: NodeRuntime
//!    ├── Runtime: NpmRuntime
//!    └── Runtime: NpxRuntime
//! ```
//!
//! # Example
//!
//! ```rust,ignore
//! use vx_runtime::{Runtime, Provider, RuntimeContext, VersionInfo};
//!
//! // Implement a custom runtime
//! struct MyRuntime;
//!
//! #[async_trait::async_trait]
//! impl Runtime for MyRuntime {
//!     fn name(&self) -> &str { "myruntime" }
//!
//!     async fn fetch_versions(&self, ctx: &RuntimeContext) -> anyhow::Result<Vec<VersionInfo>> {
//!         // Fetch versions from API
//!         Ok(vec![])
//!     }
//! }
//! ```

pub mod constraints;
pub mod context;
pub mod ecosystem;
pub mod impls;
pub mod integrated_resolver;
pub mod layout;
pub mod manifest_runtime;
pub mod normalizer;
pub mod package_runtime;
pub mod platform;
pub mod provider;
pub mod provider_env;
pub mod provider_loader;
pub mod region;
pub mod registry;
pub mod runtime;
pub mod shim;
pub mod shim_registry;
#[cfg(any(feature = "testing", test))]
pub mod testing;
pub mod traits;
pub mod types;

// Re-exports
pub use context::{ExecutionContext, RuntimeContext};
pub use ecosystem::Ecosystem;
pub use impls::{RealCommandExecutor, RealFileSystem, RealPathProvider};
// Note: RealHttpClient, RealInstaller, create_runtime_context* have moved to vx-runtime-http
pub use layout::{
    ArchiveLayout, BinaryLayout, DownloadType, ExecutableLayout, LayoutContext, PlatformLayout,
    ResolvedLayout,
};
pub use package_runtime::{InstallMethod, PackageRuntime};
pub use platform::{Arch, Libc, Os, Platform, compare_semver};
pub use provider::Provider;
pub use registry::{PlatformError, ProviderRegistry};
pub use runtime::{
    Runtime,
    // ISP sub-traits (blanket-implemented for all Runtime types)
    RuntimeEnvironment,
    RuntimeExecutable,
    RuntimeExecuteOps,
    RuntimeHooks,
    RuntimeIdentity,
    RuntimeInstallable,
    RuntimePlatform,
    RuntimeShell,
    RuntimeVersioning,
    VerificationResult,
};
pub use shim::{Shim, ShimBuilder, ShimType, VX_SHIM_MARKER, create_shim};
pub use shim_registry::{
    CommandShim, ShimRegistry, create_command_shim, create_command_shim_in_home,
    validate_command_shim_name,
};
pub use traits::{
    CommandExecutor, CorePathProvider, FileSystem, HttpClient, Installer, PathProvider,
};
pub use types::{
    ExecutionPrep, ExecutionResult, InstallResult, RuntimeDependency, RuntimeSpec, VersionInfo,
    VersionInfoResult,
};

// Re-export testing utilities (only available with "testing" feature or in test builds)
#[cfg(any(feature = "testing", test))]
pub use testing::{
    MockCommandExecutor, MockFileSystem, MockHttpClient, MockInstaller, MockPathProvider,
    RuntimeTestResult, RuntimeTester, TestCaseResult, TestCheckType, TestCommand, TestConfig,
    mock_context, mock_execution_context,
};
// Version cache and resolver - re-exported directly from vx-versions
pub use vx_versions::{
    CACHE_SCHEMA_VERSION, CacheData, CacheEntry, CacheMetadata, CacheMode, CacheStats,
    CompactVersion, DEFAULT_CACHE_TTL, VersionCache, github_release_to_compact,
};
pub use vx_versions::{RangeConstraint, RangeOp, Version, VersionConstraint, VersionResolver};

// Provider environment and version resolution (REZ-like environment)
pub use provider_env::{ProviderEnvironment, ProviderEnvironmentResolver, ResolvedVersionInfo};

// Integrated resolver using existing vx infrastructure
pub use integrated_resolver::{IntegratedVersionResolver, ProviderEnvBuilder};

// Constraints system
pub use constraints::{
    ConstraintRule, ConstraintsRegistry, DEFAULT_CONSTRAINTS, DependencyConstraint,
    ManifestVersionPattern, VersionPattern, build_constraint_rules, get_default_constraints,
    init_constraints_from_star,
};

// Manifest-driven runtimes (RFC 0021)
pub use manifest_runtime::{
    DetectionConfig as ManifestDetectionConfig, ExecutePathFn, InstallStrategy,
    ManifestDrivenRuntime, PostExtractFn, ProvidedTool, ProviderSource, RezBundleFn,
    RezBundleRequest, RezSourceInfo, ScriptType, ShellDefinition, SourceAuthRule, SystemDepType,
    SystemDependency, SystemDepsConfig,
};
pub use provider_loader::{
    LoadedProvider, ProviderLoader as ManifestProviderLoader, ProviderLoaderConfig,
};

// RFC 0022: Post-install normalization
pub use normalizer::{NormalizeContext, NormalizeResult, Normalizer};

// Note: vx-runtime-core and vx-runtime-archive are no longer dependencies.
// Consumers should depend on them directly if needed.
// This keeps vx-runtime lightweight (~10s) so providers can start compiling early.
