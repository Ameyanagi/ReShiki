//! Search data used by both the saved-result views and native TS calculations.
use crate::qcdata::{CalcResult, Frame, TransitionStateId};
use std::sync::Arc;

mod assessment;
pub use assessment::{
    Assessment, AssessmentIssue, IMAGINARY_CM1, assess_result, is_ts, method_name,
    optimized_reactant_energy, path_energies, relative_energies, reported_reason, saved_search,
};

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

/// All frames and energies use this arrow's atom map, charge, spin and level.
#[derive(Clone, Debug)]
pub struct DiscoveredMinimum {
    pub drawn: Option<DrawnSpecies>,
    pub frame: Arc<Frame>,
    pub energy_hartree: f64,
    pub gibbs_correction_hartree: Option<f64>,
}

impl DiscoveredMinimum {
    pub fn energy(&self, gibbs: bool) -> Option<f64> {
        Some(
            self.energy_hartree
                + if gibbs {
                    self.gibbs_correction_hartree?
                } else {
                    0.
                },
        )
    }
}

#[derive(Clone, Debug)]
pub struct DiscoveredSegment {
    pub reactant: usize,
    pub product: usize,
    pub ts: Arc<CalcResult>,
    pub frames: Vec<Arc<Frame>>,
}

#[derive(Clone, Debug)]
pub struct DiscoveredGap {
    pub reactant: usize,
    pub product: usize,
    pub reason: String,
}

#[derive(Clone, Debug)]
pub struct DiscoveredPath {
    pub minima: Vec<DiscoveredMinimum>,
    pub order: Vec<usize>,
    pub segments: Vec<DiscoveredSegment>,
    pub gaps: Vec<DiscoveredGap>,
    pub diagnostics: Vec<String>,
}

impl DiscoveredPath {
    pub fn has_gibbs(&self) -> bool {
        self.order
            .iter()
            .skip(1)
            .take(self.order.len().saturating_sub(2))
            .all(|id| {
                self.minima
                    .get(*id)
                    .and_then(|m| m.gibbs_correction_hartree)
                    .is_some()
            })
            && self.segments.iter().all(|s| s.ts.thermo.is_some())
    }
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
