//! Transition-state searches on mapped Cartesian geometries in atomic units.
//!
//! A climbing-image elastic band supplies the starting point and direction for
//! partitioned rational-function optimization. Vibrational analysis and two
//! downhill intrinsic reaction paths characterize the resulting stationary point.
//!
//! Bracketed keys such as \[Henkelman2000CINEB\] name the full citations in
//! docs/references/xtb.md.

pub mod discovery;
mod encounter;
mod endpoint;
mod idpp;
mod irc;
mod mapping;
mod modes;
mod neb;
mod reactive_start;
mod recovery;
mod saddle;

#[cfg(test)]
mod tests;

pub use encounter::encounter_complex;
pub use endpoint::{bonds, bonds_at_most, build_endpoint, nearer_acceptor};
pub use mapping::least_motion_map;
pub use modes::harmonic_modes;
pub use reactive_start::{ReactiveStart, prepare_reactive_start};
pub use recovery::{SaddleCandidate, refine, refine_from_candidate, refine_with_verification};
use std::{fmt, ops::ControlFlow};

use crate::{Accuracy, EvalError, KCAL_PER_HARTREE, Options, Potential, Status, optimize};

/// Upper bound for searches using dense Cartesian Hessians.
pub const MAX_ATOMS: usize = reshiki_qcdata::MAX_TS_ATOMS;
/// An imaginary frequency must exceed this magnitude in cm⁻¹ to qualify.
pub const IMAGINARY_CM1: f64 = 50.0;

/// Mapped endpoints in bohr. Atom i in the reactant corresponds to atom i in the product.
#[derive(Debug, Clone, Copy)]
pub struct Search<'a> {
    pub numbers: &'a [u8],
    pub masses_amu: &'a [f64],
    pub reactant: &'a [f64],
    pub product: &'a [f64],
    pub options: &'a TsOptions,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TsOptions {
    /// Number of images, including both endpoints (5 through 24).
    pub images: usize,
    /// Relax both input geometries at the optimizer's Normal level. The
    /// resulting endpoints must remain distinct before interpolation.
    pub optimize_endpoints: bool,
    /// Require distinct prepared endpoints with the input seeds' mapped bond
    /// graphs, including when endpoint optimization is off.
    /// Defaults to false; direct geometry refinement always checks identity.
    pub preserve_endpoint_identity: bool,
    pub neb_max_iterations: usize,
    pub saddle_max_steps: usize,
    /// Energy headroom in kcal/mol above the climbing image. A successful
    /// handoff to an observed between-image peak raises the reference to that
    /// midpoint's energy before applying the same headroom.
    pub saddle_headroom_kcal: f64,
    /// Periodic Hessian rebuild interval in accepted saddle steps. Zero disables
    /// scheduled builds. Mode tracking, failed secant steps and the final
    /// stationarity check can also request a fresh Hessian.
    pub hessian_every: usize,
    /// Maximum number of accepted downhill IRC steps in each direction,
    /// before the separate endpoint relaxation.
    pub irc_max_steps: usize,
    /// Maximum mass-weighted arc length per adaptive IRC step (√amu bohr).
    pub irc_step: f64,
    /// Maximum accumulated mass-weighted IRC arc in each direction (√amu bohr).
    /// This limits the accepted trace independently of its adaptive step sizes.
    pub irc_max_length: f64,
}

impl Default for TsOptions {
    fn default() -> Self {
        Self {
            images: 15,
            optimize_endpoints: true,
            preserve_endpoint_identity: false,
            neb_max_iterations: 300,
            saddle_max_steps: 100,
            saddle_headroom_kcal: 10.0,
            hessian_every: 0,
            irc_max_steps: 499,
            irc_step: 0.15,
            // More than twice the longest frozen reference IRC (~18.2 √amu bohr).
            irc_max_length: 40.0,
        }
    }
}

/// Why saddle refinement stopped. The final spectrum independently reports
/// whether a stationary point has one qualifying imaginary frequency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaddleReason {
    Stationary,
    AcceptedStepLimit,
    MinimumRadiusExhausted,
    EnergyCeiling,
    FollowedModeLost,
    HessianBudgetExhausted,
}

