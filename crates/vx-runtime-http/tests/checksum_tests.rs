use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use sha2::{Digest, Sha256};
use vx_cache::{CacheLookupResult, DownloadCache};
use vx_runtime::Installer;
use vx_runtime_http::RealInstaller;

fn archive_bytes() -> Vec<u8> {
    let mut output = Cursor::new(Vec::new());
    let mut zip = zip::ZipWriter::new(&mut output);
    zip.start_file("bin/rez", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"rez").unwrap();
    zip.finish().unwrap();
    output.into_inner()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn serve_routes(routes: Vec<(String, Vec<u8>, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen_clone = Arc::clone(&seen);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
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
            seen_clone.lock().unwrap().push(path.to_string());
            if let Some((_, body, content_type)) = routes.iter().find(|(route, _, _)| route == path)
            {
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
    (address, seen)
}

#[tokio::test]
async fn test_matching_archive_digest_with_sidecar_and_index_verifies_before_extract() {
    let archive = archive_bytes();
    let expected = sha256_hex(&archive);
    let checksum = format!(
        "{}  other-artifact.zip\n{}  artifact.zip\n",
        "f".repeat(64),
        expected
    );
    let index = serde_json::json!({
        "assets": [
            {
                "download_url": "https://example.invalid/releases/artifact.zip",
                "sha256": expected
            }
        ]
    })
    .to_string();
    let (base, _seen) = serve_routes(vec![
        ("/artifact.zip".into(), archive, "application/zip"),
        (
            "/artifact.sha256".into(),
            checksum.into_bytes(),
            "text/plain",
        ),
        ("/index.json".into(), index.into_bytes(), "application/json"),
    ]);

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("rez");
    let metadata = HashMap::from([
        ("checksum_url".into(), format!("{base}/artifact.sha256")),
        ("index_url".into(), format!("{base}/index.json")),
    ]);

    RealInstaller::new()
        .download_with_layout(&format!("{base}/artifact.zip"), &dest, &metadata)
        .await
        .unwrap();
    assert!(dest.join("bin/rez").is_file());
}

#[tokio::test]
async fn test_mismatched_archive_digest_is_rejected_without_caching_or_extracting() {
    let archive = archive_bytes();
    let checksum = format!("{}  artifact.zip\n", "0".repeat(64));
    let (base, _seen) = serve_routes(vec![
        ("/artifact.zip".into(), archive, "application/zip"),
        (
            "/artifact.sha256".into(),
            checksum.into_bytes(),
            "text/plain",
        ),
    ]);

    let temp = tempfile::tempdir().unwrap();
    let cache_dir = temp.path().join("cache");
    let dest = temp.path().join("rez");
    let url = format!("{base}/artifact.zip");
    let metadata = HashMap::from([("checksum_url".into(), format!("{base}/artifact.sha256"))]);

    let err = RealInstaller::with_download_cache(cache_dir.clone())
        .download_with_layout(&url, &dest, &metadata)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("SHA256 mismatch"));
    assert!(!dest.exists());
    assert!(matches!(
        DownloadCache::new(cache_dir).lookup(&url),
        CacheLookupResult::Miss
    ));
}

#[tokio::test]
async fn test_index_only_verifies_matching_and_rejects_mismatched_digest() {
    let archive = archive_bytes();
    let expected = sha256_hex(&archive);
    let good_index = serde_json::json!({
        "assets": [{"download_url": "https://example.invalid/artifact.zip", "sha256": expected}]
    })
    .to_string();
    let bad_index = serde_json::json!({
        "assets": [{"download_url": "https://example.invalid/artifact.zip", "sha256": "0".repeat(64)}]
    })
    .to_string();
    let (base, _seen) = serve_routes(vec![
        ("/artifact.zip".into(), archive, "application/zip"),
        (
            "/good-index.json".into(),
            good_index.into_bytes(),
            "application/json",
        ),
        (
            "/bad-index.json".into(),
            bad_index.into_bytes(),
            "application/json",
        ),
    ]);

    let temp = tempfile::tempdir().unwrap();
    let url = format!("{base}/artifact.zip");

    let good_dest = temp.path().join("good");
    RealInstaller::new()
        .download_with_layout(
            &url,
            &good_dest,
            &HashMap::from([("index_url".into(), format!("{base}/good-index.json"))]),
        )
        .await
        .unwrap();
    assert!(good_dest.join("bin/rez").is_file());

    let bad_dest = temp.path().join("bad");
    let err = RealInstaller::new()
        .download_with_layout(
            &url,
            &bad_dest,
            &HashMap::from([("index_url".into(), format!("{base}/bad-index.json"))]),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("SHA256 mismatch"));
    assert!(!bad_dest.exists());
}

#[tokio::test]
async fn test_conflicting_explicit_and_checksum_digests_fail_before_extract() {
    let archive = archive_bytes();
    let actual = sha256_hex(&archive);
    let checksum = format!("{}  artifact.zip\n", "1".repeat(64));
    let (base, _seen) = serve_routes(vec![
        ("/artifact.zip".into(), archive, "application/zip"),
        (
            "/artifact.sha256".into(),
            checksum.into_bytes(),
            "text/plain",
        ),
    ]);

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("rez");
    let metadata = HashMap::from([
        ("sha256".into(), actual),
        ("checksum_url".into(), format!("{base}/artifact.sha256")),
    ]);

    let err = RealInstaller::new()
        .download_with_layout(&format!("{base}/artifact.zip"), &dest, &metadata)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("does not match expected SHA-256"));
    assert!(!dest.exists());
}

#[tokio::test]
async fn test_checksum_lookup_requires_exact_basename_match() {
    let archive = archive_bytes();
    let actual = sha256_hex(&archive);
    let checksum = format!("{actual}  prefix-just-1.59.0.zip\n{actual} *\n{actual}  zip\n");
    let (base, _seen) = serve_routes(vec![
        ("/just-1.59.0.zip".into(), archive, "application/zip"),
        ("/just.sha256".into(), checksum.into_bytes(), "text/plain"),
    ]);

    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("just");
    let metadata = HashMap::from([("checksum_url".into(), format!("{base}/just.sha256"))]);

    let err = RealInstaller::new()
        .download_with_layout(&format!("{base}/just-1.59.0.zip"), &dest, &metadata)
        .await
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("does not contain SHA-256 for just-1.59.0.zip")
    );
    assert!(!dest.exists());
}
