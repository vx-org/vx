//! Starlark routing, ABI gating, and catalog discovery tests for explicitly
//! configured Rez bundle sources.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;

use rstest::rstest;
use vx_runtime::RezSourceInfo;
use vx_starlark::context::PlatformInfo;
use vx_starlark::{ProviderContext, StarlarkEngine, StarlarkProvider};

const PYTHON_PROVIDER_SOURCE: &str = include_str!("../../vx-providers/python/provider.star");
const GO_PROVIDER_SOURCE: &str = include_str!("../../vx-providers/go/provider.star");
const RIPGREP_PROVIDER_SOURCE: &str = include_str!("../../vx-providers/ripgrep/provider.star");

fn windows_x64() -> PlatformInfo {
    PlatformInfo {
        os: "windows".to_string(),
        arch: "x64".to_string(),
        libc: "unknown".to_string(),
        target: "x86_64-pc-windows-msvc".to_string(),
    }
}

#[tokio::test]
async fn custom_rez_source_routes_python_37_and_bundled_pip_without_changing_default_provider() {
    let rez_source = RezSourceInfo::resolve(
        "python",
        "https://artifacts.example.com/rez-python",
        None,
        Some("python-3.7.9-studio.2"),
        &BTreeMap::new(),
        Some("ORG_PYTHON_TOKEN"),
        None,
        true,
    )
    .expect("resolve custom python source");

    // 1. Default provider (no custom source) keeps the pinned portable Python 3.7.9 build
    //    (evaluated offline without hitting the live GitHub API).
    let default_ctx = ProviderContext::new("python", std::env::temp_dir())
        .with_platform(&windows_x64())
        .with_runtime_name("python");
    let default_url_val = StarlarkEngine::new()
        .call_function(
            std::path::Path::new("<builtin:python>"),
            PYTHON_PROVIDER_SOURCE,
            "download_url",
            &default_ctx,
            &[serde_json::json!("3.7.9")],
        )
        .expect("default download_url evaluates");
    let default_url = default_url_val.as_str().expect("default URL string");
    assert!(
        default_url.contains("python-build-standalone/releases/download/20200822"),
        "default Python 3.7.9 must remain on pinned portable build, got: {default_url}"
    );

    // 2. With explicit Rez source attached, Python 3.7.9 routes to the custom Rez bundle
    //    and isolated store directory.
    let custom_provider = StarlarkProvider::from_content("python", PYTHON_PROVIDER_SOURCE)
        .await
        .expect("load default python provider")
        .with_rez_source(rez_source.clone());
    let descriptor = custom_provider
        .download_descriptor_for_runtime("3.7.9", Some("python"), Some(&windows_x64()))
        .await
        .expect("custom descriptor resolves")
        .expect("custom descriptor present");
    assert_eq!(
        descriptor.url,
        "https://artifacts.example.com/rez-python/python-3.7.9-studio.2/python-3.7.9-x86_64-pc-windows-msvc.rez.tar.zst"
    );
    assert_eq!(
        descriptor.checksum_url.as_deref(),
        Some(
            "https://artifacts.example.com/rez-python/python-3.7.9-studio.2/python-3.7.9-x86_64-pc-windows-msvc.rez.tar.zst.sha256"
        )
    );
    assert_eq!(
        descriptor.index_url.as_deref(),
        Some("https://artifacts.example.com/rez-python/python-3.7.9-studio.2/index.json")
    );

    let store_root = custom_provider
        .call_store_root()
        .await
        .expect("store_root evaluates")
        .expect("store_root string");
    assert!(
        store_root.ends_with(&format!("/store/{}", rez_source.store_name)),
        "custom store_root must isolate by Rez source hash, got: {store_root}"
    );

    let py_bundle = custom_provider
        .rez_bundle_for_runtime("3.7.9", "python")
        .await
        .expect("python rez_bundle")
        .expect("python rez_bundle enabled");
    assert_eq!(py_bundle.program.as_path(), std::path::Path::new("python"));
    assert!(py_bundle.program_args.is_empty());
    assert!(
        py_bundle.required_package_path.is_none(),
        "isolated custom Rez store must require Rez solve directly without portable fallback marker"
    );

    // Bundled `pip` resolves through `python -m pip` inside the same activated Rez bundle.
    let pip_bundle = custom_provider
        .rez_bundle_for_runtime("3.7.9", "pip")
        .await
        .expect("pip rez_bundle")
        .expect("pip rez_bundle enabled");
    assert_eq!(pip_bundle.program.as_path(), std::path::Path::new("python"));
    assert_eq!(pip_bundle.program_args, vec!["-m", "pip"]);
}

