//! End-to-end CLI tests for explicitly configured Rez runtime artifact sources.
//!
//! Verifies:
//! - Same upstream version (`3.7.9`) from two distinct builds/sources (local `file://`
//!   repository and authenticated HTTP server via `token_env`) coexisting in isolated
//!   store paths without collision.
//! - Zero credential leakage into `vx.lock`, `.vx-rez-artifact.json`, or CLI output,
//!   and rejection of embedded URL credentials.
//! - Offline activation after the remote artifact server stops.
//! - Portable `vx.lock` generation (`vx lock` / `vx lock --check`) and clean-machine
//!   reproducibility without machine-local paths.
//! - Clear failure with zero silent fallback on bad SHA-256 digests or missing
//!   platform/architecture variants.
//! - Restoring default provider behavior when an explicit source is cleared/removed.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};

fn binary_name() -> &'static str {
    if cfg!(windows) { "vx.exe" } else { "vx" }
}

fn vx_bin() -> PathBuf {
    let candidate = std::env::var_os("VX_BINARY")
        .map(PathBuf::from)
        .or_else(|| option_env!("CARGO_BIN_EXE_vx").map(PathBuf::from))
        .unwrap_or_else(|| {
            let test_executable = std::env::current_exe().unwrap();
            let local = test_executable
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join(binary_name());
            let artifact = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../bin")
                .join(binary_name());
            let candidates = if std::env::var_os("CI").is_some() {
                [artifact, local]
            } else {
                [local, artifact]
            };
            candidates
                .iter()
                .find(|path| path.is_file())
                .cloned()
                .unwrap_or_else(|| {
                    panic!(
                        "candidate vx binary missing from {candidates:?}; build vx or set VX_BINARY"
                    )
                })
        });
    assert!(
        candidate.is_file(),
        "candidate vx is missing: {}",
        candidate.display()
    );
    candidate
}

fn python_rez_target_supported() -> bool {
    cfg!(target_arch = "x86_64")
        && (cfg!(target_os = "windows") || cfg!(target_os = "macos") || cfg!(target_os = "linux"))
}

fn host_rez_target() -> (&'static str, &'static str, &'static str) {
    let rez_platform = if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else {
        "linux"
    };
    let rez_arch = if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "arm_64"
    } else {
        panic!("unsupported test host architecture")
    };
    let triple = match (rez_platform, rez_arch) {
        ("windows", "x86_64") => "x86_64-pc-windows-msvc",
        ("windows", "arm_64") => "aarch64-pc-windows-msvc",
        ("linux", "x86_64") => "x86_64-unknown-linux-gnu",
        ("linux", "arm_64") => "aarch64-unknown-linux-gnu",
        ("osx", "x86_64") => "x86_64-apple-darwin",
        ("osx", "arm_64") => "aarch64-apple-darwin",
        _ => panic!("unsupported test host target"),
    };
    (rez_platform, rez_arch, triple)
}

