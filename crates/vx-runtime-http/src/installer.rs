//! Real installer implementation

use crate::http_client::RealHttpClient;
use anyhow::{Context, Result};
use async_trait::async_trait;
use backon::{ExponentialBuilder, Retryable};
use std::path::Path;
use std::time::Duration;
use vx_runtime::manifest_runtime::rez_source::{SourceAuthRule, file_url_to_path};
use vx_runtime::{HttpClient, Installer};

/// Real installer for downloading and extracting archives
pub struct RealInstaller {
    http: RealHttpClient,
}

impl RealInstaller {
    /// Create a new real installer
    pub fn new() -> Self {
        Self {
            http: RealHttpClient::new(),
        }
    }

    /// Create a new installer with download caching enabled
    pub fn with_download_cache(cache_dir: std::path::PathBuf) -> Self {
        Self {
            http: RealHttpClient::new().with_download_cache(cache_dir),
        }
    }

    /// Attach origin-scoped authentication rules for explicitly configured artifact sources.
    pub fn with_source_auth_rules(mut self, rules: Vec<SourceAuthRule>) -> Self {
        self.http = self.http.with_source_auth_rules(rules);
        self
    }

    /// Extract filename from response headers and final URL.
    ///
    /// Tries in order:
    /// 1. Content-Disposition header
    /// 2. Final URL path (after redirects)
    fn extract_filename_from_response(
        response: &reqwest::Response,
        original_url: &str,
    ) -> Option<String> {
        // Try Content-Disposition header first
        if let Some(content_disposition) = response.headers().get("content-disposition")
            && let Ok(value) = content_disposition.to_str()
            && let Some(filename) = Self::parse_content_disposition(value)
        {
            tracing::debug!("Got filename from Content-Disposition: {}", filename);
            return Some(filename);
        }

        // Try to get filename from final URL (after redirects)
        let final_url = response.url().as_str();
        if final_url != original_url {
            let filename = final_url
                .split('/')
                .next_back()
                .unwrap_or("download")
                .split('?')
                .next()
                .unwrap_or("download");
            // Only use if it has a valid extension
            if filename.contains('.') && !filename.starts_with('.') {
                tracing::debug!("Got filename from final URL: {}", filename);
                return Some(filename.to_string());
            }
        }

        None
    }

    /// Download a file and return the detected filename from the server response.
    ///
    /// This avoids a separate HEAD request by extracting the filename from
    /// the GET response's Content-Disposition header or final redirected URL.
    /// For APIs like Adoptium that use redirect chains (307 → 302 → CDN),
    /// this saves ~3-5 seconds by eliminating the redundant HEAD round-trip.
    async fn download_and_detect_filename(
        &self,
        url: &str,
        dest: &Path,
        expected_sha256: Option<&str>,
    ) -> Result<Option<String>> {
        use futures_util::StreamExt;
        use indicatif::{ProgressBar, ProgressStyle};
        use tokio::io::AsyncWriteExt;

        // Check download cache first
        if let Some(cache) = &self.http.download_cache {
            let lookup = cache.lookup(url);
            match lookup {
                vx_cache::CacheLookupResult::Hit { path, metadata } => {
                    let filename = RealHttpClient::extract_display_name_from_url(url);
                    let size_mb = metadata.size as f64 / 1_000_000.0;
                    let pb = ProgressBar::new_spinner();
                    pb.set_style(
                        ProgressStyle::with_template(&format!(
                            "{filename} (cached) {{spinner:.green}} {size_mb:.1} MB"
                        ))
                        .unwrap_or_else(|_| ProgressStyle::default_spinner()),
                    );
                    pb.enable_steady_tick(std::time::Duration::from_millis(50));
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::copy(&path, dest)?;
                    pb.finish_and_clear();
                    self.verify_download(url, dest, expected_sha256)?;
                    tracing::debug!(url = url, cached_path = ?path, "Served from download cache");
                    // Return cached filename from metadata
                    let cached_filename = if !metadata.filename.is_empty()
                        && metadata.filename.contains('.')
                        && !metadata.filename.starts_with('.')
                    {
                        Some(metadata.filename.clone())
                    } else {
                        None
                    };
                    return Ok(cached_filename);
                }
                vx_cache::CacheLookupResult::NeedsRevalidation { path, metadata } => {
                    let filename = RealHttpClient::extract_display_name_from_url(url);
                    let size_mb = metadata.size as f64 / 1_000_000.0;
                    let pb = ProgressBar::new_spinner();
                    pb.set_style(
                        ProgressStyle::with_template(&format!(
                            "{filename} (cached) {{spinner:.green}} {size_mb:.1} MB"
                        ))
                        .unwrap_or_else(|_| ProgressStyle::default_spinner()),
                    );
                    pb.enable_steady_tick(std::time::Duration::from_millis(50));
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::copy(&path, dest)?;
                    pb.finish_and_clear();
                    self.verify_download(url, dest, expected_sha256)?;
                    tracing::debug!(url = url, cached_path = ?path, "Served from download cache (with ETag)");
                    return Ok(None);
                }
                vx_cache::CacheLookupResult::Miss => {}
            }
        }

        // Local file:// source repository: copy directly, verify SHA-256 before caching, and store in DownloadCache for offline reuse.
        if let Some(local_path) = file_url_to_path(url)? {
            if let Some(parent) = dest.parent() {
                std::fs::create_dir_all(parent)?;
            }
            tokio::fs::copy(&local_path, dest).await.with_context(|| {
                format!(
                    "failed to read artifact from local source {}",
                    local_path.display()
                )
            })?;
            self.verify_download(url, dest, expected_sha256)?;
            if let Some(cache) = &self.http.download_cache
                && let Err(e) = cache.store(url, dest, None, None, None)
            {
                tracing::warn!(url = url, error = %e, "Failed to cache local artifact");
            }
            let filename = local_path
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| s.contains('.') && !s.starts_with('.'))
                .map(str::to_string);
            return Ok(filename);
        }

        // Optimize URL with CDN if enabled
        let download_url = self.http.optimize_url(url).await;
        let using_cdn = download_url.as_str() != url;
        if using_cdn {
            tracing::info!(
                original = url,
                optimized = %download_url,
                "Using CDN accelerated URL"
            );
        }

        // Retry the initial HTTP GET request with exponential backoff.
        // This handles transient errors like 502 Bad Gateway from GitHub CDN.
        let url_owned = url.to_string();
        let download_url_owned = download_url.to_string();

