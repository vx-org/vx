//! Unit tests for explicit Rez runtime artifact source contracts, credential
//! rejection, cross-platform `file://` resolution, and store identity isolation.

use std::collections::BTreeMap;

use rstest::rstest;
use vx_runtime::manifest_runtime::rez_source::{
    RezSourceInfo, SourceAuthRule, expand_portable_lock_url, file_url_to_path, path_to_file_url,
    read_local_catalog_json, resolve_bearer_token_for_url, url_origin, validate_release_tag,
    validate_source_location, validate_token_env_name,
};

#[rstest]
#[case("https://user:secret@artifacts.example.com/rez")]
#[case("https://ghp_secret_token@github.com/my-org/python/releases/download")]
#[case("http://token@127.0.0.1:8080/releases")]
#[case("https://artifacts.example.com/rez?token=supersecret")]
#[case("https://artifacts.example.com/rez?access_token=supersecret")]
#[case("https://artifacts.example.com/rez?api_key=supersecret")]
#[case("https://artifacts.example.com/rez?X-Amz-Signature=deadbeef")]
#[case("https://artifacts.example.com/rez?X-Goog-Credential=deadbeef")]
#[case("ftp://artifacts.example.com/rez")]
#[case("ssh://git@github.com/my-org/python")]
#[case("")]
fn rejects_credential_embedding_or_unsupported_source_locations(#[case] raw: &str) {
    let err = validate_source_location(raw)
        .expect_err("credential-bearing or invalid source location must be rejected");
    assert!(
        !err.to_string().is_empty(),
        "expected descriptive error for '{raw}'"
    );
}

#[rstest]
#[case("../escape")]
#[case("..")]
#[case(".")]
#[case("python-3.7.9/subpath")]
#[case("python-3.7.9\\subpath")]
#[case("python-3.7.9?token=1")]
#[case("python-3.7.9#frag")]
#[case("python 3.7.9")]
fn rejects_unsafe_release_tags(#[case] tag: &str) {
    assert!(
        validate_release_tag(tag).is_err(),
        "tag '{tag}' must be rejected"
    );
}

#[rstest]
#[case("ghp_1234567890abcdef")]
#[case("github_pat_11ABCDEF")]
#[case("glpat_abcdef123")]
#[case("123_STARTS_WITH_DIGIT")]
#[case("TOKEN=VALUE")]
#[case("MY-TOKEN-WITH-HYPHENS")]
#[case("")]
fn rejects_invalid_or_raw_secret_token_env_names(#[case] env_name: &str) {
    assert!(
        validate_token_env_name(env_name).is_err(),
        "token_env '{env_name}' must be rejected"
    );
}

#[test]
fn accepts_valid_token_env_identifier() {
    validate_token_env_name("VX_TEST_CUSTOM_SOURCE_TOKEN")
        .expect("valid POSIX env var identifier succeeds");
}

#[test]
fn project_relative_local_source_keeps_portable_lock_identity_without_machine_paths() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_dir = temp.path().join("workspace with spaces");
    std::fs::create_dir_all(project_dir.join("vendor/rez")).expect("create vendor/rez");

    let info = RezSourceInfo::resolve(
        "python",
        "./vendor/rez",
        None,
        Some("python-3.7.9-studio.1"),
        &BTreeMap::new(),
        None,
        Some(&project_dir),
        true,
    )
    .expect("project-relative local source resolves");

    assert_eq!(info.source_id, "file:./vendor/rez");
    assert!(info.is_project_relative_local());
    assert!(info.base_url.starts_with("file:///"));
    assert!(
        info.versions_url
            .ends_with("/python-3.7.9-studio.1/index.json")
    );

    let resolved_asset = format!(
        "{}/python-3.7.9-studio.1/python-3.7.9-x86_64-pc-windows-msvc.rez.tar.zst",
        info.base_url
    );
    let portable = info.portable_lock_url(&resolved_asset);
    assert_eq!(
        portable,
        "file:./vendor/rez/python-3.7.9-studio.1/python-3.7.9-x86_64-pc-windows-msvc.rez.tar.zst"
    );
    assert!(
        !portable.contains(&project_dir.to_string_lossy().to_string()),
        "portable lock URL must not leak machine-local checkout paths: {portable}"
    );

    // Expanding the portable URL on a completely different checkout directory produces
    // a valid file:// URL pointing into the new checkout directory.
    let second_checkout = temp.path().join("another-machine/checkout");
    let expanded =
        expand_portable_lock_url(&portable, &second_checkout).expect("expand portable URL");
    let expanded_path = file_url_to_path(&expanded)
        .expect("valid file:// URL")
        .expect("local path");
    assert_eq!(
        expanded_path,
        second_checkout
            .join("vendor")
            .join("rez")
            .join("python-3.7.9-studio.1")
            .join("python-3.7.9-x86_64-pc-windows-msvc.rez.tar.zst")
    );
}

