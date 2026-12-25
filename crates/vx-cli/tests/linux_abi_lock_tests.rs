//! Cross-target Linux ABI lock generation and lookup isolation tests.

use std::collections::HashMap;
use std::path::Path;

use rstest::rstest;
use vx_cli::commands::install::resolve_locked_download_url_for_platform;
use vx_cli::commands::lock::{common_platforms, resolve_platform_urls_for_lock};
use vx_resolver::{LockFile, LockedTool};
use vx_runtime::{Arch, Libc, ManifestDrivenRuntime, Os, Platform, ProviderSource};

#[tokio::test]
async fn test_resolve_platform_urls_for_lock_emits_linux_abi_keys() {
    let platforms = common_platforms();
    assert!(platforms.contains(&Platform::with_libc(Os::Linux, Arch::X86_64, Libc::Gnu)));
    assert!(platforms.contains(&Platform::with_libc(Os::Linux, Arch::X86_64, Libc::Musl)));
    assert!(platforms.contains(&Platform::with_libc(Os::Linux, Arch::Aarch64, Libc::Gnu)));
    assert!(platforms.contains(&Platform::with_libc(Os::Linux, Arch::Aarch64, Libc::Musl)));

    let runtime = ManifestDrivenRuntime::new("abi-tool", "abi-tool", ProviderSource::BuiltIn)
        .with_download_url(|version, platform| {
            let url = format!(
                "https://example.invalid/abi-tool-{version}-{}.tar.gz",
                platform.rust_target_triple()
            );
            Box::pin(async move { Ok(Some(url)) })
        });

    let entries = resolve_platform_urls_for_lock(&runtime, "1.0.0").await;
    let url_map: HashMap<String, String> = entries
        .into_iter()
        .map(|(_platform, key, url)| (key, url))
        .collect();

    assert_eq!(
        url_map.get("linux-x64-gnu").map(String::as_str),
        Some("https://example.invalid/abi-tool-1.0.0-x86_64-unknown-linux-gnu.tar.gz")
    );
    assert_eq!(
        url_map.get("linux-x64-musl").map(String::as_str),
        Some("https://example.invalid/abi-tool-1.0.0-x86_64-unknown-linux-musl.tar.gz")
    );
    assert_eq!(
        url_map.get("linux-arm64-gnu").map(String::as_str),
        Some("https://example.invalid/abi-tool-1.0.0-aarch64-unknown-linux-gnu.tar.gz")
    );
    assert_eq!(
        url_map.get("linux-arm64-musl").map(String::as_str),
        Some("https://example.invalid/abi-tool-1.0.0-aarch64-unknown-linux-musl.tar.gz")
    );
    assert!(
        !url_map.contains_key("linux-x64"),
        "new lock entries must use ABI-qualified Linux keys"
    );
}

#[rstest]
#[case(
    Libc::Musl,
    "x86_64-unknown-linux-gnu",
    None,
    &[
        ("linux-x64-gnu", "https://example.invalid/gnu.tar.gz"),
        ("linux-x64-musl", "https://example.invalid/musl.tar.gz"),
    ],
    Some("https://example.invalid/musl.tar.gz")
)]
#[case(
    Libc::Musl,
    "x86_64-unknown-linux-gnu",
    None,
    &[("linux-x64", "https://example.invalid/legacy-gnu.tar.gz")],
    None
)]
#[case(
    Libc::Musl,
    "x86_64-unknown-linux-gnu",
    Some("https://example.invalid/primary-gnu.tar.gz"),
    &[],
    None
)]
#[case(
    Libc::Musl,
    "x86_64-unknown-linux-musl",
    Some("https://example.invalid/primary-musl.tar.gz"),
    &[],
    Some("https://example.invalid/primary-musl.tar.gz")
)]
#[case(
    Libc::Gnu,
    "x86_64-unknown-linux-gnu",
    None,
    &[("linux-x64", "https://example.invalid/legacy-gnu.tar.gz")],
    Some("https://example.invalid/legacy-gnu.tar.gz")
)]
#[case(
    Libc::Gnu,
    "x86_64-unknown-linux-gnu",
    None,
    &[
        ("linux-x64-gnu", "https://example.invalid/gnu.tar.gz"),
        ("linux-x64-musl", "https://example.invalid/musl.tar.gz"),
    ],
    Some("https://example.invalid/gnu.tar.gz")
)]
fn test_resolve_locked_download_url_isolates_musl_from_legacy_linux_key(
    #[case] host_libc: Libc,
    #[case] lock_metadata_platform: &str,
    #[case] download_url: Option<&str>,
    #[case] platform_urls: &[(&str, &str)],
    #[case] expected: Option<&str>,
) {
    let mut lockfile = LockFile::new();
    lockfile.metadata.platform = lock_metadata_platform.to_string();

    let mut locked_tool = LockedTool::new("1.0.0".to_string(), "provider".to_string());
    if let Some(url) = download_url {
        locked_tool = locked_tool.with_download_url(url.to_string());
    }
    for (key, url) in platform_urls {
        locked_tool = locked_tool.with_platform_url((*key).to_string(), (*url).to_string());
    }

    let current_platform = Platform::with_libc(Os::Linux, Arch::X86_64, host_libc);
    let resolved = resolve_locked_download_url_for_platform(
        &lockfile,
        &locked_tool,
        "abi-tool",
        Path::new("."),
        &current_platform,
    );

    assert_eq!(
        resolved
            .as_ref()
            .map(|(ver, url)| (ver.as_str(), url.as_str())),
        expected.map(|url| ("1.0.0", url))
    );
}