        let fetch_response = {
            let url_ref = &url_owned;
            let download_url_ref = &download_url_owned;
            let http_ref = &self.http;

            (|| async {
                let response = http_ref
                    .authorized_get(download_url_ref.as_str())
                    .send()
                    .await;

                match response {
                    Ok(resp) if resp.status().is_success() => Ok((resp, using_cdn)),
                    Ok(resp) if using_cdn => {
                        let status = resp.status();
                        tracing::warn!(
                            cdn_url = %download_url_ref,
                            status = %status,
                            original_url = url_ref,
                            "CDN download failed, falling back to original URL"
                        );
                        let fallback_resp =
                            http_ref.authorized_get(url_ref).send().await.map_err(|e| {
                                DownloadError::retryable(format!("Download failed: {}", e))
                            })?;
                        if !fallback_resp.status().is_success() {
                            let status = fallback_resp.status();
                            return Err(DownloadError::from_status(status, url_ref));
                        }
                        Ok((fallback_resp, false))
                    }
                    Ok(resp) => {
                        let status = resp.status();
                        Err(DownloadError::from_status(status, url_ref))
                    }
                    Err(e) if using_cdn => {
                        tracing::warn!(
                            cdn_url = %download_url_ref,
                            error = %e,
                            original_url = url_ref,
                            "CDN download error, falling back to original URL"
                        );
                        let fallback_resp =
                            http_ref.authorized_get(url_ref).send().await.map_err(|e| {
                                DownloadError::retryable(format!("Download failed: {}", e))
                            })?;
                        if !fallback_resp.status().is_success() {
                            let status = fallback_resp.status();
                            return Err(DownloadError::from_status(status, url_ref));
                        }
                        Ok((fallback_resp, false))
                    }
                    Err(e) => Err(DownloadError::retryable(format!("Download failed: {}", e))),
                }
            })
            .retry(
                ExponentialBuilder::default()
                    .with_min_delay(Duration::from_secs(2))
                    .with_max_delay(Duration::from_secs(30))
                    .with_max_times(3)
                    .with_jitter(),
            )
            .notify(|err: &DownloadError, dur: Duration| {
                tracing::warn!(
                    error = %err,
                    retry_in = ?dur,
                    url = %url_owned,
                    "Retrying download after transient error"
                );
            })
            .when(|e: &DownloadError| e.is_retryable)
            .await
            .map_err(|e| anyhow::anyhow!("{}", e))?
        };

        let (response, actual_using_cdn) = fetch_response;

        // Extract filename from response BEFORE consuming the body
        let detected_filename = Self::extract_filename_from_response(&response, url);
        let total_size = response.content_length().unwrap_or(0);

        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let mut file = tokio::fs::File::create(dest).await?;
        let mut stream = response.bytes_stream();

        let filename_display = RealHttpClient::extract_display_name_from_url(url);
        let cdn_suffix = if actual_using_cdn { " [CDN]" } else { "" };

        // Use global progress manager to ensure progress bar is properly coordinated
        // with other output (messages, spinners, etc.)
        let pm = vx_console::global_progress_manager();
        let progress_bar = if total_size > 0 {
            let pb = pm.multi().add(ProgressBar::new(total_size));
            pb.set_style(
                ProgressStyle::with_template(&format!(
                    "{filename_display}{cdn_suffix} (download) {{wide_bar:.cyan/blue}} {{bytes}}/{{total_bytes}}"
                ))
                .unwrap_or_else(|_| ProgressStyle::default_bar())
                .progress_chars("━━╺"),
            );
            pb
        } else {
            let pb = pm.multi().add(ProgressBar::new_spinner());
            pb.set_style(
                ProgressStyle::with_template(&format!(
                    "{{spinner:.green}} {filename_display}{cdn_suffix} (download) {{bytes}}"
                ))
                .unwrap_or_else(|_| ProgressStyle::default_spinner()),
            );
            pb.enable_steady_tick(std::time::Duration::from_millis(100));
            pb
        };

        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            file.write_all(&chunk).await?;
            progress_bar.inc(chunk.len() as u64);
        }

        progress_bar.finish_and_clear();
        file.flush().await?;
        drop(file);

        // The catalog digest is authoritative for every transport, including
        // mirrors and cache hits. Never admit an unverified payload to cache.
        self.verify_download(url, dest, expected_sha256)?;

        // Store in download cache if enabled
        if let Some(cache) = &self.http.download_cache
            && let Err(e) = cache.store(url, dest, None, None, None)
        {
            tracing::warn!(url = url, error = %e, "Failed to cache download");
        }

        Ok(detected_filename)
    }

    fn verify_download(&self, url: &str, path: &Path, expected: Option<&str>) -> Result<()> {
        use sha2::{Digest, Sha256};
        use std::io::Read;

        let Some(expected) = expected else {
            return Ok(());
        };
        let mut file = std::fs::File::open(path)?;
        let mut hasher = Sha256::new();
        let mut buffer = [0; 64 * 1024];
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            hasher.update(&buffer[..count]);
        }
        let actual = hex::encode(hasher.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            if let Some(cache) = &self.http.download_cache {
                let _ = cache.remove(url);
            }
            anyhow::bail!(
                "SHA256 mismatch for {url}: expected {expected}, got {actual}; refusing installation"
            );
        }
        tracing::info!(url, sha256 = %actual, "Verified artifact SHA256");
        Ok(())
    }

    /// Parse filename from Content-Disposition header value
    fn parse_content_disposition(value: &str) -> Option<String> {
        // Handle: attachment; filename=xxx.zip
        // Handle: attachment; filename="xxx.zip"
        // Handle: attachment; filename*=UTF-8''xxx.zip

        for part in value.split(';') {
            let part = part.trim();

            // Standard filename parameter
            if let Some(filename) = part.strip_prefix("filename=") {
                let filename = filename.trim_matches('"').trim_matches('\'');
                if !filename.is_empty() {
                    return Some(filename.to_string());
                }
            }

            // RFC 5987 encoded filename (filename*=)
            if let Some(encoded) = part.strip_prefix("filename*=") {
                // Format: charset'language'encoded_filename
                // e.g., UTF-8''OpenJDK25U-jdk_x64_windows_hotspot_25.0.1_8.zip
                if let Some(pos) = encoded.rfind("''") {
                    let filename = &encoded[pos + 2..];
                    // URL decode the filename
                    if let Ok(decoded) = urlencoding::decode(filename)
                        && !decoded.is_empty()
                    {
                        return Some(decoded.into_owned());
                    }
                }
            }
        }

        None
    }
}

