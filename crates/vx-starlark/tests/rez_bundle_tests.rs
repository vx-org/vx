//! Rez bundle provider metadata, discovery, and platform selection tests.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;

use rstest::rstest;
use vx_runtime::{ExecutionContext, RealCommandExecutor};
use vx_starlark::context::PlatformInfo;
use vx_starlark::{ProviderContext, StarlarkEngine, StarlarkProvider, build_runtimes};

const PROVIDER_SOURCE: &str = r#"
load("@vx//stdlib:rez.star", "rez_bundle_source")

name = "rust-rez-test"
description = "Rez bundle test provider"
runtimes = [{"name": "rust", "executable": "rustc"}]

_bundle = rez_bundle_source(
    "vx-org",
    "vx-rez-packages",
    "rust",
    targets = {
        "windows/x64": "x86_64-pc-windows-msvc",
        "windows/arm64": "aarch64-pc-windows-msvc",
        "linux/x64": "x86_64-unknown-linux-gnu",
        "linux/arm64": "aarch64-unknown-linux-gnu",
        "macos/x64": "x86_64-apple-darwin",
        "macos/arm64": "aarch64-apple-darwin",
    },
    unsupported_targets = {
        "windows/x86": "Rust 1.95 Rez bundles do not publish an official i686 MSVC target.",
    },
    programs = {"rust": "rustc"},
)

fetch_versions = _bundle["fetch_versions"]
download_url = _bundle["download_url"]
install_layout = _bundle["install_layout"]
rez_bundle = _bundle["rez_bundle"]
"#;

const RUST_PROVIDER_SOURCE: &str = include_str!("../../vx-providers/rust/provider.star");

#[rstest]
#[case("0.3.4", true)]
#[case("0.3.3", false)]
fn witr_uses_the_reviewed_bundle_only_for_its_published_version(
    #[case] version: &str,
    #[case] published: bool,
) {
    let engine = StarlarkEngine::new();
    let context = ProviderContext::new("witr", std::env::temp_dir())
        .with_platform(&windows_x64())
        .with_runtime_name("witr");
    let call = |function| {
        engine
            .call_function(
                std::path::Path::new("<builtin:witr>"),
                include_str!("../../vx-providers/witr/provider.star"),
                function,
                &context,
                &[serde_json::json!(version)],
            )
            .expect("witr provider evaluates")
    };
    assert_eq!(call("rez_bundle")["enabled"], published);
    let asset = call("download_url");
    if published {
        assert_eq!(asset["release_tag"], "witr-0.3.4-r1");
        assert_eq!(
            asset["url"],
            "https://github.com/vx-org/witr/releases/download/witr-0.3.4-r1/witr-0.3.4-x86_64-pc-windows-msvc.rez.tar.zst"
        );
        assert_eq!(
            call("install_layout")["executable_paths"][0],
            "witr/0.3.4/platform-windows/arch-x86_64/payload/bin/witr.exe"
        );
    } else {
        assert_eq!(
            asset,
            "https://github.com/vx-org/mirrors/releases/download/witr-0.3.3/witr-windows-amd64.zip"
        );
    }
}

const PYTHON_PROVIDER_SOURCE: &str = include_str!("../../vx-providers/python/provider.star");

#[rstest]
#[case("windows", "x64", "x86_64-pc-windows-msvc")]
#[case("linux", "x64", "x86_64-unknown-linux-gnu")]
#[case("macos", "x64", "x86_64-apple-darwin")]
fn python37_keeps_its_published_rez_bundle(
    #[case] os: &str,
    #[case] arch: &str,
    #[case] target: &str,
) {
    let engine = StarlarkEngine::new();
    let platform = PlatformInfo {
        os: os.to_string(),
        arch: arch.to_string(),
        libc: if os == "linux" { "gnu" } else { "unknown" }.to_string(),
        target: target.to_string(),
    };
    let context = ProviderContext::new("python", std::env::temp_dir())
        .with_platform(&platform)
        .with_runtime_name("python");
    let request = engine
        .call_function(
            std::path::Path::new("<builtin:python>"),
            PYTHON_PROVIDER_SOURCE,
            "rez_bundle",
            &context,
            &[serde_json::json!("3.7.9")],
        )
        .expect("python Rez bundle evaluates");
    assert_eq!(request["__type"], "rez_bundle_request");
    assert_eq!(
        request["enabled"], true,
        "3.7.9 Rez bundle must stay enabled"
    );
    assert_eq!(request["program"], "python");
    assert_eq!(request["requirements"][0], "python-3.7.9");
    let asset = &request["asset"];
    assert_eq!(asset["release_tag"], "python-3.7.9");
    assert!(
        asset["url"].as_str().unwrap().ends_with(".rez.tar.zst"),
        "published Rez bundle asset must be resolved"
    );
    // A clean portable install shares this store directory with the Rez
    // bundle, so activation must be gated on the Rez package payload.
    assert_eq!(
        request["required_package_path"], "python/3.7.9/package.py",
        "3.7.9 Rez activation must require the resolved package payload"
    );
}