#[test]
fn file_url_round_trips_paths_with_spaces() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir_with_spaces = temp
        .path()
        .join("rez repo")
        .join("python 3.7.9")
        .join("index.json");
    let url = path_to_file_url(&dir_with_spaces);
    assert!(url.starts_with("file:///"), "unexpected file URL: {url}");
    assert!(url.contains("%20"), "spaces must be percent-encoded: {url}");

    let round_tripped = file_url_to_path(&url)
        .expect("parse file URL")
        .expect("some path");
    assert_eq!(round_tripped, dir_with_spaces);
}

#[test]
fn distinct_sources_and_builds_of_same_version_receive_isolated_store_names() {
    let base_a = RezSourceInfo::resolve(
        "python",
        "https://artifacts-a.example.com/rez",
        None,
        Some("python-3.7.9-build.1"),
        &BTreeMap::new(),
        None,
        None,
        true,
    )
    .expect("resolve source A build 1");

    let base_a_build_2 = RezSourceInfo::resolve(
        "python",
        "https://artifacts-a.example.com/rez",
        None,
        Some("python-3.7.9-build.2"),
        &BTreeMap::new(),
        None,
        None,
        true,
    )
    .expect("resolve source A build 2");

    let base_b_build_1 = RezSourceInfo::resolve(
        "python",
        "https://artifacts-b.example.com/rez",
        None,
        Some("python-3.7.9-build.1"),
        &BTreeMap::new(),
        None,
        None,
        true,
    )
    .expect("resolve source B build 1");

    assert!(base_a.store_name.starts_with("python-rez-"));
    assert_ne!(
        base_a.store_name, "python",
        "custom source must never overwrite default store"
    );
    assert_ne!(
        base_a.store_name, base_a_build_2.store_name,
        "two builds of the same version from the same source must isolate store paths"
    );
    assert_ne!(
        base_a.store_name, base_b_build_1.store_name,
        "same version and build tag from two distinct sources must isolate store paths"
    );
}

#[test]
fn github_releases_download_source_infers_releases_api_and_covers_both_auth_origins() {
    let info = RezSourceInfo::resolve(
        "python",
        "https://github.com/my-org/python-rez/releases/download",
        None,
        None,
        &BTreeMap::new(),
        Some("MY_ORG_GH_TOKEN"),
        None,
        true,
    )
    .expect("GitHub releases source resolves");

    assert_eq!(
        info.versions_url,
        "https://api.github.com/repos/my-org/python-rez/releases?per_page=100"
    );
    let origins: Vec<String> = info.auth_rules().into_iter().map(|r| r.origin).collect();
    assert_eq!(
        origins,
        vec![
            "https://github.com".to_string(),
            "https://api.github.com".to_string()
        ]
    );
}

#[test]
fn bearer_token_is_scoped_strictly_to_configured_origin() {
    let env_key = "VX_TEST_SCOPED_TOKEN_EXAMPLE";
    // SAFETY: test-unique environment variable name not shared with other tests.
    unsafe {
        std::env::set_var(env_key, "scoped-secret-value");
    }

    let rules = vec![SourceAuthRule {
        origin: url_origin("https://private.artifacts.example.com:8443/rez").unwrap(),
        path_prefix: Some("/rez".to_string()),
        token_env: Some(env_key.to_string()),
    }];

    assert_eq!(
        resolve_bearer_token_for_url(
            "https://private.artifacts.example.com:8443/rez/python-3.7.9/index.json",
            &rules,
        )
        .as_deref(),
        Some("scoped-secret-value")
    );
    assert_eq!(
        resolve_bearer_token_for_url("https://other.example.com/rez/index.json", &rules),
        None,
        "configured token must never be sent to an unconfigured origin"
    );
    assert_eq!(
        resolve_bearer_token_for_url(
            "https://private.artifacts.example.com:9443/rez/index.json",
            &rules
        ),
        None,
        "configured token must respect exact origin port"
    );

    unsafe {
        std::env::remove_var(env_key);
    }
}