impl Default for RealInstaller {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl Installer for RealInstaller {
    async fn extract(&self, archive: &Path, dest: &Path) -> Result<()> {
        std::fs::create_dir_all(dest).with_context(|| {
            format!("failed to create extraction destination {}", dest.display())
        })?;

        let archive_str = archive.to_string_lossy();

        // First try to determine format by extension

        // Set when format detection already located the embedded 7z signature,
        // so opening the payload does not scan the same prefix a second time.
        #[cfg(feature = "extended-formats")]
        let mut sevenz_offset = None;

        let format = if archive_str.ends_with(".tar.gz") || archive_str.ends_with(".tgz") {
            Some("tar.gz")
        } else if archive_str.ends_with(".tar.xz") {
            Some("tar.xz")
        } else if archive_str.ends_with(".tar.bz2") || archive_str.ends_with(".tbz2") {
            Some("tar.bz2")
        } else if archive_str.ends_with(".tar.zst") || archive_str.ends_with(".tzst") {
            Some("tar.zst")
        } else if archive_str.ends_with(".zip") {
            Some("zip")
        } else if archive_str.ends_with(".7z") {
            Some("7z")
        } else if archive_str.ends_with(".7z.exe") || archive_str.ends_with(".7z.sfx") {
            // 7z Self-Extracting Archive (SFX) - common for Git for Windows
            Some("7z")
        } else if archive_str.ends_with(".msi") {
            Some("msi")
        } else if archive_str.ends_with(".pkg") {
            Some("pkg")
        } else {
            // Try to detect by magic bytes
            // For SFX executables (.exe), we need to scan for embedded 7z signature
            use std::io::Read;

            // Check if it's a .exe file - might be a 7z SFX
            if archive_str.ends_with(".exe") {
                let offset = sevenz_signature_offset(archive).with_context(|| {
                    format!("failed to scan {archive_str} for an embedded 7z signature")
                })?;
                #[cfg(feature = "extended-formats")]
                {
                    sevenz_offset = offset;
                }
                offset.map(|_| "7z")
            } else {
                // Check magic bytes at start of file
                let mut magic = [0u8; 6];
                let mut file = std::fs::File::open(archive)?;
                if file.read(&mut magic).is_ok() {
                    if magic[0] == 0x50 && magic[1] == 0x4B {
                        // ZIP magic: PK\x03\x04
                        Some("zip")
                    } else if magic[0] == 0x1f && magic[1] == 0x8b {
                        // GZIP magic: \x1f\x8b
                        Some("tar.gz")
                    } else if magic[0] == 0xFD
                        && magic[1] == 0x37
                        && magic[2] == 0x7A
                        && magic[3] == 0x58
                    {
                        // XZ magic: \xFD7zXZ
                        Some("tar.xz")
                    } else if magic[0] == 0x28
                        && magic[1] == 0xB5
                        && magic[2] == 0x2F
                        && magic[3] == 0xFD
                    {
                        // Zstd magic: \x28\xB5\x2F\xFD
                        Some("tar.zst")
                    } else if magic[0] == 0x37
                        && magic[1] == 0x7A
                        && magic[2] == 0xBC
                        && magic[3] == 0xAF
                        && magic[4] == 0x27
                        && magic[5] == 0x1C
                    {
                        // 7z magic: 7z\xBC\xAF\x27\x1C
                        Some("7z")
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
        };

        match format {
            Some("tar.gz") => {
                let file = std::fs::File::open(archive)?;
                let decoder = flate2::read::GzDecoder::new(file);
                let mut archive = tar::Archive::new(decoder);
                archive.unpack(dest)?;
            }
            Some("tar.xz") => {
                use xz2::read::XzDecoder;
                let file = std::fs::File::open(archive)?;
                let decoder = XzDecoder::new(file);
                let mut archive = tar::Archive::new(decoder);
                archive.unpack(dest)?;
            }
            Some("tar.bz2") => {
                use bzip2::read::BzDecoder;
                let file = std::fs::File::open(archive)?;
                let decoder = BzDecoder::new(file);
                let mut archive = tar::Archive::new(decoder);
                archive.unpack(dest)?;
            }
            Some("tar.zst") => {
                let file = std::fs::File::open(archive)?;
                let decoder = zstd::stream::read::Decoder::new(std::io::BufReader::new(file))?;
                let mut archive = tar::Archive::new(decoder);
                archive.unpack(dest)?;
            }
            Some("zip") => {
                extract_zip_robust(archive, dest)?;
            }
            Some("7z") => {
                #[cfg(feature = "extended-formats")]
                {
                    let payload =
                        open_sevenz_payload(archive, sevenz_offset).with_context(|| {
                            format!("failed to open the 7z payload in {archive_str}")
                        })?;
                    sevenz_rust::decompress_with_extract_fn(payload, dest, |entry, reader, _| {
                        let path = safe_sevenz_entry_path(dest, entry.name())
                            .map_err(sevenz_rust::Error::io)?;
                        sevenz_rust::default_entry_extract_fn(entry, reader, &path)?;
                        Ok(true)
                    })
                    .map_err(|e| anyhow::anyhow!("Failed to extract 7z archive: {}", e))?;
                }
                #[cfg(not(feature = "extended-formats"))]
                {
                    return Err(anyhow::anyhow!(
                        "7z extraction is not supported in this build. Please use a build with extended-formats feature enabled."
                    ));
                }
            }
            Some("msi") => {
                // Use msiexec to extract MSI packages (Windows-only)
                #[cfg(target_os = "windows")]
                {
                    let status = std::process::Command::new("msiexec")
                        .args([
                            "/a",
                            &archive.to_string_lossy(),
                            "/qn",
                            &format!("TARGETDIR={}", dest.to_string_lossy()),
                        ])
                        .status()?;
                    if !status.success() {
                        return Err(anyhow::anyhow!(
                            "msiexec failed to extract MSI (exit code: {:?})",
                            status.code()
                        ));
                    }
                }
                #[cfg(not(target_os = "windows"))]
                {
                    return Err(anyhow::anyhow!(
                        "MSI extraction is only supported on Windows: {}",
                        archive_str
                    ));
                }
            }
            Some("pkg") => {
                // Use pkgutil to extract macOS .pkg packages
                #[cfg(target_os = "macos")]
                {
                    let expand_dir = dest.join(".pkg_expand");

                    let output = std::process::Command::new("pkgutil")
                        .arg("--expand-full")
                        .arg(archive)
                        .arg(&expand_dir)
                        .output()?;

                    if !output.status.success() {
                        let stderr = String::from_utf8_lossy(&output.stderr);
                        return Err(anyhow::anyhow!("pkgutil --expand-full failed: {}", stderr));
                    }

                    // Promote Payload contents to dest directory
                    promote_pkg_payload_contents(&expand_dir, dest)?;

                    // Clean up expand directory
                    let _ = std::fs::remove_dir_all(&expand_dir);

                    // Flatten executables to the install root so vx can find them.
                    flatten_pkg_executables(dest)?;
                }
                #[cfg(not(target_os = "macos"))]
                {
                    return Err(anyhow::anyhow!(
                        "PKG extraction is only supported on macOS: {}",
                        archive_str
                    ));
                }
            }
            _ => {
                return Err(anyhow::anyhow!(
                    "Unsupported archive format: {}",
                    archive_str
                ));
            }
        }

        Ok(())
    }

    async fn download_and_extract(&self, url: &str, dest: &Path) -> Result<()> {
        self.download_and_extract_impl(url, dest, false, None).await
    }

    async fn download_with_layout(
        &self,
        url: &str,
        dest: &Path,
        metadata: &std::collections::HashMap<String, String>,
    ) -> Result<()> {
        // Named binary layouts preserve embedded installer archives (for
        // example, NSIS). Explicit archive extensions still take precedence.
        let skip_embedded_archive_detection =
            metadata.contains_key("target_name") && metadata.contains_key("target_dir");
        let resolved_sha256 = self.resolve_expected_sha256(url, metadata).await?;
        let expected_sha256 = resolved_sha256.as_deref();
        self.download_and_extract_impl(url, dest, skip_embedded_archive_detection, expected_sha256)
            .await?;

        // Debug: log metadata and dest contents
        tracing::info!("download_with_layout: dest = {}", dest.display());
        tracing::info!("download_with_layout: metadata = {:?}", metadata);
        if let Ok(entries) = std::fs::read_dir(dest) {
            let entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
            tracing::info!(
                "download_with_layout: dest contains {} entries",
                entries.len()
            );
            for e in &entries {
                tracing::info!(
                    "  - {} (is_dir={})",
                    e.file_name().to_string_lossy(),
                    e.path().is_dir()
                );
            }
        }

        // Handle strip_prefix for archive extraction
        // This moves contents from a nested directory to the root of dest.
        if let Some(strip_prefix) = metadata.get("strip_prefix") {
            tracing::info!("download_with_layout: strip_prefix = '{}'", strip_prefix);
            let prefix_dir = if strip_prefix.is_empty() {
                // Auto-detect: check if dest contains exactly one directory and nothing else
                let entries: Vec<_> = std::fs::read_dir(dest)?.filter_map(|e| e.ok()).collect();
                if entries.len() == 1 && entries[0].path().is_dir() {
                    Some(entries[0].path())
                } else {
                    None
                }
            } else {
                let p = dest.join(strip_prefix);
                tracing::info!(
                    "download_with_layout: checking path {} (exists={}, is_dir={})",
                    p.display(),
                    p.exists(),
                    p.is_dir()
                );
                if p.exists() && p.is_dir() {
                    Some(p)
                } else {
                    tracing::warn!(
                        "strip_prefix directory not found: {} (expected at {})",
                        strip_prefix,
                        p.display()
                    );
                    None
                }
            };

            if let Some(prefix_dir) = prefix_dir {
                tracing::debug!(
                    "Stripping prefix directory: {} -> {}",
                    prefix_dir.display(),
                    dest.display()
                );
                // Rename prefix_dir to a temporary name first to avoid name
                // collisions when a file inside prefix_dir shares its name with
                // the prefix itself (e.g. archive `age/` contains binary `age`,
                // so moving `dest/age/age` → `dest/age` would otherwise try to
                // remove the parent dir we're iterating from).
                let parent = prefix_dir.parent().unwrap_or(dest);
                let mut tmp_dir = parent.join(".vx-strip-prefix-tmp");
                // If a stale tmp exists (from a previous failed install), remove it
                if tmp_dir.exists() {
                    let _ = std::fs::remove_dir_all(&tmp_dir);
                }
                // Pick a unique name if the default is taken
                let mut counter = 0u32;
                while tmp_dir.exists() {
                    counter += 1;
                    tmp_dir = parent.join(format!(".vx-strip-prefix-tmp-{}", counter));
                }
                std::fs::rename(&prefix_dir, &tmp_dir)?;

                // Move all contents from tmp_dir to dest
                for entry in std::fs::read_dir(&tmp_dir)? {
                    let entry = entry?;
                    let source = entry.path();
                    let target = dest.join(entry.file_name());

                    // Remove target if it exists (shouldn't normally happen)
                    if target.exists() {
                        if target.is_dir() {
                            let _ = std::fs::remove_dir_all(&target);
                        } else {
                            let _ = std::fs::remove_file(&target);
                        }
                    }

                    // Move (rename) the entry
                    std::fs::rename(&source, &target)?;
                }

                // Remove the now-empty temporary directory
                let _ = std::fs::remove_dir(&tmp_dir);
            }
        }

        // Apply layout transformations if metadata is provided
        if let (Some(target_name), Some(target_dir)) =
            (metadata.get("target_name"), metadata.get("target_dir"))
        {
            let target_path = dest.join(target_dir).join(target_name);

            // Determine the source file path.
            //
            // Case 1: explicit source_name (e.g. rust provider: rustup-init-1.29.0-...)
            // Case 2: no source_name — single-binary download where the downloaded file
            //   was placed in target_dir with its original name (e.g. kind-darwin-arm64).
            //   In that case we look for ANY file in target_dir that is not target_name.
            let source_path = if let Some(source_name) = metadata.get("source_name") {
                Some(dest.join(target_dir).join(source_name))
            } else if !target_path.exists() {
                // Scan target_dir for the single file placed there by download_and_extract
                std::fs::read_dir(dest.join(target_dir))
                    .ok()
                    .and_then(|entries| {
                        entries
                            .filter_map(|e| e.ok())
                            .filter(|e| e.path().is_file())
                            .find(|e| {
                                e.file_name().to_string_lossy().as_ref() != target_name.as_str()
                            })
                            .map(|e| e.path())
                    })
            } else {
                None
            };

            if let Some(source_path) = source_path {
                tracing::info!(
                    "download_with_layout: renaming {} -> {}",
                    source_path.display(),
                    target_path.display()
                );
                if source_path.exists() && source_path != target_path {
                    // On Windows, rename might fail if target exists, so remove target first
                    if target_path.exists() {
                        let _ = std::fs::remove_file(&target_path);
                    }

                    // Try rename first (atomic on same filesystem)
                    if std::fs::rename(&source_path, &target_path).is_err() {
                        // Fallback to copy + delete
                        std::fs::copy(&source_path, &target_path)?;
                        let _ = std::fs::remove_file(&source_path);
                    }

                    // Set permissions if specified
                    #[cfg(unix)]
                    if let Some(perm_str) = metadata.get("target_permissions") {
                        use std::os::unix::fs::PermissionsExt;
                        if let Ok(mode) = u32::from_str_radix(perm_str, 8) {
                            let mut perms = std::fs::metadata(&target_path)?.permissions();
                            perms.set_mode(mode);
                            std::fs::set_permissions(&target_path, perms)?;
                        }
                    }
                }
            }
        }

        // Ensure extracted binaries have executable permissions on Unix.
        // Archive extraction (tar/zip/7z) does not guarantee execute bits,
        // unlike the single-file path which explicitly chmods 0o755.
        // Many providers place executables at the archive root (not in bin/),
        // so we must cover both locations.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;

            // Helper: set 0o755 on all regular files under a directory.
            let chmod_dir = |dir: &std::path::Path| {
                if dir.is_dir()
                    && let Ok(entries) = std::fs::read_dir(dir)
                {
                    for entry in entries.filter_map(|e| e.ok()) {
                        let path = entry.path();
                        if path.is_file()
                            && let Ok(meta) = std::fs::metadata(&path)
                        {
                            let mut perms = meta.permissions();
                            perms.set_mode(0o755);
                            let _ = std::fs::set_permissions(&path, perms);
                        }
                    }
                }
            };

            // Cover bins placed in a bin/ subdirectory (e.g. github_binary_provider).
            chmod_dir(&dest.join("bin"));
            // Cover bins placed at the archive root (e.g. github_rust_provider,
            // github_go_provider, and many custom archive layouts).
            chmod_dir(dest);
        }

        Ok(())
    }
}

impl RealInstaller {
    async fn resolve_expected_sha256(
        &self,
        artifact_url: &str,
        metadata: &std::collections::HashMap<String, String>,
    ) -> Result<Option<String>> {
        use vx_runtime::manifest_runtime::integrity;

        let explicit = metadata.get("sha256").map(String::as_str);
        if let Some(digest) = explicit
            && !integrity::is_valid_sha256(digest)
        {
            anyhow::bail!("Invalid artifact SHA256: expected exactly 64 hexadecimal characters");
        }
        let checksum = if let Some(checksum_url) = metadata.get("checksum_url") {
            let text = self.http.get(checksum_url).await.with_context(|| {
                format!("failed to fetch checksum metadata from {checksum_url}")
            })?;
            Some(integrity::parse_checksum_text(&text, artifact_url)?)
        } else {
            None
        };
        let index = if let Some(index_url) = metadata.get("index_url") {
            let value = self
                .http
                .get_json_value(index_url)
                .await
                .with_context(|| format!("failed to fetch artifact index from {index_url}"))?;
            Some(integrity::find_index_digest(&value, artifact_url)?)
        } else {
            None
        };
        integrity::merge_expected_sha256(
            explicit,
            checksum.as_deref(),
            index.as_deref(),
            artifact_url,
        )
    }

    async fn download_and_extract_impl(
        &self,
        url: &str,
        dest: &Path,
        skip_embedded_archive_detection: bool,
        expected_sha256: Option<&str>,
    ) -> Result<()> {
        // Create temp file for download
        let temp_dir = tempfile::tempdir()?;

        // Extract archive name from URL, handling URL fragments (e.g., #.zip hint)
        let url_without_fragment = url.split('#').next().unwrap_or(url);

        // Download and detect filename in a single GET request (no separate HEAD).
        let temp_download_path = temp_dir.path().join("download_temp");
        let detected_filename = self
            .download_and_detect_filename(
                url_without_fragment,
                &temp_download_path,
                expected_sha256,
            )
            .await?;

        let archive_name = detected_filename.unwrap_or_else(|| {
            url_without_fragment
                .split('/')
                .next_back()
                .unwrap_or("archive")
                .split('?')
                .next()
                .unwrap_or("archive")
                .to_string()
        });

        // Rename temp file to actual filename so extraction can detect format
        let temp_path = temp_dir.path().join(&archive_name);
        if temp_download_path != temp_path {
            std::fs::rename(&temp_download_path, &temp_path)?;
        }

        // Check for extension hint in URL fragment
        let extension_hint = url.split('#').nth(1);

        let archive_str = archive_name.to_lowercase();
        // Check if it's an archive or a single executable.
        let mut is_archive = archive_str.ends_with(".tar.gz")
                || archive_str.ends_with(".tgz")
                || archive_str.ends_with(".tar.xz")
                || archive_str.ends_with(".tar.bz2")
                || archive_str.ends_with(".tbz2")
                || archive_str.ends_with(".tar.zst")
                || archive_str.ends_with(".tzst")
                || archive_str.ends_with(".zip")
                || archive_str.ends_with(".7z")
                // 7z Self-Extracting Archives (.7z.exe, .7z.sfx) must be treated as
                // archives, not as single executables. PortableGit for Windows
                // distributes as PortableGit-*.7z.exe which contains cmd/git.exe etc.
                || archive_str.ends_with(".7z.exe")
                || archive_str.ends_with(".7z.sfx")
                || archive_str.ends_with(".msi")
                || archive_str.ends_with(".pkg");

        // Check extension hint from URL fragment
        if !is_archive && let Some(hint) = extension_hint {
            is_archive = hint.ends_with(".tar.gz")
                || hint.ends_with(".tgz")
                || hint.ends_with(".tar.xz")
                || hint.ends_with(".zip")
                || hint.ends_with(".7z");
        }

        // Check file magic bytes if still uncertain
        if !is_archive && let Ok(mut file) = std::fs::File::open(&temp_path) {
            use std::io::Read;
            let mut magic = [0u8; 6];
            if file.read_exact(&mut magic).is_ok() {
                is_archive = (magic[0] == 0x50 && magic[1] == 0x4B)  // ZIP
                            || (magic[0] == 0x1f && magic[1] == 0x8b) // GZIP (tar.gz)
                            || (magic[0] == 0x37 && magic[1] == 0x7A && magic[2] == 0xBC
                                && magic[3] == 0xAF && magic[4] == 0x27 && magic[5] == 0x1C);
                // 7z
            }
        }

        if !is_archive && !skip_embedded_archive_detection && archive_str.ends_with(".exe") {
            is_archive = sevenz_signature_offset(&temp_path)?.is_some();
        }

        if is_archive {
            // Extract archive with retry for transient failures.
            // Large zip archives (e.g. Go 1.26.2 with 15 009 entries) can
            // experience truncated extraction on Windows due to filesystem
            // pressure. Retry with exponential backoff to recover.
            let temp_path_owned = temp_path.clone();
            let dest_owned = dest.to_path_buf();
            let extract_op = || async { self.extract(&temp_path_owned, &dest_owned).await };
            let result = extract_op
                .retry(
                    ExponentialBuilder::default()
                        .with_min_delay(Duration::from_secs(1))
                        .with_max_delay(Duration::from_secs(10))
                        .with_max_times(3)
                        .with_jitter(),
                )
                .notify(|err: &anyhow::Error, dur: Duration| {
                    tracing::warn!(
                        error = %err,
                        retry_in = ?dur,
                        "Retrying archive extraction after transient error"
                    );
                })
                .await;
            if result.is_err()
                && let Some(cache) = &self.http.download_cache
                && let Err(error) = cache.remove(url_without_fragment)
            {
                tracing::warn!(%error, "Failed to invalidate archive after extraction failure");
            }
            result?;
        } else {
            // Single executable file - place under bin/
            let bin_dir = dest.join("bin");
            std::fs::create_dir_all(&bin_dir)?;

            // Preserve original filename (e.g., kubectl.exe, bun)
            let exe_name = archive_name.to_string();
            let dest_path = bin_dir.join(&exe_name);
            std::fs::copy(&temp_path, &dest_path)?;

            // Make executable on Unix
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&dest_path)?.permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&dest_path, perms)?;
            }
        }