impl std::fmt::Display for SaddleReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Stationary => "stationary",
            Self::AcceptedStepLimit => "accepted-step limit",
            Self::MinimumRadiusExhausted => "minimum radius exhausted",
            Self::EnergyCeiling => "energy ceiling exhausted",
            Self::FollowedModeLost => "followed mode lost",
            Self::HessianBudgetExhausted => "recovery Hessian budget exhausted",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Endpoints,
    Interpolation,
    Neb,
    Saddle,
    Frequencies,
    Irc,
}

impl Stage {
    pub fn key(self) -> &'static str {
        match self {
            Self::Endpoints => "endpoints",
            Self::Interpolation => "interpolation",
            Self::Neb => "neb",
            Self::Saddle => "saddle",
            Self::Frequencies => "frequencies",
            Self::Irc => "irc",
        }
    }
}

/// Progress on the calling thread. Energies are hartree, forces and gradients hartree/bohr.
#[derive(Debug, Clone, Copy)]
pub enum Event<'a> {
    Endpoint {
        product: bool,
        step: usize,
        energy: f64,
    },
    PreparedEndpoint {
        product: bool,
        minimum: &'a Minimum,
        relaxed: bool,
        electronic_temperature_k: Option<f64>,
    },
    /// The evaluated or interrupted NEB band. NaN marks an unevaluated image.
    Band {
        iteration: usize,
        positions: &'a [Vec<f64>],
        energies: &'a [f64],
        electronic_temperatures_k: &'a [Option<f64>],
    },
    Neb {
        iteration: usize,
        energies: &'a [f64],
        max_force: f64,
        climbing: Option<usize>,
        /// This is the last evaluated band, whether converged or budget-limited.
        /// Consumers should publish it even when intermediate updates are throttled.
        finished: bool,
    },
    Saddle {
        step: usize,
        energy: f64,
        max_gradient: f64,
        rms_gradient: f64,
        eigenvalue: f64,
        overlap: f64,
        radius: f64,
        /// Newton displacement along the IRC launch mode, when checked.
        mode_displacement: Option<f64>,
        /// Whether the current Hessian was evaluated at this geometry.
        exact: bool,
    },
    SaddleTrial {
        energy: f64,
        max_gradient: f64,
        rms_gradient: f64,
        length: f64,
        /// Ratio used for the trust decision, including force-based acceptance.
        ratio: f64,
        /// Measured over predicted energy change. May be undefined for a zero prediction.
        energy_ratio: f64,
        /// Measured over predicted squared-force reduction. May be undefined for a zero prediction.
        force_ratio: f64,
        decision: &'static str,
    },
    SaddleStatus(&'static str),
    /// Steps after the downhill path also cover the branch's final minimization.
    Irc {
        forward: bool,
        step: usize,
        energy: f64,
    },
    Stage(Stage),
}

/// Cartesian positions in bohr and their energy in hartree.
#[derive(Debug, Clone, PartialEq)]
pub struct Minimum {
    pub positions: Vec<f64>,
    pub energy: f64,
}

/// An endpoint of the reactant-to-product band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Endpoint {
    Reactant,
    Product,
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Reactant => "reactant",
            Self::Product => "product",
        })
    }
}

/// Identity of a relaxed IRC end under the supplied atom map. A unique match to
/// an endpoint's covalent bond graph includes its other conformers and separated
/// fragments. When both endpoint graphs match, the closer endpoint must have
/// superposed all-atom RMSD below 0.5 Å. Otherwise the end is `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    Reactant,
    Product,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrcBranch {
    /// TS energy, each accepted downhill point, and the relaxed end energy.
    pub energies: Vec<f64>,
    /// Accepted downhill points in bohr, excluding the TS and relaxed end.
    pub path: Vec<Minimum>,
    /// Why the downhill trace stopped, before the separate endpoint relaxation.
    pub reason: IrcReason,
    /// Gradient evaluations in the trace, including rejected proposals and the
    /// initial TS evaluation, excluding the separate endpoint relaxation.
    pub gradient_calls: usize,
    /// Accumulated accepted mass-weighted arc (√amu bohr), including the launch
    /// and the quadratic descent curves between the saved points.
    pub path_length: f64,
    pub end: Minimum,
    pub reached: Reached,
}