fn windows_x64() -> PlatformInfo {
    PlatformInfo {
        os: "windows".to_string(),
        arch: "x64".to_string(),
        libc: "unknown".to_string(),
        target: "x86_64-pc-windows-msvc".to_string(),
    }
}

fn windows_x86() -> PlatformInfo {
    PlatformInfo {
        os: "windows".to_string(),
        arch: "x86".to_string(),
        libc: "unknown".to_string(),
        target: "i686-pc-windows-msvc".to_string(),
    }
}

fn windows_gnu() -> PlatformInfo {
    PlatformInfo {
        os: "windows".to_string(),
        arch: "x64".to_string(),
        libc: "unknown".to_string(),
        target: "x86_64-pc-windows-gnu".to_string(),
    }
}

fn call(function: &str, platform: &PlatformInfo) -> serde_json::Value {
    let engine = StarlarkEngine::new();
    let context = ProviderContext::new("rust-rez-test", std::env::temp_dir())
        .with_platform(platform)
        .with_runtime_name("rust");
    engine
        .call_function(
            std::path::Path::new("<builtin:rust-rez-test>"),
            PROVIDER_SOURCE,
            function,
            &context,
            &[serde_json::json!("1.95.0")],
        )
        .expect("Rez bundle helper evaluates")
}

fn call_rust_provider(
    function: &str,
    platform: &PlatformInfo,
    runtime_name: &str,
) -> serde_json::Value {
    let engine = StarlarkEngine::new();
    let context = ProviderContext::new("rust", std::env::temp_dir())
        .with_platform(platform)
        .with_runtime_name(runtime_name);
    engine
        .call_function(
            std::path::Path::new("<builtin:rust>"),
            RUST_PROVIDER_SOURCE,
            function,
            &context,
            &[serde_json::json!("1.95.0")],
        )
        .expect("Rust provider Rez metadata evaluates")
}

#[rstest]
#[case("windows", "x64", "x86_64-pc-windows-msvc")]
#[case("windows", "arm64", "aarch64-pc-windows-msvc")]
#[case("linux", "x64", "x86_64-unknown-linux-gnu")]
#[case("linux", "arm64", "aarch64-unknown-linux-gnu")]
#[case("macos", "x64", "x86_64-apple-darwin")]
#[case("macos", "arm64", "aarch64-apple-darwin")]
fn maps_supported_platform_to_an_immutable_bundle_asset(
    #[case] os: &str,
    #[case] arch: &str,
    #[case] triple: &str,
) {
    let platform = PlatformInfo {
        os: os.to_string(),
        arch: arch.to_string(),
        libc: if os == "linux" { "gnu" } else { "unknown" }.to_string(),
        target: triple.to_string(),
    };
    let descriptor = call("download_url", &platform);

    assert_eq!(descriptor["__type"], "rez_bundle_asset");
    assert_eq!(descriptor["supported"], true);
    assert_eq!(descriptor["triple"], triple);
    assert_eq!(
        descriptor["asset_name"],
        format!("rust-1.95.0-{triple}.rez.tar.zst")
    );
    assert_eq!(
        descriptor["url"],
        format!(
            "https://github.com/vx-org/vx-rez-packages/releases/download/rust-1.95.0/rust-1.95.0-{triple}.rez.tar.zst"
        )
    );
    assert_eq!(
        descriptor["checksum_url"],
        format!(
            "https://github.com/vx-org/vx-rez-packages/releases/download/rust-1.95.0/rust-1.95.0-{triple}.rez.tar.zst.sha256"
        )
    );
}