        Ok(())
    }
}

/// Locate a complete 7z signature header within the bounded SFX prefix.
fn sevenz_signature_offset(path: &Path) -> std::io::Result<Option<u64>> {
    use std::io::Read;

    const MAGIC: &[u8] = b"7z\xBC\xAF\x27\x1C";
    const MAX_SCAN: u64 = 4 * 1024 * 1024;
    let file = std::fs::File::open(path)?;
    let mut prefix = Vec::new();
    file.take(MAX_SCAN).read_to_end(&mut prefix)?;
    for (offset, bytes) in prefix.windows(MAGIC.len()).enumerate() {
        if bytes != MAGIC {
            continue;
        }
        let Some(header) = prefix.get(offset..offset + 32) else {
            continue;
        };
        if header[6] != 0 {
            continue;
        }
        let expected_crc = u32::from_le_bytes(header[8..12].try_into().unwrap());
        let mut crc = flate2::Crc::new();
        crc.update(&header[12..32]);
        if crc.sum() == expected_crc {
            return Ok(Some(offset as u64));
        }
    }
    Ok(None)
}

/// A `Read + Seek` view of the 7z payload embedded at `start` in a larger file.
///
/// sevenz-rust seeks from byte zero, so an SFX stub (the PE executable in front
/// of the archive) has to be hidden from it. Copying the payload into an unnamed
/// temporary file does that, but it duplicates a whole installer - a
/// Git-for-Windows SFX is hundreds of MiB - into the process-wide temp
/// directory, which every other test in the workspace and the CI runner itself
/// also write to. A bounded window over the file that is already open needs
/// neither the copy nor that shared directory.
#[cfg(feature = "extended-formats")]
struct SevenzPayloadWindow {
    file: std::fs::File,
    start: u64,
    /// Payload length: the file length past the stub.
    len: u64,
    /// Read/seek position relative to `start`, so the stub is invisible.
    pos: u64,
}