/// Wrap raw tar bytes in a valid RFC 8878 Zstandard frame using uncompressed Raw_Blocks.
/// Decodes identically through `libzstd` without adding external test dependencies.
fn wrap_tar_in_zstd_raw_frame(tar_bytes: &[u8]) -> Vec<u8> {
    const MAX_BLOCK_SIZE: usize = 128 * 1024;
    let mut out = Vec::with_capacity(tar_bytes.len() + 32);
    // Zstandard frame magic number (0xFD2FB528 LE)
    out.extend_from_slice(&[0x28, 0xB5, 0x2F, 0xFD]);
    // Frame_Header_Descriptor: FCS_Field_Size=4 (bits 7..6 = 10), Single_Segment_Flag=1 (bit 5 = 1)
    out.push(0xA0);
    out.extend_from_slice(&(tar_bytes.len() as u32).to_le_bytes());

    if tar_bytes.is_empty() {
        // Single empty last Raw_Block
        out.extend_from_slice(&[0x01, 0x00, 0x00]);
        return out;
    }

    let chunks: Vec<&[u8]> = tar_bytes.chunks(MAX_BLOCK_SIZE).collect();
    for (idx, chunk) in chunks.iter().enumerate() {
        let is_last = u32::from(idx + 1 == chunks.len());
        // Block_Type = 0 (Raw_Block), Block_Size = chunk.len()
        let block_header = ((chunk.len() as u32) << 3) | is_last;
        out.push((block_header & 0xFF) as u8);
        out.push(((block_header >> 8) & 0xFF) as u8);
        out.push(((block_header >> 16) & 0xFF) as u8);
        out.extend_from_slice(chunk);
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn append_tar_file(
    builder: &mut tar::Builder<Vec<u8>>,
    rel_path: &str,
    contents: &[u8],
    mode: u32,
) {
    let mut header = tar::Header::new_gnu();
    header.set_size(contents.len() as u64);
    header.set_mode(mode);
    header.set_mtime(1_700_000_000);
    header.set_cksum();
    builder
        .append_data(&mut header, rel_path, contents)
        .expect("append tar entry");
}

/// Build a complete, runnable schema-v1 Rez bundle `.rez.tar.zst` + `index.json` + `.sha256`
/// inside `repo_dir/<release_tag>/`.
fn write_synthetic_python_rez_release(
    repo_dir: &Path,
    version: &str,
    release_tag: &str,
    build_label: &str,
    rez_platform: &str,
    rez_arch: &str,
    triple: &str,
) -> (PathBuf, String) {
    let release_dir = repo_dir.join(release_tag);
    std::fs::create_dir_all(&release_dir).expect("create release dir");

    let mut tar_builder = tar::Builder::new(Vec::new());

    let platform_pkg = format!("name = \"platform\"\nversion = \"{rez_platform}\"\n",);
    append_tar_file(
        &mut tar_builder,
        &format!("platform/{rez_platform}/package.py"),
        platform_pkg.as_bytes(),
        0o644,
    );

    let arch_pkg = format!("name = \"arch\"\nversion = \"{rez_arch}\"\n",);
    append_tar_file(
        &mut tar_builder,
        &format!("arch/{rez_arch}/package.py"),
        arch_pkg.as_bytes(),
        0o644,
    );

    let python_pkg = format!(
        r#"name = "python"
version = "{version}"

variants = [
    ["platform-{rez_platform}", "arch-{rez_arch}"],
]

def commands():
    env.PATH.prepend("{{root}}/payload/bin")
    env.VX_REZ_BUILD_MARKER = "{build_label}"
"#
    );
    append_tar_file(
        &mut tar_builder,
        &format!("python/{version}/package.py"),
        python_pkg.as_bytes(),
        0o644,
    );

    let variant_prefix = format!("python/{version}/platform-{rez_platform}/arch-{rez_arch}");
    if cfg!(windows) {
        let script = format!(
            "@echo off\r\nif \"%~1\"==\"-m\" if \"%~2\"==\"pip\" (\r\n  echo pip 20.2.2 from {build_label} [marker=%VX_REZ_BUILD_MARKER%]\r\n  exit /b 0\r\n)\r\necho Python {version} [{build_label}] marker=%VX_REZ_BUILD_MARKER%\r\n"
        );
        append_tar_file(
            &mut tar_builder,
            &format!("{variant_prefix}/payload/bin/python.cmd"),
            script.as_bytes(),
            0o755,
        );
    } else {
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"-m\" ] && [ \"$2\" = \"pip\" ]; then\n  echo \"pip 20.2.2 from {build_label} [marker=${{VX_REZ_BUILD_MARKER}}]\"\n  exit 0\nfi\necho \"Python {version} [{build_label}] marker=${{VX_REZ_BUILD_MARKER}}\"\n"
        );
        append_tar_file(
            &mut tar_builder,
            &format!("{variant_prefix}/payload/bin/python"),
            script.as_bytes(),
            0o755,
        );
    }

    let tar_bytes = tar_builder.into_inner().expect("finish tar");
    let zst_bytes = wrap_tar_in_zstd_raw_frame(&tar_bytes);
    let digest = sha256_hex(&zst_bytes);

    let asset_name = format!("python-{version}-{triple}.rez.tar.zst");
    let asset_path = release_dir.join(&asset_name);
    std::fs::write(&asset_path, &zst_bytes).expect("write .rez.tar.zst");
    std::fs::write(
        release_dir.join(format!("{asset_name}.sha256")),
        format!("{digest}  {asset_name}\n"),
    )
    .expect("write .sha256 sidecar");

    let index_json = serde_json::json!({
        "schema_version": 1,
        "release_tag": release_tag,
        "bundles": [
            {
                "tool": "python",
                "version": version,
                "platform": rez_platform,
                "arch": rez_arch,
                "triple": triple,
                "bundle_schema_version": 1,
                "package_root": format!("python/{version}"),
                "asset_name": asset_name,
                "sha256": digest,
                "size": zst_bytes.len(),
            }
        ]
    });
    std::fs::write(
        release_dir.join("index.json"),
        serde_json::to_string_pretty(&index_json).unwrap(),
    )
    .expect("write index.json");

    (asset_path, digest)
}

const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;

enum HttpHeaderRead {
    Complete(String),
    TooLarge,
    Incomplete,
}

fn read_http_request_headers(stream: &mut TcpStream) -> HttpHeaderRead {
    let mut request = Vec::new();
    let mut buffer = [0u8; 1024];
    loop {
        if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            return HttpHeaderRead::Complete(String::from_utf8_lossy(&request[..end]).into_owned());
        }
        let remaining = MAX_HTTP_HEADER_BYTES.saturating_sub(request.len());
        if remaining == 0 {
            return HttpHeaderRead::TooLarge;
        }
        let to_read = remaining.min(buffer.len());
        match stream.read(&mut buffer[..to_read]) {
            Ok(0) => return HttpHeaderRead::Incomplete,
            Ok(count) => request.extend_from_slice(&buffer[..count]),
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return HttpHeaderRead::Incomplete,
        }
    }
}