/// Downhill trace measurements, available even if the subsequent relaxation fails.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IrcTraceDiagnostics {
    pub reason: IrcReason,
    pub steps: usize,
    pub gradient_calls: usize,
    pub path_length: f64,
    /// Only a relaxed end can be classified.
    pub reached: Option<Reached>,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{cause}")]
pub struct IrcFailure {
    pub cause: TsError,
    /// Finished traces in +mode, −mode order. A missing entry never finished tracing.
    pub traces: [Option<IrcTraceDiagnostics>; 2],
}

/// Why an IRC branch stopped. Endpoint relaxation does not alter this reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrcReason {
    Converged,
    LengthCap,
    StepBudget,
    StepSizeExhausted,
}

impl std::fmt::Display for IrcReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Converged => "converged",
            Self::LengthCap => "length cap",
            Self::StepBudget => "step budget",
            Self::StepSizeExhausted => "step size exhausted",
        })
    }
}

impl IrcBranch {
    /// Whether the downhill trace converged before endpoint relaxation.
    pub fn completed(&self) -> bool {
        self.reason == IrcReason::Converged
    }

    fn diagnostics(&self) -> IrcTraceDiagnostics {
        IrcTraceDiagnostics {
            reason: self.reason,
            steps: self.path.len(),
            gradient_calls: self.gradient_calls,
            path_length: self.path_length,
            reached: Some(self.reached),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TsReport {
    pub reactant: Minimum,
    pub product: Minimum,
    /// Final band including endpoints, in the reactant frame. Direct geometry
    /// refinement instead returns its target-method R / TS / P profile.
    pub path: Vec<Minimum>,
    /// Whether the physical band met the force tolerances before refinement.
    /// False for direct geometry refinement, which does not run NEB.
    pub neb_converged: bool,
    pub climbing_image: usize,
    pub ts: Minimum,
    /// Whether P-RFO met the Normal projected gradient tolerances and its IRC launch-mode
    /// Newton displacement was below one tenth of the mass-weighted IRC step.
    pub saddle_converged: bool,
    pub saddle_reason: SaddleReason,
    /// Diagnostics from optional recovery and candidate checks, including
    /// geometry-specific SCF failures and unresolved energy ceilings.
    /// Cancellation and fatal potential errors remain search errors.
    pub saddle_diagnostics: Vec<String>,
    /// Rebuilt Cartesian Hessian at the fitted TS in Eh/bohr², stored row-major.
    pub hessian: Vec<f64>,
    /// Ascending projected harmonic wavenumbers, with imaginary values negative.
    pub frequencies_cm1: Vec<f64>,
    /// Number of projected frequencies strictly below −[`IMAGINARY_CM1`].
    pub imaginary: usize,
    /// Cartesian unit displacement corresponding to the lowest mass-weighted mode.
    pub transition_mode: Vec<f64>,
    /// Branches along +transition_mode and −transition_mode, respectively.
    /// Present only for a converged candidate with one qualifying imaginary frequency.
    pub irc: Option<[IrcBranch; 2]>,
    /// Failure during IRC verification after characterization. Cancellation is
    /// returned as [`TsError::Cancelled`] instead of being recorded here.
    pub irc_error: Option<IrcFailure>,
    /// Whether the two relaxed IRC ends classify as the two requested endpoints.
    pub connects: bool,
    /// All energy/gradient calls, including central differences and minimizations.
    pub evaluations: usize,
    /// Hessian builds, counting an unavailable analytic probe plus its differences as one.
    pub hessians: usize,
}

impl TsReport {
    pub fn irc_diagnostics(&self) -> [Option<IrcTraceDiagnostics>; 2] {
        match (&self.irc, &self.irc_error) {
            (Some(branches), _) => branches.each_ref().map(|b| Some(b.diagnostics())),
            (_, Some(failure)) => failure.traces,
            _ => [None; 2],
        }
    }

    pub fn forward_barrier_kcal(&self) -> f64 {
        (self.ts.energy - self.reactant.energy) * KCAL_PER_HARTREE
    }

    pub fn reverse_barrier_kcal(&self) -> f64 {
        (self.ts.energy - self.product.energy) * KCAL_PER_HARTREE
    }
}

#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum TsError {
    #[error("invalid transition-state input: {0}")]
    Invalid(String),
    #[error("no barrier along the path: the climbing image is lower than the {endpoint} endpoint")]
    NoBarrier { endpoint: Endpoint },
    #[error("saddle refinement produced an unphysical geometry: {0}")]
    InvalidSaddle(String),
    #[error("SCF failure: {0}")]
    Scf(String),
    #[error("NEB image {index}: {source}")]
    Image {
        /// One-based index in reactant-to-product order, including endpoints.
        index: usize,
        source: Box<TsError>,
    },
    #[error("{0}")]
    Failed(String),
    #[error("reactant and product are the same structure after endpoint preparation{detail}")]
    CollapsedEndpoints {
        detail: String,
        /// The endpoint that changed connectivity, when only one did.
        moved: Option<Endpoint>,
    },
    #[error("transition-state search cancelled")]
    Cancelled,
}

impl TsError {
    pub fn is_scf(&self) -> bool {
        match self {
            Self::Scf(_) => true,
            Self::Image { source, .. } => source.is_scf(),
            _ => false,
        }
    }
}

impl From<EvalError> for TsError {
    fn from(error: EvalError) -> Self {
        match error {
            EvalError::Scf(message) => Self::Scf(message),
            EvalError::Failed(message) => Self::Failed(message),
            EvalError::Cancelled => Self::Cancelled,
        }
    }
}

fn validate_geometry(numbers: &[u8], x: &[f64]) -> Result<(), TsError> {
    if !(2..=MAX_ATOMS).contains(&numbers.len()) || numbers.iter().any(|z| !(1..=118).contains(z)) {
        return Err(TsError::Invalid(format!(
            "expected 2..={MAX_ATOMS} atoms with atomic numbers in 1..=118"
        )));
    }
    if x.len() != 3 * numbers.len() || !x.iter().all(|v| v.is_finite()) {
        return Err(TsError::Invalid(
            "expected three finite coordinates per atom".into(),
        ));
    }
    Ok(())
}

impl Search<'_> {
    fn validate(&self) -> Result<(), TsError> {
        validate_geometry(self.numbers, self.reactant)?;
        endpoint::validate_nuclei_separation(self.reactant)?;
        validate_geometry(self.numbers, self.product)?;
        endpoint::validate_nuclei_separation(self.product)?;
        if self.masses_amu.len() != self.numbers.len()
            || !self.masses_amu.iter().all(|&m| m.is_finite() && m > 0.)
        {
            return Err(TsError::Invalid(
                "expected one finite positive mass per atom".into(),
            ));
        }
        if !(5..=reshiki_qcdata::MAX_TS_IMAGES).contains(&self.options.images) {
            return Err(TsError::Invalid(format!(
                "images must be in 5..={}",
                reshiki_qcdata::MAX_TS_IMAGES
            )));
        }
        if !self.options.saddle_headroom_kcal.is_finite() || self.options.saddle_headroom_kcal < 0.
        {
            return Err(TsError::Invalid(
                "saddle headroom must be finite and nonnegative".into(),
            ));
        }
        if !self.options.irc_step.is_finite() || self.options.irc_step <= 0. {
            return Err(TsError::Invalid(
                "IRC step must be finite and positive".into(),
            ));
        }
        if !self.options.irc_max_length.is_finite() || self.options.irc_max_length <= 0. {
            return Err(TsError::Invalid(
                "IRC maximum length must be finite and positive".into(),
            ));
        }
        Ok(())
    }
}

struct Counted<'a, P> {
    potential: &'a mut P,
    evaluations: usize,
    hessians: usize,
}

