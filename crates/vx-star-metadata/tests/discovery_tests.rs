use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use vx_star_metadata::{DiscoveryConfig, discover_providers};

#[test]
fn discovery_uses_provider_and_runtime_platform_constraints() {
    let root = create_temp_dir();

    write_provider(
        &root,
        "provider-platforms",
        r#"
name = "provider-platforms"
platforms = {"os": ["windows", "macos"]}
"#,
    );

    write_provider(
        &root,
        "runtime-platforms",
        r#"
name = "runtime-platforms"
runtimes = [
    runtime_def("runtime-all"),
    runtime_def("runtime-linux", platform_constraint = {"os": ["linux"]}),
]
"#,
    );

    write_provider(
        &root,
        "supported-platforms",
        r#"
name = "supported-platforms"
def supported_platforms():
    return [
        {"os": "linux", "arch": "x64"},
        {"os": "macos", "arch": "arm64"},
    ]

runtimes = [runtime_def("runtime-supported")]
"#,
    );

    let mut config = DiscoveryConfig::new(&root, 2);
    config.skip_always = BTreeSet::from(["runtime-all".to_string()]);

    let result = discover_providers(&config).expect("discovery should succeed");

    assert_eq!(result.total_runtimes, 4);
    assert_eq!(result.testable_runtimes, 3);
    assert_eq!(
        result.linux.runtimes,
        vec!["runtime-linux", "runtime-supported"]
    );
    assert_eq!(
        result.macos.runtimes,
        vec!["provider-platforms", "runtime-supported"]
    );
    assert_eq!(result.windows.runtimes, vec!["provider-platforms"]);
    assert_eq!(result.linux.matrix, vec!["runtime-linux,runtime-supported"]);

    fs::remove_dir_all(root).ok();
}

#[test]
fn discovery_excludes_bundled_runtimes() {
    let root = create_temp_dir();

    write_provider(
        &root,
        "node",
        r#"
name = "node"
runtimes = [
    runtime_def("node"),
    bundled_runtime_def("npm", bundled_with = "node"),
    bundled_runtime_def("npx", bundled_with = "node"),
]
"#,
    );

    let config = DiscoveryConfig::new(&root, 10);

    let result = discover_providers(&config).expect("discovery should succeed");

    // Only "node" should be discovered; npm and npx are bundled and excluded
    assert_eq!(result.total_runtimes, 1);
    assert_eq!(result.testable_runtimes, 1);
    assert_eq!(result.linux.runtimes, vec!["node"]);

    fs::remove_dir_all(root).ok();
}

#[test]
fn discovery_runtime_filter_on_bundled_returns_empty() {
    let root = create_temp_dir();

    write_provider(
        &root,
        "node",
        r#"
name = "node"
runtimes = [
    runtime_def("node"),
    bundled_runtime_def("npm", bundled_with = "node"),
    bundled_runtime_def("npx", bundled_with = "node"),
]
"#,
    );

    // Filtering for bundled runtimes should return empty since they are excluded
    let mut config = DiscoveryConfig::new(&root, 2);
    config.runtime_filter = BTreeSet::from(["npm".to_string(), "npx".to_string()]);

    let result = discover_providers(&config).expect("discovery should succeed");

    assert_eq!(result.testable_runtimes, 0);
    assert!(result.linux.runtimes.is_empty());

    fs::remove_dir_all(root).ok();
}

#[test]
fn discovery_provider_filter_limits_selected_providers() {
    let root = create_temp_dir();

    write_provider(
        &root,
        "node",
        r#"
name = "node"
runtimes = [runtime_def("node")]
"#,
    );

    write_provider(
        &root,
        "go",
        r#"
name = "go"
runtimes = [runtime_def("go")]
"#,
    );

    let mut config = DiscoveryConfig::new(&root, 10);
    config.provider_filter = BTreeSet::from(["node".to_string()]);

    let result = discover_providers(&config).expect("discovery should succeed");

    assert_eq!(result.total_runtimes, 1);
    assert_eq!(result.testable_runtimes, 1);
    assert_eq!(result.linux.runtimes, vec!["node"]);
    assert!(result.macos.runtimes.contains(&"node".to_string()));
    assert!(!result.linux.runtimes.contains(&"go".to_string()));

    fs::remove_dir_all(root).ok();
}