#[test]
fn local_catalog_aggregates_per_release_subdirectory_indices() {
    let temp = tempfile::tempdir().expect("tempdir");
    let rel_a = temp.path().join("python-3.7.9");
    let rel_b = temp.path().join("python-3.11.9");
    std::fs::create_dir_all(&rel_a).unwrap();
    std::fs::create_dir_all(&rel_b).unwrap();

    std::fs::write(
        rel_a.join("index.json"),
        serde_json::json!({
            "schema_version": 1,
            "bundles": [{"tool": "python", "version": "3.7.9"}]
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        rel_b.join("index.json"),
        serde_json::json!({
            "schema_version": 1,
            "bundles": [{"tool": "python", "version": "3.11.9"}]
        })
        .to_string(),
    )
    .unwrap();

    let catalog =
        read_local_catalog_json(&temp.path().join("index.json")).expect("aggregates subdirs");
    let versions: Vec<&str> = catalog["bundles"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["version"].as_str())
        .collect();
    assert_eq!(versions, vec!["3.11.9", "3.7.9"]);
}

#[test]
fn same_relative_source_across_distinct_projects_keeps_portable_identity_and_isolates_store_name() {
    let temp = tempfile::tempdir().expect("tempdir");
    let project_a = temp.path().join("project-a");
    let project_b = temp.path().join("project-b");
    std::fs::create_dir_all(project_a.join("vendor/rez")).unwrap();
    std::fs::create_dir_all(project_b.join("vendor/rez")).unwrap();

    for build in [Some("python-3.7.9-local"), None] {
        let info_a = RezSourceInfo::resolve(
            "python",
            "./vendor/rez",
            None,
            build,
            &BTreeMap::new(),
            None,
            Some(&project_a),
            true,
        )
        .expect("project A resolves");
        let info_b = RezSourceInfo::resolve(
            "python",
            "./vendor/rez",
            None,
            build,
            &BTreeMap::new(),
            None,
            Some(&project_b),
            true,
        )
        .expect("project B resolves");

        assert_eq!(info_a.source_id, "file:./vendor/rez");
        assert_eq!(info_a.source_id, info_b.source_id);
        assert_eq!(
            info_a.identity_hash, info_b.identity_hash,
            "portable lock identity must remain identical across checkouts"
        );
        assert_ne!(
            info_a.base_url, info_b.base_url,
            "concrete base_url must anchor at each project directory"
        );
        assert_ne!(
            info_a.store_name, info_b.store_name,
            "local store directories must not collide for identical relative paths"
        );
    }

    let info_a_again = RezSourceInfo::resolve(
        "python",
        "./vendor/rez",
        None,
        Some("python-3.7.9-local"),
        &BTreeMap::new(),
        None,
        Some(&project_a),
        true,
    )
    .expect("project A re-resolves");
    let info_a_first = RezSourceInfo::resolve(
        "python",
        "./vendor/rez",
        None,
        Some("python-3.7.9-local"),
        &BTreeMap::new(),
        None,
        Some(&project_a),
        true,
    )
    .expect("project A resolves");
    assert_eq!(info_a_first.store_name, info_a_again.store_name);
}

#[test]
fn path_prefix_auth_rules_disambiguate_same_origin_and_respect_segment_boundaries() {
    let key_a = "VX_TEST_PREFIX_TOKEN_A";
    let key_b = "VX_TEST_PREFIX_TOKEN_B";
    // SAFETY: test-unique environment variables not shared with other tests.
    unsafe {
        std::env::set_var(key_a, "token-for-team-a");
        std::env::set_var(key_b, "token-for-team-b");
    }

    let src_a = RezSourceInfo::resolve(
        "python",
        "https://artifacts.example.com/team-a",
        None,
        Some("python-3.7.9-a"),
        &BTreeMap::new(),
        Some(key_a),
        None,
        true,
    )
    .unwrap();
    let src_b = RezSourceInfo::resolve(
        "go",
        "https://artifacts.example.com/team-b",
        None,
        Some("go-1.22.0-b"),
        &BTreeMap::new(),
        Some(key_b),
        None,
        true,
    )
    .unwrap();

    let mut rules = src_a.auth_rules();
    rules.extend(src_b.auth_rules());

    assert_eq!(
        resolve_bearer_token_for_url(
            "https://artifacts.example.com/team-a/python-3.7.9-a/index.json",
            &rules,
        )
        .as_deref(),
        Some("token-for-team-a")
    );
    assert_eq!(
        resolve_bearer_token_for_url(
            "https://artifacts.example.com/team-b/go-1.22.0-b/index.json",
            &rules,
        )
        .as_deref(),
        Some("token-for-team-b")
    );
    assert_eq!(
        resolve_bearer_token_for_url("https://artifacts.example.com/team-ab/index.json", &rules),
        None,
        "path prefix /team-a must not match sibling prefix /team-ab"
    );

    unsafe {
        std::env::remove_var(key_a);
        std::env::remove_var(key_b);
    }
}