impl<P: Potential> Potential for Counted<'_, P> {
    fn evaluate(&mut self, x: &[f64], g: &mut [f64], a: Accuracy) -> Result<f64, EvalError> {
        self.evaluations += 1;
        self.potential.evaluate(x, g, a)
    }

    fn electronic_temperature_k(&self, positions: &[f64], energy: f64) -> Option<f64> {
        self.potential.electronic_temperature_k(positions, energy)
    }

    fn hessian(&mut self, x: &[f64], h: &mut [f64]) -> Option<Result<(), EvalError>> {
        self.hessians += 1;
        self.potential.hessian(x, h)
    }
}

fn evaluate(p: &mut impl Potential, x: &[f64]) -> Result<(f64, Vec<f64>), TsError> {
    let mut g = vec![f64::NAN; x.len()];
    let e = p.evaluate(x, &mut g, Accuracy::Normal)?;
    if !e.is_finite() || !g.iter().all(|v| v.is_finite()) {
        return Err(TsError::Failed(
            "non-finite potential energy or gradient".into(),
        ));
    }
    Ok((e, g))
}

fn minimize(
    p: &mut impl Potential,
    numbers: &[u8],
    x: &[f64],
    on_step: impl FnMut(usize, f64) -> ControlFlow<()>,
) -> Result<Minimum, TsError> {
    minimize_with_options(p, numbers, x, &Options::default(), on_step)
}