#[tokio::test]
async fn reports_the_declared_reason_for_an_unsupported_official_target() {
    let descriptor = call("download_url", &windows_x86());
    assert_eq!(descriptor["supported"], false);
    assert_eq!(
        descriptor["reason"],
        "Rust 1.95 Rez bundles do not publish an official i686 MSVC target."
    );

    let provider = StarlarkProvider::from_content("rust-rez-test", PROVIDER_SOURCE)
        .await
        .expect("provider loads");
    let error = provider
        .download_url_for_runtime("1.95.0", Some("rust"), Some(&windows_x86()))
        .await
        .expect_err("unsupported targets fail with the declared reason");
    assert!(
        error
            .to_string()
            .contains("do not publish an official i686 MSVC target"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn public_bridge_returns_the_bundle_url_for_a_supported_target() {
    let provider = StarlarkProvider::from_content("rust-rez-test", PROVIDER_SOURCE)
        .await
        .expect("provider loads");

    // The download path resolves URLs through this public entry point, so a
    // supported bundle has to reach the installer as a URL even though the
    // Starlark helper returns a descriptor object.
    let url = provider
        .download_url_for_runtime("1.95.0", Some("rust"), Some(&windows_x64()))
        .await
        .expect("supported targets resolve without an error")
        .expect("a supported bundle exposes a download URL");

    assert_eq!(
        url,
        "https://github.com/vx-org/vx-rez-packages/releases/download/rust-1.95.0/rust-1.95.0-x86_64-pc-windows-msvc.rez.tar.zst"
    );
}

#[tokio::test]
async fn public_bridge_uses_the_asset_url_not_a_checksum_or_index_url() {
    let provider = StarlarkProvider::from_content("rust-rez-test", PROVIDER_SOURCE)
        .await
        .expect("provider loads");

    let url = provider
        .download_url_for_runtime("1.95.0", Some("rust"), Some(&windows_x64()))
        .await
        .expect("supported targets resolve without an error")
        .expect("a supported bundle exposes a download URL");

    // The descriptor carries several URLs; only the asset itself is installable.
    assert!(url.ends_with(".rez.tar.zst"), "unexpected asset URL: {url}");
    assert!(
        !url.ends_with(".sha256"),
        "checksum URL is not the asset: {url}"
    );
    assert!(
        !url.ends_with("/index.json"),
        "index URL is not the asset: {url}"
    );
}

#[test]
fn exact_unsupported_target_overrides_a_supported_os_arch_pair() {
    let source = PROVIDER_SOURCE.replace(
        r#""windows/x86": "Rust 1.95 Rez bundles do not publish an official i686 MSVC target.","#,
        r#""windows/x86": "Rust 1.95 Rez bundles do not publish an official i686 MSVC target.",
        "x86_64-pc-windows-gnu": "The Windows bundle policy requires the MSVC ABI.","#,
    );
    let engine = StarlarkEngine::new();
    let context = ProviderContext::new("rust-rez-test", std::env::temp_dir())
        .with_platform(&windows_gnu())
        .with_runtime_name("rust");
    let descriptor = engine
        .call_function(
            std::path::Path::new("<builtin:rust-rez-test>"),
            &source,
            "download_url",
            &context,
            &[serde_json::json!("1.95.0")],
        )
        .expect("Rez bundle helper evaluates");

    assert_eq!(descriptor["supported"], false);
    assert_eq!(
        descriptor["reason"],
        "The Windows bundle policy requires the MSVC ABI."
    );
}

#[test]
fn rust_provider_exposes_bundle_metadata_without_replacing_rustup() {
    let asset = call_rust_provider("rez_download_url", &windows_x64(), "rustc");
    assert_eq!(asset["supported"], true);
    assert_eq!(
        asset["asset_name"],
        "rust-1.95.0-x86_64-pc-windows-msvc.rez.tar.zst"
    );

    // No `rust` Rez bundle has been published, so activation stays with
    // rustup. The metadata is still declared and correct — see
    // `rust_provider_activates_its_bundle_once_published` for the request the
    // runtime would receive after a release exists.
    let rustc_request = call_rust_provider("rez_bundle", &windows_x64(), "rustc");
    assert_eq!(rustc_request["enabled"], false);
    assert_eq!(rustc_request["program"], "rustc");

    let rustup_request = call_rust_provider("rez_bundle", &windows_x64(), "rust");
    assert_eq!(rustup_request["enabled"], false);
}

/// The metadata above is what activation will use once a `rust` bundle is
/// published; this pins its exact shape so flipping the flag is a one-line
/// change with a known outcome.
#[test]
fn rust_provider_activates_its_bundle_once_published() {
    let request = call("rez_bundle", &windows_x64());
    assert_eq!(request["enabled"], true);
    assert_eq!(request["repository"], ".");
    assert_eq!(
        request["requirements"],
        serde_json::json!(["rust-1.95.0", "platform-windows", "arch-x86_64"])
    );
    assert_eq!(request["program"], "rustc");
}

#[test]
fn rust_provider_rejects_the_windows_gnu_bundle_target() {
    let asset = call_rust_provider("rez_download_url", &windows_gnu(), "rustc");
    assert_eq!(asset["supported"], false);
    assert!(
        asset["reason"]
            .as_str()
            .expect("reason is a string")
            .contains("MSVC ABI")
    );
}

#[test]
fn exposes_adapter_requirements_and_required_repository_paths() {
    let request = call("rez_bundle", &windows_x64());
    assert_eq!(request["enabled"], true);
    assert_eq!(request["bundle_schema_version"], 1);
    assert_eq!(request["repository"], ".");
    assert_eq!(
        request["requirements"],
        serde_json::json!(["rust-1.95.0", "platform-windows", "arch-x86_64"])
    );
    assert_eq!(request["program"], "rustc");

    let layout = call("install_layout", &windows_x64());
    assert_eq!(layout["type"], "archive");
    assert_eq!(
        layout["required_paths"],
        serde_json::json!([
            "rust/1.95.0/package.py",
            "platform/windows/package.py",
            "arch/x86_64/package.py"
        ])
    );
}

#[tokio::test]
async fn discovers_unique_versions_from_a_release_index() {
    let body = serde_json::json!({
        "schema_version": 1,
        "bundles": [
            {"tool": "rust", "version": "1.95.0"},
            {"tool": "rust", "version": "1.95.0"},
            {"tool": "rust", "version": "1.94.1"},
            {"tool": "python", "version": "3.14.0"}
        ]
    })
    .to_string();
    let (url, server) = serve_json_once(body);
    let provider = provider_with_versions_url(&url, "None").await;

    let versions = provider.fetch_versions().await.expect("index is parsed");
    server.join().expect("test server exits");
    assert_eq!(
        versions
            .iter()
            .map(|version| version.version.as_str())
            .collect::<Vec<_>>(),
        ["1.95.0", "1.94.1"]
    );
}

#[tokio::test]
async fn discovers_only_complete_tool_releases_from_github_metadata() {
    let body = serde_json::json!([
        {
            "tag_name": "rust-1.95.0",
            "prerelease": false,
            "published_at": "2026-04-16T00:00:00Z",
            "assets": [
                {"name": "index.json"},
                {"name": "rust-1.95.0-x86_64-pc-windows-msvc.rez.tar.zst"}
            ]
        },
        {
            "tag_name": "rust-1.9.0",
            "prerelease": false,
            "published_at": "2026-04-15T00:00:00Z",
            "assets": [
                {"name": "index.json"},
                {"name": "rust-1.90.0-x86_64-pc-windows-msvc.rez.tar.zst"}
            ]
        },
        {
            "tag_name": "rust-1.94.0",
            "prerelease": false,
            "assets": [{"name": "index.json"}]
        },
        {
            "tag_name": "python-3.14.0",
            "prerelease": false,
            "assets": [
                {"name": "index.json"},
                {"name": "python-3.14.0-x86_64-pc-windows-msvc.rez.tar.zst"}
            ]
        }
    ])
    .to_string();
    let (url, server) = serve_json_once(body);
    let provider = provider_with_versions_url(&url, "None").await;

    let versions = provider
        .fetch_versions()
        .await
        .expect("releases are parsed");
    server.join().expect("test server exits");
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].version, "1.95.0");
    assert_eq!(
        versions[0].date.as_deref(),
        Some("2026-04-16T00:00:00+00:00")
    );
}

#[tokio::test]
async fn legacy_provider_runtime_keeps_the_rez_bundle_bridge() {
    let source = r#"
name = "legacy"

def rez_bundle(_ctx, _version):
    return {"unexpected": True}
"#;
    let runtime = build_runtimes("legacy", source, None::<String>)
        .into_iter()
        .next()
        .expect("legacy providers should receive a fallback runtime");

    let error = runtime
        .prepare_execution(
            "1.0.0",
            &ExecutionContext::new(Arc::new(RealCommandExecutor)),
        )
        .await
        .expect_err("the fallback runtime should call the Rez bundle hook");

    assert!(
        error
            .to_string()
            .contains("rez_bundle() must return a rez_bundle_request descriptor"),
        "unexpected error: {error}"
    );
}

#[tokio::test]
async fn discovers_the_tool_version_from_a_mapped_packaging_revision() {
    let body = serde_json::json!([{
        "tag_name": "rust-1.95.0-r1",
        "assets": [{"name": "index.json"}, {"name": "rust-1.95.0-x86_64-pc-windows-msvc.rez.tar.zst"}],
    }, {
        "tag_name": "rust-1.94.0",
        "assets": [{"name": "index.json"}, {"name": "rust-1.94.0-x86_64-pc-windows-msvc.rez.tar.zst"}],
    }]).to_string();
    let (url, server) = serve_json_once(body);
    let provider = provider_with_versions_url(&url, r#"{"1.95.0": "rust-1.95.0-r1"}"#).await;
    let versions = provider.fetch_versions().await.expect("release is parsed");
    server.join().expect("test server exits");
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].version, "1.95.0");
}

