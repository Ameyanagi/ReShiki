//! A calculation job and its result, shared by the editor and worker.
use crate::Evaluation;
pub use crate::Failure;
use reshiki_optimize::Method as Optimizer;
use reshiki_qcdata::XtbMethod;
use reshiki_xtb_worker::protocol::{
    self, Computed, Conventions, Engine, Method, OrbitalOutput, ScfSettings, Solvent,
};

#[cfg(any(not(target_arch = "wasm32"), feature = "browser-engine"))]
mod solver;
#[cfg(any(not(target_arch = "wasm32"), feature = "browser-engine"))]
pub use solver::*;

#[cfg(any(target_arch = "wasm32", test))]
mod transport;
#[cfg(any(target_arch = "wasm32", test))]
pub use transport::{decode_report, encode_report};

/// What to calculate. Positions are in ångströms, in frame order.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub optimize: bool,
    pub frequencies: bool,
    /// Analysis masses (u) for isotope-labelled molecules; standard masses otherwise.
    pub masses: Option<Vec<f64>>,
    /// Atom labels encoded as Z * 1000 + isotope (0 for natural), when masses are explicit.
    pub isotope_labels: Vec<u32>,
    pub numbers: Vec<u8>,
    pub positions: Vec<[f64; 3]>,
    pub charge: i32,
    /// Unpaired electrons.
    pub uhf: u32,
    pub method: Method,
    pub conventions: Conventions,
    pub scf: ScfSettings,
    pub solvent: Option<Solvent>,
    pub threads: u32,
    /// Zero-based frame atoms the optimizer holds fixed.
    pub fixed: Vec<usize>,
    /// Use Tight convergence instead of Normal.
    pub tight: bool,
    /// GFN-FF only: the geometry (Å) its topology comes from, when it is not
    /// `positions` (a conformer search keeps one topology for every start).
    pub topology: Option<Vec<[f64; 3]>>,
    /// ML Potential only: checkpoint path, model provenance, compute device & optional xTB electronic properties.
    pub mlip: Option<protocol::MlipOpen>,
    pub max_steps: Option<usize>,
    /// Override the final electronic properties, which otherwise follow the method.
    pub properties: Option<Properties>,
    pub thermo: protocol::ThermoRequest,
}

impl Job {
    fn effective_solvent(&self) -> Option<Solvent> {
        self.solvent.clone().map(|mut solvent| {
            solvent.correction = crate::method::solvent_correction(self.method.xtb_method());
            solvent
        })
    }
}

pub fn worker_method(method: XtbMethod) -> Method {
    match method {
        XtbMethod::Gfn2Xtb => Method::Gfn2,
        XtbMethod::GfnFf => Method::Gfnff,
        XtbMethod::GXtb => Method::Gxtb,
        XtbMethod::Mlip => Method::Mlip,
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Properties {
    pub gradient: bool,
    pub bond_orders: bool,
    pub orbitals: OrbitalOutput,
}

#[derive(Debug, Clone)]
pub enum Event {
    /// Accepted steps since the previous event, starting at `first`.
    /// Step 0 is the input. Positions are in Å for the newest step.
    Steps {
        first: usize,
        energies: Vec<f64>,
        positions: Vec<[f64; 3]>,
    },
    /// The final Hessian evaluation is starting.
    Hessian,
}

#[derive(Debug)]
#[cfg_attr(
    any(target_arch = "wasm32", test),
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct Report {
    /// From the worker's hello.
    pub engine: Engine,
    /// The worker's final calculation at `positions`.
    pub computed: Computed,
    /// Hartree, at `positions`.
    pub energy: f64,
    /// Whether optimization converged. Always true for energy jobs.
    pub converged: bool,
    /// Final geometry in Å (the input geometry for an energy job).
    pub positions: Vec<[f64; 3]>,
    /// Accepted optimizer steps (0 for an energy job).
    pub steps: usize,
    /// Algorithms selected during optimization, including fallback attempts.
    pub optimizers: Vec<Optimizer>,
    /// One energy per accepted geometry, including the input.
    pub energies: Vec<f64>,
    /// Step-major Å coordinates, one block per energy. Empty for single points,
    /// conformer ranking, and optimizations exceeding the trajectory budget.
    pub path: Vec<f64>,
    /// Every energy the worker computed, in order, for the Log tab.
    pub evaluations: Vec<Evaluation>,
}

impl From<&Computed> for Evaluation {
    fn from(computed: &Computed) -> Self {
        Self {
            energy: computed.energy,
            scf_iterations: computed.scf.as_ref().map_or(0, |scf| scf.iterations),
            seconds: computed.seconds,
        }
    }
}

/// Keep optimizer provenance in the existing saved method text.
pub fn optimizer_provenance(method: &str, optimizers: &[Optimizer]) -> String {
    if optimizers.is_empty() {
        return method.into();
    }
    let labels: Vec<_> = optimizers
        .iter()
        .map(|method| match method {
            Optimizer::Internal => "TRIC",
            Optimizer::AncRfo => "ANC",
            Optimizer::Lbfgs => "L-BFGS",
        })
        .collect();
    format!(
        "{method}{}{}",
        crate::OPTIMIZER_SEPARATOR,
        labels.join(", ")
    )
}

/// The hello's engine, as tests answer it.
#[cfg(any(test, feature = "test-fixtures"))]
#[doc(hidden)]
pub fn example_engine() -> Engine {
    Engine {
        name: "axtb".into(),
        version: "0.2.0".into(),
        license: "LGPL-3.0-or-later".into(),
        source: "https://github.com/Ameyanagi/axtb".into(),
        rev: "9d0388c".into(),
    }
}

/// A neutral singlet GFN2-xTB answer with only an energy and a gap.
#[cfg(any(test, feature = "test-fixtures"))]
#[doc(hidden)]
pub fn example_computed(energy: f64, gap_ev: f64) -> Computed {
    serde_json::from_value(serde_json::json!({
        "method": "gfn2",
        "conventions": "axtb",
        "engine_conventions": "axtb",
        "numerics": "f64",
        "settings": { "charge": 0, "uhf": 0, "solvent": null, "scf": {}, "threads": 1 },
        "energy": energy,
        "energy_terms": {},
        "homo_lumo_gap_ev": gap_ev,
        "near_degenerate": gap_ev < protocol::NEAR_DEGENERATE_GAP_EV,
        "arrays": [],
        "seconds": 0.003
    }))
    .expect("worker response")
}