fn minimize_with_options(
    p: &mut impl Potential,
    numbers: &[u8],
    x: &[f64],
    options: &Options,
    mut on_step: impl FnMut(usize, f64) -> ControlFlow<()>,
) -> Result<Minimum, TsError> {
    let out = optimize(p, numbers, x, options, |s| on_step(s.index, s.energy));
    match out.status {
        Status::Converged => Ok(Minimum {
            positions: out.positions,
            energy: out.energy,
        }),
        Status::MaxSteps => Err(TsError::Failed(
            "endpoint minimization reached its step limit".into(),
        )),
        Status::ScfFailure(m) => Err(TsError::Scf(m)),
        Status::Failed(m) => Err(TsError::Failed(m)),
        Status::Cancelled => Err(TsError::Cancelled),
    }
}

fn emit(on_event: &mut impl FnMut(Event) -> ControlFlow<()>, event: Event) -> Result<(), TsError> {
    match on_event(event) {
        ControlFlow::Break(()) => Err(TsError::Cancelled),
        ControlFlow::Continue(()) => Ok(()),
    }
}

/// Locate and characterize a saddle between two atom-mapped geometries.
/// Refinement proceeds from the highest interior image even if NEB exhausts
/// its budget. A first-order saddle has one frequency below −[`IMAGINARY_CM1`].
/// The report retains the spectrum and stationarity status of each candidate.
/// IRC runs only for a converged refinement with exactly one qualifying mode.
/// Image i uses potential i modulo the pool size. All other evaluations use
/// the first potential. The caller may cancel at any stage or progress event.
pub fn search<P: Potential + Send>(
    potentials: &mut [P],
    search: &Search,
    on_event: impl FnMut(Event) -> ControlFlow<()>,
) -> Result<TsReport, TsError> {
    search_with_cancel(potentials, search, on_event, || ControlFlow::Continue(()))
}

/// Like [`search`], with additional cancellation polling during IDPP interpolation.
/// `on_cancel` runs before the first IDPP iteration and at most 20 iterations
/// apart thereafter. Return `ControlFlow::Break(())` to cancel the search.
pub fn search_with_cancel<P: Potential + Send>(
    potentials: &mut [P],
    search: &Search,
    on_event: impl FnMut(Event) -> ControlFlow<()>,
    on_cancel: impl FnMut() -> ControlFlow<()>,
) -> Result<TsReport, TsError> {
    search_with_verification(potentials, search, on_event, on_cancel, |_, _, _| {
        Ok((true, ()))
    })
    .map(|(report, ())| report)
}