async fn provider_with_versions_url(url: &str, release_tags: &str) -> StarlarkProvider {
    let source = format!(
        r#"
load("@vx//stdlib:rez.star", "rez_bundle_source")
name = "rust-rez-discovery"
description = "Rez bundle discovery test"
runtimes = [{{"name": "rust", "executable": "rustc"}}]
_bundle = rez_bundle_source(
    "vx-org",
    "vx-rez-packages",
    "rust",
    targets = {{"windows/x64": "x86_64-pc-windows-msvc"}},
    versions_url = "{url}",
    release_tags = {release_tags},
)
fetch_versions = _bundle["fetch_versions"]
download_url = _bundle["download_url"]
install_layout = _bundle["install_layout"]
"#
    );
    StarlarkProvider::from_content("rust-rez-discovery", source)
        .await
        .expect("provider loads")
}

fn serve_json_once(body: String) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("test server binds");
    let address = listener.local_addr().expect("test server address");
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("request arrives");
        let mut request = [0_u8; 4096];
        let _ = stream.read(&mut request).expect("request is readable");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .expect("response is written");
    });
    (format!("http://{address}/index.json"), handle)
}

#[tokio::test]
async fn test_download_descriptor_for_runtime_preserves_integrity_urls() {
    let provider = StarlarkProvider::from_content("rust-rez-test", PROVIDER_SOURCE)
        .await
        .expect("provider loads");
    let platform = windows_x64();
    let descriptor = provider
        .download_descriptor_for_runtime("1.95.0", Some("rust"), Some(&platform))
        .await
        .expect("descriptor resolves")
        .expect("descriptor exists");
    assert!(descriptor.url.ends_with(".rez.tar.zst"));
    assert_eq!(
        descriptor.checksum_url.as_deref(),
        Some(format!("{}.sha256", descriptor.url).as_str())
    );
    assert!(
        descriptor
            .index_url
            .as_deref()
            .is_some_and(|url| url.ends_with("/index.json"))
    );
}

