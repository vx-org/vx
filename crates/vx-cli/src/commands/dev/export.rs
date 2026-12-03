//! Environment export functionality for various formats

use crate::commands::dev::tools::get_registry;
use crate::commands::setup::ConfigView;
use crate::commands::tool_paths::{build_runtime_spec, installed_rez_bundles};
use anyhow::Result;
use std::collections::HashMap;
use std::env;
use vx_env::{ToolEnvironment, quote_arg};
use vx_runtime::manifest_runtime::activate_rez_bundles;

/// Output format for environment export
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// Shell script (bash/zsh compatible)
    Shell,
    /// PowerShell script
    PowerShell,
    /// Windows batch file
    Batch,
    /// GitHub Actions format (GITHUB_ENV and GITHUB_PATH)
    GithubActions,
}

impl ExportFormat {
    /// Detect the best format based on the current environment
    pub fn detect() -> Self {
        // Check if running in GitHub Actions
        if env::var("GITHUB_ACTIONS").is_ok() {
            return Self::GithubActions;
        }

        #[cfg(windows)]
        {
            // Check if running in PowerShell
            if env::var("PSModulePath").is_ok() {
                return Self::PowerShell;
            }
            Self::Batch
        }

        #[cfg(not(windows))]
        {
            Self::Shell
        }
    }

    /// Parse format from string
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "shell" | "sh" | "bash" | "zsh" => Some(Self::Shell),
            "powershell" | "pwsh" | "ps1" => Some(Self::PowerShell),
            "batch" | "bat" | "cmd" => Some(Self::Batch),
            "github" | "github-actions" | "gha" => Some(Self::GithubActions),
            _ => None,
        }
    }
}

/// Handle --export mode: output shell script for environment activation
pub async fn handle_export(config: &ConfigView, format: Option<String>) -> Result<()> {
    let export_format = match format {
        Some(f) => ExportFormat::parse(&f).ok_or_else(|| {
            anyhow::anyhow!(
                "Unknown format: {}. Use: shell, powershell, batch, or github",
                f
            )
        })?,
        None => ExportFormat::detect(),
    };

    let output = generate_env_export(config, export_format).await?;
    print!("{}", output);

    Ok(())
}

/// Generate environment export script for the given config
///
/// This function generates a script that can be sourced/executed to set up
/// the environment with all vx-managed tools in PATH.
///
/// Usage:
/// - Bash/Zsh: `eval "$(vx env --export)"`
/// - PowerShell: `Invoke-Expression (vx env --export --format powershell)`
/// - GitHub Actions: `eval "$(vx dev --export --format github)"`
pub async fn generate_env_export(config: &ConfigView, format: ExportFormat) -> Result<String> {
    // System tool detection reads the Starlark provider handles, which are
    // registered lazily. Make sure they are available before resolving tools.
    crate::registry::ensure_provider_metadata_initialized().await;

    // Merge env from vx.toml with setenv from settings
    let mut env_vars = config.env.clone();
    env_vars.extend(config.setenv.clone());

    // Get registry to query runtime bin directories
    let (registry, context) = get_registry()?;

    // Create RuntimeSpecs with proper bin directories from runtime providers
    let mut tool_specs = Vec::new();
    for (tool_name, version) in &config.tools {
        // Merge runtime-specific environment variables (e.g., MSVC's INCLUDE, LIB)
        if let Some(provider) = registry.providers().iter().find(|p| p.supports(tool_name))
            && let Some(runtime) = provider.get_runtime(tool_name)
            && let Ok(runtime_env) = runtime.prepare_environment(version, &context).await
        {
            for (key, value) in runtime_env {
                env_vars.insert(key, value);
            }
        }

        tool_specs.push(build_runtime_spec(&registry, &context, tool_name, version).await);
    }

    // Build environment using ToolEnvironment
    let bundles = installed_rez_bundles(&registry, &context, &tool_specs).await?;
    let parent = ToolEnvironment::new()
        .isolation(config.isolation)
        .passenv(config.passenv.clone())
        .tools_from_specs(tool_specs)
        .env_vars(&env_vars)
        .warn_missing(false)
        .build()?;

    let mut all_env_vars = activate_rez_bundles(&bundles, parent).await?;
    // The caller already has its parent environment. Serialize only explicit
    // project variables and values changed by bundle activation.
    all_env_vars.retain(|key, value| {
        key == "PATH" || env_vars.contains_key(key) || env::var(key).as_ref().ok() != Some(value)
    });

    // Extract PATH entries for export formatting
    let path = all_env_vars.get("PATH").cloned().unwrap_or_default();
    let sep = if cfg!(windows) { ";" } else { ":" };
    let current_path = std::env::var("PATH").unwrap_or_default();

    // Get only the new path entries (the ones we added, not from system PATH)
    // The new entries are at the beginning of PATH before the original PATH
    let current_path_entries: std::collections::HashSet<&str> = current_path.split(sep).collect();

    let path_entries: Vec<String> = path
        .split(sep)
        .filter(|p| !p.is_empty() && !current_path_entries.contains(*p))
        .map(|s| s.to_string())
        .collect();

    all_env_vars.remove("PATH");
    validate_exports(format, &path_entries, &all_env_vars)?;

    // Generate output based on format
    let output = match format {
        ExportFormat::Shell => generate_shell_export(&path_entries, &all_env_vars),
        ExportFormat::PowerShell => generate_powershell_export(&path_entries, &all_env_vars),
        ExportFormat::Batch => generate_batch_export(&path_entries, &all_env_vars),
        ExportFormat::GithubActions => generate_github_actions_export(&path_entries, &all_env_vars),
    };

    Ok(output)
}

