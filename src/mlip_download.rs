//! Explicit, digest-pinned downloads shared by Settings, Studio and the CLI.
//! Running a simulation never calls this module.
use reshiki_mlip::CatalogEntry;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

/// PET stays separate from the Orb-only catalog used by molecular jobs and
/// local safetensors imports. It cannot become the default molecular model.
pub const PET: CatalogEntry = CatalogEntry {
    id: "pet-oam-l",
    name: "PET-OAM-L",
    variant: "v0.1.1 · crystals",
    short_label: "PET-OAM-L",
    filename: "pet-oam-l-v0.1.1.ckpt",
    base_url: "https://huggingface.co/lab-cosmo/upet/resolve/main/models",
    size_bytes: 771_693_215,
    sha256: reshiki_xtb_jobs::periodic::PET_WEIGHTS_SHA256,
    recommended: false,
    charge_spin_aware: false,
    periodic_capable: true,
    conservative: true,
    compact_fp16: false,
    domain_note: "Neutral periodic crystals · Native Rust · 3D Studio and CLI",
    license: "BSD-3-Clause",
};

pub fn find(id: &str) -> Option<&'static CatalogEntry> {
    if cfg!(any(feature = "xtb", feature = "mlip")) && id == PET.id {
        Some(&PET)
    } else {
        reshiki_mlip::find_catalog(id)
    }
}

pub const PET_OVERRIDE_WARNING: &str =
    "RESHIKI_PET_MODEL overrides the download. Unset it to use the installed checkpoint.";

/// The installer always writes to the application directory. A separate
/// user-managed file takes precedence for calculations, even if missing.
pub fn pet_override() -> Option<PathBuf> {
    let path = std::env::var_os("RESHIKI_PET_MODEL").filter(|value| !value.is_empty())?;
    let path = PathBuf::from(path);
    (Some(&path) != PET.installed_path().as_ref()).then_some(path)
}

#[cfg(any(feature = "xtb", feature = "mlip"))]
pub fn install_pet() -> Result<PathBuf, String> {
    download(PET.id, &AtomicBool::new(false), |_, _| {})
}

pub fn download(
    id: &str,
    cancel: &AtomicBool,
    on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    let entry = find(id).ok_or_else(|| format!("Unknown MLIP catalog entry `{id}`."))?;
    let dest = entry.installed_path().ok_or_else(|| {
        "Could not determine application data directory for MLIP models.".to_owned()
    })?;
    download_to(entry, dest, &entry.download_url(), cancel, on_progress)
}

