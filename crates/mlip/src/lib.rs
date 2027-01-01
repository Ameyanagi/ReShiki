//! Native Rust OrbMol / Orb-v3 machine learning interatomic potential engine.

pub mod catalog;
pub mod gemm;
pub mod gpu_probe;
#[cfg(feature = "engine")]
pub mod graph_ops;
#[cfg(all(feature = "engine", target_os = "macos", feature = "metal"))]
pub mod metal_backend;
#[cfg(feature = "engine")]
pub mod model;
#[cfg(feature = "engine")]
pub mod ops;
#[cfg(feature = "engine")]
pub mod physics;
#[cfg(feature = "engine")]
pub mod potential;
pub mod simd;
#[cfg(feature = "engine")]
pub mod small_gemm;
#[cfg(feature = "engine")]
pub mod vibrational;
pub mod weights;
#[cfg(all(feature = "engine", feature = "wgpu"))]
pub mod wgpu_backend;

pub use catalog::{CATALOG, CatalogEntry, file_sha256, find_catalog, mace_model_dir, models_dir};
pub use gemm::{Backend, ComputeDevice, HardwareInfo, detect_hardware};
#[cfg(feature = "engine")]
pub use model::{
    EV_PER_ANG3_TO_GPA, EvalOutput, HessianOutput, MemoryMode, OrbError, OrbModel,
    latent_dipole_e_bohr,
};
#[cfg(feature = "engine")]
pub use potential::{EV_PER_HARTREE, KCAL_PER_EV, OrbPotential};
pub use weights::{CheckpointSummary, LoadError, ModelConfig, OrbWeights, inspect_safetensors};
