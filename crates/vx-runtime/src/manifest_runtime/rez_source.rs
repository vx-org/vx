//! Explicit source descriptors and transport helpers for schema-v1 Rez runtime bundles.
//!
//! Keeps version and immutable build/source identity distinct, validates that
//! configuration files never embed access tokens, converts local filesystem
//! repositories to/from `file://` URLs safely across Windows and Unix, and
//! resolves bearer tokens strictly from the user's credential environment for
//! matching configured origins.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

/// Query parameter keys that must never appear in configured source or catalog URLs.
const FORBIDDEN_CREDENTIAL_QUERY_KEYS: &[&str] = &[
    "token",
    "access_token",
    "api_key",
    "apikey",
    "password",
    "passwd",
    "secret",
    "auth",
    "authorization",
    "bearer",
    "private_token",
    "x-amz-credential",
    "x-amz-security-token",
    "x-amz-signature",
    "x-goog-credential",
    "x-goog-signature",
];

/// Prefixes of raw personal access tokens that indicate a secret value was
/// mistakenly written into `token_env` instead of an environment variable name.
const RAW_TOKEN_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat_",
];

/// Resolved, validated Rez bundle source configuration for one provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RezSourceInfo {
    /// Portable canonical source identity (recorded in `vx.lock`, never contains secrets or machine-local paths for relative project sources).
    pub source_id: String,
    /// Concrete fetchable base URL (`https://...`, `http://...`, or `file:///...`) without trailing `/`.
    pub base_url: String,
    /// Catalog/index URL used by `fetch_versions`.
    pub versions_url: String,
    /// Whether `versions_url` was explicitly set by the user/project config.
    pub explicit_versions_url: bool,
    /// Optional default immutable build/release tag.
    pub build: Option<String>,
    /// Optional per-version mapping from upstream runtime version to immutable build/release tag.
    pub release_tags: BTreeMap<String, String>,
    /// Optional environment variable name supplying a bearer token for `base_url`'s origin.
    pub token_env: Option<String>,
    /// Deterministic 16-character SHA-256 hex digest of `(provider, source_id, build, release_tags)`.
    /// Kept portable across machines for `vx.lock`.
    pub identity_hash: String,
    /// Isolated store directory name (`<provider>-rez-<hash>`).
    /// For project-relative local sources, `<hash>` also incorporates the canonical
    /// `base_url` so two projects using `./vendor/rez` on the same host never collide.
    pub store_name: String,
}

/// Origin-scoped authentication rule for an explicitly configured HTTPS/HTTP artifact source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceAuthRule {
    /// Normalized `scheme://host[:port]` origin (lowercased).
    pub origin: String,
    /// Optional normalized URL path prefix (without trailing `/`) scoping this rule
    /// when multiple providers share the same origin.
    pub path_prefix: Option<String>,
    /// Optional environment variable name overriding the default `VX_SOURCE_TOKEN`.
    pub token_env: Option<String>,
}

