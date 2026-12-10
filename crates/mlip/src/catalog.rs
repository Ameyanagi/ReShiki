//! Curated MLIP model catalog, local app-data storage paths, and SHA-256 verification.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// Default base URL for curated `.safetensors` release assets (overridable via
/// `RESHIKI_MLIP_CATALOG_BASE_URL` for staging, mirrors, or enterprise hosts).
pub const DEFAULT_CATALOG_BASE_URL: &str =
    "https://github.com/Ameyanagi/ReShiki/releases/download/mlip-models-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub variant: &'static str,
    pub short_label: &'static str,
    pub filename: &'static str,
    pub size_bytes: u64,
    /// Lowercase hex SHA-256 of the verified release asset, or `None` when
    /// upstream release hash is not yet pinned.
    pub sha256: Option<&'static str>,
    pub recommended: bool,
    pub charge_spin_aware: bool,
    pub conservative: bool,
    pub compact_fp16: bool,
    pub domain_note: &'static str,
    pub license: &'static str,
}

pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        id: "orbmol-v2-fp16",
        name: "OrbMol-v2",
        variant: "Compact FP16 weights",
        short_label: "OrbMol-v2",
        filename: "orbmol-v2-fp16.safetensors",
        size_bytes: 51_890_000,
        sha256: None,
        recommended: true,
        charge_spin_aware: true,
        conservative: true,
        compact_fp16: true,
        domain_note: "Molecules & organometallics · Charge & spin aware · FP32 compute",
        license: "Apache-2.0",
    },
    CatalogEntry {
        id: "orbmol-v2",
        name: "OrbMol-v2",
        variant: "Full FP32 weights",
        short_label: "OrbMol-v2 FP32",
        filename: "orbmol-v2.safetensors",
        size_bytes: 103_494_000,
        sha256: None,
        recommended: false,
        charge_spin_aware: true,
        conservative: true,
        compact_fp16: false,
        domain_note: "Exact full-precision checkpoint · Charge & spin aware · FP32 compute",
        license: "Apache-2.0",
    },
    CatalogEntry {
        id: "orb-v3-conservative-20-omat",
        name: "Orb-v3 Conservative",
        variant: "OMat",
        short_label: "Orb-v3 OMat",
        filename: "orb-v3-conservative-20-omat.safetensors",
        size_bytes: 104_857_600,
        sha256: None,
        recommended: false,
        charge_spin_aware: false,
        conservative: true,
        compact_fp16: false,
        domain_note: "Organometallics & main-group molecules · Neutral closed-shell only",
        license: "Apache-2.0",
    },
];

impl CatalogEntry {
    pub fn download_url(&self) -> String {
        let base = std::env::var("RESHIKI_MLIP_CATALOG_BASE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_CATALOG_BASE_URL.to_owned());
        format!("{}/{}", base.trim_end_matches('/'), self.filename)
    }

    pub fn installed_path(&self) -> Option<PathBuf> {
        Some(models_dir()?.join(self.filename))
    }

    pub fn size_mb(&self) -> u64 {
        self.size_bytes.div_ceil(1_000_000)
    }
}

pub fn find_catalog(id: &str) -> Option<&'static CatalogEntry> {
    CATALOG.iter().find(|entry| entry.id == id)
}

/// Platform app-data directory for downloaded MLIP weights (never inside the app bundle).
pub fn models_dir() -> Option<PathBuf> {
    let dirs = directories_next::ProjectDirs::from("org", "reshiki", "ReShiki")?;
    Some(dirs.data_local_dir().join("mlip-models"))
}

/// Stream-hash a file with SHA-256 and return lowercase hex.
pub fn file_sha256(path: impl AsRef<Path>) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}