/// Start a minimal static file HTTP server serving `root_dir`, optionally requiring
/// `Authorization: Bearer <token>`.
struct StaticAuthServer {
    base_url: String,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl StaticAuthServer {
    fn start(root_dir: PathBuf, required_bearer: Option<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind HTTP server");
        listener
            .set_nonblocking(true)
            .expect("set_nonblocking on listener");
        let addr = listener.local_addr().expect("local_addr");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_flag.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // On Windows, accepted sockets inherit nonblocking mode from the
                        // listener; switch back to blocking I/O with bounded timeouts.
                        if stream.set_nonblocking(false).is_err() {
                            continue;
                        }
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        let req = match read_http_request_headers(&mut stream) {
                            HttpHeaderRead::Complete(headers) => headers,
                            HttpHeaderRead::TooLarge => {
                                let body = b"{\"error\":\"request headers too large\"}";
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(body);
                                let _ = stream.flush();
                                let _ = stream.shutdown(std::net::Shutdown::Write);
                                continue;
                            }
                            HttpHeaderRead::Incomplete => continue,
                        };
                        let mut lines = req.lines();
                        let Some(request_line) = lines.next() else {
                            continue;
                        };
                        let path_part = request_line
                            .split_whitespace()
                            .nth(1)
                            .unwrap_or("/")
                            .split('?')
                            .next()
                            .unwrap_or("/");

                        if let Some(ref token) = required_bearer {
                            let expected = format!("Bearer {token}");
                            let authorized = req.lines().any(|line| {
                                line.split_once(':').is_some_and(|(k, v)| {
                                    k.trim().eq_ignore_ascii_case("Authorization")
                                        && v.trim() == expected
                                })
                            });
                            if !authorized {
                                let body = b"{\"error\":\"missing or invalid bearer token\"}";
                                let _ = write!(
                                    stream,
                                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    body.len()
                                );
                                let _ = stream.write_all(body);
                                let _ = stream.flush();
                                let _ = stream.shutdown(std::net::Shutdown::Write);
                                continue;
                            }
                        }

                        let rel = path_part.trim_start_matches('/');
                        let file_path = root_dir.join(rel);
                        if file_path.is_file()
                            && let Ok(bytes) = std::fs::read(&file_path)
                        {
                            let content_type = if rel.ends_with(".json") {
                                "application/json"
                            } else if rel.ends_with(".sha256") {
                                "text/plain"
                            } else {
                                "application/octet-stream"
                            };
                            let _ = write!(
                                stream,
                                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                bytes.len()
                            );
                            let _ = stream.write_all(&bytes);
                        } else {
                            let body = b"not found";
                            let _ = write!(
                                stream,
                                "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(body);
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(15));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            base_url: format!("http://{addr}"),
            stop,
            handle: Some(handle),
        }
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for StaticAuthServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_vx(
    cwd: &Path,
    vx_home: &Path,
    args: &[&str],
    extra_env: &HashMap<&str, &str>,
    removed_env: &[&str],
) -> Output {
    let mut cmd = Command::new(vx_bin());
    cmd.current_dir(cwd)
        .args(args)
        .env("VX_HOME", vx_home)
        .env("VX_NO_UPDATE_CHECK", "1")
        .env("NO_COLOR", "1");
    for key in removed_env {
        cmd.env_remove(key);
    }
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn vx binary")
}

fn combined_output(out: &Output) -> String {
    format!(
        "STDOUT:\n{}\nSTDERR:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn static_auth_server_handles_delayed_split_headers_and_rejects_bad_auth() {
    let temp = tempfile::tempdir().expect("tempdir");
    let root = temp.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("index.json"), b"{\"ok\":true}").unwrap();

    let token = "split-header-test-token";
    let server = StaticAuthServer::start(root, Some(token.to_string()));
    let addr = server.base_url.trim_start_matches("http://");

    let send_raw = |chunks: &[(&[u8], u64)]| -> String {
        let mut stream = TcpStream::connect(addr).expect("connect to StaticAuthServer");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        for (bytes, delay_ms) in chunks {
            if *delay_ms > 0 {
                thread::sleep(Duration::from_millis(*delay_ms));
            }
            stream.write_all(bytes).expect("write request chunk");
            stream.flush().expect("flush request chunk");
        }
        let mut resp = Vec::new();
        stream.read_to_end(&mut resp).expect("read response");
        String::from_utf8_lossy(&resp).into_owned()
    };

    // Delayed first packet + split Authorization header across multiple TCP writes.
    let split_resp = send_raw(&[
        (b"GET /index.json HTTP/1.1\r\nHost: 127.0.0.1\r\n", 10),
        (b"Authorization: Bea", 20),
        (
            format!("rer {token}\r\nConnection: close\r\n\r\n").as_bytes(),
            20,
        ),
    ]);
    assert!(
        split_resp.starts_with("HTTP/1.1 200 OK\r\n") && split_resp.ends_with("{\"ok\":true}"),
        "delayed/split authorized request should return 200 OK, got:\n{split_resp}"
    );

    // Missing token -> 401.
    let missing_resp = send_raw(&[(
        b"GET /index.json HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        0,
    )]);
    assert!(
        missing_resp.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
        "missing token must return 401, got:\n{missing_resp}"
    );

    // Wrong token -> 401.
    let wrong_resp = send_raw(&[(
        b"GET /index.json HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer nope\r\nConnection: close\r\n\r\n",
        0,
    )]);
    assert!(
        wrong_resp.starts_with("HTTP/1.1 401 Unauthorized\r\n"),
        "wrong token must return 401, got:\n{wrong_resp}"
    );

    // Oversized headers -> 431 (server stops reading at MAX_HTTP_HEADER_BYTES and
    // closes after sending 431, which on Windows can emit TCP RST after the reply
    // when unread request bytes remain in the socket receive buffer).
    let oversized = format!(
        "GET /index.json HTTP/1.1\r\nX-Pad: {}\r\n\r\n",
        "a".repeat(MAX_HTTP_HEADER_BYTES + 128)
    );
    let mut stream = TcpStream::connect(addr).expect("connect for oversized header test");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let _ = stream.write_all(oversized.as_bytes());
    let _ = stream.flush();
    let mut raw_resp = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => raw_resp.extend_from_slice(&chunk[..n]),
            Err(ref e)
                if e.kind() == std::io::ErrorKind::ConnectionReset && !raw_resp.is_empty() =>
            {
                break;
            }
            Err(e) => panic!("read oversized header response: {e:?}"),
        }
    }
    let too_large_resp = String::from_utf8_lossy(&raw_resp).into_owned();
    assert!(
        too_large_resp.starts_with("HTTP/1.1 431 Request Header Fields Too Large\r\n"),
        "oversized headers must return 431, got:\n{too_large_resp}"
    );
}

#[test]
fn installs_and_isolates_two_builds_of_same_version_across_local_and_authenticated_http_sources() {
    if !python_rez_target_supported() {
        // Python provider Rez targets are x64-only (windows/x64, macos/x64, linux/x64);
        // linux/arm64 and macos/arm64 rejections are verified in vx-starlark tests.
        return;
    }
    let (rez_platform, rez_arch, triple) = host_rez_target();
    let temp = tempfile::tempdir().expect("tempdir");
    let shared_vx_home = temp.path().join("vx-home");
    std::fs::create_dir_all(&shared_vx_home).unwrap();

    // Project A: local relative repository (`./vendor/rez-a`) serving build `python-3.7.9-studio.a`
    let project_a = temp.path().join("project-a");
    let repo_a = project_a.join("vendor/rez-a");
    write_synthetic_python_rez_release(
        &repo_a,
        "3.7.9",
        "python-3.7.9-studio.a",
        "studio-a",
        rez_platform,
        rez_arch,
        triple,
    );
    let script_cmd = if cfg!(windows) {
        "python.cmd --version"
    } else {
        "python --version"
    };
    std::fs::write(
        project_a.join("vx.toml"),
        format!(
            r#"[tools.python]
version = "3.7.9"
source = "./vendor/rez-a"
build = "python-3.7.9-studio.a"

[scripts]
probe = "{script_cmd}"
"#
        ),
    )
    .unwrap();

    // Project B: authenticated HTTP server serving build `python-3.7.9-studio.b`
    let repo_b = temp.path().join("http-repo-b");
    write_synthetic_python_rez_release(
        &repo_b,
        "3.7.9",
        "python-3.7.9-studio.b",
        "studio-b",
        rez_platform,
        rez_arch,
        triple,
    );
    let secret_token = "top-secret-rez-token-example";
    let mut server_b = StaticAuthServer::start(repo_b, Some(secret_token.to_string()));
    let project_b = temp.path().join("project-b");
    std::fs::create_dir_all(&project_b).unwrap();
    std::fs::write(
        project_b.join("vx.toml"),
        format!(
            r#"[providers.python]
source = "{}"
build = "python-3.7.9-studio.b"
token_env = "VX_E2E_CUSTOM_TOKEN"

[tools]
python = "3.7.9"
"#,
            server_b.base_url
        ),
    )
    .unwrap();

    // 1. Project B WITHOUT token_env set must fail closed (HTTP 401), never falling back
    //    to public Python or host Python.
    let unauth_out = run_vx(
        &project_b,
        &shared_vx_home,
        &["python@3.7.9", "--version"],
        &HashMap::new(),
        &["VX_E2E_CUSTOM_TOKEN", "VX_SOURCE_TOKEN"],
    );
    assert!(
        !unauth_out.status.success(),
        "unauthenticated request against private source must fail:\n{}",
        combined_output(&unauth_out)
    );

    let wrong_token_env = HashMap::from([("VX_E2E_CUSTOM_TOKEN", "wrong-rez-token-example")]);
    let wrong_auth_out = run_vx(
        &project_b,
        &shared_vx_home,
        &["python@3.7.9", "--version"],
        &wrong_token_env,
        &["VX_SOURCE_TOKEN"],
    );
    assert!(
        !wrong_auth_out.status.success(),
        "wrong bearer token against private source must fail:\n{}",
        combined_output(&wrong_auth_out)
    );

    // 2. Project B WITH token_env set installs, locks, and activates studio-b + pip.
    let auth_env = HashMap::from([("VX_E2E_CUSTOM_TOKEN", secret_token)]);
    let py_b = run_vx(
        &project_b,
        &shared_vx_home,
        &["python@3.7.9", "--version"],
        &auth_env,
        &[],
    );
    assert!(
        py_b.status.success(),
        "authenticated custom Rez python should succeed:\n{}",
        combined_output(&py_b)
    );
    let stdout_b = String::from_utf8_lossy(&py_b.stdout);
    assert!(
        stdout_b.contains("Python 3.7.9 [studio-b] marker=studio-b"),
        "expected studio-b output, got:\n{}",
        combined_output(&py_b)
    );

    let pip_b = run_vx(
        &project_b,
        &shared_vx_home,
        &["pip", "--version"],
        &auth_env,
        &[],
    );
    assert!(
        pip_b.status.success(),
        "bundled vx pip should resolve through same Rez bundle:\n{}",
        combined_output(&pip_b)
    );
    assert!(
        String::from_utf8_lossy(&pip_b.stdout)
            .contains("pip 20.2.2 from studio-b [marker=studio-b]"),
        "unexpected pip output:\n{}",
        combined_output(&pip_b)
    );

    let lock_b = run_vx(&project_b, &shared_vx_home, &["lock"], &auth_env, &[]);
    assert!(
        lock_b.status.success(),
        "vx lock should succeed for authenticated HTTP source:\n{}",
        combined_output(&lock_b)
    );
    let lock_b_content = std::fs::read_to_string(project_b.join("vx.lock")).unwrap();
    assert!(
        !lock_b_content.contains(secret_token),
        "vx.lock must NEVER contain secret token:\n{lock_b_content}"
    );
    assert!(
        !combined_output(&lock_b).contains(secret_token),
        "vx lock output must NEVER print secret token"
    );

    // 3. Project A installs `3.7.9` (`studio-a`) into the SAME shared VX_HOME without colliding!
    let py_a = run_vx(
        &project_a,
        &shared_vx_home,
        &["python", "--version"],
        &HashMap::new(),
        &["VX_E2E_CUSTOM_TOKEN"],
    );
    assert!(
        py_a.status.success(),
        "local file:// custom Rez python should succeed:\n{}",
        combined_output(&py_a)
    );
    assert!(
        String::from_utf8_lossy(&py_a.stdout).contains("Python 3.7.9 [studio-a] marker=studio-a"),
        "expected studio-a output, got:\n{}",
        combined_output(&py_a)
    );

    // Verify `vx run` and `vx dev --export` in Project A expose the Rez environment and PATH!
    let run_a = run_vx(
        &project_a,
        &shared_vx_home,
        &["run", "probe"],
        &HashMap::new(),
        &[],
    );
    assert!(
        run_a.status.success()
            && String::from_utf8_lossy(&run_a.stdout)
                .contains("Python 3.7.9 [studio-a] marker=studio-a"),
        "vx run must resolve the same custom Rez runtime and env:\n{}",
        combined_output(&run_a)
    );

    let export_fmt = if cfg!(windows) { "powershell" } else { "shell" };
    let export_a = run_vx(
        &project_a,
        &shared_vx_home,
        &["dev", "--export", "--format", export_fmt],
        &HashMap::new(),
        &[],
    );
    assert!(
        export_a.status.success(),
        "vx dev --export should succeed:\n{}",
        combined_output(&export_a)
    );
    let export_stdout = String::from_utf8_lossy(&export_a.stdout);
    assert!(
        export_stdout.contains("VX_REZ_BUILD_MARKER") && export_stdout.contains("studio-a"),
        "vx dev --export must include package.py environment variables:\n{export_stdout}"
    );
    assert!(
        export_stdout.contains("python-rez-"),
        "vx dev --export PATH must point into isolated custom Rez store:\n{export_stdout}"
    );

    // 4. Verify two isolated store directories exist simultaneously in shared VX_HOME
    //    and neither contains the raw token in `.vx-rez-artifact.json`.
    let store_entries: Vec<PathBuf> = std::fs::read_dir(shared_vx_home.join("store"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("python-rez-"))
        })
        .collect();
    assert_eq!(
        store_entries.len(),
        2,
        "expected two isolated python-rez-<hash> store roots, got: {store_entries:?}"
    );
    for store_root in &store_entries {
        let receipt =
            std::fs::read_to_string(store_root.join("3.7.9").join(".vx-rez-artifact.json"))
                .expect("Rez integrity receipt must exist");
        assert!(
            !receipt.contains(secret_token),
            "package receipt must never contain secret token"
        );
    }

