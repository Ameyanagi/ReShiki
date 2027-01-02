//! Shared xTB calculations and conformer searches for desktop and Python clients.
#![forbid(unsafe_code)]

pub mod conformers;
mod failure;
pub mod method;
#[cfg(not(target_arch = "wasm32"))]
pub mod orbitals;
#[cfg(not(target_arch = "wasm32"))]
pub mod periodic;
#[cfg(not(target_arch = "wasm32"))]
pub mod report;
pub mod run;
pub mod scf;
#[cfg(not(target_arch = "wasm32"))]
pub mod search;
#[cfg(not(target_arch = "wasm32"))]
pub mod warm;

pub use failure::Failure;

/// Separates the optimizer record from the method or conformer recipe.
pub const OPTIMIZER_SEPARATOR: &str = " · optimizer ";

/// One SCF the worker ran.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evaluation {
    pub energy: f64,
    pub scf_iterations: usize,
    pub seconds: f64,
}

/// Resolve the Calculate card's Auto thread setting.
pub fn threads(count: u32) -> u32 {
    if count == 0 {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(8) as u32)
    } else {
        count
    }
}

/// Warning shown by the xTB calculation interfaces for a small electronic gap.
pub const XTB_NEAR_DEGENERATE: &str = "Near-degenerate electronic structure: results can differ between computers. Try a higher electronic temperature or more unpaired electrons.";

#[cfg(not(target_arch = "wasm32"))]
pub mod walsh;

#[cfg(not(target_arch = "wasm32"))]
pub mod wh;