fn create_temp_dir() -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after unix epoch")
        .as_nanos();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("vx-star-discovery-tests-{unique}-{pid}-{seq}"));
    fs::create_dir_all(&dir).expect("temp dir should be created");
    dir
}

fn write_provider(root: &Path, name: &str, source: &str) {
    let provider_dir = root.join(name);
    fs::create_dir_all(&provider_dir).expect("provider dir should be created");
    fs::write(provider_dir.join("provider.star"), source).expect("provider.star should be written");
}

#[test]
fn discovery_excludes_bundled_runtimes_positional_arg() {
    let root = create_temp_dir();

    // Use positional second arg form (as in real ffmpeg provider.star)
    write_provider(
        &root,
        "ffmpeg",
        r#"
name = "ffmpeg"
runtimes = [
    runtime_def("ffmpeg"),
    bundled_runtime_def("ffprobe", "ffmpeg",
        description = "FFmpeg media stream analyzer",
    ),
    bundled_runtime_def("ffplay", "ffmpeg",
        description = "FFmpeg media player",
    ),
]
"#,
    );

    let config = DiscoveryConfig::new(&root, 10);
    let result = discover_providers(&config).expect("discovery should succeed");

    // Only "ffmpeg" should be discovered; ffprobe and ffplay are bundled
    assert_eq!(result.total_runtimes, 1);
    assert_eq!(result.testable_runtimes, 1);
    assert_eq!(result.linux.runtimes, vec!["ffmpeg"]);

    fs::remove_dir_all(root).ok();
}

#[test]
fn discovery_excludes_package_alias_providers() {
    let root = create_temp_dir();

    // Regular provider (should be discovered)
    write_provider(
        &root,
        "ripgrep",
        r#"
name = "ripgrep"
runtimes = [runtime_def("rg", aliases = ["ripgrep"])]
"#,
    );

    // Package alias provider (should be excluded)
    write_provider(
        &root,
        "openclaw",
        r#"
name = "openclaw"
package_alias = {"ecosystem": "npm", "package": "openclaw"}
runtimes = [
    runtime_def("openclaw", aliases = ["claw"]),
    bundled_runtime_def("clawhub", bundled_with = "openclaw"),
]
"#,
    );

    // Another package alias provider
    write_provider(
        &root,
        "vite",
        r#"
name = "vite"
package_alias = {"ecosystem": "npm", "package": "vite"}
runtimes = [runtime_def("vite")]
"#,
    );

    let config = DiscoveryConfig::new(&root, 10);
    let result = discover_providers(&config).expect("discovery should succeed");

    // Only "rg" should be discovered; openclaw and vite are package_alias providers
    assert_eq!(result.total_runtimes, 1);
    assert_eq!(result.testable_runtimes, 1);
    assert_eq!(result.linux.runtimes, vec!["rg"]);
    assert!(
        !result.linux.runtimes.contains(&"openclaw".to_string()),
        "openclaw should NOT appear (package_alias)"
    );
    assert!(
        !result.linux.runtimes.contains(&"vite".to_string()),
        "vite should NOT appear (package_alias)"
    );

    fs::remove_dir_all(root).ok();
}

#[test]
fn discovery_multiline_platforms_excludes_from_other_os() {
    let root = create_temp_dir();

    // Multi-line platforms dict (as in real rcedit provider.star)
    write_provider(
        &root,
        "rcedit",
        r#"
name = "rcedit"

platforms = {
    "os": ["windows"],
}

runtimes = [runtime_def("rcedit")]
"#,
    );

    let config = DiscoveryConfig::new(&root, 10);
    let result = discover_providers(&config).expect("discovery should succeed");

    // rcedit should only appear for windows, not linux or macos
    assert!(
        result.linux.runtimes.is_empty(),
        "rcedit should NOT appear in Linux: {:?}",
        result.linux.runtimes
    );
    assert!(
        result.macos.runtimes.is_empty(),
        "rcedit should NOT appear in macOS: {:?}",
        result.macos.runtimes
    );
    assert_eq!(result.windows.runtimes, vec!["rcedit"]);

    fs::remove_dir_all(root).ok();
}