impl RezSourceInfo {
    /// Validate and resolve a provider's explicit Rez bundle source configuration.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve(
        provider_name: &str,
        raw_source: &str,
        raw_versions_url: Option<&str>,
        build: Option<&str>,
        release_tags: &BTreeMap<String, String>,
        token_env: Option<&str>,
        config_dir: Option<&Path>,
        preserve_relative_identity: bool,
    ) -> Result<Self> {
        let provider_trimmed = provider_name.trim();
        ensure!(
            !provider_trimmed.is_empty()
                && provider_trimmed
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
            "invalid provider name '{provider_name}' in Rez source configuration"
        );

        validate_source_location(raw_source)?;
        if let Some(v_url) = raw_versions_url {
            validate_source_location(v_url)?;
        }

        let normalized_build = match build.map(str::trim).filter(|s| !s.is_empty()) {
            Some(tag) => {
                validate_release_tag(tag)?;
                Some(tag.to_string())
            }
            None => None,
        };

        let mut normalized_tags = BTreeMap::new();
        for (ver, tag) in release_tags {
            let ver_trimmed = ver.trim();
            let tag_trimmed = tag.trim();
            ensure!(
                !ver_trimmed.is_empty()
                    && !ver_trimmed.contains(['/', '\\', '\0', '\r', '\n'])
                    && ver_trimmed != "."
                    && ver_trimmed != "..",
                "invalid version key '{ver}' in Rez source release_tags"
            );
            validate_release_tag(tag_trimmed)?;
            normalized_tags.insert(ver_trimmed.to_string(), tag_trimmed.to_string());
        }

        let normalized_token_env = match token_env.map(str::trim).filter(|s| !s.is_empty()) {
            Some(env_name) => {
                validate_token_env_name(env_name)?;
                Some(env_name.to_string())
            }
            None => None,
        };

        let (source_id, base_url) =
            resolve_location_pair(raw_source.trim(), config_dir, preserve_relative_identity)?;

        let (versions_url, explicit_versions_url) =
            if let Some(v_url) = raw_versions_url.map(str::trim).filter(|s| !s.is_empty()) {
                let (_, resolved_v_url) = resolve_location_pair(v_url, config_dir, false)?;
                (resolved_v_url, true)
            } else if normalized_tags.len() == 1 {
                let (_, only_tag) = normalized_tags.iter().next().expect("checked len == 1");
                (format!("{base_url}/{only_tag}/index.json"), false)
            } else if normalized_tags.is_empty()
                && let Some(ref b) = normalized_build
            {
                (format!("{base_url}/{b}/index.json"), false)
            } else if let Some(gh_api_url) = infer_github_releases_api_url(&base_url) {
                (gh_api_url, false)
            } else {
                (format!("{base_url}/index.json"), false)
            };

        let tags_canonical = normalized_tags
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("\n");
        let identity_payload = format!(
            "rez-source-v1\nprovider={provider_trimmed}\nsource={source_id}\nbuild={}\ntags={tags_canonical}",
            normalized_build.as_deref().unwrap_or("")
        );
        let full_digest = vx_cache::DownloadCache::cache_key(&identity_payload);
        let identity_hash = full_digest[..16].to_string();
        let is_project_relative =
            source_id.starts_with("file:") && !source_id.starts_with("file://");
        let store_hash = if is_project_relative {
            let store_payload = format!("{identity_payload}\nbase_url={base_url}");
            vx_cache::DownloadCache::cache_key(&store_payload)[..16].to_string()
        } else {
            identity_hash.clone()
        };
        let store_name = format!("{provider_trimmed}-rez-{store_hash}");

        Ok(Self {
            source_id,
            base_url,
            versions_url,
            explicit_versions_url,
            build: normalized_build,
            release_tags: normalized_tags,
            token_env: normalized_token_env,
            identity_hash,
            store_name,
        })
    }

    /// Resolve the immutable release/build tag for `version`, matching `@vx//stdlib:rez.star`.
    pub fn resolve_release_tag(&self, tool: &str, version: &str) -> Result<String> {
        if let Some(tag) = self.release_tags.get(version) {
            return Ok(tag.clone());
        }
        if !self.release_tags.is_empty() {
            let mapped = self
                .release_tags
                .keys()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            bail!(
                "Configured Rez source '{}' for {tool} maps versions [{mapped}], not '{version}'",
                self.source_id
            );
        }
        if let Some(ref build) = self.build {
            return Ok(build.clone());
        }
        Ok(format!("{tool}-{version}"))
    }

    /// Return true when `source_id` is a project-relative local URI (`file:./...` or `file:...` without `file://`).
    pub fn is_project_relative_local(&self) -> bool {
        self.source_id.starts_with("file:") && !self.source_id.starts_with("file://")
    }

    /// Rewrite a resolved `file:///...` download URL into portable lockfile representation
    /// when this source is a project-relative local repository.
    pub fn portable_lock_url(&self, resolved_url: &str) -> String {
        if self.is_project_relative_local()
            && let Some(suffix) = resolved_url.strip_prefix(&self.base_url)
        {
            return format!("{}{}", self.source_id, suffix);
        }
        resolved_url.to_string()
    }

    /// Build an origin-scoped authentication rule if this is an HTTP(S) source.
    pub fn auth_rule(&self) -> Option<SourceAuthRule> {
        url_origin(&self.base_url).map(|origin| SourceAuthRule {
            origin,
            path_prefix: url_auth_prefix(&self.base_url),
            token_env: self.token_env.clone(),
        })
    }

    /// Build origin-scoped authentication rules covering both `base_url` and `versions_url`.
    pub fn auth_rules(&self) -> Vec<SourceAuthRule> {
        let mut rules: Vec<SourceAuthRule> = Vec::new();
        for url in [&self.base_url, &self.versions_url] {
            if let Some(origin) = url_origin(url) {
                let path_prefix = url_auth_prefix(url);
                let covered_by_existing = rules.iter().any(|r| {
                    r.origin == origin
                        && prefix_matches(
                            path_prefix.as_deref().unwrap_or("/"),
                            r.path_prefix.as_deref(),
                        )
                });
                if !covered_by_existing {
                    rules.push(SourceAuthRule {
                        origin,
                        path_prefix,
                        token_env: self.token_env.clone(),
                    });
                }
            }
        }
        rules
    }
}

