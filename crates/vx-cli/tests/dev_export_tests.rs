//! Regression tests for environment export validation and script rendering.
//!
//! These helpers are shared by `vx dev --export` and must stay portable across
//! the supported shell formats.

use std::collections::HashMap;

use vx_cli::commands::dev::{
    ExportFormat, generate_batch_export, generate_github_actions_export, validate_exports,
};

#[test]
fn export_rejects_unrepresentable_names_and_batch_values() {
    let invalid_name = HashMap::from([("MY VAR".to_owned(), "value".to_owned())]);
    assert!(validate_exports(ExportFormat::Shell, &[], &invalid_name).is_err());
    for value in ["two\nlines", "two\rlines", "a\"b", "!flag!"] {
        let vars = HashMap::from([("TOOL".to_owned(), value.to_owned())]);
        assert!(validate_exports(ExportFormat::Batch, &[], &vars).is_err());
    }
    let vars = HashMap::from([("TOOL".to_owned(), "%PATH%".to_owned())]);
    assert!(generate_batch_export(&[], &vars).contains("TOOL=%%PATH%%"));
}

#[test]
fn github_export_keeps_multiline_values_in_one_record() {
    let value = "first\nVX_ENV_EOF\nsecond";
    let vars = HashMap::from([("PACKAGE".to_owned(), value.to_owned())]);
    let script = generate_github_actions_export(&[], &vars);
    assert!(script.contains("PACKAGE<<VX_ENV_EOF_\nfirst\nVX_ENV_EOF\nsecond\nVX_ENV_EOF_"));
    assert!(validate_exports(ExportFormat::GithubActions, &["a\nb".to_owned()], &vars).is_err());
}
