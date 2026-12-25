//! Command building and execution
//!
//! This module handles:
//! - Building the command to execute (with PATH debugging)
//! - Handling Windows .cmd/.bat files (using raw_arg for proper quoting)
//! - Running the command with timeout

use crate::Result;
use std::collections::HashMap;
use std::process::{ExitStatus, Stdio};
use tokio::process::Command;
use tracing::trace;

use super::pipeline::error::ExecuteError;

/// Build a command for execution.
///
/// When `use_filter` is `true`, stdout and stderr are set to `Stdio::piped()`
/// so the caller can drive [`vx_output_filter::stream::run_filtered_child`].
/// stdin is **always** inherited so interactive tools keep working.
/// When `use_filter` is `false` (default), all three streams are inherited.
pub fn build_command(
    resolution: &crate::resolver::ResolutionResult,
    args: &[String],
    runtime_env: &HashMap<String, String>,
    inherit_vx_path: bool,
    vx_tools_path: Option<String>,
) -> Result<Command> {
    build_command_inner(
        resolution,
        args,
        runtime_env,
        inherit_vx_path,
        vx_tools_path,
        false,
    )
}

/// Build a command for execution with an explicit `use_filter` flag.
pub fn build_command_with_filter(
    resolution: &crate::resolver::ResolutionResult,
    args: &[String],
    runtime_env: &HashMap<String, String>,
    inherit_vx_path: bool,
    vx_tools_path: Option<String>,
    use_filter: bool,
) -> Result<Command> {
    build_command_inner(
        resolution,
        args,
        runtime_env,
        inherit_vx_path,
        vx_tools_path,
        use_filter,
    )
}

fn build_command_inner(
    resolution: &crate::resolver::ResolutionResult,
    args: &[String],
    runtime_env: &HashMap<String, String>,
    inherit_vx_path: bool,
    vx_tools_path: Option<String>,
    use_filter: bool,
) -> Result<Command> {
    let executable = &resolution.executable;

    // On Windows, .cmd and .bat files need to be executed via cmd.exe
    // We use raw_arg to properly handle paths with spaces, because cmd.exe
    // doesn't follow standard CommandLineToArgvW escaping rules.
    //
    // The correct format for cmd /c with spaces is:
    //   cmd /c ""path with spaces" arg1 arg2"
    // The outer quotes are stripped by /c, leaving the inner quotes intact.
    #[cfg(windows)]
    let mut cmd = {
        // Resolve the actual executable to use on Windows.
        //
        // Some code paths (ExecPathCache, ResolutionCache, or edge cases in
        // directory search) may resolve to a bare Unix shell script (e.g.,
        // `npm` instead of `npm.cmd`).  Attempting to spawn a shell script
        // directly on Windows produces OS error 193 ("%1 is not a valid Win32
        // application").
        //
        // As a safety net we check: if the executable has no extension (or an
        // unknown extension), try `.cmd` / `.exe` variants in the same
        // directory.  If a variant exists, use that instead.
        let resolved = resolve_windows_executable(executable);
        let resolved_ref = resolved.as_deref().unwrap_or(executable.as_path());

        let ext = resolved_ref
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if ext == "cmd" || ext == "bat" {
            let mut c = Command::new("cmd.exe");
            c.arg("/c");

            // Build the complete command string with proper quoting
            // Format: ""path" args..." where outer quotes are stripped by /c
            let cmd_string = build_cmd_string(resolved_ref, &resolution.command_prefix, args);
            c.raw_arg(cmd_string);

            // Return early since we've already added all arguments via raw_arg
            return finalize_command(
                c,
                runtime_env,
                inherit_vx_path,
                vx_tools_path,
                resolution,
                use_filter,
            );
        } else {
            Command::new(resolved_ref)
        }
    };

    #[cfg(unix)]
    let mut cmd = {
        ensure_vx_store_executable_permission(executable)?;
        Command::new(executable)
    };

    #[cfg(all(not(windows), not(unix)))]
    let mut cmd = Command::new(executable);

    // Add command prefix if any (e.g., "msbuild" for dotnet)
    for prefix in &resolution.command_prefix {
        cmd.arg(prefix);
    }

    // Add user arguments
    cmd.args(args);

    finalize_command(
        cmd,
        runtime_env,
        inherit_vx_path,
        vx_tools_path,
        resolution,
        use_filter,
    )
}

#[cfg(unix)]
fn ensure_vx_store_executable_permission(executable: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if !executable.is_absolute() || !executable.is_file() {
        return Ok(());
    }

    let Ok(paths) = vx_paths::VxPaths::new() else {
        return Ok(());
    };

    if !executable.starts_with(&paths.store_dir) {
        return Ok(());
    }

    let metadata = std::fs::metadata(executable)?;
    let mode = metadata.permissions().mode();
    if mode & 0o111 != 0 {
        return Ok(());
    }

    let mut permissions = metadata.permissions();
    permissions.set_mode(mode | 0o111);
    std::fs::set_permissions(executable, permissions)?;
    trace!(
        "Restored execute permissions for vx-managed executable: {}",
        executable.display()
    );

    Ok(())
}