fn infer_github_releases_api_url(base_url: &str) -> Option<String> {
    let trimmed = base_url.trim_end_matches('/');
    let rest = trimmed.strip_prefix("https://github.com/")?;
    let repo_path = rest.strip_suffix("/releases/download")?;
    let (owner, repo) = repo_path.split_once('/')?;
    if owner.is_empty() || repo.is_empty() || repo.contains('/') {
        return None;
    }
    Some(format!(
        "https://api.github.com/repos/{owner}/{repo}/releases?per_page=100"
    ))
}

/// Expand a portable project-relative `file:./...` lockfile URL back into an
/// absolute `file:///...` URL anchored at `project_root`. Non-portable URLs are
/// returned unchanged.
pub fn expand_portable_lock_url(url: &str, project_root: &Path) -> Result<String> {
    let trimmed = url.trim();
    if let Some(rel) = trimmed.strip_prefix("file:")
        && !rel.starts_with("//")
    {
        let base = if project_root.is_absolute() {
            project_root.to_path_buf()
        } else {
            std::env::current_dir()?.join(project_root)
        };
        let joined = base.join(rel);
        let normalized = lexically_normalize_path(&joined)?;
        return Ok(path_to_file_url(&normalized));
    }
    Ok(trimmed.to_string())
}

/// Read a local `index.json` catalog file, or aggregate `<subdir>/index.json` bundles
/// when `path` points to a multi-release local directory root that has no root `index.json`.
pub fn read_local_catalog_json(path: &Path) -> Result<serde_json::Value> {
    if path.is_file() {
        let content = std::fs::read_to_string(path).map_err(|e| {
            anyhow::anyhow!("failed to read local catalog '{}': {e}", path.display())
        })?;
        return serde_json::from_str(&content).map_err(|e| {
            anyhow::anyhow!("invalid JSON in local catalog '{}': {e}", path.display())
        });
    }

    if path.file_name().and_then(|n| n.to_str()) == Some("index.json")
        && let Some(parent) = path.parent()
        && parent.is_dir()
    {
        let mut subdirs: Vec<PathBuf> = std::fs::read_dir(parent)
            .map_err(|e| {
                anyhow::anyhow!(
                    "failed to read local Rez repository '{}': {e}",
                    parent.display()
                )
            })?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|p| p.is_dir() && p.join("index.json").is_file())
            .collect();
        // Sort reverse-naturally so newer numeric versions (e.g. python-3.11.9 > python-3.7.9) appear first.
        subdirs.sort_by(|a, b| {
            let a_name = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let b_name = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
            natural_cmp(b_name, a_name)
        });

        if !subdirs.is_empty() {
            let mut combined_bundles = Vec::new();
            for dir in subdirs {
                let sub_index = dir.join("index.json");
                let content = std::fs::read_to_string(&sub_index).map_err(|e| {
                    anyhow::anyhow!(
                        "failed to read local catalog '{}': {e}",
                        sub_index.display()
                    )
                })?;
                let parsed: serde_json::Value = serde_json::from_str(&content).map_err(|e| {
                    anyhow::anyhow!(
                        "invalid JSON in local catalog '{}': {e}",
                        sub_index.display()
                    )
                })?;
                if let Some(bundles) = parsed.get("bundles").and_then(|b| b.as_array()) {
                    combined_bundles.extend(bundles.iter().cloned());
                }
            }
            return Ok(serde_json::json!({
                "schema_version": 1,
                "bundles": combined_bundles,
            }));
        }
    }

    bail!("local Rez catalog '{}' does not exist", path.display())
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let mut ai = a.as_bytes();
    let mut bi = b.as_bytes();
    while !ai.is_empty() && !bi.is_empty() {
        if ai[0].is_ascii_digit() && bi[0].is_ascii_digit() {
            let a_len = ai.iter().take_while(|c| c.is_ascii_digit()).count();
            let b_len = bi.iter().take_while(|c| c.is_ascii_digit()).count();
            let a_num = std::str::from_utf8(&ai[..a_len])
                .ok()
                .and_then(|s| s.parse::<u64>().ok());
            let b_num = std::str::from_utf8(&bi[..b_len])
                .ok()
                .and_then(|s| s.parse::<u64>().ok());
            let ord = match (a_num, b_num) {
                (Some(an), Some(bn)) => an.cmp(&bn),
                _ => ai[..a_len].cmp(&bi[..b_len]),
            };
            if !ord.is_eq() {
                return ord;
            }
            ai = &ai[a_len..];
            bi = &bi[b_len..];
        } else {
            let ord = ai[0].cmp(&bi[0]);
            if !ord.is_eq() {
                return ord;
            }
            ai = &ai[1..];
            bi = &bi[1..];
        }
    }
    ai.len().cmp(&bi.len())
}

