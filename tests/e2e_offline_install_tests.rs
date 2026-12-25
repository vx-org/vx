use std::fs;
use std::process::Command;

use rstest::rstest;

#[rstest]
#[case("offline-bundle-probe@1.0.0")]
#[case("offline-bundle-probe")]
fn offline_cache_miss_does_not_request_versions_or_assets(#[case] runtime: &str) {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("project");
    let provider = project.join(".vx/providers/offline-bundle-probe");
    fs::create_dir_all(&provider).unwrap();
    fs::write(project.join("vx.toml"), "[tools]\n").unwrap();
    fs::write(
        provider.join("provider.star"),
        r#"
load("@vx//stdlib:provider.star", "runtime_def")
name = "offline-bundle-probe"
runtimes = [runtime_def("offline-bundle-probe")]

def fetch_versions(_ctx):
    fail("unexpected version lookup during offline execution")

def download_url(_ctx, _version):
    fail("unexpected download during offline execution")
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_vx"))
        .current_dir(&project)
        .env("VX_HOME", temp.path().join("home"))
        .args(["--cache-mode", "offline", runtime, "--version"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("Offline cache miss"), "{stderr}");
}