/// Resolve a Windows executable path, handling bare Unix scripts.
///
/// On Windows, some executables (e.g., `npm`, `npx`) ship as both a Unix shell
/// script (no extension) and a `.cmd` batch wrapper.  If the resolved path has
/// no known Windows-executable extension, this function checks for `.cmd`,
/// `.bat`, and `.exe` variants in the same directory and returns the first one
/// found.
///
/// Returns `None` if the executable already has a known extension or no better
/// variant exists (caller should use the original path).
#[cfg(windows)]
fn resolve_windows_executable(executable: &std::path::Path) -> Option<std::path::PathBuf> {
    // Only act on absolute paths (relative names go through PATH resolution)
    if !executable.is_absolute() {
        return None;
    }

    let ext = executable
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    // Already has a known Windows extension — nothing to do
    if matches!(ext.as_str(), "exe" | "cmd" | "bat" | "com" | "ps1") {
        return None;
    }

    // Try Windows-native extensions in priority order
    // .cmd first because tools like npm/npx use .cmd wrappers
    for try_ext in &["cmd", "exe", "bat"] {
        let variant = executable.with_extension(try_ext);
        if variant.is_file() {
            trace!(
                "resolve_windows_executable: {} → {} (resolved extensionless file)",
                executable.display(),
                variant.display()
            );
            return Some(variant);
        }
    }

    // No variant found — caller will use the original path
    None
}

/// Build a command string for cmd.exe /c with proper quoting
///
/// Format: ""path with spaces" arg1 "arg with spaces" arg2"
/// The outer quotes are needed because /c strips the first and last quote.
#[cfg(windows)]
fn build_cmd_string(
    executable: &std::path::Path,
    command_prefix: &[String],
    args: &[String],
) -> String {
    let mut parts = Vec::new();

    // Add executable (quote if contains spaces)
    let exe_str = executable.to_string_lossy();
    parts.push(quote_if_needed(&exe_str));

    // Add command prefix
    for prefix in command_prefix {
        parts.push(quote_if_needed(prefix));
    }

    // Add arguments
    for arg in args {
        parts.push(quote_if_needed(arg));
    }

    // Join with spaces
    parts.join(" ")
}

/// Quote a string if it contains spaces or special characters
#[cfg(windows)]
fn quote_if_needed(s: &str) -> String {
    // Characters that require quoting in cmd.exe
    let needs_quoting = s.contains(' ')
        || s.contains('"')
        || s.contains('&')
        || s.contains('|')
        || s.contains('<')
        || s.contains('>')
        || s.contains('^');

    if needs_quoting {
        // Escape any existing quotes by doubling them
        let escaped = s.replace('"', "\"\"");
        format!("\"{}\"", escaped)
    } else {
        s.to_string()
    }
}

/// Finalize command setup with environment variables and stdio
fn finalize_command(
    mut cmd: Command,
    runtime_env: &HashMap<String, String>,
    inherit_vx_path: bool,
    vx_tools_path: Option<String>,
    resolution: &crate::resolver::ResolutionResult,
    use_filter: bool,
) -> Result<Command> {
    // Build the final environment
    let mut final_env = runtime_env.clone();

    // If inherit_vx_path is enabled, prepend all vx-managed tool bin directories to PATH
    if inherit_vx_path && let Some(vx_path) = vx_tools_path {
        let current_path = final_env
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var("PATH").ok())
            .unwrap_or_default();

        let new_path = if current_path.is_empty() {
            vx_path
        } else {
            vx_paths::prepend_to_path(&current_path, &[vx_path])
        };

        final_env.retain(|k, _| !k.eq_ignore_ascii_case("PATH"));
        final_env.insert("PATH".to_string(), new_path);
        trace!("PATH includes vx-managed tools for {}", resolution.runtime);
    }

    // CRITICAL: Ensure essential system paths are always present in PATH
    // This is a safety net — even if upstream PATH construction has bugs,
    // child processes must always be able to find fundamental system executables
    // like cmd.exe (Windows) or sh/bash (Unix).
    {
        let current_path = final_env
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("PATH"))
            .map(|(_, v)| v.clone())
            .or_else(|| std::env::var("PATH").ok())
            .unwrap_or_default();

        let mut path_parts: Vec<String> = vx_paths::split_path(&current_path)
            .map(String::from)
            .collect();

        let essential_paths = essential_system_paths();
        let mut added_any = false;

        for essential in &essential_paths {
            let essential_lower = essential.to_lowercase();
            if !path_parts
                .iter()
                .any(|p| p.to_lowercase() == essential_lower)
                && std::path::Path::new(essential).exists()
            {
                path_parts.push(essential.clone());
                added_any = true;
            }
        }

        if added_any {
            let new_path = std::env::join_paths(&path_parts)
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or(current_path);
            final_env.retain(|k, _| !k.eq_ignore_ascii_case("PATH"));
            final_env.insert("PATH".to_string(), new_path);
            trace!("Added essential system paths for child processes");
        }
    }

    // CRITICAL: Ensure essential Windows system environment variables are present.
    // When runtime_env contains explicit env vars, cmd.env() overwrites only those keys
    // while inheriting the rest from the parent process. However, some tools (e.g.,
    // node-gyp, python subprocess) rely on variables like SYSTEMROOT, COMSPEC, PATHEXT
    // to locate system executables (cmd.exe, powershell.exe). If any upstream code
    // accidentally clears or filters these, child processes break with errors like
    // "'cmd' is not recognized as an internal or external command".
    #[cfg(windows)]
    {
        for var_name in WINDOWS_ESSENTIAL_ENV_VARS {
            if !final_env.keys().any(|k| k.eq_ignore_ascii_case(var_name))
                && let Ok(value) = std::env::var(var_name)
            {
                final_env.insert(var_name.to_string(), value);
            }
        }
    }

    // Ensure vx executable's own directory is in PATH
    // This allows sub-processes (e.g., just recipes calling `vx npm ci`) to find vx
    if let Ok(current_exe) = std::env::current_exe()
        && let Some(exe_dir) = current_exe.parent()
    {
        let exe_dir_str = exe_dir.to_string_lossy().to_string();
        let current_path = final_env.get("PATH").cloned().unwrap_or_default();
        if !current_path
            .to_lowercase()
            .contains(&exe_dir_str.to_lowercase())
        {
            let sep = if cfg!(windows) { ";" } else { ":" };
            let new_path = if current_path.is_empty() {
                exe_dir_str
            } else {
                format!("{}{}{}", current_path, sep, exe_dir_str)
            };
            final_env.insert("PATH".to_string(), new_path);
        }
    }

    // Inject environment variables
    if !final_env.is_empty() {
        trace!(
            "injecting {} env vars for {}",
            final_env.len(),
            resolution.runtime
        );
        for (key, value) in &final_env {
            cmd.env(key, value);
        }
    }

    // stdio: stdin is always inherited (keyboards must work even in compact mode).
    // When use_filter is true, pipe stdout/stderr so the caller can apply filtering.
    cmd.stdin(Stdio::inherit());
    if use_filter {
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
    } else {
        cmd.stdout(Stdio::inherit());
        cmd.stderr(Stdio::inherit());
    }

    Ok(cmd)
}

