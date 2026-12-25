//! Configuration validation

use crate::types::VxConfig;

/// Validation result
#[derive(Debug, Default)]
pub struct ValidationResult {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

impl ValidationResult {
    /// Check if validation passed (no errors)
    pub fn is_ok(&self) -> bool {
        self.errors.is_empty()
    }

    /// Add an error
    pub fn error(&mut self, message: impl Into<String>) {
        self.errors.push(message.into());
    }

    /// Add a warning
    pub fn warn(&mut self, message: impl Into<String>) {
        self.warnings.push(message.into());
    }
}

/// Validate configuration
pub fn validate_config(config: &VxConfig) -> ValidationResult {
    let mut result = ValidationResult::default();

    // Validate min_version if specified
    if let Some(min_version) = &config.min_version
        && let Err(e) = validate_version_requirement(min_version)
    {
        result.error(e);
    }

    // Validate tool versions
    for (name, tool_version) in &config.tools {
        validate_tool_name(name, &mut result);
        if let crate::types::ToolVersion::Detailed(detail) = tool_version {
            validate_tool_source_fields(
                &format!("tools.{name}"),
                detail.source.as_deref(),
                detail.build.as_deref(),
                detail.token_env.as_deref(),
                &mut result,
            );
        }
    }

    // Validate provider artifact sources
    for (name, provider_cfg) in &config.providers {
        validate_tool_name(name, &mut result);
        validate_tool_source_fields(
            &format!("providers.{name}"),
            provider_cfg.source.as_deref(),
            provider_cfg.build.as_deref(),
            provider_cfg.token_env.as_deref(),
            &mut result,
        );
        if let Some(ref versions_url) = provider_cfg.versions_url
            && !versions_url.trim().is_empty()
            && let Err(e) = validate_source_url_no_secrets(versions_url)
        {
            result.error(format!("providers.{name}.versions_url: {e}"));
        }
        for (ver, tag) in &provider_cfg.release_tags {
            if ver.trim().is_empty() || ver.contains(['/', '\\']) {
                result.error(format!(
                    "providers.{name}.release_tags has invalid version key '{ver}'"
                ));
            }
            if tag.trim().is_empty()
                || tag.contains(['/', '\\', '?', '#'])
                || tag.chars().any(char::is_whitespace)
            {
                result.error(format!(
                    "providers.{name}.release_tags['{ver}'] has invalid build tag '{tag}'"
                ));
            }
        }
    }

    // Validate scripts
    for name in config.scripts.keys() {
        validate_script_name(name, &mut result);
    }

    // Validate services
    for (name, service) in &config.services {
        validate_service(name, service, &mut result);
    }

    result
}

/// Validate version requirement
fn validate_version_requirement(version: &str) -> Result<(), String> {
    // Parse version requirement
    let parts: Vec<&str> = version.split('.').collect();
    if parts.is_empty() || parts.len() > 3 {
        return Err(format!("Invalid version format: {}", version));
    }

    // Check each part is a valid number
    for part in parts {
        if part.parse::<u32>().is_err() {
            return Err(format!("Invalid version number: {}", part));
        }
    }

    Ok(())
}

/// Validate tool name
fn validate_tool_name(name: &str, result: &mut ValidationResult) {
    // Check for valid characters
    if !name
        .chars()
        .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    {
        result.warn(format!("Tool name '{}' contains unusual characters", name));
    }
}

/// Validate script name
fn validate_script_name(name: &str, result: &mut ValidationResult) {
    // Check for valid characters
    if !name
        .chars()
        .all(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == ':')
    {
        result.warn(format!(
            "Script name '{}' contains unusual characters",
            name
        ));
    }
}

/// Validate service configuration
fn validate_service(
    name: &str,
    service: &crate::types::ServiceConfig,
    result: &mut ValidationResult,
) {
    // Service must have either image or command
    if service.image.is_none() && service.command.is_none() {
        result.warn(format!(
            "Service '{}' has neither 'image' nor 'command' specified",
            name
        ));
    }

    // Validate port format
    for port in &service.ports {
        if !is_valid_port_mapping(port) {
            result.warn(format!(
                "Service '{}' has invalid port mapping: {}",
                name, port
            ));
        }
    }
}

/// Check if port mapping is valid (e.g., "8080:80" or "8080")
fn is_valid_port_mapping(port: &str) -> bool {
    let parts: Vec<&str> = port.split(':').collect();
    match parts.len() {
        1 => parts[0].parse::<u16>().is_ok(),
        2 => parts[0].parse::<u16>().is_ok() && parts[1].parse::<u16>().is_ok(),
        _ => false,
    }
}

fn validate_tool_source_fields(
    scope: &str,
    source: Option<&str>,
    build: Option<&str>,
    token_env: Option<&str>,
    result: &mut ValidationResult,
) {
    if let Some(src) = source {
        let trimmed = src.trim();
        if !trimmed.is_empty()
            && let Err(e) = validate_source_url_no_secrets(trimmed)
        {
            result.error(format!("{scope}.source: {e}"));
        }
    }
    if let Some(tag) = build {
        let trimmed = tag.trim();
        if !trimmed.is_empty()
            && (trimmed == "."
                || trimmed == ".."
                || trimmed.contains(['/', '\\', '?', '#', '\0'])
                || trimmed.chars().any(char::is_whitespace))
        {
            result.error(format!(
                "{scope}.build: invalid build/release tag '{trimmed}'"
            ));
        }
    }
    if let Some(env_name) = token_env {
        let trimmed = env_name.trim();
        if !trimmed.is_empty() {
            let mut bytes = trimmed.bytes();
            let valid = trimmed.len() <= 128
                && bytes
                    .next()
                    .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
                && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_');
            let lower = trimmed.to_ascii_lowercase();
            let looks_like_secret = [
                "ghp_",
                "gho_",
                "ghu_",
                "ghs_",
                "ghr_",
                "github_pat_",
                "glpat_",
            ]
            .iter()
            .any(|p| lower.starts_with(p));
            if !valid || looks_like_secret {
                result.error(format!(
                    "{scope}.token_env must be a valid environment variable name, never a raw token"
                ));
            }
        }
    }
}

fn validate_source_url_no_secrets(raw: &str) -> Result<(), String> {
    if raw.chars().any(|c| c.is_control()) {
        return Err("source must not contain control characters".to_string());
    }
    if let Some((scheme, rest)) = raw.split_once("://") {
        let scheme_lower = scheme.to_ascii_lowercase();
        if !matches!(scheme_lower.as_str(), "https" | "http" | "file") {
            return Err(format!("unsupported scheme '{scheme}://'"));
        }
        let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = &rest[..authority_end];
        if matches!(scheme_lower.as_str(), "https" | "http") && authority.is_empty() {
            return Err("URL is missing a host".to_string());
        }
        if authority.contains('@') {
            return Err(
                "URL must not embed credentials in userinfo; use your credential environment"
                    .to_string(),
            );
        }
        if let Some(q_idx) = rest.find('?') {
            let after_q = &rest[q_idx + 1..];
            let query = after_q.split('#').next().unwrap_or(after_q);
            for pair in query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let key = pair.split('=').next().unwrap_or(pair).trim();
                if [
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
                ]
                .iter()
                .any(|f| key.eq_ignore_ascii_case(f))
                {
                    return Err(format!(
                        "URL must not embed credential query parameter '{key}'"
                    ));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_config_str;

    #[test]
    fn test_validate_valid_config() {
        let content = r#"
min_version = "0.6.0"

[tools]
node = "20"

[scripts]
dev = "npm run dev"
"#;
        let config = parse_config_str(content).unwrap();
        let result = validate_config(&config);
        assert!(result.is_ok());
        assert!(result.warnings.is_empty());
    }

    #[test]
    fn test_validate_invalid_version() {
        let content = r#"
min_version = "invalid"
"#;
        let config = parse_config_str(content).unwrap();
        let result = validate_config(&config);
        assert!(!result.is_ok());
    }

    #[test]
    fn test_validate_service_warning() {
        let content = r#"
[services.empty]
# No image or command
"#;
        let config = parse_config_str(content).unwrap();
        let result = validate_config(&config);
        assert!(!result.warnings.is_empty());
    }
}