/// Validate that a source path or URL is well-formed and never embeds credentials.
pub fn validate_source_location(raw: &str) -> Result<()> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "Rez artifact source must not be empty");
    ensure!(
        !trimmed.chars().any(|c| c.is_control()),
        "Rez artifact source must not contain control characters"
    );

    if let Some((scheme, rest)) = trimmed.split_once("://") {
        let scheme_lower = scheme.to_ascii_lowercase();
        ensure!(
            matches!(scheme_lower.as_str(), "https" | "http" | "file"),
            "unsupported Rez artifact source scheme '{scheme}://'; expected https://, http://, file://, or a local directory path"
        );

        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if matches!(scheme_lower.as_str(), "https" | "http") {
            ensure!(
                !authority.is_empty(),
                "Rez artifact source URL '{trimmed}' is missing a host"
            );
            ensure!(
                !authority.contains('@'),
                "Rez artifact source URL must not embed credentials in userinfo; keep access tokens in your credential environment"
            );
        } else if authority.contains('@') {
            bail!(
                "Rez artifact source URL must not embed credentials in userinfo; keep access tokens in your credential environment"
            );
        }

        if let Some(query_start) = rest.find('?') {
            let after_q = &rest[query_start + 1..];
            let query = after_q.split('#').next().unwrap_or(after_q);
            for pair in query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let key = pair.split('=').next().unwrap_or(pair).trim();
                if FORBIDDEN_CREDENTIAL_QUERY_KEYS
                    .iter()
                    .any(|forbidden| key.eq_ignore_ascii_case(forbidden))
                {
                    bail!(
                        "Rez artifact source URL must not embed credential query parameter '{key}'; keep access tokens in your credential environment"
                    );
                }
            }
        }
    }

    Ok(())
}

/// Validate an immutable release/build tag so it cannot traverse directories or inject URL components.
pub fn validate_release_tag(tag: &str) -> Result<()> {
    ensure!(
        !tag.is_empty() && tag != "." && tag != "..",
        "Rez build/release tag must be a non-empty identifier"
    );
    ensure!(
        !tag.contains(['/', '\\', '?', '#', '\0', '\r', '\n'])
            && !tag.chars().any(char::is_whitespace),
        "Rez build/release tag '{tag}' must not contain path separators, whitespace, or URL query/fragment delimiters"
    );
    Ok(())
}

