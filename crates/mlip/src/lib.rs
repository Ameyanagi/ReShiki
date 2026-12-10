//! Native Rust OrbMol / Orb-v3 machine learning interatomic potential engine.

pub mod catalog;
pub mod gemm;
#[cfg(all(target_os = "macos", feature = "metal"))]
pub mod metal_backend;
pub mod model;
pub mod ops;
pub mod physics;
pub mod potential;
pub mod vibrational;
pub mod weights;
#[cfg(feature = "wgpu")]
pub mod wgpu_backend;

pub use catalog::{CATALOG, CatalogEntry, file_sha256, find_catalog, models_dir};
pub use gemm::{Backend, ComputeDevice, HardwareInfo, detect_hardware};
pub use model::{EvalOutput, MemoryMode, OrbError, OrbModel};
pub use potential::{EV_PER_HARTREE, KCAL_PER_EV, OrbPotential};
pub use weights::{CheckpointSummary, LoadError, ModelConfig, OrbWeights, inspect_safetensors};
