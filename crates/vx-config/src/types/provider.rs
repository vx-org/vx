//! Provider-level artifact source configuration (`[providers.<name>]`).

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Explicit artifact source configuration for a provider (`[providers.<name>]`).
///
/// Allows user (`config.toml`) or project (`vx.toml`) configuration to supply
/// verified schema-v1 Rez runtime bundles from a local directory repository or
/// an authenticated HTTPS release endpoint without forking `provider.star` or
/// storing credentials in configuration files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(default)]
pub struct ProviderSourceConfig {
    /// Base URL (`https://...`, `http://...`, `file://...`) or local directory path
    /// containing Rez release directories (`<source>/<release_tag>/index.json` + bundle assets).
    /// Set to `""` in project `vx.toml` to clear an inherited user-level source override.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,

    /// Optional default immutable build / release tag (e.g. `"python-3.7.9-org.1"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,

    /// Optional per-version mapping from upstream runtime version (e.g. `"3.7.9"`)
    /// to immutable release/build tag (e.g. `"python-3.7.9-org.1"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub release_tags: BTreeMap<String, String>,

    /// Optional explicit catalog/index URL for `fetch_versions`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub versions_url: Option<String>,

    /// Optional name of an environment variable holding a bearer token for `source`
    /// (e.g. `"ORG_ARTIFACT_TOKEN"`). Access tokens themselves must remain in the
    /// user's credential environment, never in `vx.toml`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_env: Option<String>,
}