/// Validate that `token_env` names an environment variable, never a raw credential.
pub fn validate_token_env_name(name: &str) -> Result<()> {
    let trimmed = name.trim();
    ensure!(
        !trimmed.is_empty() && trimmed.len() <= 128,
        "token_env must be a valid environment variable name"
    );
    let mut bytes = trimmed.bytes();
    let valid_ident = bytes
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_');
    ensure!(
        valid_ident,
        "token_env '{trimmed}' is not a valid environment variable name; set token_env to the variable name (e.g. 'ORG_ARTIFACT_TOKEN'), never a raw token"
    );
    let lower = trimmed.to_ascii_lowercase();
    if RAW_TOKEN_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        bail!(
            "token_env must name an environment variable, not a raw access token; move the secret into your environment"
        );
    }
    Ok(())
}

/// Extract normalized `scheme://host[:port]` origin from an HTTP/HTTPS URL.
pub fn url_origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme_lower = scheme.to_ascii_lowercase();
    if !matches!(scheme_lower.as_str(), "https" | "http") {
        return None;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest[..authority_end].trim();
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    Some(format!(
        "{scheme_lower}://{}",
        authority.to_ascii_lowercase()
    ))
}

/// Extract the normalized URL path (leading `/`, no query or fragment).
fn url_path(url: &str) -> Option<String> {
    let (_, rest) = url.trim().split_once("://")?;
    let without_fragment = rest.split('#').next().unwrap_or(rest);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    match without_query.split_once('/') {
        Some((_, raw_path)) => Some(format!("/{}", raw_path.trim_start_matches('/'))),
        None => Some("/".to_string()),
    }
}

/// Extract a directory-style URL path prefix for scoped auth rule matching.
///
/// Catalog file URLs ending in `.json` map to their parent directory so both
/// `.../team-a/index.json` and `.../team-a/build/asset.tar.zst` share `/team-a`.
fn url_auth_prefix(url: &str) -> Option<String> {
    let path = url_path(url)?;
    let trimmed = path.trim_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let dir_path = if trimmed.ends_with(".json") {
        match trimmed.rsplit_once('/') {
            Some((parent, _)) => parent,
            None => "",
        }
    } else {
        trimmed
    };
    if dir_path.is_empty() {
        return None;
    }
    Some(format!("/{dir_path}"))
}

