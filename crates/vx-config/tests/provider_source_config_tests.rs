//! Configuration parsing and validation tests for explicit provider/tool Rez sources.

use rstest::rstest;
use vx_config::{ToolVersion, parse_config_str, validate_config};

#[test]
fn parses_and_validates_provider_and_tool_rez_source_configuration() {
    let toml = r#"
[providers.python]
source = "https://artifacts.example.com/rez/python"
versions_url = "https://artifacts.example.com/rez/python/index.json"
token_env = "ORG_REZ_TOKEN"

[providers.python.release_tags]
"3.7.9" = "python-3.7.9-compat.1"

[tools.python]
version = "3.7.9"

[tools.ripgrep]
version = "15.1.0"
source = "./vendor/rez-bundles"
build = "ripgrep-15.1.0-custom.2"
"#;

    let cfg = parse_config_str(toml).expect("valid vx.toml parses");
    let validation = validate_config(&cfg);
    assert!(
        validation.is_ok(),
        "expected clean validation, got errors: {:?}",
        validation.errors
    );

    let py_provider = cfg.providers.get("python").expect("providers.python");
    assert_eq!(
        py_provider.source.as_deref(),
        Some("https://artifacts.example.com/rez/python")
    );
    assert_eq!(py_provider.token_env.as_deref(), Some("ORG_REZ_TOKEN"));
    assert_eq!(
        py_provider.release_tags.get("3.7.9").map(String::as_str),
        Some("python-3.7.9-compat.1")
    );

    match cfg.tools.get("ripgrep").expect("tools.ripgrep") {
        ToolVersion::Detailed(detail) => {
            assert_eq!(detail.version, "15.1.0");
            assert_eq!(detail.source.as_deref(), Some("./vendor/rez-bundles"));
            assert_eq!(detail.build.as_deref(), Some("ripgrep-15.1.0-custom.2"));
        }
        other => panic!("expected detailed tool config, got {other:?}"),
    }
}

#[rstest]
#[case(
    r#"
[tools.python]
version = "3.7.9"
source = "https://token:secret@artifacts.example.com/rez"
"#,
    "userinfo"
)]
#[case(
    r#"
[providers.python]
source = "https://artifacts.example.com/rez?access_token=abc"
"#,
    "access_token"
)]
#[case(
    r#"
[tools.python]
version = "3.7.9"
source = "https://artifacts.example.com/rez"
token_env = "ghp_1234567890abcdef"
"#,
    "token_env"
)]
#[case(
    r#"
[tools.python]
version = "3.7.9"
source = "./rez-repo"
build = "../escape"
"#,
    "build"
)]
fn rejects_secrets_and_traversal_in_config_validation(
    #[case] toml: &str,
    #[case] expected_fragment: &str,
) {
    let cfg = parse_config_str(toml).expect("TOML syntax parses");
    let validation = validate_config(&cfg);
    assert!(
        !validation.is_ok(),
        "expected validation failure for:\n{toml}"
    );
    let joined = validation.errors.join("\n");
    assert!(
        joined.contains(expected_fragment),
        "expected '{expected_fragment}' in validation errors, got:\n{joined}"
    );
}