fn download_to(
    entry: &CatalogEntry,
    dest: PathBuf,
    url: &str,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<PathBuf, String> {
    use sha2::{Digest, Sha256};
    use std::io::Write as _;

    if cancel.load(Ordering::Relaxed) {
        return Err("canceled".into());
    }
    let parent = dest.parent().ok_or("Missing MLIP model directory")?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("Could not create model directory: {e}"))?;
    if entry.id == PET.id && dest.exists() {
        let hash = reshiki_mlip::file_sha256(&dest)
            .map_err(|e| format!("Could not read {}: {e}", dest.display()))?;
        if hash != entry.sha256 {
            return Err(format!(
                "{} differs from the official PET-OAM-L checkpoint. Move it aside before downloading.",
                dest.display()
            ));
        }
        return Ok(dest);
    }
    let mut part = tempfile::NamedTempFile::new_in(parent)
        .map_err(|e| format!("Could not create temporary download file: {e}"))?;
    let parsed_url =
        reqwest::Url::parse(url).map_err(|e| format!("Invalid MLIP catalog URL `{url}`: {e}"))?;
    let is_loopback = matches!(
        parsed_url.host_str(),
        Some("localhost" | "127.0.0.1" | "[::1]")
    );

    let _ = rustls::crypto::ring::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Failed to start download runtime: {e}"))?;

    let sha256_hex = rt.block_on(async {
        let client = reqwest::Client::builder()
            .https_only(!is_loopback)
            .connect_timeout(std::time::Duration::from_secs(20))
            .read_timeout(std::time::Duration::from_secs(60))
            .user_agent(concat!("ReShiki/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("Could not initialize HTTPS client: {e}"))?;

        let mut resp = client
            .get(parsed_url)
            .send()
            .await
            .map_err(|e| format!("Download failed for {url}: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Download failed ({}): {}", resp.status(), url));
        }

        let total = entry.size_bytes;
        if let Some(len) = resp.content_length()
            && len != total
        {
            return Err(format!(
                "Unexpected size for {}. Expected {total} bytes, received {len}.",
                entry.filename
            ));
        }
        let file = part.as_file_mut();
        let mut hasher = Sha256::new();
        let mut received = 0u64;
        let mut last_reported = 0u64;

        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("Network error during download: {e}"))?
        {
            if cancel.load(Ordering::Relaxed) {
                return Err("canceled".to_owned());
            }
            if chunk.len() as u64 > total - received {
                return Err(format!("Download exceeds the expected {total} bytes."));
            }
            file.write_all(&chunk)
                .map_err(|e| format!("Disk write error: {e}"))?;
            hasher.update(&chunk);
            received += chunk.len() as u64;
            if received.saturating_sub(last_reported) >= 256 * 1024 || received >= total {
                last_reported = received;
                on_progress(received, total);
            }
        }
        if received != total {
            return Err(format!(
                "Incomplete download. Expected {total} bytes, received {received}."
            ));
        }
        file.sync_all()
            .map_err(|e| format!("Disk flush error: {e}"))?;
        Ok::<String, String>(format!("{:x}", hasher.finalize()))
    })?;

    if !sha256_hex.eq_ignore_ascii_case(entry.sha256) {
        return Err(format!(
            "SHA-256 verification failed for {} (expected {}, got {sha256_hex}).",
            entry.filename, entry.sha256
        ));
    }

    // The complete file digest is the format identifier for the single PET
    // layout. Never load a pickle to inspect a downloaded checkpoint.
    if entry.id != PET.id {
        let summary = reshiki_mlip::inspect_safetensors(part.path())
            .map_err(|e| format!("Downloaded checkpoint is invalid: {e}"))?;
        if !summary.config.conservative {
            return Err("Downloaded checkpoint is not a conservative potential.".into());
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err("canceled".to_owned());
    }

    if entry.id == PET.id {
        part.persist_noclobber(&dest)
            .map_err(|e| format!("Could not install PET checkpoint: {e}"))?;
    } else {
        part.persist(&dest)
            .map_err(|e| format!("Could not finalize downloaded model file: {e}"))?;
    }
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    // Exercise the actual HTTP transport without a user profile or model.
    const SAMPLE: CatalogEntry = CatalogEntry {
        size_bytes: 3,
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ..PET
    };

    fn serve_once(body: &'static str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = BufReader::new(&socket);
            let mut line = String::new();
            while request.read_line(&mut line).unwrap() > 2 {
                line.clear();
            }
            write!(socket, "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{body}").unwrap();
        });
        url
    }

    #[test]
    fn verified_checkpoint_is_installed_once_and_reused_offline() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join(PET.filename);
        let cancel = AtomicBool::new(false);
        let mut progress = None;
        let path = download_to(
            &SAMPLE,
            dest.clone(),
            &serve_once("abc"),
            &cancel,
            |n, total| {
                assert!(!dest.exists());
                progress = Some((n, total));
            },
        )
        .unwrap();
        assert_eq!(progress, Some((3, 3)));
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        assert_eq!(
            download_to(
                &SAMPLE,
                dest.clone(),
                "offline",
                &cancel,
                |_, _| unreachable!()
            )
            .unwrap(),
            path
        );
        std::fs::write(&dest, b"bad").unwrap();
        let error = download_to(
            &SAMPLE,
            dest.clone(),
            "offline",
            &cancel,
            |_, _| unreachable!(),
        )
        .unwrap_err();
        assert!(error.contains("differs"));
        assert_eq!(std::fs::read(&dest).unwrap(), b"bad");
    }

    #[test]
    fn invalid_and_canceled_downloads_leave_no_checkpoint_or_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        for (body, expected) in [
            ("bad", "SHA-256 verification failed"),
            ("ab", "Incomplete download"),
            ("abcd", "exceeds"),
            ("abc", "canceled"),
        ] {
            let cancel = AtomicBool::new(false);
            let err = download_to(
                &SAMPLE,
                dir.path().join(PET.filename),
                &serve_once(body),
                &cancel,
                |_, _| {
                    if body == "abc" {
                        cancel.store(true, Ordering::Relaxed);
                    }
                },
            )
            .unwrap_err();
            assert!(err.contains(expected), "{err}");
            assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        }
    }
}
