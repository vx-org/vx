//! End-to-end tests for pinned Rez asset digest verification through the full
//! StarlarkProvider -> ManifestDrivenRuntime -> RealHttpClient/RealInstaller ->
//! is_installed -> prepare_execution (Rez activation) pipeline.

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};
use vx_cache::{CacheLookupResult, DownloadCache};
use vx_runtime::{
    ExecutionContext, RealCommandExecutor, RealFileSystem, RealPathProvider, RuntimeContext,
};
use vx_runtime_http::{RealHttpClient, RealInstaller};
use vx_starlark::provider::build_runtimes;

const TOOL: &str = "reztool";
const VERSION: &str = "1.0.0";

fn host_platform() -> &'static str {
    match std::env::consts::OS {
        "macos" => "osx",
        platform => platform,
    }
}

fn host_architecture() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm_64",
        architecture => architecture,
    }
}

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "reztool.exe"
    } else {
        "reztool"
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn build_rez_bundle_zip() -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut output);
    let options = zip::write::SimpleFileOptions::default();

    zip.start_file(format!("{TOOL}/{VERSION}/package.py"), options)
        .unwrap();
    zip.write_all(
        format!(
            "name = \"{TOOL}\"\nversion = \"{VERSION}\"\n\ndef commands():\n    env.PATH.prepend(\"{{root}}/bin\")\n    env.VX_E2E_REZ = \"verified\"\n"
        )
        .as_bytes(),
    )
    .unwrap();

    zip.start_file(format!("platform/{}/package.py", host_platform()), options)
        .unwrap();
    zip.write_all(format!("name = \"platform\"\nversion = \"{}\"\n", host_platform()).as_bytes())
        .unwrap();

    zip.start_file(format!("arch/{}/package.py", host_architecture()), options)
        .unwrap();
    zip.write_all(format!("name = \"arch\"\nversion = \"{}\"\n", host_architecture()).as_bytes())
        .unwrap();

    #[cfg(unix)]
    let exe_options = options.unix_permissions(0o755);
    #[cfg(windows)]
    let exe_options = options;
    zip.start_file(format!("{TOOL}/{VERSION}/bin/{}", exe_name()), exe_options)
        .unwrap();
    #[cfg(windows)]
    zip.write_all(&std::fs::read(std::env::current_exe().unwrap()).unwrap())
        .unwrap();
    #[cfg(unix)]
    zip.write_all(b"#!/bin/sh\nexit 0\n").unwrap();

    zip.finish().unwrap();
    output.into_inner()
}

struct LocalAssetServer {
    base_url: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl LocalAssetServer {
    fn start(archive: Vec<u8>, sidecar_digest: String, index_digest: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let base_url = format!("http://{addr}");
        let asset_name = format!("{TOOL}-{VERSION}.zip");
        let sidecar = format!("{sidecar_digest}  {asset_name}\n").into_bytes();
        let index = serde_json::json!({
            "assets": [
                {
                    "download_url": format!("{base_url}/{asset_name}"),
                    "sha256": index_digest,
                }
            ]
        })
        .to_string()
        .into_bytes();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_clone.load(Ordering::SeqCst) {
                let Ok((mut stream, _)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut request = Vec::new();
                let mut buffer = [0u8; 1024];
                while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                    let Ok(count) = stream.read(&mut buffer) else {
                        break;
                    };
                    if count == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..count]);
                }
                let first_line = String::from_utf8_lossy(&request)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let (body, content_type) = if path == format!("/{asset_name}") {
                    (Some(archive.as_slice()), "application/zip")
                } else if path == format!("/{asset_name}.sha256") {
                    (Some(sidecar.as_slice()), "text/plain")
                } else if path == "/index.json" {
                    (Some(index.as_slice()), "application/json")
                } else {
                    (None, "text/plain")
                };
                if let Some(body) = body {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: {content_type}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(body);
                } else {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                }
            }
        });

        Self {
            base_url,
            stop,
            handle: Some(handle),
        }
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LocalAssetServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn starlark_provider_script(base_url: &str, repository: &std::path::Path) -> String {
    let repo_escaped = repository.to_string_lossy().replace('\\', "/");
    let asset_name = format!("{TOOL}-{VERSION}.zip");
    let exe = format!("{TOOL}/{VERSION}/bin/{}", exe_name());
    format!(
        r#"
name = "{TOOL}"
description = "Rez integrity e2e test provider"
ecosystem = "devtools"

def download_url(_ctx, version):
    url = "{base_url}/{asset_name}"
    return {{
        "__type": "rez_bundle_asset",
        "supported": True,
        "tool": "{TOOL}",
        "version": version,
        "rez_platform": "{rez_platform}",
        "architecture": "{rez_arch}",
        "url": url,
        "checksum_url": url + ".sha256",
        "index_url": "{base_url}/index.json",
        "bundle_schema_version": 1,
    }}

def install_layout(_ctx, version):
    return {{
        "type": "archive",
        "executable_paths": ["{exe}"],
        "required_paths": [
            "{TOOL}/{{}}/package.py".format(version),
            "platform/{rez_platform}/package.py",
            "arch/{rez_arch}/package.py",
        ],
    }}

def rez_bundle(ctx, version):
    return {{
        "__type": "rez_bundle_request",
        "enabled": True,
        "bundle_schema_version": 1,
        "repository": "{repo_escaped}",
        "requirements": [
            "{TOOL}-{{}}".format(version),
            "platform-{rez_platform}",
            "arch-{rez_arch}",
        ],
        "program": "{TOOL}",
        "asset": download_url(ctx, version),
    }}
"#,
        rez_platform = host_platform(),
        rez_arch = host_architecture(),
    )
}