fn validate_exports(
    format: ExportFormat,
    paths: &[String],
    vars: &HashMap<String, String>,
) -> Result<()> {
    for key in vars.keys() {
        let mut bytes = key.bytes();
        anyhow::ensure!(
            bytes
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
                && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_'),
            "environment export requires portable variable names"
        );
    }
    if format == ExportFormat::Batch {
        anyhow::ensure!(
            paths
                .iter()
                .chain(vars.values())
                .all(|v| !v.contains(['\r', '\n', '"', '!'])),
            "batch export cannot represent line breaks, double quotes, or exclamation marks"
        );
    }
    if format == ExportFormat::GithubActions {
        anyhow::ensure!(
            paths.iter().all(|p| !p.contains(['\r', '\n'])),
            "GitHub Actions PATH entries must fit on one line"
        );
    }
    Ok(())
}

fn ps_literal(value: &str) -> String {
    let mut literal = String::from("'");
    for c in value.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            literal.push('\'');
        }
        literal.push(c);
    }
    literal.push('\'');
    literal
}

fn generate_shell_export(path_entries: &[String], env_vars: &HashMap<String, String>) -> String {
    let mut output = String::new();

    // Header comment
    output.push_str("# VX Environment Activation Script\n");
    output.push_str("# Usage: eval \"$(vx dev --export)\"\n\n");

    // Define deactivate function (similar to venv)
    output.push_str(
        r#"# Deactivate function to restore previous environment
vx_deactivate() {
    # Restore old PATH
    if [ -n "${_OLD_VX_PATH:-}" ]; then
        export PATH="$_OLD_VX_PATH"
        unset _OLD_VX_PATH
    fi

    # Restore old PS1 prompt
    if [ -n "${_OLD_VX_PS1:-}" ]; then
        export PS1="$_OLD_VX_PS1"
        unset _OLD_VX_PS1
    fi

    # Unset VX environment variables
    unset VX_DEV
    unset VX_PROJECT_NAME
    unset VX_PROJECT_ROOT

    # Self-destruct
    unset -f vx_deactivate
}

"#,
    );

    // Save old environment (if not already in a vx environment)
    output.push_str(
        r#"# Save current environment (only if not already activated)
if [ -z "${VX_DEV:-}" ]; then
    export _OLD_VX_PATH="$PATH"
    export _OLD_VX_PS1="${PS1:-}"
fi

"#,
    );

    // Export PATH
    if !path_entries.is_empty() {
        let paths = path_entries.join(":");
        output.push_str(&format!("export PATH={}:\"$PATH\"\n", quote_arg(&paths)));
    }

    // Export VX-specific environment variables
    output.push_str("\n# VX environment variables\n");
    output.push_str("export VX_DEV=1\n");

    // Export custom environment variables (filter out PATH as it's handled above)
    let project_name = env_vars.get("VX_PROJECT_NAME").cloned().unwrap_or_default();
    for (key, value) in env_vars {
        if key == "PATH" {
            continue; // Already handled
        }
        output.push_str(&format!("export {}={}\n", key, quote_arg(value)));
    }

    // Update prompt to show vx environment
    if !project_name.is_empty()
        && project_name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-".contains(c))
    {
        output.push_str(&format!(
            "\n# Update prompt\nexport PS1=\"({}[vx]) ${{_OLD_VX_PS1:-\\w\\$ }}\"\n",
            project_name
        ));
    }

    output.push_str("\n# Type 'vx_deactivate' to exit the vx environment\n");

    output
}