/// Like [`search_with_cancel`], with an independent candidate check before IRC.
/// The check receives the first potential, the fitted candidate in bohr, and
/// its significant imaginary-mode count. Return false to retain the characterized
/// candidate without launching IRC. Its payload is returned with that candidate,
/// allowing worker calculations to stay paired with their geometry. Engine work
/// counts exclude evaluations owned by the callback. Errors and cancellation propagate.
pub fn search_with_verification<P: Potential + Send, T>(
    potentials: &mut [P],
    search: &Search,
    mut on_event: impl FnMut(Event) -> ControlFlow<()>,
    mut on_cancel: impl FnMut() -> ControlFlow<()>,
    mut verify: impl FnMut(&mut P, &[f64], usize) -> Result<(bool, T), TsError>,
) -> Result<(TsReport, T), TsError> {
    search.validate()?;
    if potentials.is_empty() {
        return Err(TsError::Invalid(
            "at least one potential is required".into(),
        ));
    }
    let mut pool: Vec<_> = potentials
        .iter_mut()
        .map(|potential| Counted {
            potential,
            evaluations: 0,
            hessians: 0,
        })
        .collect();
    let options = search.options;
    let masses = search.masses_amu;
    emit(&mut on_event, Event::Stage(Stage::Endpoints))?;
    let mut endpoint = |product, x: &[f64]| {
        let progress = |step, energy| Event::Endpoint {
            product,
            step,
            energy,
        };
        let minimum = if options.optimize_endpoints {
            minimize(&mut pool[0], search.numbers, x, |i, e| {
                on_event(progress(i, e))
            })
        } else {
            let (energy, _) = evaluate(&mut pool[0], x)?;
            emit(&mut on_event, progress(0, energy))?;
            Ok(Minimum {
                positions: x.to_vec(),
                energy,
            })
        }?;
        emit(
            &mut on_event,
            Event::PreparedEndpoint {
                product,
                minimum: &minimum,
                relaxed: options.optimize_endpoints,
                electronic_temperature_k: pool[0]
                    .electronic_temperature_k(&minimum.positions, minimum.energy),
            },
        )?;
        Ok::<_, TsError>(minimum)
    };
    let reactant = endpoint(false, search.reactant)?;
    let mut product = endpoint(true, search.product)?;
    if options.optimize_endpoints || options.preserve_endpoint_identity {
        endpoint::validate_prepared_endpoints(
            search.numbers,
            [search.reactant, search.product],
            [&reactant, &product],
            options.preserve_endpoint_identity,
        )?;
    }
    product.positions = mapping::superpose(&reactant.positions, &product.positions, masses);

    emit(&mut on_event, Event::Stage(Stage::Interpolation))?;
    let images = idpp::interpolate(
        &reactant.positions,
        &product.positions,
        masses,
        options.images,
        &mut on_cancel,
    )?;
    emit(&mut on_event, Event::Stage(Stage::Neb))?;
    let band = neb::run(
        &mut pool,
        images,
        [reactant.energy, product.energy],
        masses,
        options,
        &mut on_event,
    )?;

    let (mut report, verification) = refine_and_characterize(
        &mut pool[0],
        search,
        &band,
        reactant,
        product,
        &mut on_event,
        &mut verify,
    )?;
    report.evaluations = pool.iter().map(|p| p.evaluations).sum();
    report.hessians = pool.iter().map(|p| p.hessians).sum();
    Ok((report, verification))
}