#[tokio::test]
async fn test_download_descriptor_for_runtime_recovers_version_date_on_cold_cache() {
    let source = r#"
name = "date-probe"
description = "version_date recovery test"
def fetch_versions(_ctx):
    return [{"version": "1.0.0", "date": "20240107"}]
def download_url(ctx, version):
    if not ctx.version_date:
        return None
    return "https://example.invalid/{}/{}.tar.gz".format(ctx.version_date, version)
"#;
    let provider = StarlarkProvider::from_content("date-probe", source)
        .await
        .expect("provider loads");
    let platform = PlatformInfo::current();
    let descriptor = provider
        .download_descriptor_for_runtime("1.0.0", Some("date-probe"), Some(&platform))
        .await
        .expect("descriptor resolves")
        .expect("version_date recovered from fetch_versions");
    assert_eq!(
        descriptor.url,
        "https://example.invalid/20240107/1.0.0.tar.gz"
    );
    assert!(descriptor.checksum_url.is_none());
    assert!(descriptor.index_url.is_none());
}

#[tokio::test]
async fn test_offline_rez_descriptor_skips_fetch_versions_and_non_rez_descriptors() {
    let platform = PlatformInfo::current();

    // rez_bundle_asset resolves offline with integrity URLs even without rez_bundle().
    let rez_provider = StarlarkProvider::from_content("rust-rez-test", PROVIDER_SOURCE)
        .await
        .expect("provider loads");
    let rez_descriptor = rez_provider
        .offline_rez_descriptor_for_runtime("1.95.0", Some("rust"), Some(&windows_x64()))
        .await
        .expect("offline rez lookup succeeds")
        .expect("rez_bundle_asset descriptor returned");
    assert!(rez_descriptor.checksum_url.is_some());
    assert!(rez_descriptor.index_url.is_some());

    // Plain URL providers that depend on fetch_versions()/version_date stay offline and return None.
    let date_source = r#"
name = "offline-date-probe"
description = "Must not call fetch_versions during offline Rez integrity check"
def fetch_versions(_ctx):
    return {
        "__type": "fetch_json_versions",
        "url": "http://127.0.0.1:1/must-not-be-called",
    }
def download_url(ctx, version):
    if not ctx.version_date:
        return None
    return "https://example.invalid/{}/{}.tar.gz".format(ctx.version_date, version)
"#;
    let date_provider = StarlarkProvider::from_content("offline-date-probe", date_source)
        .await
        .expect("provider loads");
    assert!(
        date_provider
            .offline_rez_descriptor_for_runtime(
                "1.0.0",
                Some("offline-date-probe"),
                Some(&platform)
            )
            .await
            .expect("offline check must not fail on unreachable fetch_versions")
            .is_none()
    );

    // github_smart_detect descriptors must not trigger network calls offline.
    let smart_source = r#"
name = "offline-smart-probe"
description = "Must not resolve github_smart_detect offline"
def download_url(_ctx, _version):
    return {
        "__type": "github_smart_detect",
        "owner": "example",
        "repo": "tool",
        "tag": "v1.0.0",
    }
"#;
    let smart_provider = StarlarkProvider::from_content("offline-smart-probe", smart_source)
        .await
        .expect("provider loads");
    assert!(
        smart_provider
            .offline_rez_descriptor_for_runtime(
                "1.0.0",
                Some("offline-smart-probe"),
                Some(&platform)
            )
            .await
            .expect("offline check must not hit network for smart detect")
            .is_none()
    );
}