#[test]
fn discovery_allows_empty_when_filtered_providers_are_package_alias_or_skipped() {
    let root = create_temp_dir();

    write_provider(
        &root,
        "codebuddy",
        r#"
name = "codebuddy"
package_alias = {"ecosystem": "npm", "package": "@tencent-ai/codebuddy-code", "executable": "codebuddy"}
runtimes = [runtime_def("codebuddy", aliases = ["codebuddy-code", "cbc"])]
"#,
    );

    write_provider(
        &root,
        "msvc",
        r#"
name = "msvc"
runtimes = [
    runtime_def("msvc"),
    runtime_def("msbuild"),
]
"#,
    );

    // Single package_alias provider
    let mut pkg_config = DiscoveryConfig::new(&root, 10);
    pkg_config.provider_filter = BTreeSet::from(["codebuddy".to_string()]);
    let pkg_result = discover_providers(&pkg_config).expect("discovery should succeed");
    assert_eq!(pkg_result.testable_runtimes, 0);
    assert_eq!(pkg_result.package_alias_providers, 1);
    assert_eq!(pkg_result.skipped_always_runtimes, 0);
    assert!(pkg_result.all_providers_static_or_skipped);
    let lines = pkg_result.to_key_value_lines();
    assert!(lines.contains(&"package-alias-providers=1".to_string()));
    assert!(lines.contains(&"skipped-always-runtimes=0".to_string()));
    assert!(lines.contains(&"all-providers-static-or-skipped=true".to_string()));

    // Single direct-install provider whose runtimes are all in skip_always
    let mut skip_config = DiscoveryConfig::new(&root, 10);
    skip_config.provider_filter = BTreeSet::from(["msvc".to_string()]);
    skip_config.skip_always = BTreeSet::from(["msvc".to_string(), "msbuild".to_string()]);
    let skip_result = discover_providers(&skip_config).expect("discovery should succeed");
    assert_eq!(skip_result.testable_runtimes, 0);
    assert_eq!(skip_result.package_alias_providers, 0);
    assert_eq!(skip_result.skipped_always_runtimes, 2);
    assert!(skip_result.all_providers_static_or_skipped);

    // Mixed package_alias + skip_always
    let mut mixed_config = DiscoveryConfig::new(&root, 10);
    mixed_config.provider_filter = BTreeSet::from(["codebuddy".to_string(), "msvc".to_string()]);
    mixed_config.skip_always = BTreeSet::from(["msvc".to_string(), "msbuild".to_string()]);
    let mixed_result = discover_providers(&mixed_config).expect("discovery should succeed");
    assert_eq!(mixed_result.testable_runtimes, 0);
    assert_eq!(mixed_result.package_alias_providers, 1);
    assert_eq!(mixed_result.skipped_always_runtimes, 2);
    assert!(mixed_result.all_providers_static_or_skipped);

    // Unfiltered full discovery must never report all_providers_static_or_skipped
    let mut full_config = DiscoveryConfig::new(&root, 10);
    full_config.skip_always = BTreeSet::from(["msvc".to_string(), "msbuild".to_string()]);
    let full_result = discover_providers(&full_config).expect("discovery should succeed");
    assert_eq!(full_result.testable_runtimes, 0);
    assert!(!full_result.all_providers_static_or_skipped);

    // Runtime filter active must never allow empty via static-only bypass
    let mut runtime_filter_config = DiscoveryConfig::new(&root, 10);
    runtime_filter_config.provider_filter = BTreeSet::from(["codebuddy".to_string()]);
    runtime_filter_config.runtime_filter = BTreeSet::from(["nonexistent".to_string()]);
    let runtime_filter_result =
        discover_providers(&runtime_filter_config).expect("discovery should succeed");
    assert_eq!(runtime_filter_result.testable_runtimes, 0);
    assert!(!runtime_filter_result.all_providers_static_or_skipped);

    fs::remove_dir_all(root).ok();
}