/// Refine the highest interior image of a saved band, then characterize the
/// candidate with the same frequency and IRC checks as [`search`].
///
/// The saved images and their finite energies must be in reactant-to-product
/// order, in bohr and hartree. Their count must match `search.options.images`,
/// and the endpoint coordinates must match `search.reactant` and
/// `search.product`. Endpoint optimization, interpolation and NEB are skipped;
/// `neb_converged` preserves the earlier band's convergence status. All images
/// must describe the same potential and atomic state as `potential`.
///
/// If a converged band's climbing image has a higher adjacent endpoint,
/// refinement stops before [`Stage::Saddle`]. Returning
/// `ControlFlow::Break(())` from `on_event` cancels refinement or
/// characterization just as in [`search`].
pub fn refine_from_band<P: Potential>(
    potential: &mut P,
    search: &Search<'_>,
    path: &[Minimum],
    neb_converged: bool,
    mut on_event: impl FnMut(Event) -> ControlFlow<()>,
) -> Result<TsReport, TsError> {
    validate_saved_band(search, path)?;
    let reactant = &path[0];
    let product = &path[path.len() - 1];
    let mut counted = Counted {
        potential,
        evaluations: 0,
        hessians: 0,
    };
    let band = neb::Band::from_saved(path, search.masses_amu, neb_converged);
    refine_and_characterize(
        &mut counted,
        search,
        &band,
        reactant.clone(),
        product.clone(),
        &mut on_event,
        &mut |_, _, _| Ok((true, ())),
    )
    .map(|(report, ())| report)
}

fn validate_saved_band(search: &Search<'_>, path: &[Minimum]) -> Result<(), TsError> {
    search.validate()?;
    if path.len() != search.options.images {
        return Err(TsError::Invalid(
            "saved band length must match the requested image count".into(),
        ));
    }
    for point in path {
        validate_geometry(search.numbers, &point.positions)?;
        endpoint::validate_nuclei_separation(&point.positions)?;
        if !point.energy.is_finite() {
            return Err(TsError::Invalid(
                "saved band energies must be finite".into(),
            ));
        }
    }
    // Search validation guarantees at least five images, so these endpoints
    // exist once the saved length has been checked.
    let reactant = &path[0];
    let product = &path[path.len() - 1];
    if reactant.positions.as_slice() != search.reactant
        || product.positions.as_slice() != search.product
    {
        return Err(TsError::Invalid(
            "saved band endpoints must match the search endpoints".into(),
        ));
    }
    Ok(())
}

fn refine_and_characterize<P: Potential, T>(
    potential: &mut Counted<'_, P>,
    search: &Search<'_>,
    band: &neb::Band,
    reactant: Minimum,
    product: Minimum,
    on_event: &mut impl FnMut(Event) -> ControlFlow<()>,
    verify: &mut impl FnMut(&mut P, &[f64], usize) -> Result<(bool, T), TsError>,
) -> Result<(TsReport, T), TsError> {
    if band.converged {
        let climbing = band.climbing;
        let energy = band.path[climbing].energy;
        if climbing == 1 && band.path[0].energy > energy {
            return Err(TsError::NoBarrier {
                endpoint: Endpoint::Reactant,
            });
        }
        if climbing + 2 == band.path.len() && band.path[climbing + 1].energy > energy {
            return Err(TsError::NoBarrier {
                endpoint: Endpoint::Product,
            });
        }
    }
    emit(on_event, Event::Stage(Stage::Saddle))?;
    let refinement =
        saddle::refine_band(potential, band, search.masses_amu, search.options, on_event)?;
    characterize(
        potential,
        search,
        band,
        [reactant, product],
        SaddleReference::band(band),
        refinement,
        on_event,
        verify,
    )
}

#[derive(Clone, Copy)]
enum SaddleReference {
    BandMaximum(f64),
    HigherEndpoint(f64),
}