#[cfg(feature = "extended-formats")]
impl std::io::Read for SevenzPayloadWindow {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self.len.saturating_sub(self.pos);
        if remaining == 0 {
            return Ok(0);
        }
        let limit = buf.len().min(remaining as usize);
        // `self.file` is kept at `start + pos`, so a read needs no seek.
        let bytes = self.file.read(&mut buf[..limit])?;
        self.pos += bytes as u64;
        Ok(bytes)
    }
}

#[cfg(feature = "extended-formats")]
impl std::io::Seek for SevenzPayloadWindow {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        let target = match position {
            std::io::SeekFrom::Start(offset) => offset as i128,
            std::io::SeekFrom::End(offset) => self.len as i128 + offset as i128,
            std::io::SeekFrom::Current(offset) => self.pos as i128 + offset as i128,
        };
        if target < 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot seek before byte 0 of the 7z payload",
            ));
        }
        let target = u64::try_from(target).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "7z payload seek offset does not fit in u64",
            )
        })?;
        if target != self.pos {
            self.file
                .seek(std::io::SeekFrom::Start(self.start.saturating_add(target)))?;
        }
        self.pos = target;
        Ok(target)
    }
}

/// Open the 7z payload of `path`, skipping an SFX stub when one is present.
///
/// `known_offset` carries the signature offset format detection already found,
/// so the prefix is scanned once per extraction instead of twice.
#[cfg(feature = "extended-formats")]
fn open_sevenz_payload(
    path: &Path,
    known_offset: Option<u64>,
) -> std::io::Result<SevenzPayloadWindow> {
    use std::io::{Seek, SeekFrom};

    let offset = match known_offset {
        Some(offset) => offset,
        None => sevenz_signature_offset(path)?.ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "valid 7z signature header not found within the first 4 MiB",
            )
        })?,
    };
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len().saturating_sub(offset);
    if offset > 0 {
        file.seek(SeekFrom::Start(offset))?;
    }
    Ok(SevenzPayloadWindow {
        file,
        start: offset,
        len,
        pos: 0,
    })
}