#[tokio::test]
async fn custom_rez_source_works_generically_for_non_python_providers_without_provider_fork() {
    let rez_source = RezSourceInfo::resolve(
        "ripgrep",
        "https://artifacts.example.com/rez-tools",
        None,
        Some("ripgrep-15.1.0-internal.1"),
        &BTreeMap::new(),
        None,
        None,
        true,
    )
    .expect("resolve custom ripgrep source");

    let provider = StarlarkProvider::from_content("ripgrep", RIPGREP_PROVIDER_SOURCE)
        .await
        .expect("load ripgrep provider")
        .with_rez_source(rez_source);

    let descriptor = provider
        .download_descriptor_for_runtime("15.1.0", Some("rg"), Some(&windows_x64()))
        .await
        .expect("ripgrep custom descriptor resolves")
        .expect("ripgrep custom descriptor present");
    assert_eq!(
        descriptor.url,
        "https://artifacts.example.com/rez-tools/ripgrep-15.1.0-internal.1/ripgrep-15.1.0-x86_64-pc-windows-msvc.rez.tar.zst"
    );

    let bundle = provider
        .rez_bundle_for_runtime("15.1.0", "rg")
        .await
        .expect("ripgrep rez_bundle")
        .expect("ripgrep rez_bundle enabled");
    assert_eq!(bundle.program.as_path(), std::path::Path::new("rg"));
}

#[rstest]
#[case("linux", "x64", "x86_64-unknown-linux-musl", "musl")]
#[case("windows", "x64", "x86_64-pc-windows-gnu", "MSVC ABI")]
#[case("linux", "arm64", "aarch64-unknown-linux-gnu", "linux/arm64")]
#[case("macos", "arm64", "aarch64-apple-darwin", "macos/arm64")]
#[tokio::test]
async fn custom_python_rez_source_rejects_unsupported_abi_or_arch_without_public_fallback(
    #[case] os: &str,
    #[case] arch: &str,
    #[case] target: &str,
    #[case] expected_reason: &str,
) {
    let rez_source = RezSourceInfo::resolve(
        "python",
        "https://artifacts.example.com/rez-python",
        None,
        Some("python-3.7.9-studio.1"),
        &BTreeMap::new(),
        None,
        None,
        true,
    )
    .expect("resolve custom python source");

    let provider = StarlarkProvider::from_content("python", PYTHON_PROVIDER_SOURCE)
        .await
        .expect("load python provider")
        .with_rez_source(rez_source);

    let libc = if os == "linux" {
        if target.contains("musl") {
            "musl"
        } else {
            "gnu"
        }
    } else {
        "unknown"
    };
    let platform = PlatformInfo {
        os: os.to_string(),
        arch: arch.to_string(),
        libc: libc.to_string(),
        target: target.to_string(),
    };

    let err = provider
        .download_descriptor_for_runtime("3.7.9", Some("python"), Some(&platform))
        .await
        .expect_err("unsupported platform/ABI must fail clearly");
    assert!(
        err.to_string().contains(expected_reason),
        "expected '{expected_reason}' in error, got: {err}"
    );
}

