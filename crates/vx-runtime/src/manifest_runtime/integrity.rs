//! Shared integrity verification and receipt helpers for pinned artifacts.

use std::collections::HashMap;

use anyhow::Result;
use serde_json::Value;

/// Receipt file written for digest-pinned portable artifact layouts.
pub const ARTIFACT_RECEIPT_FILE: &str = ".vx-artifact.json";

/// Receipt file written for Rez bundle assets verified via `checksum_url` / `index_url`.
///
/// Kept separate from [`ARTIFACT_RECEIPT_FILE`] so a portable reinstall sharing
/// the same store directory (such as Python 3.7.9) cannot overwrite a retained
/// Rez bundle's verification receipt.
pub const REZ_ARTIFACT_RECEIPT_FILE: &str = ".vx-rez-artifact.json";

/// Return true if `value` is a 64-character ASCII hexadecimal SHA-256 digest.
pub fn is_valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Return true if installer metadata declares any artifact integrity contract.
pub fn has_integrity_metadata(metadata: &HashMap<String, String>) -> bool {
    metadata.contains_key("sha256")
        || metadata.contains_key("checksum_url")
        || metadata.contains_key("index_url")
}

/// Extract the exact non-empty file basename from a URL or checksum path.
///
/// Rejects empty strings, `.`, `..`, and strips fragments, queries, and the
/// leading `*` binary-mode marker used by checksum files.
pub fn artifact_basename(url_or_path: &str) -> Option<&str> {
    let without_fragment = url_or_path.split('#').next().unwrap_or(url_or_path);
    let without_query = without_fragment
        .split('?')
        .next()
        .unwrap_or(without_fragment);
    let trimmed = without_query.trim().trim_start_matches('*');
    let name = trimmed.rsplit(['/', '\\']).next()?.trim();
    if name.is_empty() || name == "." || name == ".." {
        None
    } else {
        Some(name)
    }
}

/// Parse a SHA-256 digest matching `artifact_url`'s exact basename from checksum text.
pub fn parse_checksum_text(text: &str, artifact_url: &str) -> Result<String> {
    let target_name = artifact_basename(artifact_url)
        .ok_or_else(|| anyhow::anyhow!("cannot determine artifact filename from {artifact_url}"))?;
    let mut named_matches = Vec::new();
    let mut bare_matches = Vec::new();
    let mut saw_named_entry = false;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(first) = parts.next() else {
            continue;
        };
        if !is_valid_sha256(first) {
            continue;
        }
        let rest = line[first.len()..].trim();
        if rest.is_empty() {
            bare_matches.push(first.to_ascii_lowercase());
            continue;
        }
        saw_named_entry = true;
        if artifact_basename(rest) == Some(target_name) {
            named_matches.push(first.to_ascii_lowercase());
        }
    }

    named_matches.sort();
    named_matches.dedup();
    if !named_matches.is_empty() {
        return match named_matches.as_slice() {
            [digest] => Ok(digest.clone()),
            _ => anyhow::bail!(
                "checksum metadata contains multiple SHA-256 values for {target_name}"
            ),
        };
    }

    if saw_named_entry {
        anyhow::bail!("checksum metadata does not contain SHA-256 for {target_name}");
    }

    bare_matches.sort();
    bare_matches.dedup();
    match bare_matches.as_slice() {
        [digest] => Ok(digest.clone()),
        [] => anyhow::bail!("checksum metadata does not contain SHA-256 for {target_name}"),
        _ => anyhow::bail!("checksum metadata contains multiple SHA-256 values for {target_name}"),
    }
}