fn make_context(base_dir: &std::path::Path, cache_dir: &std::path::Path) -> RuntimeContext {
    RuntimeContext::new(
        Arc::new(RealPathProvider::with_base_dir(base_dir)),
        Arc::new(RealHttpClient::new()),
        Arc::new(RealFileSystem::new()),
        Arc::new(RealInstaller::with_download_cache(cache_dir.to_path_buf())),
    )
}

fn exec_context() -> ExecutionContext {
    ExecutionContext {
        working_dir: None,
        env: HashMap::new(),
        capture_output: false,
        timeout: None,
        executor: Arc::new(RealCommandExecutor),
    }
}

#[tokio::test]
async fn test_rez_asset_e2e_install_offline_reuse_and_receipt_gating() {
    let temp = tempfile::tempdir().unwrap();
    let cache_dir = temp.path().join("cache");
    let ctx = make_context(temp.path(), &cache_dir);
    let install_dir = ctx.paths.version_store_dir(TOOL, VERSION);

    let archive = build_rez_bundle_zip();
    let digest = sha256_hex(&archive);
    let mut server = LocalAssetServer::start(archive, digest.clone(), digest);
    let script = starlark_provider_script(&server.base_url, &install_dir);
    let runtime = build_runtimes(TOOL, script, None::<String>)
        .into_iter()
        .next()
        .unwrap();

    // 1. Cold install verifies sidecar + index digests and writes .vx-rez-artifact.json.
    let result = runtime.install(VERSION, &ctx).await.unwrap();
    assert!(result.success);
    assert!(install_dir.join(".vx-rez-artifact.json").is_file());
    assert!(runtime.is_installed(VERSION, &ctx).await.unwrap());
    assert!(
        runtime
            .get_executable_path_for_version(VERSION, &ctx)
            .await
            .unwrap()
            .is_some()
    );

    // 2. Stop the HTTP server: reuse and Rez activation must still work offline.
    server.stop();
    assert!(runtime.is_installed(VERSION, &ctx).await.unwrap());
    assert!(
        runtime
            .get_executable_path_for_version(VERSION, &ctx)
            .await
            .unwrap()
            .is_some()
    );
    let reused = runtime.install(VERSION, &ctx).await.unwrap();
    assert!(reused.already_installed);

    let prepared = runtime
        .prepare_execution(VERSION, &exec_context())
        .await
        .expect("verified Rez bundle must activate offline");
    assert!(prepared.proxy_ready);
    assert_eq!(
        prepared.env_vars.get("VX_E2E_REZ").map(String::as_str),
        Some("verified")
    );

    // 3. Tampering or removing the receipt blocks cache reuse, exe lookup, and activation.
    let receipt_path = install_dir.join(".vx-rez-artifact.json");
    let valid_receipt = std::fs::read_to_string(&receipt_path).unwrap();
    std::fs::write(&receipt_path, r#"{"schema_version":1,"sha256":"tampered"}"#).unwrap();
    assert!(!runtime.is_installed(VERSION, &ctx).await.unwrap());
    assert!(
        runtime
            .get_executable_path_for_version(VERSION, &ctx)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        runtime
            .prepare_execution(VERSION, &exec_context())
            .await
            .is_err()
    );

    std::fs::remove_file(&receipt_path).unwrap();
    assert!(!runtime.is_installed(VERSION, &ctx).await.unwrap());
    assert!(
        runtime
            .prepare_execution(VERSION, &exec_context())
            .await
            .is_err()
    );

    // Restore valid receipt and verify offline activation returns.
    std::fs::write(&receipt_path, valid_receipt).unwrap();
    assert!(runtime.is_installed(VERSION, &ctx).await.unwrap());
    assert!(
        runtime
            .prepare_execution(VERSION, &exec_context())
            .await
            .unwrap()
            .proxy_ready
    );
}

#[tokio::test]
async fn test_rez_asset_e2e_rejects_digest_mismatch_without_polluting_cache_or_store() {
    let archive = build_rez_bundle_zip();
    let good = sha256_hex(&archive);
    let bad = "0".repeat(64);

    for (label, sidecar_digest, index_digest) in [
        ("sidecar_mismatch", bad.clone(), bad.clone()),
        ("index_mismatch", good.clone(), bad.clone()),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let cache_dir = temp.path().join("cache");
        let ctx = make_context(temp.path(), &cache_dir);
        let install_dir = ctx.paths.version_store_dir(TOOL, VERSION);

        let server = LocalAssetServer::start(archive.clone(), sidecar_digest, index_digest);
        let asset_url = format!("{}/{TOOL}-{VERSION}.zip", server.base_url);
        let script = starlark_provider_script(&server.base_url, &install_dir);
        let runtime = build_runtimes(TOOL, script, None::<String>)
            .into_iter()
            .next()
            .unwrap();

        let err = runtime.install(VERSION, &ctx).await.unwrap_err();
        assert!(
            err.to_string().contains("mismatch")
                || err.to_string().contains("does not match expected SHA-256"),
            "unexpected error for {label}: {err}"
        );
        assert!(
            !install_dir.exists(),
            "{label} must not leave an install directory behind"
        );
        assert!(
            matches!(
                DownloadCache::new(cache_dir).lookup(&asset_url),
                CacheLookupResult::Miss
            ),
            "{label} must not pollute download cache"
        );
    }
}

#[tokio::test]
async fn test_rez_asset_e2e_reinstall_restores_tampered_payload_after_receipt_loss() {
    let temp = tempfile::tempdir().unwrap();
    let cache_dir = temp.path().join("cache");
    let ctx = make_context(temp.path(), &cache_dir);
    let install_dir = ctx.paths.version_store_dir(TOOL, VERSION);
    let package_py = install_dir.join(TOOL).join(VERSION).join("package.py");
    let exe_path = install_dir
        .join(TOOL)
        .join(VERSION)
        .join("bin")
        .join(exe_name());
    let receipt_path = install_dir.join(".vx-rez-artifact.json");

    let archive = build_rez_bundle_zip();
    let digest = sha256_hex(&archive);
    let _server = LocalAssetServer::start(archive, digest.clone(), digest.clone());
    let script = starlark_provider_script(&_server.base_url, &install_dir);
    let runtime = build_runtimes(TOOL, script, None::<String>)
        .into_iter()
        .next()
        .unwrap();

    let initial = runtime.install(VERSION, &ctx).await.unwrap();
    assert!(initial.success);
    let authentic_package_py = std::fs::read_to_string(&package_py).unwrap();
    let authentic_exe = std::fs::read(&exe_path).unwrap();

    for scenario in ["corrupted_receipt", "missing_receipt"] {
        std::fs::write(
            &package_py,
            "name = \"reztool\"\nversion = \"1.0.0\"\ntampered = True\n",
        )
        .unwrap();
        std::fs::write(&exe_path, b"tampered payload").unwrap();
        match scenario {
            "corrupted_receipt" => {
                std::fs::write(&receipt_path, r#"{"schema_version":1,"sha256":"bad"}"#).unwrap();
            }
            "missing_receipt" => {
                std::fs::remove_file(&receipt_path).unwrap();
            }
            _ => unreachable!(),
        }

        assert!(!runtime.is_installed(VERSION, &ctx).await.unwrap());
        let reinstalled = runtime.install(VERSION, &ctx).await.unwrap();
        assert!(reinstalled.success, "{scenario} must trigger reinstall");
        assert!(
            !reinstalled.already_installed,
            "{scenario} must not reuse tampered install"
        );
        assert_eq!(
            std::fs::read_to_string(&package_py).unwrap(),
            authentic_package_py,
            "{scenario} must replace tampered package.py with verified archive"
        );
        assert_eq!(
            std::fs::read(&exe_path).unwrap(),
            authentic_exe,
            "{scenario} must replace tampered executable with verified archive"
        );
        let receipt_json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&receipt_path).unwrap()).unwrap();
        assert_eq!(receipt_json["sha256"].as_str(), Some(digest.as_str()));
        assert!(runtime.is_installed(VERSION, &ctx).await.unwrap());
        let prepared = runtime
            .prepare_execution(VERSION, &exec_context())
            .await
            .expect("reinstalled verified bundle must activate");
        assert_eq!(
            prepared.env_vars.get("VX_E2E_REZ").map(String::as_str),
            Some("verified")
        );
    }
}