#[test]
fn discovery_rejects_empty_bypass_for_invalid_missing_or_partial_providers() {
    let root = create_temp_dir();

    write_provider(
        &root,
        "codebuddy",
        r#"
name = "codebuddy"
package_alias = {"ecosystem": "npm", "package": "@tencent-ai/codebuddy-code", "executable": "codebuddy"}
runtimes = [runtime_def("codebuddy")]
"#,
    );

    write_provider(
        &root,
        "bad-platform",
        r#"
name = "bad-platform"
platforms = {"os": ["darwin"]}
runtimes = [runtime_def("bad-platform")]
"#,
    );

    write_provider(
        &root,
        "partial-skip",
        r#"
name = "partial-skip"
runtimes = [
    runtime_def("skipped-rt"),
    runtime_def("invalid-rt", platform_constraint = {"os": ["win"]}),
]
"#,
    );

    write_provider(
        &root,
        "bundled-only",
        r#"
name = "bundled-only"
runtimes = [bundled_runtime_def("helper", bundled_with = "parent")]
"#,
    );

    // Directory without provider.star
    fs::create_dir_all(root.join("missing-star")).expect("dir should be created");

    // Direct-install provider with invalid platform OS
    let mut invalid_config = DiscoveryConfig::new(&root, 10);
    invalid_config.provider_filter = BTreeSet::from(["bad-platform".to_string()]);
    let invalid_result = discover_providers(&invalid_config).expect("discovery should succeed");
    assert_eq!(invalid_result.testable_runtimes, 0);
    assert!(!invalid_result.all_providers_static_or_skipped);

    // Mixed package_alias + invalid direct-install provider
    let mut mixed_invalid_config = DiscoveryConfig::new(&root, 10);
    mixed_invalid_config.provider_filter =
        BTreeSet::from(["codebuddy".to_string(), "bad-platform".to_string()]);
    let mixed_invalid_result =
        discover_providers(&mixed_invalid_config).expect("discovery should succeed");
    assert_eq!(mixed_invalid_result.testable_runtimes, 0);
    assert_eq!(mixed_invalid_result.package_alias_providers, 1);
    assert!(!mixed_invalid_result.all_providers_static_or_skipped);

    // Partial skip + invalid platform runtime
    let mut partial_config = DiscoveryConfig::new(&root, 10);
    partial_config.provider_filter = BTreeSet::from(["partial-skip".to_string()]);
    partial_config.skip_always = BTreeSet::from(["skipped-rt".to_string()]);
    let partial_result = discover_providers(&partial_config).expect("discovery should succeed");
    assert_eq!(partial_result.testable_runtimes, 0);
    assert_eq!(partial_result.skipped_always_runtimes, 1);
    assert!(!partial_result.all_providers_static_or_skipped);

    // Direct-install provider with only bundled runtime
    let mut bundled_config = DiscoveryConfig::new(&root, 10);
    bundled_config.provider_filter = BTreeSet::from(["bundled-only".to_string()]);
    let bundled_result = discover_providers(&bundled_config).expect("discovery should succeed");
    assert_eq!(bundled_result.testable_runtimes, 0);
    assert!(!bundled_result.all_providers_static_or_skipped);

    // Directory missing provider.star
    let mut missing_config = DiscoveryConfig::new(&root, 10);
    missing_config.provider_filter = BTreeSet::from(["missing-star".to_string()]);
    let missing_result = discover_providers(&missing_config).expect("discovery should succeed");
    assert_eq!(missing_result.testable_runtimes, 0);
    assert!(!missing_result.all_providers_static_or_skipped);

    // Mixed package_alias + missing provider.star
    let mut mixed_missing_config = DiscoveryConfig::new(&root, 10);
    mixed_missing_config.provider_filter =
        BTreeSet::from(["codebuddy".to_string(), "missing-star".to_string()]);
    let mixed_missing_result =
        discover_providers(&mixed_missing_config).expect("discovery should succeed");
    assert_eq!(mixed_missing_result.testable_runtimes, 0);
    assert_eq!(mixed_missing_result.package_alias_providers, 1);
    assert!(!mixed_missing_result.all_providers_static_or_skipped);

    fs::remove_dir_all(root).ok();
}