fn prefix_matches(candidate_path: &str, prefix: Option<&str>) -> bool {
    let Some(prefix) = prefix.filter(|p| !p.is_empty() && *p != "/") else {
        return true;
    };
    let norm_prefix = prefix.trim_end_matches('/');
    if candidate_path == norm_prefix {
        return true;
    }
    candidate_path
        .strip_prefix(norm_prefix)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Return true if `url` belongs to one of the explicitly configured custom source origins.
pub fn is_custom_source_origin(url: &str, rules: &[SourceAuthRule]) -> bool {
    let Some(origin) = url_origin(url) else {
        return false;
    };
    rules.iter().any(|rule| rule.origin == origin)
}

/// Resolve an optional bearer token for `url` using user credential storage and origin-scoped rules.
pub fn resolve_bearer_token_for_url(url: &str, rules: &[SourceAuthRule]) -> Option<String> {
    let origin = url_origin(url)?;
    let candidate_path = url_path(url).unwrap_or_else(|| "/".to_string());

    let mut best_len: Option<usize> = None;
    let mut best_rules: Vec<&SourceAuthRule> = Vec::new();
    for rule in rules {
        if rule.origin != origin || !prefix_matches(&candidate_path, rule.path_prefix.as_deref()) {
            continue;
        }
        let len = rule
            .path_prefix
            .as_deref()
            .map(|p| p.trim_end_matches('/').len())
            .unwrap_or(0);
        match best_len {
            None => {
                best_len = Some(len);
                best_rules.push(rule);
            }
            Some(current) if len > current => {
                best_len = Some(len);
                best_rules.clear();
                best_rules.push(rule);
            }
            Some(current) if len == current => {
                best_rules.push(rule);
            }
            Some(_) => {}
        }
    }

    if let Some(first) = best_rules.first() {
        let has_conflict = best_rules
            .iter()
            .any(|other| other.token_env != first.token_env);
        if has_conflict {
            return None;
        }
        if let Some(ref env_var) = first.token_env {
            if let Some(token) = read_non_empty_env(env_var) {
                return Some(token);
            }
        } else if let Some(token) = read_non_empty_env("VX_SOURCE_TOKEN") {
            return Some(token);
        }
    }

    if is_github_origin(&origin) {
        return load_user_github_token();
    }

    None
}

fn read_non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn is_github_origin(origin: &str) -> bool {
    let Some((_, host_port)) = origin.split_once("://") else {
        return false;
    };
    let host = host_port.split(':').next().unwrap_or(host_port);
    host == "github.com" || host == "api.github.com"
}

fn load_user_github_token() -> Option<String> {
    if let Some(token) = read_non_empty_env("GITHUB_TOKEN") {
        return Some(token);
    }
    if let Some(token) = read_non_empty_env("GH_TOKEN") {
        return Some(token);
    }
    if let Ok(paths) = vx_paths::VxPaths::new() {
        let token_file = paths.config_dir.join("github_token");
        if token_file.is_file()
            && let Ok(token) = std::fs::read_to_string(&token_file)
        {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Convert an absolute filesystem path into a canonical `file://` URL.
pub fn path_to_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!("//{unc}")
    } else if let Some(verbatim) = raw.strip_prefix(r"\\?\") {
        verbatim.to_string()
    } else {
        raw.into_owned()
    };

    let slash = stripped.replace('\\', "/");
    if let Some(unc_rest) = slash.strip_prefix("//") {
        let encoded = encode_file_url_segments(unc_rest, false);
        format!("file://{encoded}")
    } else if slash.starts_with('/') {
        let encoded = encode_file_url_segments(slash.trim_start_matches('/'), false);
        format!("file:///{encoded}")
    } else {
        let encoded = encode_file_url_segments(&slash, true);
        format!("file:///{encoded}")
    }
}

fn encode_file_url_segments(path: &str, allow_drive_colon: bool) -> String {
    let mut out = String::with_capacity(path.len());
    for (idx, seg) in path.split('/').enumerate() {
        if idx > 0 {
            out.push('/');
        }
        if idx == 0
            && allow_drive_colon
            && seg.len() == 2
            && seg.as_bytes()[0].is_ascii_alphabetic()
            && seg.as_bytes()[1] == b':'
        {
            out.push_str(seg);
            continue;
        }
        for &byte in seg.as_bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// Parse a `file://` URL into a local `PathBuf`, returning `Ok(None)` for non-`file://` URLs.
pub fn file_url_to_path(url: &str) -> Result<Option<PathBuf>> {
    let trimmed = url.trim();
    if trimmed.len() < 7 || !trimmed[..7].eq_ignore_ascii_case("file://") {
        return Ok(None);
    }

    let without_scheme = &trimmed[7..];
    let without_fragment = without_scheme.split('#').next().unwrap_or(without_scheme);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);

    let (host, raw_path) = if let Some(rest) = without_query.strip_prefix('/') {
        ("", format!("/{rest}"))
    } else if let Some((h, rest)) = without_query.split_once('/') {
        (h, format!("/{rest}"))
    } else {
        (without_query, String::new())
    };

    ensure!(
        !raw_path.is_empty(),
        "file:// URL '{trimmed}' is missing a filesystem path"
    );

    let decoded = percent_decode(&raw_path)?;
    ensure!(
        !decoded.contains('\0'),
        "file:// URL must not contain NUL bytes"
    );

    let is_localhost = host.is_empty() || host.eq_ignore_ascii_case("localhost");
    #[cfg(windows)]
    let path = {
        if !is_localhost {
            let win_tail = decoded.trim_start_matches('/').replace('/', "\\");
            PathBuf::from(format!(r"\\{host}\{win_tail}"))
        } else {
            let bytes = decoded.as_bytes();
            if bytes.len() >= 3
                && bytes[0] == b'/'
                && bytes[1].is_ascii_alphabetic()
                && bytes[2] == b':'
            {
                PathBuf::from(decoded[1..].replace('/', "\\"))
            } else if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                PathBuf::from(decoded.replace('/', "\\"))
            } else {
                PathBuf::from(decoded)
            }
        }
    };

    #[cfg(not(windows))]
    let path = {
        ensure!(
            is_localhost,
            "non-local file:// host '{host}' is not supported on Unix"
        );
        PathBuf::from(decoded)
    };

    let normalized = lexically_normalize_path(&path)?;
    Ok(Some(normalized))
}

fn percent_decode(input: &str) -> Result<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            ensure!(
                i + 2 < bytes.len(),
                "incomplete percent-escape in file:// URL"
            );
            let hi = (bytes[i + 1] as char)
                .to_digit(16)
                .ok_or_else(|| anyhow::anyhow!("invalid hex digit in file:// URL"))?;
            let lo = (bytes[i + 2] as char)
                .to_digit(16)
                .ok_or_else(|| anyhow::anyhow!("invalid hex digit in file:// URL"))?;
            out.push(((hi << 4) | lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|e| anyhow::anyhow!("file:// URL is not valid UTF-8: {e}"))
}

fn lexically_normalize_path(path: &Path) -> Result<PathBuf> {
    let mut out = PathBuf::new();
    let mut normal_depth = 0usize;
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::Normal(seg) => {
                out.push(seg);
                normal_depth += 1;
            }
            Component::ParentDir => {
                ensure!(
                    normal_depth > 0,
                    "path '{}' escapes root directory",
                    path.display()
                );
                out.pop();
                normal_depth -= 1;
            }
        }
    }
    Ok(out)
}

