//! Search data used by both the saved-result views and native TS calculations.
use crate::qcdata::TransitionStateId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retry {
    FinerPath,
    RefineHighest,
    Gxtb(TransitionStateId),
}

pub const SCF_RETRY_WARNING: &str = "SCF retries";
pub const SCF_VERIFICATION_WARNING: &str = "SCF barrier verification";
pub const SCF_ENDPOINT_WARNING: &str =
    "Barrier unverified because endpoints used SCF retry settings";

#[derive(Clone, Debug)]
pub struct FailedSearch {
    pub band: Vec<reshiki_optimize::ts::Minimum>,
    pub scf_warning: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Stage {
    #[default]
    Endpoints,
    Idpp,
    Neb,
    Saddle,
    Irc,
    Thermochemistry,
}

impl Stage {
    pub fn step_index(self) -> usize {
        match self {
            Self::Endpoints => 0,
            Self::Idpp | Self::Neb => 1,
            Self::Saddle => 2,
            Self::Irc => 3,
            Self::Thermochemistry => 4,
        }
    }
}

/// Worker data for storing the result and previewing the NEB band in this session.
#[derive(Clone, Debug)]
pub struct Extras {
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub endpoint_energies_hartree: [f64; 2],
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub endpoint_thermo: Option<[Option<crate::qcdata::Thermo>; 2]>,
    pub image_positions: Vec<Vec<[f64; 3]>>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub neb_converged: bool,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub candidate: Option<reshiki_optimize::ts::SaddleCandidate>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub reached_positions_angstrom: Vec<[f64; 3]>,
    pub saddle_converged: bool,
    pub num_imaginary: usize,
    pub diagnostics: Vec<(String, String)>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub irc: Option<crate::qcdata::IrcPath>,
    pub connects: bool,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub forming: Vec<[usize; 2]>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub breaking: Vec<[usize; 2]>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub worker_frequencies: Vec<f64>,
    pub climbing: usize,
    pub engine_imaginary: Option<f64>,
}

/// An existing drawing was independently matched to this calculated minimum.
#[derive(Clone, Debug)]
pub struct DrawnSpecies {
    pub atoms: Vec<u64>,
    pub label: String,
    pub baseline: String,
}

pub const THERMO_IMAGINARY_CM1: f64 = 20.;
pub const DISCOVERED_PATH: &str = "Discovered path";
pub const IRC_RETURNS_TO_REACTANT: &str = "IRC reaches the reactant on both sides";

/// The sorted frequency list starts with the reaction mode for a verified TS.
pub fn extra_thermo_imaginary(frequencies: &[f64]) -> Option<f64> {
    frequencies
        .iter()
        .copied()
        .filter(|&f| f <= -THERMO_IMAGINARY_CM1)
        .nth(1)
}