impl SaddleReference {
    fn band(band: &neb::Band) -> Self {
        Self::BandMaximum(
            band.path
                .iter()
                .map(|image| image.energy)
                .fold(f64::NEG_INFINITY, f64::max),
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn characterize<P: Potential, T>(
    potential: &mut Counted<'_, P>,
    search: &Search<'_>,
    band: &neb::Band,
    endpoints: [Minimum; 2],
    reference: SaddleReference,
    refinement: saddle::Refinement,
    on_event: &mut impl FnMut(Event) -> ControlFlow<()>,
    verify: &mut impl FnMut(&mut P, &[f64], usize) -> Result<(bool, T), TsError>,
) -> Result<(TsReport, T), TsError> {
    let [reactant, product] = endpoints;
    let masses = search.masses_amu;
    let saddle::Refinement {
        point: mut ts,
        converged: saddle_converged,
        reason: saddle_reason,
        diagnostics: saddle_diagnostics,
        hessian,
    } = refinement;
    // These are geometry sanity limits, independent of the optimizer's
    // headroom. Recovery can legitimately find a peak above a coarse band.
    const MIN_SADDLE_SEPARATION_ANGSTROM: f64 = 0.5;
    const MAX_BAND_EXCESS_KCAL: f64 = 100.;
    // A guess has no sampled barrier for comparison, so allow a larger
    // rise from the higher endpoint than from an evaluated band.
    const MAX_ENDPOINT_EXCESS_KCAL: f64 = 250.;
    for a in 0..search.numbers.len() {
        for b in a + 1..search.numbers.len() {
            let separation = endpoint::distance(&ts.positions, a, b) * crate::ANGSTROM_PER_BOHR;
            if separation < MIN_SADDLE_SEPARATION_ANGSTROM {
                return Err(TsError::InvalidSaddle(format!(
                    "atoms {} and {} are {separation:.3} Å apart",
                    a + 1,
                    b + 1
                )));
            }
        }
    }
    let (reference_energy, limit, reference_name) = match reference {
        SaddleReference::BandMaximum(energy) => (energy, MAX_BAND_EXCESS_KCAL, "the path"),
        SaddleReference::HigherEndpoint(energy) => {
            (energy, MAX_ENDPOINT_EXCESS_KCAL, "the higher endpoint")
        }
    };
    let excess = (ts.energy - reference_energy) * KCAL_PER_HARTREE;
    if excess > limit {
        return Err(TsError::InvalidSaddle(format!(
            "energy is {excess:.1} kcal/mol above {reference_name}"
        )));
    }
    // The exact Hessian that certified the Newton displacement also supplies the
    // spectrum. Rotate it with the fitted geometry so the reported mode and IRC
    // launch share that frame. An exhausted Bofill model needs a fresh build.
    let fit = mapping::Fit::new(&reactant.positions, &ts.positions, masses);
    ts.positions = fit.apply(&ts.positions);
    emit(on_event, Event::Stage(Stage::Frequencies))?;
    let hessian = match hessian {
        Some(h) => fit.rotate_hessian(&h, ts.positions.len()),
        None => saddle::hessian(potential, &ts.positions)?,
    };
    let (frequencies_cm1, transition_mode) = modes::frequencies(&ts.positions, &hessian, masses)?;
    let imaginary = frequencies_cm1
        .iter()
        .filter(|&&f| f < -IMAGINARY_CM1)
        .count();
    let (agrees, verification) = verify(potential.potential, &ts.positions, imaginary)?;
    let (irc, irc_error) = if saddle_converged && imaginary == 1 && agrees {
        emit(on_event, Event::Stage(Stage::Irc))?;
        match irc::branches(
            potential,
            search,
            [&reactant, &product],
            &ts,
            &hessian,
            &transition_mode,
            on_event,
        ) {
            Ok(branches) => (Some(branches), None),
            Err(failure) if failure.cause == TsError::Cancelled => return Err(TsError::Cancelled),
            Err(failure) => (None, Some(failure)),
        }
    } else {
        (None, None)
    };
    let connects = irc.as_ref().is_some_and(|[plus, minus]| {
        matches!(
            (plus.reached, minus.reached),
            (Reached::Reactant, Reached::Product) | (Reached::Product, Reached::Reactant)
        )
    });
    Ok((
        TsReport {
            reactant,
            product,
            path: band.path.clone(),
            neb_converged: band.converged,
            climbing_image: band.climbing,
            ts,
            saddle_converged,
            saddle_reason,
            saddle_diagnostics,
            hessian,
            imaginary,
            frequencies_cm1,
            transition_mode,
            irc,
            irc_error,
            connects,
            evaluations: potential.evaluations,
            hessians: potential.hessians,
        },
        verification,
    ))
}