#[tokio::test]
async fn custom_rez_source_fetches_versions_from_local_file_repo_and_authenticated_http() {
    // 1. Local directory repository via file://
    let temp = tempfile::tempdir().expect("tempdir");
    let release_dir = temp.path().join("python-3.7.9-local.1");
    std::fs::create_dir_all(&release_dir).unwrap();
    std::fs::write(
        release_dir.join("index.json"),
        serde_json::json!({
            "schema_version": 1,
            "bundles": [
                {"tool": "python", "version": "3.7.9"},
                {"tool": "other", "version": "9.9.9"}
            ]
        })
        .to_string(),
    )
    .unwrap();

    let local_source = RezSourceInfo::resolve(
        "python",
        &temp.path().to_string_lossy(),
        None,
        Some("python-3.7.9-local.1"),
        &BTreeMap::new(),
        None,
        None,
        false,
    )
    .expect("resolve local file source");

    let local_provider = StarlarkProvider::from_content("python", PYTHON_PROVIDER_SOURCE)
        .await
        .expect("load python provider")
        .with_rez_source(local_source);
    let local_versions = local_provider
        .fetch_versions_for_runtime(Some("python"))
        .await
        .expect("fetch versions from local file repo");
    assert_eq!(
        local_versions
            .iter()
            .map(|v| v.version.as_str())
            .collect::<Vec<_>>(),
        vec!["3.7.9"]
    );

    // 2. Authenticated HTTP catalog requiring Bearer token from token_env
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind auth test server");
    let addr = listener.local_addr().expect("local_addr");
    let server = thread::spawn(move || {
        // Expect 2 requests: first without token (401), second with token (200).
        for _ in 0..2 {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).expect("read request");
            let req = String::from_utf8_lossy(&buf[..n]);
            let authorized = req.lines().any(|line| {
                line.eq_ignore_ascii_case("Authorization: Bearer secret-catalog-token-example")
            });
            if authorized {
                let body = serde_json::json!({
                    "schema_version": 1,
                    "bundles": [{"tool": "python", "version": "3.7.9"}]
                })
                .to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            } else {
                let body = r#"{"error":"unauthorized"}"#;
                write!(
                    stream,
                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                )
                .unwrap();
            }
        }
    });

    let token_var = "VX_TEST_STARLARK_AUTH_TOKEN";
    unsafe {
        std::env::remove_var(token_var);
    }

    let unauth_source = RezSourceInfo::resolve(
        "python",
        &format!("http://{addr}"),
        None,
        Some("python-3.7.9-unauth"),
        &BTreeMap::new(),
        Some(token_var),
        None,
        true,
    )
    .expect("resolve unauth http source");
    let unauth_provider = StarlarkProvider::from_content("python", PYTHON_PROVIDER_SOURCE)
        .await
        .expect("load python provider")
        .with_rez_source(unauth_source);
    let unauth_err = unauth_provider
        .fetch_versions_for_runtime(Some("python"))
        .await
        .expect_err("missing bearer token must fail with 401");
    assert!(
        unauth_err.to_string().contains("401"),
        "expected HTTP 401 failure, got: {unauth_err}"
    );

    unsafe {
        std::env::set_var(token_var, "secret-catalog-token-example");
    }
    let auth_source = RezSourceInfo::resolve(
        "python",
        &format!("http://{addr}"),
        None,
        Some("python-3.7.9-auth"),
        &BTreeMap::new(),
        Some(token_var),
        None,
        true,
    )
    .expect("resolve auth http source");
    let auth_provider = StarlarkProvider::from_content("python", PYTHON_PROVIDER_SOURCE)
        .await
        .expect("load python provider")
        .with_rez_source(auth_source);
    let auth_versions = auth_provider
        .fetch_versions_for_runtime(Some("python"))
        .await
        .expect("authorized fetch succeeds");
    assert_eq!(auth_versions.len(), 1);
    assert_eq!(auth_versions[0].version, "3.7.9");

    unsafe {
        std::env::remove_var(token_var);
    }
    server.join().expect("server thread finishes");
}