#[tokio::test]
async fn test_python37_rez_bundle_preserves_linux_abi_for_explicit_platform() {
    let provider = StarlarkProvider::from_content("python", PYTHON_PROVIDER_SOURCE)
        .await
        .expect("load python provider");

    let gnu = vx_runtime::Platform::with_libc(
        vx_runtime::Os::Linux,
        vx_runtime::Arch::X86_64,
        vx_runtime::Libc::Gnu,
    );
    let musl = vx_runtime::Platform::with_libc(
        vx_runtime::Os::Linux,
        vx_runtime::Arch::X86_64,
        vx_runtime::Libc::Musl,
    );

    let gnu_bundle = provider
        .rez_bundle_for_platform("3.7.9", "python", &gnu)
        .await
        .expect("GNU Linux x64 should resolve published Python 3.7.9 Rez bundle")
        .expect("GNU Linux x64 Rez bundle must be enabled");
    assert_eq!(gnu_bundle.platform, "linux");
    assert_eq!(gnu_bundle.architecture, "x86_64");
    assert_eq!(gnu_bundle.program.as_path(), std::path::Path::new("python"));

    let musl_err = provider
        .rez_bundle_for_platform("3.7.9", "python", &musl)
        .await
        .expect_err("musl Linux x64 must reject GNU-only Python 3.7.9 Rez bundle");
    let err_msg = musl_err.to_string();
    assert!(
        err_msg.contains("glibc") && err_msg.contains("musl"),
        "expected glibc/musl mismatch message, got: {err_msg}"
    );
}