#[cfg(feature = "extended-formats")]
fn safe_sevenz_entry_path(dest: &Path, name: &str) -> std::io::Result<std::path::PathBuf> {
    use std::path::Component;

    let normalized = name.replace('\\', "/");
    let relative = Path::new(&normalized);
    if normalized.contains(':')
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Unsafe path in 7z archive",
        ));
    }
    let path = dest.join(relative);
    for ancestor in path.ancestors().take_while(|path| path.starts_with(dest)) {
        match ancestor.symlink_metadata() {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Symlink in 7z extraction path",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(path)
}

/// Never follow an existing link while creating an archive entry.
fn ensure_zip_output_path(root: &Path, path: &Path) -> std::io::Result<()> {
    use std::path::Component;

    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "Unsafe ZIP output path");
    let relative = path.strip_prefix(root).map_err(|_| invalid())?;
    if relative
        .components()
        .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(invalid());
    }
    let mut current = root.to_path_buf();
    for component in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(component) = component {
            current.push(component.as_os_str());
        }
        match current.symlink_metadata() {
            Ok(metadata) if zip_path_is_link(&metadata) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Symlink in ZIP output path",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn zip_path_is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT, including junctions.
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(windows)]
fn windows_zip_path_starts_with(path: &Path, prefix: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        #[link_name = "CompareStringOrdinal"]
        fn compare_string_ordinal(
            left: *const u16,
            left_length: i32,
            right: *const u16,
            right_length: i32,
            ignore_case: i32,
        ) -> i32;
    }

    let mut components = path.components();
    for prefix_component in prefix.components() {
        let Some(component) = components.next() else {
            return false;
        };
        let left: Vec<u16> = component.as_os_str().encode_wide().collect();
        let right: Vec<u16> = prefix_component.as_os_str().encode_wide().collect();
        let (Ok(left_length), Ok(right_length)) =
            (i32::try_from(left.len()), i32::try_from(right.len()))
        else {
            return false;
        };
        // SAFETY: Both pointers refer to buffers valid for their explicit UTF-16
        // lengths. Windows ordinal folding matches case-insensitive path names.
        let comparison = unsafe {
            compare_string_ordinal(left.as_ptr(), left_length, right.as_ptr(), right_length, 1)
        };
        if comparison != 2 {
            // CSTR_EQUAL
            return false;
        }
    }
    true
}

#[cfg(windows)]
fn windows_zip_link_target(
    root: &Path,
    link: &Path,
    target: &str,
) -> std::io::Result<std::path::PathBuf> {
    use std::path::Component;
    let invalid = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Unsafe or noncanonical ZIP symlink target",
        )
    };
    if target.is_empty() || target.contains(['\\', ':', '\0']) {
        return Err(invalid());
    }
    let mut relative = link
        .parent()
        .and_then(|path| path.strip_prefix(root).ok())
        .ok_or_else(invalid)?
        .to_path_buf();
    let mut normal_seen = false;
    for component in Path::new(target).components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir if !normal_seen && relative.pop() => {}
            Component::Normal(name) => {
                normal_seen = true;
                relative.push(name);
            }
            _ => return Err(invalid()),
        }
    }
    Ok(root.join(relative))
}

/// Windows ZIPs may contain portable relative links without requiring Developer
/// Mode. Materialize validated targets after all regular entries have arrived.
#[cfg(windows)]
fn materialize_windows_zip_links(
    root: &Path,
    links: &[(std::path::PathBuf, std::path::PathBuf)],
) -> std::io::Result<()> {
    use std::fs::{File, OpenOptions};
    use std::path::PathBuf;
    let invalid = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Unsafe, cyclic or missing ZIP symlink target",
        )
    };

    fn copy_target(
        root: &Path,
        source: &Path,
        destination: &Path,
        created: &mut Vec<PathBuf>,
    ) -> std::io::Result<()> {
        ensure_zip_output_path(root, source)?;
        ensure_zip_output_path(root, destination)?;
        // Canonical existing paths also catch aliases with different Windows
        // case/short names before a directory could be copied into itself.
        let canonical_source = source.canonicalize()?;
        let canonical_destination = destination
            .parent()
            .ok_or_else(|| std::io::Error::other("Missing ZIP link parent"))?
            .canonicalize()?
            .join(
                destination
                    .file_name()
                    .ok_or_else(|| std::io::Error::other("Missing ZIP link name"))?,
            );
        if windows_zip_path_starts_with(&canonical_destination, &canonical_source) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "ZIP symlink target contains its destination",
            ));
        }
        let mut pending = vec![(source.to_path_buf(), destination.to_path_buf())];
        while let Some((source, destination)) = pending.pop() {
            ensure_zip_output_path(root, &source)?;
            ensure_zip_output_path(root, &destination)?;
            let metadata = source.symlink_metadata()?;
            if metadata.is_dir() {
                std::fs::create_dir(&destination)?;
                created.push(destination.clone());
                for entry in std::fs::read_dir(&source)? {
                    let entry = entry?;
                    pending.push((entry.path(), destination.join(entry.file_name())));
                }
            } else if metadata.is_file() {
                let mut output = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&destination)?;
                created.push(destination);
                std::io::copy(&mut File::open(source)?, &mut output)?;
            } else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Unsupported ZIP symlink target type",
                ));
            }
        }
        Ok(())
    }

    fn materialize(
        root: &Path,
        links: &[(PathBuf, PathBuf)],
        index: usize,
        states: &mut [u8],
        depth: usize,
        created: &mut Vec<PathBuf>,
    ) -> std::io::Result<()> {
        if states[index] == 2 {
            return Ok(());
        }
        if states[index] == 1 || depth >= 40 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Cyclic or excessive ZIP symlink chain",
            ));
        }
        states[index] = 1;
        let (destination, source) = &links[index];
        // Resolve an alias used by the target, and aliases anywhere inside a
        // directory target, before copying. This includes forward references.
        for (other, (link, _)) in links.iter().enumerate() {
            if windows_zip_path_starts_with(source, link)
                || windows_zip_path_starts_with(link, source)
            {
                materialize(root, links, other, states, depth + 1, created)?;
            }
        }
        copy_target(root, source, destination, created)?;
        states[index] = 2;
        Ok(())
    }

    let mut states = vec![0; links.len()];
    let mut created = Vec::new();
    let result = (|| {
        for (destination, source) in links {
            ensure_zip_output_path(root, destination)?;
            ensure_zip_output_path(root, source)?;
            match destination.symlink_metadata() {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                _ => return Err(invalid()),
            }
        }
        for index in 0..links.len() {
            materialize(root, links, index, &mut states, 0, &mut created)?;
        }
        Ok(())
    })();
    if result.is_err() {
        // Only remove paths this call created, in reverse order. Never recurse
        // through a pre-existing file, directory, symlink or junction.
        for path in created.iter().rev() {
            let _ = std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path));
        }
    }
    result
}