    // 5. Offline verification: shut down Project B's HTTP server, remove token, and
    //    verify Project B continues activating offline without hitting the network!
    server_b.shutdown();
    let offline_b = run_vx(
        &project_b,
        &shared_vx_home,
        &["python@3.7.9", "--version"],
        &HashMap::new(),
        &["VX_E2E_CUSTOM_TOKEN", "VX_SOURCE_TOKEN"],
    );
    assert!(
        offline_b.status.success()
            && String::from_utf8_lossy(&offline_b.stdout)
                .contains("Python 3.7.9 [studio-b] marker=studio-b"),
        "already-installed custom Rez bundle must activate offline after server stops:\n{}",
        combined_output(&offline_b)
    );
}

#[test]
fn lockfile_is_portable_across_clean_checkout_and_flags_source_drift() {
    if !python_rez_target_supported() {
        return;
    }
    let (rez_platform, rez_arch, triple) = host_rez_target();
    let temp = tempfile::tempdir().expect("tempdir");

    let checkout_1 = temp.path().join("machine-one-checkout");
    let vx_home_1 = temp.path().join("vx-home-1");
    write_synthetic_python_rez_release(
        &checkout_1.join("vendor/rez"),
        "3.7.9",
        "python-3.7.9-portable.1",
        "portable-1",
        rez_platform,
        rez_arch,
        triple,
    );
    let vx_toml = r#"[tools.python]
version = "3.7.9"
source = "./vendor/rez"
build = "python-3.7.9-portable.1"
"#;
    std::fs::write(checkout_1.join("vx.toml"), vx_toml).unwrap();

    let lock_1 = run_vx(&checkout_1, &vx_home_1, &["lock"], &HashMap::new(), &[]);
    assert!(
        lock_1.status.success(),
        "vx lock failed:\n{}",
        combined_output(&lock_1)
    );

    let lock_text = std::fs::read_to_string(checkout_1.join("vx.lock")).unwrap();
    assert!(
        lock_text.contains("source = \"file:./vendor/rez\""),
        "expected portable relative source in vx.lock:\n{lock_text}"
    );
    assert!(
        lock_text.contains("rez_build = \"python-3.7.9-portable.1\""),
        "expected rez_build in vx.lock:\n{lock_text}"
    );
    assert!(
        lock_text.contains("checksum = \"sha256:"),
        "expected sha256 checksum in vx.lock:\n{lock_text}"
    );
    assert!(
        !lock_text.contains("machine-one-checkout"),
        "vx.lock must not leak machine-local checkout directory:\n{lock_text}"
    );

    // Simulate a clean second machine at a different path with a fresh empty VX_HOME.
    let checkout_2 = temp.path().join("clean-runner/workspace-two");
    let vx_home_2 = temp.path().join("vx-home-2");
    write_synthetic_python_rez_release(
        &checkout_2.join("vendor/rez"),
        "3.7.9",
        "python-3.7.9-portable.1",
        "portable-1",
        rez_platform,
        rez_arch,
        triple,
    );
    std::fs::write(checkout_2.join("vx.toml"), vx_toml).unwrap();
    std::fs::write(checkout_2.join("vx.lock"), &lock_text).unwrap();

    let check_2 = run_vx(
        &checkout_2,
        &vx_home_2,
        &["lock", "--check"],
        &HashMap::new(),
        &[],
    );
    assert!(
        check_2.status.success(),
        "vx lock --check must pass on clean checkout:\n{}",
        combined_output(&check_2)
    );

    let exec_2 = run_vx(
        &checkout_2,
        &vx_home_2,
        &["python", "--version"],
        &HashMap::new(),
        &[],
    );
    assert!(
        exec_2.status.success()
            && String::from_utf8_lossy(&exec_2.stdout)
                .contains("Python 3.7.9 [portable-1] marker=portable-1"),
        "clean checkout must install and run locked Rez bundle:\n{}",
        combined_output(&exec_2)
    );

    // Changing build tag in vx.toml must cause `vx lock --check` to detect drift.
    std::fs::write(
        checkout_2.join("vx.toml"),
        r#"[tools.python]
version = "3.7.9"
source = "./vendor/rez"
build = "python-3.7.9-portable.2"
"#,
    )
    .unwrap();
    let drift_check = run_vx(
        &checkout_2,
        &vx_home_2,
        &["lock", "--check"],
        &HashMap::new(),
        &[],
    );
    assert!(
        !drift_check.status.success(),
        "vx lock --check must fail when Rez build/source changes:\n{}",
        combined_output(&drift_check)
    );
    assert!(
        combined_output(&drift_check).contains("artifact source changed"),
        "expected source drift diagnostic:\n{}",
        combined_output(&drift_check)
    );
}