fn generate_powershell_export(
    path_entries: &[String],
    env_vars: &HashMap<String, String>,
) -> String {
    let mut output = String::new();

    // Header comment
    output.push_str("# VX Environment Activation Script for PowerShell\n");
    output.push_str("# Usage: Invoke-Expression (vx dev --export --format powershell)\n\n");

    // Define deactivate function (similar to venv's activate.ps1)
    output.push_str(
        r#"# Deactivate function to restore previous environment
function global:Vx-Deactivate {
    [CmdletBinding()]
    param([switch]$NonDestructive)

    # Restore old PATH
    if (Test-Path variable:global:_OLD_VX_PATH) {
        $env:PATH = $global:_OLD_VX_PATH
        Remove-Variable -Name _OLD_VX_PATH -Scope Global
    }

    # Restore old prompt
    if (Test-Path function:global:_old_vx_prompt) {
        $function:prompt = $function:_old_vx_prompt
        Remove-Item function:\_old_vx_prompt -ErrorAction SilentlyContinue
    }

    # Unset VX environment variables
    Remove-Item env:VX_DEV -ErrorAction SilentlyContinue
    Remove-Item env:VX_PROJECT_NAME -ErrorAction SilentlyContinue
    Remove-Item env:VX_PROJECT_ROOT -ErrorAction SilentlyContinue

    if (-not $NonDestructive) {
        # Self destruct
        Remove-Item function:Vx-Deactivate -ErrorAction SilentlyContinue
    }
}

"#,
    );

    // Save old environment (only if not already activated)
    output.push_str(
        r#"# Save current environment (only if not already activated)
if (-not $env:VX_DEV) {
    $global:_OLD_VX_PATH = $env:PATH

    # Save old prompt function
    if (Test-Path function:prompt) {
        $function:global:_old_vx_prompt = $function:prompt
    }
}

"#,
    );

    // Export PATH using single-quoted string for literal paths
    if !path_entries.is_empty() {
        let paths = path_entries.join(";");
        output.push_str(&format!(
            "$env:PATH = {} + ';' + $env:PATH\n",
            ps_literal(&paths)
        ));
    }

    // Export VX-specific environment variables
    output.push_str("\n# VX environment variables\n");
    output.push_str("$env:VX_DEV = '1'\n");

    // Export custom environment variables (filter out PATH)
    let project_name = env_vars.get("VX_PROJECT_NAME").cloned().unwrap_or_default();
    for (key, value) in env_vars {
        if key == "PATH" {
            continue; // Already handled
        }
        output.push_str(&format!("$env:{} = {}\n", key, ps_literal(value)));
    }

    // Update prompt to show vx environment
    if !project_name.is_empty()
        && project_name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-".contains(c))
    {
        output.push_str(&format!(
            r#"
# Update prompt to show vx environment
function global:prompt {{
    $previous_prompt = if (Test-Path function:global:_old_vx_prompt) {{
        & $function:_old_vx_prompt
    }} else {{
        "PS $($executionContext.SessionState.Path.CurrentLocation)$('>' * ($nestedPromptLevel + 1))"
    }}
    "({}[vx]) $($previous_prompt.TrimEnd()) "
}}
"#,
            project_name
        ));
    }

    output.push_str("\n# Type 'Vx-Deactivate' to exit the vx environment\n");

    output
}