#[tokio::test]
async fn test_rez_asset_e2e_enforces_receipt_gate_without_rez_bundle_hook() {
    let temp = tempfile::tempdir().unwrap();
    let cache_dir = temp.path().join("cache");
    let ctx = make_context(temp.path(), &cache_dir);
    let install_dir = ctx.paths.version_store_dir(TOOL, VERSION);
    let asset_name = format!("{TOOL}-{VERSION}.zip");
    let exe = format!("{TOOL}/{VERSION}/bin/{}", exe_name());

    let archive = build_rez_bundle_zip();
    let digest = sha256_hex(&archive);
    let mut server = LocalAssetServer::start(archive, digest.clone(), digest);
    // Provider returns rez_bundle_asset from download_url() without exporting rez_bundle().
    let script = format!(
        r#"
name = "{TOOL}"
description = "Rez integrity provider without rez_bundle hook"
ecosystem = "devtools"

def download_url(_ctx, version):
    url = "{base_url}/{asset_name}"
    return {{
        "__type": "rez_bundle_asset",
        "supported": True,
        "tool": "{TOOL}",
        "version": version,
        "rez_platform": "{rez_platform}",
        "architecture": "{rez_arch}",
        "url": url,
        "checksum_url": url + ".sha256",
        "index_url": "{base_url}/index.json",
        "bundle_schema_version": 1,
    }}

def install_layout(_ctx, version):
    return {{
        "type": "archive",
        "executable_paths": ["{exe}"],
        "required_paths": [
            "{TOOL}/{{}}/package.py".format(version),
            "platform/{rez_platform}/package.py",
            "arch/{rez_arch}/package.py",
        ],
    }}
"#,
        base_url = server.base_url,
        rez_platform = host_platform(),
        rez_arch = host_architecture(),
    );
    let runtime = build_runtimes(TOOL, script, None::<String>)
        .into_iter()
        .next()
        .unwrap();

    let result = runtime.install(VERSION, &ctx).await.unwrap();
    assert!(result.success);
    server.stop();

    let receipt_path = install_dir.join(".vx-rez-artifact.json");
    assert!(receipt_path.is_file());
    assert!(runtime.is_installed(VERSION, &ctx).await.unwrap());
    assert!(
        runtime
            .get_executable_path_for_version(VERSION, &ctx)
            .await
            .unwrap()
            .is_some()
    );

    std::fs::write(&receipt_path, r#"{"schema_version":1,"sha256":"tampered"}"#).unwrap();
    assert!(!runtime.is_installed(VERSION, &ctx).await.unwrap());
    assert!(
        runtime
            .get_executable_path_for_version(VERSION, &ctx)
            .await
            .unwrap()
            .is_none()
    );

    std::fs::remove_file(&receipt_path).unwrap();
    assert!(!runtime.is_installed(VERSION, &ctx).await.unwrap());
    assert!(
        runtime
            .get_executable_path_for_version(VERSION, &ctx)
            .await
            .unwrap()
            .is_none()
    );
}