#[test]
fn rejects_bad_digest_missing_variant_and_url_credentials_and_honors_source_removal() {
    if !python_rez_target_supported() {
        return;
    }
    let (rez_platform, rez_arch, triple) = host_rez_target();
    let temp = tempfile::tempdir().expect("tempdir");
    let vx_home = temp.path().join("vx-home");

    // 1. Corrupted SHA-256 digest must fail and leave no store entry.
    let bad_digest_project = temp.path().join("bad-digest");
    let (asset_path, _) = write_synthetic_python_rez_release(
        &bad_digest_project.join("repo"),
        "3.7.9",
        "python-3.7.9-tampered",
        "tampered",
        rez_platform,
        rez_arch,
        triple,
    );
    // Tamper with archive bytes after index.json & .sha256 were computed.
    let mut tampered = std::fs::read(&asset_path).unwrap();
    tampered.push(0x00);
    std::fs::write(&asset_path, tampered).unwrap();
    std::fs::write(
        bad_digest_project.join("vx.toml"),
        r#"[tools.python]
version = "3.7.9"
source = "./repo"
build = "python-3.7.9-tampered"
"#,
    )
    .unwrap();

    let bad_out = run_vx(
        &bad_digest_project,
        &vx_home,
        &["install", "python@3.7.9"],
        &HashMap::new(),
        &[],
    );
    assert!(
        !bad_out.status.success(),
        "tampered archive must be rejected:\n{}",
        combined_output(&bad_out)
    );
    assert!(
        combined_output(&bad_out)
            .to_ascii_lowercase()
            .contains("sha256"),
        "expected SHA256 diagnostic:\n{}",
        combined_output(&bad_out)
    );
    if vx_home.join("store").exists() {
        for runtime_entry in std::fs::read_dir(vx_home.join("store")).unwrap() {
            let runtime_dir = runtime_entry.unwrap().path();
            if runtime_dir.is_dir() {
                let remaining: Vec<PathBuf> = std::fs::read_dir(&runtime_dir)
                    .unwrap()
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .collect();
                assert!(
                    remaining.is_empty(),
                    "failed digest verification must not commit any version into store, found: {remaining:?}"
                );
            }
        }
    }

    // 2. Missing host platform/arch variant must fail before committing to store.
    let wrong_variant_project = temp.path().join("wrong-variant");
    let wrong_rel = wrong_variant_project.join("repo/python-3.7.9-wrongvar");
    std::fs::create_dir_all(&wrong_rel).unwrap();
    let mut tar_builder = tar::Builder::new(Vec::new());
    append_tar_file(
        &mut tar_builder,
        "platform/freebsd/package.py",
        b"name = \"platform\"\nversion = \"freebsd\"\n",
        0o644,
    );
    append_tar_file(
        &mut tar_builder,
        "arch/sparc64/package.py",
        b"name = \"arch\"\nversion = \"sparc64\"\n",
        0o644,
    );
    append_tar_file(
        &mut tar_builder,
        "python/3.7.9/package.py",
        b"name = \"python\"\nversion = \"3.7.9\"\nvariants = [[\"platform-freebsd\", \"arch-sparc64\"]]\n",
        0o644,
    );
    let wrong_zst = wrap_tar_in_zstd_raw_frame(&tar_builder.into_inner().unwrap());
    let wrong_sha = sha256_hex(&wrong_zst);
    let asset_name = format!("python-3.7.9-{triple}.rez.tar.zst");
    std::fs::write(wrong_rel.join(&asset_name), &wrong_zst).unwrap();
    std::fs::write(
        wrong_rel.join(format!("{asset_name}.sha256")),
        format!("{wrong_sha}  {asset_name}\n"),
    )
    .unwrap();
    std::fs::write(
        wrong_rel.join("index.json"),
        serde_json::json!({
            "schema_version": 1,
            "bundles": [{
                "tool": "python",
                "version": "3.7.9",
                "bundle_schema_version": 1,
                "asset_name": asset_name,
                "sha256": wrong_sha,
            }]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        wrong_variant_project.join("vx.toml"),
        r#"[tools.python]
version = "3.7.9"
source = "./repo"
build = "python-3.7.9-wrongvar"
"#,
    )
    .unwrap();

    let wrong_out = run_vx(
        &wrong_variant_project,
        &vx_home,
        &["install", "python@3.7.9"],
        &HashMap::new(),
        &[],
    );
    assert!(
        !wrong_out.status.success(),
        "bundle missing host platform/arch variant must fail:\n{}",
        combined_output(&wrong_out)
    );

    // 3. Embedded URL credentials must be rejected, while unrelated commands keep working.
    let secret_url_project = temp.path().join("secret-url");
    std::fs::create_dir_all(&secret_url_project).unwrap();
    std::fs::write(
        secret_url_project.join("vx.toml"),
        r#"[tools.python]
version = "3.7.9"
source = "https://user:inline_secret@artifacts.example.com/rez"
"#,
    )
    .unwrap();
    let secret_lock = run_vx(
        &secret_url_project,
        &vx_home,
        &["lock"],
        &HashMap::new(),
        &[],
    );
    assert!(
        !secret_lock.status.success() && combined_output(&secret_lock).contains("userinfo"),
        "embedded URL credentials must fail lock:\n{}",
        combined_output(&secret_lock)
    );
    let vx_ver = run_vx(
        &secret_url_project,
        &vx_home,
        &["--version"],
        &HashMap::new(),
        &[],
    );
    assert!(
        vx_ver.status.success(),
        "unrelated vx --version still works"
    );

    // 4. Setting `source = ""` in project vx.toml clears an inherited user config source
    //    without corrupting existing custom installs.
    let user_repo = temp.path().join("user-repo");
    write_synthetic_python_rez_release(
        &user_repo,
        "3.7.9",
        "python-3.7.9-user.1",
        "user-1",
        rez_platform,
        rez_arch,
        triple,
    );
    let config_dir = vx_home.join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    std::fs::write(
        config_dir.join("config.toml"),
        format!(
            "[providers.python]\nsource = '{}'\nbuild = 'python-3.7.9-user.1'\n",
            user_repo.display()
        ),
    )
    .unwrap();

    let inherited_project = temp.path().join("inherited-project");
    std::fs::create_dir_all(&inherited_project).unwrap();
    std::fs::write(
        inherited_project.join("vx.toml"),
        "[tools]\npython = \"3.7.9\"\n",
    )
    .unwrap();
    let inherited_run = run_vx(
        &inherited_project,
        &vx_home,
        &["python", "--version"],
        &HashMap::new(),
        &[],
    );
    assert!(
        inherited_run.status.success()
            && String::from_utf8_lossy(&inherited_run.stdout)
                .contains("Python 3.7.9 [user-1] marker=user-1"),
        "user config.toml source should apply by default:\n{}",
        combined_output(&inherited_run)
    );

    // Clearing source in project vx.toml switches back to standard default store (where
    // 3.7.9 is not installed in this isolated VX_HOME), while keeping user-1 intact!
    std::fs::write(
        inherited_project.join("vx.toml"),
        "[tools.python]\nversion = \"3.7.9\"\nsource = \"\"\n",
    )
    .unwrap();
    let where_cleared = run_vx(
        &inherited_project,
        &vx_home,
        &["where", "python@3.7.9"],
        &HashMap::new(),
        &[],
    );
    assert!(
        !where_cleared.status.success(),
        "clearing source must restore default store lookup rather than custom Rez store:\n{}",
        combined_output(&where_cleared)
    );

    // Re-removing the override immediately reuses the intact user-1 custom Rez install!
    std::fs::write(
        inherited_project.join("vx.toml"),
        "[tools]\npython = \"3.7.9\"\n",
    )
    .unwrap();
    let where_restored = run_vx(
        &inherited_project,
        &vx_home,
        &["where", "python@3.7.9"],
        &HashMap::new(),
        &[],
    );
    assert!(
        where_restored.status.success()
            && String::from_utf8_lossy(&where_restored.stdout).contains("python-rez-"),
        "existing custom Rez install must remain intact:\n{}",
        combined_output(&where_restored)
    );
}

#[test]
fn same_relative_source_in_two_projects_isolates_shared_store() {
    if !python_rez_target_supported() {
        return;
    }
    let (rez_platform, rez_arch, triple) = host_rez_target();
    let temp = tempfile::tempdir().expect("tempdir");
    let shared_vx_home = temp.path().join("vx-home");
    std::fs::create_dir_all(&shared_vx_home).unwrap();

    let project_a = temp.path().join("project-a");
    let project_b = temp.path().join("project-b");
    for (dir, marker) in [(&project_a, "alpha"), (&project_b, "beta")] {
        write_synthetic_python_rez_release(
            &dir.join("vendor/rez"),
            "3.7.9",
            "python-3.7.9-local",
            marker,
            rez_platform,
            rez_arch,
            triple,
        );
        std::fs::write(
            dir.join("vx.toml"),
            r#"[tools.python]
version = "3.7.9"
source = "./vendor/rez"
build = "python-3.7.9-local"
"#,
        )
        .unwrap();
    }

    let out_a = run_vx(
        &project_a,
        &shared_vx_home,
        &["python", "--version"],
        &HashMap::new(),
        &[],
    );
    assert!(
        out_a.status.success() && String::from_utf8_lossy(&out_a.stdout).contains("marker=alpha"),
        "project A should activate alpha build:\n{}",
        combined_output(&out_a)
    );

    let out_b = run_vx(
        &project_b,
        &shared_vx_home,
        &["python", "--version"],
        &HashMap::new(),
        &[],
    );
    assert!(
        out_b.status.success() && String::from_utf8_lossy(&out_b.stdout).contains("marker=beta"),
        "project B should activate beta build:\n{}",
        combined_output(&out_b)
    );

    // Re-running project A must still return alpha without being overwritten by project B.
    let out_a_again = run_vx(
        &project_a,
        &shared_vx_home,
        &["python", "--version"],
        &HashMap::new(),
        &[],
    );
    assert!(
        out_a_again.status.success()
            && String::from_utf8_lossy(&out_a_again.stdout).contains("marker=alpha"),
        "project A must remain isolated after project B installs:\n{}",
        combined_output(&out_a_again)
    );

    let store_entries: Vec<PathBuf> = std::fs::read_dir(shared_vx_home.join("store"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("python-rez-"))
        })
        .collect();
    assert_eq!(
        store_entries.len(),
        2,
        "identical relative paths in two projects must produce two distinct store dirs: {store_entries:?}"
    );
}

#[test]
fn invalid_custom_rez_source_fails_closed_in_dev_export_and_run() {
    let temp = tempfile::tempdir().expect("tempdir");
    let vx_home = temp.path().join("vx-home");
    let project = temp.path().join("invalid-project");
    std::fs::create_dir_all(&project).unwrap();

    let script_cmd = if cfg!(windows) {
        "python.cmd --version"
    } else {
        "python --version"
    };
    std::fs::write(
        project.join("vx.toml"),
        format!(
            r#"[tools.python]
version = "3.7.9"
source = "https://user:inline_secret@artifacts.example.com/rez"

[scripts]
probe = "{script_cmd}"
"#
        ),
    )
    .unwrap();

    let export_fmt = if cfg!(windows) { "powershell" } else { "shell" };
    for args in [
        vec!["dev", "--export", "--format", export_fmt],
        vec!["dev", "--no-install", "-c", "python"],
        vec!["run", "probe"],
    ] {
        let out = run_vx(&project, &vx_home, &args, &HashMap::new(), &[]);
        assert!(
            !out.status.success(),
            "command `vx {}` must fail closed on invalid custom Rez source:\n{}",
            args.join(" "),
            combined_output(&out)
        );
        assert!(
            combined_output(&out).contains("userinfo"),
            "command `vx {}` must report credential rejection error:\n{}",
            args.join(" "),
            combined_output(&out)
        );
    }

    // Raw token written into token_env must also fail closed across dev/export/run.
    std::fs::write(
        project.join("vx.toml"),
        format!(
            r#"[providers.python]
source = "https://artifacts.example.com/rez"
token_env = "ghp_rawSecretTokenExample12345"

[tools]
python = "3.7.9"

[scripts]
probe = "{script_cmd}"
"#
        ),
    )
    .unwrap();
    let export_raw_token = run_vx(
        &project,
        &vx_home,
        &["dev", "--export", "--format", export_fmt],
        &HashMap::new(),
        &[],
    );
    assert!(
        !export_raw_token.status.success()
            && combined_output(&export_raw_token).contains("token_env"),
        "vx dev --export must reject raw token in token_env:\n{}",
        combined_output(&export_raw_token)
    );
}

#[test]
fn generic_non_python_provider_activates_custom_rez_bundle_without_portable_env_leak() {
    let (rez_platform, rez_arch, triple) = host_rez_target();
    let temp = tempfile::tempdir().expect("tempdir");
    let vx_home = temp.path().join("vx-home");
    let project = temp.path().join("go-project");
    let release_dir = project.join("vendor/rez/go-1.22.5-custom.1");
    std::fs::create_dir_all(&release_dir).unwrap();

    let mut tar_builder = tar::Builder::new(Vec::new());
    append_tar_file(
        &mut tar_builder,
        &format!("platform/{rez_platform}/package.py"),
        format!("name = \"platform\"\nversion = \"{rez_platform}\"\n").as_bytes(),
        0o644,
    );
    append_tar_file(
        &mut tar_builder,
        &format!("arch/{rez_arch}/package.py"),
        format!("name = \"arch\"\nversion = \"{rez_arch}\"\n").as_bytes(),
        0o644,
    );
    let go_pkg = format!(
        r#"name = "go"
version = "1.22.5"

variants = [
    ["platform-{rez_platform}", "arch-{rez_arch}"],
]

def commands():
    env.PATH.prepend("{{root}}/payload/bin")
    env.VX_REZ_GO_MARKER = "custom-go-1"
"#
    );
    append_tar_file(
        &mut tar_builder,
        "go/1.22.5/package.py",
        go_pkg.as_bytes(),
        0o644,
    );
    let variant_prefix = format!("go/1.22.5/platform-{rez_platform}/arch-{rez_arch}");
    if cfg!(windows) {
        append_tar_file(
            &mut tar_builder,
            &format!("{variant_prefix}/payload/bin/go.cmd"),
            b"@echo off\r\necho go version go1.22.5 [marker=%VX_REZ_GO_MARKER%]\r\n",
            0o755,
        );
    } else {
        append_tar_file(
            &mut tar_builder,
            &format!("{variant_prefix}/payload/bin/go"),
            b"#!/bin/sh\necho \"go version go1.22.5 [marker=${VX_REZ_GO_MARKER}]\"\n",
            0o755,
        );
    }
    let zst_bytes = wrap_tar_in_zstd_raw_frame(&tar_builder.into_inner().unwrap());
    let digest = sha256_hex(&zst_bytes);
    let asset_name = format!("go-1.22.5-{triple}.rez.tar.zst");
    std::fs::write(release_dir.join(&asset_name), &zst_bytes).unwrap();
    std::fs::write(
        release_dir.join(format!("{asset_name}.sha256")),
        format!("{digest}  {asset_name}\n"),
    )
    .unwrap();
    std::fs::write(
        release_dir.join("index.json"),
        serde_json::json!({
            "schema_version": 1,
            "release_tag": "go-1.22.5-custom.1",
            "bundles": [{
                "tool": "go",
                "version": "1.22.5",
                "platform": rez_platform,
                "arch": rez_arch,
                "triple": triple,
                "bundle_schema_version": 1,
                "package_root": "go/1.22.5",
                "asset_name": asset_name,
                "sha256": digest,
                "size": zst_bytes.len(),
            }]
        })
        .to_string(),
    )
    .unwrap();

    std::fs::write(
        project.join("vx.toml"),
        r#"[tools.go]
version = "1.22.5"
source = "./vendor/rez"
build = "go-1.22.5-custom.1"
"#,
    )
    .unwrap();

    let go_out = run_vx(&project, &vx_home, &["go", "version"], &HashMap::new(), &[]);
    assert!(
        go_out.status.success()
            && String::from_utf8_lossy(&go_out.stdout)
                .contains("go version go1.22.5 [marker=custom-go-1]"),
        "generic go custom Rez bundle should activate cleanly:\n{}",
        combined_output(&go_out)
    );

    let export_fmt = if cfg!(windows) { "powershell" } else { "shell" };
    let export_out = run_vx(
        &project,
        &vx_home,
        &["dev", "--export", "--format", export_fmt],
        &HashMap::new(),
        &[],
    );
    assert!(
        export_out.status.success(),
        "vx dev --export should succeed for custom go Rez bundle:\n{}",
        combined_output(&export_out)
    );
    let export_stdout = String::from_utf8_lossy(&export_out.stdout);
    assert!(
        export_stdout.contains("VX_REZ_GO_MARKER") && export_stdout.contains("custom-go-1"),
        "vx dev --export should include Rez package.py env vars:\n{export_stdout}"
    );
    assert!(
        !export_stdout.contains("GOROOT"),
        "custom Rez go bundle must not emit portable GOROOT pointing at Rez repo root:\n{export_stdout}"
    );
}

#[test]
fn conflicting_token_env_on_same_origin_fails_closed() {
    let temp = tempfile::tempdir().expect("tempdir");
    let vx_home = temp.path().join("vx-home");
    let project = temp.path().join("conflict-project");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("vx.toml"),
        r#"[providers.go]
source = "https://artifacts.example.com/shared"
token_env = "VX_CONFLICT_TOKEN_A"

[providers.python]
source = "https://artifacts.example.com/shared"
token_env = "VX_CONFLICT_TOKEN_B"

[tools]
go = "1.22.5"
"#,
    )
    .unwrap();

    let out = run_vx(
        &project,
        &vx_home,
        &["dev", "--export", "--format", "shell"],
        &HashMap::new(),
        &[],
    );
    assert!(
        !out.status.success() && combined_output(&out).contains("Conflicting token_env"),
        "conflicting token_env on same origin+prefix must fail closed:\n{}",
        combined_output(&out)
    );

    let where_out = run_vx(&project, &vx_home, &["where", "go"], &HashMap::new(), &[]);
    assert!(
        !where_out.status.success()
            && combined_output(&where_out).contains("Conflicting token_env"),
        "vx where must fail closed on conflicting token_env:\n{}",
        combined_output(&where_out)
    );
}