/// Essential Windows environment variables that must always be present
/// for child processes to function correctly.
///
/// Without these, fundamental operations like `cmd /c "..."` or PowerShell
/// script execution will fail because the system cannot locate executables.
#[cfg(windows)]
const WINDOWS_ESSENTIAL_ENV_VARS: &[&str] = &[
    "SYSTEMROOT",             // C:\Windows — needed for cmd.exe, system DLLs
    "SYSTEMDRIVE",            // C: — base drive letter
    "WINDIR",                 // C:\Windows — legacy alias for SYSTEMROOT
    "COMSPEC",                // C:\Windows\System32\cmd.exe — default command processor
    "PATHEXT",                // .COM;.EXE;.BAT;.CMD;... — executable extensions
    "OS",                     // Windows_NT — OS identification
    "PROCESSOR_ARCHITECTURE", // AMD64/ARM64 — needed by build tools
    "NUMBER_OF_PROCESSORS",   // CPU count — used by parallel builds
];

/// Get essential system paths that must always be present in PATH.
///
/// These paths contain fundamental system executables (cmd.exe, powershell, sh, etc.)
/// that child processes expect to find.
fn essential_system_paths() -> Vec<String> {
    let mut paths = Vec::new();

    #[cfg(windows)]
    {
        // Try SYSTEMROOT env var first, fall back to hardcoded paths
        let system_root = std::env::var("SYSTEMROOT").unwrap_or_else(|_| r"C:\Windows".to_string());

        // System32 — contains cmd.exe, powershell.exe, and most system utilities
        let system32 = format!(r"{}\System32", system_root);
        paths.push(system32.clone());

        // Wbem — Windows Management Instrumentation tools
        paths.push(format!(r"{}\Wbem", system32));

        // Windows PowerShell 5.x
        paths.push(format!(r"{}\WindowsPowerShell\v1.0", system32));

        // SYSTEMROOT itself (contains some executables)
        paths.push(system_root);

        // PowerShell 7+ (if installed)
        if let Ok(pf) = std::env::var("ProgramFiles") {
            let ps7 = format!(r"{}\PowerShell\7", pf);
            if std::path::Path::new(&ps7).exists() {
                paths.push(ps7);
            }
        }
    }

    #[cfg(unix)]
    {
        paths.extend([
            "/bin".to_string(),
            "/usr/bin".to_string(),
            "/usr/local/bin".to_string(),
        ]);
    }

    paths
}

/// Run the command and return its status
pub async fn run_command(
    cmd: &mut Command,
    timeout: Option<std::time::Duration>,
) -> Result<ExitStatus> {
    let status = if let Some(timeout) = timeout {
        tokio::time::timeout(timeout, cmd.status())
            .await
            .map_err(|_| ExecuteError::Timeout {
                seconds: timeout.as_secs(),
            })??
    } else {
        cmd.status().await?
    };

    Ok(status)
}