#[cfg(unix)]
fn validate_zip_symlink_target(root: &Path, link: &Path, target: &Path) -> std::io::Result<()> {
    use std::path::Component;

    fn resolve(
        root: &Path,
        base: &Path,
        target: &Path,
        budget: &mut usize,
    ) -> std::io::Result<std::path::PathBuf> {
        let invalid = || {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Unsafe or noncanonical ZIP symlink target",
            )
        };
        let text = target.to_str().ok_or_else(invalid)?;
        if text.is_empty() || text.contains(['\\', ':', '\0']) {
            return Err(invalid());
        }
        let mut normal_seen = false;
        for component in target.components() {
            match component {
                Component::Normal(_) => normal_seen = true,
                Component::CurDir => {}
                Component::ParentDir if !normal_seen => {}
                _ => return Err(invalid()),
            }
        }
        let mut resolved = base.to_path_buf();
        for component in target.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !resolved.pop() {
                        return Err(invalid());
                    }
                }
                Component::Normal(name) => {
                    resolved.push(name);
                    match root.join(&resolved).symlink_metadata() {
                        Ok(metadata) if metadata.file_type().is_symlink() => {
                            if *budget == 0 {
                                return Err(invalid());
                            }
                            *budget -= 1;
                            let nested = std::fs::read_link(root.join(&resolved))?;
                            let parent = resolved.parent().ok_or_else(invalid)?.to_path_buf();
                            resolved = resolve(root, &parent, &nested, budget)?;
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error),
                    }
                }
                _ => return Err(invalid()),
            }
        }
        Ok(resolved)
    }

    let parent = link
        .parent()
        .and_then(|parent| parent.strip_prefix(root).ok())
        .ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidData, "Unsafe ZIP symlink path")
        })?;
    resolve(root, parent, target, &mut 40).map(|_| ())
}

#[cfg(unix)]
fn validate_created_zip_symlinks(root: &Path, links: &[std::path::PathBuf]) -> std::io::Result<()> {
    for link in links {
        let validation = std::fs::read_link(link)
            .and_then(|target| validate_zip_symlink_target(root, link, &target));
        if let Err(error) = validation {
            for created in links.iter().rev() {
                let _ = std::fs::remove_file(created);
            }
            return Err(error);
        }
    }
    Ok(())
}

/// Extract a zip archive entry-by-entry with Windows long-path support,
/// error tracking, and completeness verification.
///
/// Replaces the single `archive.extract(dest)` call which can silently
/// truncate on large archives (e.g. Go 1.26.2 with 15 009 entries on Windows).
fn extract_zip_robust(archive_path: &Path, dest: &Path) -> Result<()> {
    let file = std::fs::File::open(archive_path)
        .map_err(|e| anyhow::anyhow!("Failed to open zip archive: {}", e))?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| anyhow::anyhow!("Failed to read zip archive: {}", e))?;
    let total_entries = archive.len();

    tracing::debug!(
        archive = %archive_path.display(),
        total_entries,
        dest = %dest.display(),
        "Extracting zip archive entry-by-entry"
    );

    let mut extracted_files: usize = 0;
    let mut extracted_dirs: usize = 0;
    let mut skipped_entries: usize = 0;
    #[cfg(unix)]
    let mut extracted_symlinks = Vec::new();
    #[cfg(windows)]
    let mut pending_links = Vec::new();

    for i in 0..total_entries {
        let mut entry = match archive.by_index(i) {
            Ok(entry) => entry,
            Err(e) => {
                tracing::warn!(
                    index = i,
                    total = total_entries,
                    error = %e,
                    "Failed to read zip entry; skipping"
                );
                skipped_entries += 1;
                continue;
            }
        };

        // enclosed_name() returns a sanitized path, filtering out
        // path-traversal attacks (e.g. ../etc/passwd).
        let entry_path = match entry.enclosed_name() {
            Some(path) => dest.join(path),
            None => {
                tracing::debug!(
                    name = entry.name(),
                    "Skipping zip entry with invalid (non-enclosed) name"
                );
                skipped_entries += 1;
                continue;
            }
        };

        ensure_zip_output_path(dest, &entry_path)?;
        #[cfg(windows)]
        {
            anyhow::ensure!(
                !pending_links.iter().any(
                    |(link, _): &(std::path::PathBuf, std::path::PathBuf)| {
                        windows_zip_path_starts_with(&entry_path, link)
                    }
                ),
                "ZIP entry writes through a pending symlink"
            );
        }
        #[cfg(windows)]
        let pending_path = entry_path.clone();

        // On Windows, handle paths that exceed MAX_PATH (260 chars).
        // Go archives with deep module paths can easily exceed this limit.
        #[cfg(windows)]
        let entry_path = {
            use vx_paths::windows::{PathLengthStatus, check_path_length, to_long_path};

            match check_path_length(&entry_path) {
                PathLengthStatus::TooLong { length, .. } => {
                    tracing::debug!(
                        path = %entry_path.display(),
                        length,
                        "Using extended-length path for Windows"
                    );
                    to_long_path(&entry_path)
                }
                _ => entry_path,
            }
        };

        // Create parent directories before writing the file.
        // This handles archives where directory entries are implicit
        // (not stored as explicit entries), like Go's Windows archives.
        if let Some(parent) = entry_path.parent()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent).map_err(|e| {
                anyhow::anyhow!(
                    "Failed to create parent directory {}: {}",
                    parent.display(),
                    e
                )
            })?;
        }

        if entry.is_symlink() {
            #[cfg(unix)]
            {
                anyhow::ensure!(entry.size() <= 4096, "ZIP symlink target is too long");
                let mut target = String::new();
                let mut limited = std::io::Read::take(&mut entry, 4097);
                std::io::Read::read_to_string(&mut limited, &mut target)?;
                anyhow::ensure!(target.len() <= 4096, "ZIP symlink target is too long");
                validate_zip_symlink_target(dest, &entry_path, Path::new(&target))?;
                std::os::unix::fs::symlink(&target, &entry_path)?;
                extracted_symlinks.push(entry_path);
                extracted_files += 1;
            }
            #[cfg(windows)]
            {
                anyhow::ensure!(entry.size() <= 4096, "ZIP symlink target is too long");
                let mut target = String::new();
                let mut limited = std::io::Read::take(&mut entry, 4097);
                std::io::Read::read_to_string(&mut limited, &mut target)?;
                anyhow::ensure!(target.len() <= 4096, "ZIP symlink target is too long");
                let source = windows_zip_link_target(dest, &pending_path, &target)?;
                anyhow::ensure!(
                    pending_path
                        .symlink_metadata()
                        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
                    "ZIP symlink would overwrite an existing path"
                );
                pending_links.push((pending_path, source));
                extracted_files += 1;
            }
            #[cfg(not(any(unix, windows)))]
            anyhow::bail!("ZIP symlink extraction is unsupported on this platform");
        } else if entry.is_dir() {
            if !entry_path.exists() {
                std::fs::create_dir_all(&entry_path).map_err(|e| {
                    anyhow::anyhow!("Failed to create directory {}: {}", entry_path.display(), e)
                })?;
            }
            extracted_dirs += 1;
        } else {
            let mut output = std::fs::File::create(&entry_path).map_err(|e| {
                anyhow::anyhow!("Failed to create file {}: {}", entry_path.display(), e)
            })?;
            std::io::copy(&mut entry, &mut output).map_err(|e| {
                anyhow::anyhow!("Failed to write file {}: {}", entry_path.display(), e)
            })?;
            #[cfg(unix)]
            if entry.is_file()
                && let Some(mode) = entry.unix_mode()
            {
                use std::os::unix::fs::PermissionsExt;

                output
                    .set_permissions(std::fs::Permissions::from_mode(mode & 0o777))
                    .map_err(|e| {
                        anyhow::anyhow!(
                            "Failed to preserve permissions for {}: {}",
                            entry_path.display(),
                            e
                        )
                    })?;
            }
            extracted_files += 1;
        }
    }

    #[cfg(unix)]
    validate_created_zip_symlinks(dest, &extracted_symlinks)?;
    #[cfg(windows)]
    materialize_windows_zip_links(dest, &pending_links)?;

    tracing::info!(
        archive = %archive_path.display(),
        total_entries,
        extracted_files,
        extracted_dirs,
        skipped_entries,
        "Zip extraction complete"
    );

    // Verify extraction was substantially complete.
    // Allow a small number of invalid/skipped entries,
    // but flag significant truncation as an error.
    if total_entries > 0 {
        let extracted_total = extracted_files + extracted_dirs;
        let missing = total_entries.saturating_sub(extracted_total + skipped_entries);
        let missing_ratio = missing as f64 / total_entries as f64;

        if missing_ratio > 0.05 {
            return Err(anyhow::anyhow!(
                "Zip extraction incomplete: {}/{} entries missing ({:.1}% missing, {} files + {} dirs extracted, {} skipped). \
                 The archive may be corrupt or extraction was interrupted.",
                missing,
                total_entries,
                missing_ratio * 100.0,
                extracted_files,
                extracted_dirs,
                skipped_entries,
            ));
        }

        if missing > 0 {
            tracing::warn!(
                missing,
                total_entries,
                "{}/{} zip entries were not extracted (may be symlinks or special files)",
                missing,
                total_entries
            );
        }
    }

    Ok(())
}

