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
    pub base_url: &'static str,
    pub size_bytes: u64,
    /// Lowercase hex SHA-256 of the verified release asset.
    /// Every curated catalog entry must pin a digest so downloads are verified
    /// before installation.
    pub sha256: &'static str,
    pub recommended: bool,
    pub charge_spin_aware: bool,
    pub periodic_capable: bool,
    pub conservative: bool,
    pub compact_fp16: bool,
    pub domain_note: &'static str,
    pub license: &'static str,
}

pub const CATALOG: &[CatalogEntry] = &[
    CatalogEntry {
        base_url: DEFAULT_CATALOG_BASE_URL,
        id: "orbmol-v2-fp16",
        name: "OrbMol-v2",
        variant: "Compact FP16 weights",
        short_label: "OrbMol-v2",
        filename: "orbmol-v2-fp16.safetensors",
        size_bytes: 51_899_496,
        sha256: "211b9a840c41c140099cc6067376651c588b85880c2a36a18b2b00e88c634bf1",
        recommended: true,
        charge_spin_aware: true,
        periodic_capable: false,
        conservative: true,
        compact_fp16: true,
        domain_note: "Molecules & organometallics · Charge & spin aware · FP32 compute",
        license: "Apache-2.0",
    },
    CatalogEntry {
        base_url: DEFAULT_CATALOG_BASE_URL,
        id: "orbmol-v2",
        name: "OrbMol-v2",
        variant: "Full FP32 weights",
        short_label: "OrbMol-v2 FP32",
        filename: "orbmol-v2.safetensors",
        size_bytes: 103_509_760,
        sha256: "39e9a086fd884e99f3f0a67451095bd01217ae3321fb5669c45816a1c7c64957",
        recommended: false,
        charge_spin_aware: true,
        periodic_capable: false,
        conservative: true,
        compact_fp16: false,
        domain_note: "Exact full-precision checkpoint · Charge & spin aware · FP32 compute",
        license: "Apache-2.0",
    },
    CatalogEntry {
        base_url: DEFAULT_CATALOG_BASE_URL,
        id: "orb-v3-conservative-20-omat",
        name: "Orb-v3 Conservative",
        variant: "OMat",
        short_label: "Orb-v3 OMat",
        filename: "orb-v3-conservative-20-omat.safetensors",
        size_bytes: 102_058_424,
        sha256: "d2f96b8c79c684594c924210700f0b185b1e8c517dee8c61c4b97eec66bf35a1",
        recommended: false,
        charge_spin_aware: false,
        periodic_capable: true,
        conservative: true,
        compact_fp16: false,
        domain_note: "Neutral crystals, slabs and clusters · Spin-independent",
        license: "Apache-2.0",
    },
];

impl CatalogEntry {
    pub fn download_url(&self) -> String {
        let base = std::env::var("RESHIKI_MLIP_CATALOG_BASE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.base_url.to_owned());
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

/// An imported checkpoint can share the catalog filename without sharing its weights.
pub fn is_omat_checkpoint(sha256: &str) -> bool {
    find_catalog("orb-v3-conservative-20-omat")
        .is_some_and(|entry| entry.sha256.eq_ignore_ascii_case(sha256))
}

/// Platform app-data directory for downloaded MLIP weights (never inside the app bundle).
pub fn models_dir() -> Option<PathBuf> {
    let dirs = directories_next::ProjectDirs::from("org", "reshiki", "ReShiki")?;
    Some(dirs.data_local_dir().join("mlip-models"))
}

/// Converted MP-0b3 model directory, installed separately from Orb checkpoints.
pub fn mace_model_dir() -> Option<PathBuf> {
    std::env::var_os("RESHIKI_MACE_MODEL")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(models_dir()?.join("mace_mp0b_runtime.e3rs")))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_catalog_entry_pins_a_valid_sha256_digest() {
        assert!(!CATALOG.is_empty());
        for entry in CATALOG {
            assert_eq!(
                entry.sha256.len(),
                64,
                "catalog entry {} must pin a 64-hex-char SHA-256 digest",
                entry.id
            );
            assert!(
                entry
                    .sha256
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
                "catalog entry {} SHA-256 must be lowercase hex",
                entry.id
            );
        }
    }
}
