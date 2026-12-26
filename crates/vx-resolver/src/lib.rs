//! Runtime Resolver
//!
//! This crate provides a universal runtime command forwarding system that:
//! - Detects runtime dependencies automatically
//! - Auto-installs missing runtimes when needed
//! - Forwards commands to the appropriate runtime executable
//!
//! # Architecture
//!
//! The resolver uses a layered approach:
//! 1. **Runtime Registry** - Maps runtime names and aliases to their specifications
//! 2. **Dependency Resolver** - Determines what needs to be installed
//! 3. **Auto Installer** - Downloads and installs missing dependencies
//! 4. **Command Forwarder** - Executes the actual runtime command
//!
//! # Example
//!
//! ```rust,ignore
//! use vx_resolver::{Executor, ResolverConfig};
//!
//! async fn example() -> anyhow::Result<()> {
//!     let executor = Executor::new(ResolverConfig::default())?;
//!
//!     // Execute: vx npm install express
//!     // This will:
//!     // 1. Detect npm requires node
//!     // 2. Check if node is installed
//!     // 3. Auto-install node if missing
//!     // 4. Forward "install express" to npm
//!     let exit_code = executor.execute("npm", &["install".into(), "express".into()]).await?;
//!     Ok(())
//! }
//! ```

mod config;
mod executor;
mod resolution_cache;
mod resolver;
mod runtime_index;
mod runtime_map;
mod runtime_request;
mod runtime_spec;
pub mod rust_toolchain;
pub mod version;

pub use config::{DEFAULT_RESOLUTION_CACHE_TTL, ResolverConfig};

// Re-exported because `ProjectToolsConfig` carries a `[check]` section: the types are
// part of this crate's public surface, and callers building one need them without
// depending on `vx-config` themselves.
pub use vx_config::{CheckConfig, ToolchainPinMismatch};

pub use executor::{
    BUNDLE_DIR, BUNDLE_MANIFEST, BundleContext, BundleManifest, BundledRezMetadata,
    BundledToolInfo, Executor, ProjectToolsConfig, activate_bundle_environment,
    bundle_env_overrides, clear_bin_dir_cache, execute_bundle, execute_system_runtime,
    exit_code_from_status, has_bundle, invalidate_bin_dir_cache, is_ctrl_c_exit, is_online,
    try_get_bundle_context, try_get_bundle_context_for_version,
};

// Pipeline types (RFC 0029)
pub use executor::pipeline::{
    EnsureError, EnsureStage, ExecuteError, ExecuteStage, ExecutionConfig, ExecutionPipeline,
    ExecutionPlan, InstallStatus, PipelineError, PlannedRuntime, PrepareError, PrepareStage,
    PreparedExecution, ProxyConfig, ResolveError, ResolveRequest, ResolveStage, Stage,
    VersionResolution, VersionSource, WithDepRequest,
};
pub use resolution_cache::{
    RESOLUTION_CACHE_DIR_NAME, RESOLUTION_CACHE_SCHEMA_VERSION, ResolutionCache, ResolutionCacheKey,
};

pub use resolver::{
    IncompatibleDependency, ResolutionResult, Resolver, RuntimeStatus, UnsupportedPlatformRuntime,
};
pub use runtime_index::{
    DEFAULT_INDEX_TTL, IndexData, IndexMetadata, RUNTIME_INDEX_DIR, RUNTIME_INDEX_SCHEMA_VERSION,
    RuntimeIndex, RuntimeIndexEntry,
};
pub use runtime_map::RuntimeMap;
pub use runtime_request::RuntimeRequest;
pub use runtime_spec::{Ecosystem, RuntimeDependency, RuntimeSpec};

// Rust toolchain ownership (rustup interop).
//
// Public so `vx check` and CLI status rendering ask the same question the
// executor asks: there must be exactly one answer to "who owns the Rust
// toolchain here?".
pub use rust_toolchain::{
    RUST_TOOLCHAIN_LEGACY, RUST_TOOLCHAIN_TOML, RUSTUP_MANAGED, RUSTUP_TOOLCHAIN_ENV,
    RustToolchainOwner, RustToolchainSource, detect_toolchain_file_in_dir,
    detect_toolchain_override, detect_toolchain_owner, detect_toolchain_owner_with_env,
    effective_toolchain_version, executable_for, find_rustup_executable, find_toolchain_file,
    is_rust_toolchain_runtime, parse_rustc_version, versions_conflict,
};

// Re-export version types for convenience
pub use version::{
    ApplyConfigResult, BoundsCheckResult, Conflict, ConflictDetectionError, ConflictDetector,
    DependencyRequirement, LockFile, LockFileError, LockFileInconsistency, LockedTool,
    MergedRequirement, RangeConstraint, RangeOp, ResolvedVersion, SolverConfig, SolverError,
    SolverResult, SolverStatus, Version, VersionConstraint, VersionRangeConfig,
    VersionRangeResolver, VersionRequest, VersionSolver, VersionStrategy,
};

/// Result type for resolver operations
pub type Result<T> = anyhow::Result<T>;