/// Download error type that supports retry classification
#[derive(Debug)]
struct DownloadError {
    message: String,
    is_retryable: bool,
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for DownloadError {}

impl DownloadError {
    fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            is_retryable: true,
        }
    }

    /// Classify HTTP status code as retryable or not
    fn from_status(status: reqwest::StatusCode, url: &str) -> Self {
        let is_retryable = matches!(
            status.as_u16(),
            // Server errors that are often transient
            500..=504 |
            // Rate limiting
            429
        );
        let message = format!(
            "Download failed: HTTP {} {} for {}",
            status.as_u16(),
            status.canonical_reason().unwrap_or(""),
            url
        );
        Self {
            message,
            is_retryable,
        }
    }
}

/// Promote files from Payload directories to the target directory after pkgutil --expand-full.
#[cfg(target_os = "macos")]
fn promote_pkg_payload_contents(expand_dir: &Path, target_dir: &Path) -> Result<()> {
    if let Ok(entries) = std::fs::read_dir(expand_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let payload_dir = path.join("Payload");
                if payload_dir.exists() && payload_dir.is_dir() {
                    copy_dir_contents_recursive(&payload_dir, target_dir)?;
                }
            }
        }
    }
    Ok(())
}

/// Recursively copy/move contents of src_dir into dst_dir.
#[cfg(target_os = "macos")]
fn copy_dir_contents_recursive(src_dir: &Path, dst_dir: &Path) -> Result<()> {
    if let Ok(entries) = std::fs::read_dir(src_dir) {
        for entry in entries.flatten() {
            let src_path = entry.path();
            let file_name = match src_path.file_name() {
                Some(name) => name.to_owned(),
                None => continue,
            };
            let dst_path = dst_dir.join(&file_name);

            if src_path.is_dir() {
                std::fs::create_dir_all(&dst_path)?;
                copy_dir_contents_recursive(&src_path, &dst_path)?;
            } else {
                if let Some(parent) = dst_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::rename(&src_path, &dst_path)
                    .or_else(|_| std::fs::copy(&src_path, &dst_path).map(|_| ()))?;
            }
        }
    }
    Ok(())
}

/// Flatten executables from nested directories to the install root.
#[cfg(target_os = "macos")]
fn flatten_pkg_executables(dest: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let mut executables = Vec::new();
    find_executables_recursive(dest, &mut executables, 0, 10);

    for exe_path in &executables {
        let file_name = match exe_path.file_name() {
            Some(name) => name.to_owned(),
            None => continue,
        };
        let dest_path = dest.join(&file_name);

        // Skip if already at root level
        if exe_path.parent() == Some(dest) {
            continue;
        }

        // Skip if a file with the same name already exists at root
        if dest_path.exists() {
            continue;
        }

        tracing::debug!(
            "Flattening pkg executable: {} -> {}",
            exe_path.display(),
            dest_path.display()
        );

        // Hard-link or copy the executable to root
        std::fs::hard_link(exe_path, &dest_path)
            .or_else(|_| std::fs::copy(exe_path, &dest_path).map(|_| ()))?;
    }

    Ok(())
}

/// Recursively find executable files in a directory.
#[cfg(target_os = "macos")]
fn find_executables_recursive(
    dir: &Path,
    results: &mut Vec<std::path::PathBuf>,
    depth: usize,
    max_depth: usize,
) {
    use std::os::unix::fs::PermissionsExt;

    if depth > max_depth || !dir.exists() {
        return;
    }

    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            // Check if file is executable
            if let Ok(metadata) = std::fs::metadata(&path) {
                let mode = metadata.permissions().mode();
                if mode & 0o111 != 0 {
                    // Skip common non-tool files
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if !name.starts_with('.')
                        && !name.ends_with(".dylib")
                        && !name.ends_with(".so")
                        && !name.ends_with(".a")
                    {
                        results.push(path);
                    }
                }
            }
        } else if path.is_dir() {
            // Skip hidden directories and common non-relevant dirs
            let dir_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !dir_name.starts_with('.') {
                find_executables_recursive(&path, results, depth + 1, max_depth);
            }
        }
    }
}
