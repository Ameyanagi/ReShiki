//! Quantum chemistry data, canonical orbital conventions, and storage formats.

#![forbid(unsafe_code)]

mod basis;
mod capabilities;
/// Serde codecs for compact floating-point arrays.
pub mod compact;
pub mod esp;
mod excited;
mod frame;
mod irc;
mod molden;
mod result;
mod structure;
pub mod uv_vis;
/// Thermochemistry, IR spectra, and normal-mode geometries.
pub mod vibrational;
pub mod walsh;

pub use basis::{
    BasisSet, Beta, OrbitalSet, Orbitals, Shell, Spin, canonical_cartesian_order,
    contraction_overlap, primitive_norm,
};
pub use capabilities::{
    Capabilities, OrbitalRequest, SolventSupport, XtbMethod, check_calculation,
};
pub use excited::{
    ExcitationConfiguration, ExcitationDirection, ExcitedState, NTO_SHOWN_SHARE,
    NTO_WEIGHT_TOLERANCE, NtoPair, OrbitalRef,
};
pub use frame::{Frame, FrameHash, Trajectory};
pub use irc::{IrcEndpoint, IrcPath, IrcRelaxedEnd};
pub use molden::{
    CartesianNorm, axial_norm_ratio, mo_from_molden, mo_to_molden, molden_cartesian_order,
    molden_pure_order, shell_from_molden, shell_to_molden,
};
pub use result::{
    AtomicCharges, BondOrder, CalcResult, ChargeScheme, Convergence, Endpoints, GfnFfTopology,
    IndependentEndpoints, MappedAtom, MlipSettings, Provenance, RunSummary, ScfRetry,
    SearchSummary, Settings, SolvationState, Solvent, SolventCorrection, SolventModel, Source,
    Status, Task, Thermo, TransitionStateContext, TransitionStateId, TransitionStateMapping,
    TransitionStateRun, Vibrations, XtbConventions, XtbSettings,
};
pub use structure::{
    HydrideBridgeChanges, double_bond_cosine, hydride_bridge_changes, pyramidal_ccw,
};

/// Periodic-table metals used by relaxed geometry and coordination admission.
/// Keep this shared with callers so alkali ions such as crown-bound K are
/// treated consistently with transition-metal coordination centres.
pub fn is_metal_atomic_number(number: u32) -> bool {
    matches!(number, 3 | 4 | 11..=13 | 19..=31 | 37..=50 | 55..=84 | 87..=116)
}

/// Ångströms per bohr, CODATA 2022.
pub const ANGSTROM_PER_BOHR: f64 = 0.529177210544;
/// Debye per elementary charge times bohr, CODATA 2022.
pub const DEBYE_PER_E_BOHR: f64 = 2.541746473;
/// Electronvolts per hartree, CODATA 2022.
pub const HARTREE_TO_EV: f64 = 27.211386245981;
/// Thermochemical kcal/mol per hartree, CODATA 2022.
pub const KCAL_PER_HARTREE: f64 = 627.509_474_063;
/// Energies, gradients, optimizations and conformers accept any scientific frame.
pub const MAX_CALC_ATOMS: usize = MAX_FRAME_ATOMS;
/// A Cartesian Hessian must fit in a single compact array of (3N)² values.
pub const MAX_HESSIAN_ATOMS: usize = MAX_COMPACT_VALUES.isqrt() / 3;
/// Saddle refinement and verification require a full Cartesian Hessian.
pub const MAX_TS_ATOMS: usize = MAX_HESSIAN_ATOMS;
/// Maximum number of NEB images, including both endpoints.
pub const MAX_TS_IMAGES: usize = 24;

/// Image count for a finer search after a transition-state run.
pub fn finer_ts_images(images: usize) -> usize {
    (images + 6).min(MAX_TS_IMAGES)
}

/// Maximum number of conformers retained in a conformer result.
pub const MAX_SAVED_CONFORMERS: usize = 32;
/// Step limit for trajectories and frames read from a single file.
pub const MAX_FRAMES: usize = 1_000;
/// Atom limit for a stored scientific frame.
pub const MAX_FRAME_ATOMS: usize = 10_000;
/// Atom rows with coordinates retained across all trajectory steps.
pub const MAX_TRAJECTORY_ATOMS: usize = 1_000_000;
/// Atomic orbital count limit for a basis.
pub const MAX_BASIS_FUNCTIONS: usize = 10_000;
/// Molecular orbital coefficient count limit per spin channel.
pub const MAX_COEFFICIENTS: usize = 4_194_304;
/// Primitive count limit per contracted shell.
pub const MAX_PRIMITIVES: usize = 64;
/// Angular momentum quantum number limit.
pub const MAX_L: u8 = 5;
/// Energy evaluations a saved run summary may list.
pub const MAX_RUN_EVALUATIONS: usize = 100_000;
/// Value count limit for one compact array.
pub const MAX_COMPACT_VALUES: usize = 4_194_304;
/// Decoded bytes allowed per encoded byte in a compact array.
pub const MAX_COMPACT_EXPANSION: usize = 32;
/// Encoded heavy bytes allowed per molecule by default for imported results.
pub const MAX_IMPORTED_HEAVY_BYTES: usize = 2_000_000;
/// Minimum dimensionless bond order retained in a light result.
pub const LIGHT_BOND_ORDER_MIN: f64 = 0.1;

/// Validation or conversion failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A count exceeded its format or calculation limit.
    #[error("too many {what}: {count} exceeds {max}")]
    TooLarge {
        /// The quantity being counted.
        what: &'static str,
        /// The actual count.
        count: usize,
        /// The maximum allowed count.
        max: usize,
    },
    /// Data or settings violate the format.
    #[error("{0}")]
    Invalid(String),
    /// The method or format cannot represent the request.
    #[error("{0}")]
    Unsupported(String),
}
