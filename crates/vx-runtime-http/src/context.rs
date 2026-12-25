//! Context factory functions
//!
//! Creates production RuntimeContext instances with real HTTP client,
//! installer, filesystem, and path provider implementations.

use crate::http_client::RealHttpClient;
use crate::installer::RealInstaller;
use anyhow::Result;
use std::path::Path;
use std::sync::Arc;
use vx_runtime::CorePathProvider;
use vx_runtime::RuntimeContext;
use vx_runtime::SourceAuthRule;
use vx_runtime::VersionCache;
use vx_runtime::impls::{RealFileSystem, RealPathProvider};

/// Create a real runtime context for production use
///
/// Includes:
/// - Version cache (bincode format for fast serialization)
/// - Download cache (content-addressable storage for archives)
pub fn create_runtime_context() -> Result<RuntimeContext> {
    create_runtime_context_with_auth(Vec::new())
}

/// Create a real runtime context with origin-scoped authentication rules for configured artifact sources.
pub fn create_runtime_context_with_auth(auth_rules: Vec<SourceAuthRule>) -> Result<RuntimeContext> {
    let paths = Arc::new(RealPathProvider::new()?);
    let cache_dir = paths.cache_dir().to_path_buf();

    // Create HTTP client with download caching and source auth
    let http = Arc::new(
        RealHttpClient::new()
            .with_download_cache(cache_dir.clone())
            .with_source_auth_rules(auth_rules.clone()),
    );
    let fs = Arc::new(RealFileSystem::new());
    // Create installer with download caching and source auth
    let installer = Arc::new(
        RealInstaller::with_download_cache(cache_dir.clone()).with_source_auth_rules(auth_rules),
    );

    // Create version cache (high-performance bincode format)
    let version_cache = VersionCache::new(cache_dir);

    Ok(RuntimeContext::new(paths, http, fs, installer).with_version_cache(version_cache))
}

/// Create a real runtime context with custom base directory
///
/// Includes:
/// - Version cache (bincode format for fast serialization)
/// - Download cache (content-addressable storage for archives)
pub fn create_runtime_context_with_base(base_dir: impl AsRef<Path>) -> RuntimeContext {
    create_runtime_context_with_base_and_auth(base_dir, Vec::new())
}

/// Create a real runtime context with custom base directory and origin-scoped source auth rules.
pub fn create_runtime_context_with_base_and_auth(
    base_dir: impl AsRef<Path>,
    auth_rules: Vec<SourceAuthRule>,
) -> RuntimeContext {
    let base_dir = base_dir.as_ref();
    let paths = Arc::new(RealPathProvider::with_base_dir(base_dir));
    let cache_dir = paths.cache_dir().to_path_buf();

    let http = Arc::new(
        RealHttpClient::new()
            .with_download_cache(cache_dir.clone())
            .with_source_auth_rules(auth_rules.clone()),
    );
    let fs = Arc::new(RealFileSystem::new());
    let installer = Arc::new(
        RealInstaller::with_download_cache(cache_dir.clone()).with_source_auth_rules(auth_rules),
    );

    let version_cache = VersionCache::new(cache_dir);

    RuntimeContext::new(paths, http, fs, installer).with_version_cache(version_cache)
}