/// Find the unique SHA-256 digest matching `artifact_url`'s exact basename in a JSON index.
pub fn find_index_digest(value: &Value, artifact_url: &str) -> Result<String> {
    let target_name = artifact_basename(artifact_url)
        .ok_or_else(|| anyhow::anyhow!("cannot determine artifact filename from {artifact_url}"))?;
    let mut candidates = Vec::new();
    collect_index_digests(value, target_name, &mut candidates)?;
    candidates.sort();
    candidates.dedup();
    match candidates.as_slice() {
        [digest] => Ok(digest.clone()),
        [] => anyhow::bail!("artifact index does not contain a digest for {target_name}"),
        _ => anyhow::bail!("artifact index contains multiple SHA-256 values for {target_name}"),
    }
}

fn collect_index_digests(value: &Value, target_name: &str, out: &mut Vec<String>) -> Result<()> {
    match value {
        Value::Object(object) => {
            let identity_matches = ["name", "asset_name", "url", "download_url", "path", "file"]
                .iter()
                .filter_map(|key| object.get(*key).and_then(Value::as_str))
                .any(|candidate| artifact_basename(candidate) == Some(target_name));

            if identity_matches {
                for key in ["sha256", "sha-256", "digest"] {
                    let Some(raw) = object.get(key) else {
                        continue;
                    };
                    let raw_str = raw.as_str().ok_or_else(|| {
                        anyhow::anyhow!(
                            "invalid SHA-256 digest in artifact index for {target_name}"
                        )
                    })?;
                    let normalized = if key == "digest" {
                        raw_str
                            .strip_prefix("sha256:")
                            .or_else(|| raw_str.strip_prefix("SHA256:"))
                            .unwrap_or(raw_str)
                    } else {
                        raw_str
                    };
                    if !is_valid_sha256(normalized) {
                        anyhow::bail!("invalid SHA-256 digest in artifact index for {target_name}");
                    }
                    out.push(normalized.to_ascii_lowercase());
                }
            }

            for child in object.values() {
                collect_index_digests(child, target_name, out)?;
            }
        }
        Value::Array(values) => {
            for child in values {
                collect_index_digests(child, target_name, out)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Validate and merge SHA-256 digests from explicit layout, checksum sidecar, and index metadata.
///
/// Fails if any provided digest is malformed or if any two sources disagree.
pub fn merge_expected_sha256(
    explicit: Option<&str>,
    checksum: Option<&str>,
    index: Option<&str>,
    artifact_url: &str,
) -> Result<Option<String>> {
    let mut resolved: Option<String> = None;
    for (source, value) in [
        ("sha256 metadata", explicit),
        ("checksum metadata", checksum),
        ("artifact index", index),
    ] {
        let Some(digest) = value else {
            continue;
        };
        if !is_valid_sha256(digest) {
            anyhow::bail!("Invalid artifact SHA256: expected exactly 64 hexadecimal characters");
        }
        let normalized = digest.to_ascii_lowercase();
        if let Some(existing) = &resolved {
            if existing != &normalized {
                anyhow::bail!("{source} digest does not match expected SHA-256 for {artifact_url}");
            }
        } else {
            resolved = Some(normalized);
        }
    }
    Ok(resolved)
}

/// Verify a serialized receipt JSON string against the expected integrity contract.
pub fn receipt_matches_contract(
    receipt_text: &str,
    expected_sha256: Option<&str>,
    checksum_url: Option<&str>,
    index_url: Option<&str>,
) -> bool {
    let Ok(receipt) = serde_json::from_str::<Value>(receipt_text) else {
        return false;
    };
    if receipt.get("schema_version").and_then(Value::as_u64) != Some(1) {
        return false;
    }
    let Some(actual_sha256) = receipt.get("sha256").and_then(Value::as_str) else {
        return false;
    };
    if !is_valid_sha256(actual_sha256) {
        return false;
    }
    if let Some(expected) = expected_sha256
        && !actual_sha256.eq_ignore_ascii_case(expected)
    {
        return false;
    }
    if checksum_url.is_some() || index_url.is_some() {
        return receipt.get("checksum_url").and_then(Value::as_str) == checksum_url
            && receipt.get("index_url").and_then(Value::as_str) == index_url;
    }
    true
}