#[test]
fn invalid_custom_rez_source_fails_closed_for_where_list_and_remove_preserving_default_install() {
    let temp = tempfile::tempdir().expect("tempdir");
    let vx_home = temp.path().join("vx-home");
    let clean_project = temp.path().join("clean-project");
    let invalid_project = temp.path().join("invalid-project");
    std::fs::create_dir_all(&clean_project).unwrap();
    std::fs::create_dir_all(&invalid_project).unwrap();

    // Pre-populate a default public python@3.7.9 install in VX_HOME/store/python/3.7.9.
    let default_install_dir = vx_home.join("store/python/3.7.9");
    let default_exe = if cfg!(windows) {
        default_install_dir.join("python.exe")
    } else {
        default_install_dir.join("bin/python3")
    };
    std::fs::create_dir_all(default_exe.parent().unwrap()).unwrap();
    std::fs::write(&default_exe, b"default-public-python-placeholder").unwrap();

    // Sanity check: outside the invalid project, vx where & vx list see the default install.
    let clean_where = run_vx(
        &clean_project,
        &vx_home,
        &["where", "python"],
        &HashMap::new(),
        &[],
    );
    assert!(
        clean_where.status.success(),
        "clean project should locate default python install:\n{}",
        combined_output(&clean_where)
    );
    let clean_list = run_vx(
        &clean_project,
        &vx_home,
        &["list", "python"],
        &HashMap::new(),
        &[],
    );
    assert!(
        clean_list.status.success() && combined_output(&clean_list).contains("3.7.9"),
        "clean project should list default python install:\n{}",
        combined_output(&clean_list)
    );

    let cases = [
        (
            r#"[tools.python]
version = "3.7.9"
source = "https://user:inline_secret@artifacts.example.com/rez"
"#,
            "userinfo",
        ),
        (
            r#"[providers.python]
source = "https://artifacts.example.com/rez"
token_env = "ghp_rawSecretTokenExample12345"

[tools]
python = "3.7.9"
"#,
            "token_env",
        ),
    ];

    for (config_toml, expected_err) in cases {
        std::fs::write(invalid_project.join("vx.toml"), config_toml).unwrap();

        for args in [
            vec!["where", "python"],
            vec!["list", "python"],
            vec!["list", "--installed"],
            vec!["uninstall", "python", "3.7.9"],
            vec!["uninstall", "python@3.7.9"],
        ] {
            let out = run_vx(&invalid_project, &vx_home, &args, &HashMap::new(), &[]);
            assert!(
                !out.status.success(),
                "command `vx {}` must fail closed on invalid custom Rez source:\n{}",
                args.join(" "),
                combined_output(&out)
            );
            assert!(
                combined_output(&out).contains(expected_err),
                "command `vx {}` must report `{expected_err}`:\n{}",
                args.join(" "),
                combined_output(&out)
            );
            assert!(
                default_exe.is_file(),
                "command `vx {}` must not delete default public install at {}",
                args.join(" "),
                default_exe.display()
            );
        }
    }
}