#[tokio::test]
async fn custom_rez_source_bypasses_portable_store_root_execute_path_and_environment_hooks_for_go()
{
    let rez_source = RezSourceInfo::resolve(
        "go",
        "https://artifacts.example.com/rez-go",
        None,
        Some("go-1.22.5-studio.1"),
        &BTreeMap::new(),
        None,
        None,
        true,
    )
    .expect("resolve custom go source");

    let provider = StarlarkProvider::from_content("go", GO_PROVIDER_SOURCE)
        .await
        .expect("load go provider")
        .with_rez_source(rez_source.clone());

    let store_root = provider
        .call_store_root()
        .await
        .expect("store_root evaluates")
        .expect("store_root present");
    assert!(
        store_root.ends_with(&format!("/store/{}", rez_source.store_name)),
        "generic provider store_root must isolate under custom Rez store_name, got: {store_root}"
    );

    let env_ops = provider
        .prepare_environment("1.22.5")
        .await
        .expect("prepare_environment evaluates");
    assert!(
        env_ops.is_empty(),
        "custom Rez source must skip portable environment() hooks (e.g. GOROOT), got: {env_ops:?}"
    );

    let exec_path = provider
        .call_get_execute_path("1.22.5")
        .await
        .expect("get_execute_path evaluates");
    assert_eq!(
        exec_path, None,
        "custom Rez source must skip portable get_execute_path() hook"
    );
}

#[tokio::test]
async fn provider_handle_versions_refresh_invalidates_custom_rez_source_cache_key() {
    use vx_starlark::handle::{ProviderHandle, VersionFilter};

    let temp = tempfile::tempdir().expect("tempdir");
    let release_dir = temp.path().join("python-3.7.9-refresh.1");
    std::fs::create_dir_all(&release_dir).unwrap();
    let index_path = release_dir.join("index.json");
    std::fs::write(
        &index_path,
        serde_json::json!({
            "schema_version": 1,
            "bundles": [{"tool": "python", "version": "3.7.9"}]
        })
        .to_string(),
    )
    .unwrap();

    let local_source = RezSourceInfo::resolve(
        "python",
        &temp.path().to_string_lossy(),
        None,
        Some("python-3.7.9-refresh.1"),
        &BTreeMap::new(),
        None,
        None,
        false,
    )
    .expect("resolve local file source");

    let handle = ProviderHandle::from_content("python", PYTHON_PROVIDER_SOURCE)
        .await
        .expect("load python handle")
        .with_rez_source(local_source)
        .for_runtime("python");

    let initial = handle
        .versions(VersionFilter::default())
        .await
        .expect("initial version fetch");
    assert_eq!(
        initial
            .iter()
            .map(|v| v.version.as_str())
            .collect::<Vec<_>>(),
        vec!["3.7.9"]
    );

    // Update the catalog on disk; regular versions() should still serve the cached entry.
    std::fs::write(
        &index_path,
        serde_json::json!({
            "schema_version": 1,
            "bundles": [
                {"tool": "python", "version": "3.7.9"},
                {"tool": "python", "version": "3.7.10"}
            ]
        })
        .to_string(),
    )
    .unwrap();

    let cached = handle
        .versions(VersionFilter::default())
        .await
        .expect("cached version fetch");
    assert_eq!(
        cached
            .iter()
            .map(|v| v.version.as_str())
            .collect::<Vec<_>>(),
        vec!["3.7.9"],
        "versions() should return cached custom Rez entry before refresh"
    );

    // versions_refresh() must invalidate the `#rez-<store_name>` cache key and pick up 3.7.10.
    let refreshed = handle
        .versions_refresh(VersionFilter::default())
        .await
        .expect("refreshed version fetch");
    assert_eq!(
        refreshed
            .iter()
            .map(|v| v.version.as_str())
            .collect::<Vec<_>>(),
        vec!["3.7.9", "3.7.10"],
        "versions_refresh() must invalidate custom Rez source version cache keys"
    );
}