fn normalize_relative_posix_id(raw: &str) -> String {
    let slash = raw.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    let mut leading_parents = 0usize;
    for seg in slash.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.is_empty() {
                    leading_parents += 1;
                } else {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    let mut rendered = String::from("file:");
    if leading_parents > 0 {
        for i in 0..leading_parents {
            if i > 0 {
                rendered.push('/');
            }
            rendered.push_str("..");
        }
        if !parts.is_empty() {
            rendered.push('/');
            rendered.push_str(&parts.join("/"));
        }
    } else if parts.is_empty() {
        rendered.push('.');
    } else {
        rendered.push_str("./");
        rendered.push_str(&parts.join("/"));
    }
    rendered
}

fn resolve_location_pair(
    raw: &str,
    config_dir: Option<&Path>,
    preserve_relative_identity: bool,
) -> Result<(String, String)> {
    if let Some((scheme, rest)) = raw.split_once("://") {
        let scheme_lower = scheme.to_ascii_lowercase();
        if matches!(scheme_lower.as_str(), "https" | "http") {
            let trimmed = raw.trim_end_matches('/');
            let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let authority = rest[..authority_end].to_ascii_lowercase();
            let tail = rest[authority_end..].trim_end_matches('/');
            let canonical = format!("{scheme_lower}://{authority}{tail}");
            return Ok((canonical, trimmed.to_string()));
        }
        if scheme_lower == "file" {
            let path = file_url_to_path(raw)?
                .ok_or_else(|| anyhow::anyhow!("invalid file:// URL '{raw}'"))?;
            let url = path_to_file_url(&path).trim_end_matches('/').to_string();
            return Ok((url.clone(), url));
        }
    }

    // Filesystem path (relative or absolute, with optional ~/ expansion).
    let home_dir = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let expanded = if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = home_dir
    {
        home.join(rest)
    } else {
        PathBuf::from(raw)
    };

    let is_relative = !expanded.is_absolute();
    let anchored = if is_relative {
        let base = match config_dir {
            Some(dir) if dir.is_absolute() => dir.to_path_buf(),
            Some(dir) => std::env::current_dir()?.join(dir),
            None => std::env::current_dir()?,
        };
        base.join(&expanded)
    } else {
        expanded
    };

    let normalized_abs = lexically_normalize_path(&anchored)?;
    let base_url = path_to_file_url(&normalized_abs)
        .trim_end_matches('/')
        .to_string();
    let source_id = if is_relative && preserve_relative_identity && !raw.starts_with('~') {
        normalize_relative_posix_id(raw)
    } else {
        base_url.clone()
    };

    Ok((source_id, base_url))
}