fn generate_batch_export(path_entries: &[String], env_vars: &HashMap<String, String>) -> String {
    let mut output = String::new();

    // Header comment
    output.push_str("@REM VX Environment Activation Script for CMD\n");
    output
        .push_str("@REM Usage: vx dev --export --format batch > activate.bat && activate.bat\n\n");

    // Save old PATH (only if not already activated)
    output.push_str("@REM Save current environment\n");
    output.push_str("@if not defined VX_DEV (\n");
    output.push_str("    @set \"_OLD_VX_PATH=%PATH%\"\n");
    output.push_str("    @set \"_OLD_VX_PROMPT=%PROMPT%\"\n");
    output.push_str(")\n\n");

    // Export PATH
    if !path_entries.is_empty() {
        let paths = path_entries.join(";");
        output.push_str(&format!(
            "@set \"PATH={};%PATH%\"\n",
            paths.replace('%', "%%")
        ));
    }

    // Export VX-specific environment variables
    output.push_str("\n@REM VX environment variables\n");
    output.push_str("@set VX_DEV=1\n");

    // Export custom environment variables (filter out PATH)
    let project_name = env_vars.get("VX_PROJECT_NAME").cloned().unwrap_or_default();
    for (key, value) in env_vars {
        if key == "PATH" {
            continue; // Already handled
        }
        output.push_str(&format!("@set \"{}={}\"\n", key, value.replace('%', "%%")));
    }

    // Update prompt
    if !project_name.is_empty()
        && project_name
            .chars()
            .all(|c| c.is_alphanumeric() || " ._-".contains(c))
    {
        output.push_str(&format!(
            "\n@REM Update prompt\n@set \"PROMPT=({}[vx]) $P$G\"\n",
            project_name
        ));
    }

    // Add deactivate instructions
    output.push_str("\n@REM To deactivate, run: vx_deactivate.bat\n");
    output.push_str("@REM Or manually restore: set PATH=%_OLD_VX_PATH%\n");

    output
}

fn generate_github_actions_export(
    path_entries: &[String],
    env_vars: &HashMap<String, String>,
) -> String {
    let mut output = String::from("# VX GitHub Actions environment activation\n");
    for path in path_entries {
        output.push_str(&format!(
            "printf '%s\\n' {} >> \"$GITHUB_PATH\"\n",
            quote_arg(path)
        ));
    }
    if !path_entries.is_empty() {
        output.push_str(&format!(
            "export PATH={}:\"$PATH\"\n",
            quote_arg(&path_entries.join(":"))
        ));
    }
    for (key, value) in env_vars {
        let record = if value.contains(['\r', '\n']) {
            let mut delimiter = "VX_ENV_EOF".to_owned();
            while value.split(['\r', '\n']).any(|line| line == delimiter) {
                delimiter.push('_');
            }
            format!("{key}<<{delimiter}\n{value}\n{delimiter}")
        } else {
            format!("{key}={value}")
        };
        output.push_str(&format!(
            "printf '%s\\n' {} >> \"$GITHUB_ENV\"\n",
            quote_arg(&record)
        ));
        output.push_str(&format!("export {}={}\n", key, quote_arg(value)));
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(
            validate_exports(ExportFormat::GithubActions, &["a\nb".to_owned()], &vars).is_err()
        );
    }
}
