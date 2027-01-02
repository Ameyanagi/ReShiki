//! Drive one open molecule through every optimization and final evaluation.
use super::*;
use reshiki_optimize::{
    ANGSTROM_PER_BOHR, Accuracy, EvalError, Level, Options, Potential, Status, optimize,
};
use reshiki_qcdata::vibrational::rotational_symmetry_number;
use reshiki_xtb_worker::protocol::{Compute, ErrorKind, HessianRequest, Open, Units};
#[cfg(target_arch = "wasm32")]
use reshiki_xtb_worker::{
    browser::{self, MAX_HESSIAN_ATOMS},
    protocol::ResponseError as Error,
};
#[cfg(not(target_arch = "wasm32"))]
use reshiki_xtb_worker::{
    client::{Cancel, Error, Limits, Session},
    protocol::{Hello, MAX_HESSIAN_ATOMS},
};
use std::ops::ControlFlow;
#[cfg(not(target_arch = "wasm32"))]
use std::{
    path::Path,
    time::{Duration, Instant},
};

/// Opens `open` on `session`. An odd core (GFN2 keeps Ce's 4f electron)
/// gives the valence electrons the other parity from the molecule's full
/// count, so the worker refuses `open.uhf`: the nearest valence spin, one
/// fewer unpaired or 1 for 0, then opens on a fresh worker. Over an even core
/// the first refusal stands, and the session is spent. The caller warns with
/// the returned core electrons and spin.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_valence(
    executable: &Path,
    limits: Limits,
    session: &mut Session,
    open: &mut Open,
    cancel: &Cancel,
) -> Result<protocol::Opened, Error> {
    with_valence_spin(open, |open, retry| {
        if retry {
            (*session, _) = Session::start(executable, limits, cancel)?;
        }
        session.open(open, cancel).map(|opened| ((), opened))
    })
    .map(|(_, opened)| opened)
}

fn with_valence_spin<S>(
    open: &mut Open,
    mut attempt: impl FnMut(&Open, bool) -> Result<(S, protocol::Opened), Error>,
) -> Result<(S, protocol::Opened), Error> {
    let error = match attempt(open, false) {
        Ok(opened) => return Ok(opened),
        Err(error) => error,
    };
    #[cfg(not(target_arch = "wasm32"))]
    let Error::Engine { kind, message } = &error else {
        return Err(error);
    };
    #[cfg(target_arch = "wasm32")]
    let Error { kind, message } = &error;
    if *kind != ErrorKind::Input || !message.contains("same parity as the valence electron count") {
        return Err(error);
    }
    let asked = open.uhf;
    open.uhf = asked.map(|uhf| uhf.checked_sub(1).unwrap_or(1));
    let (session, opened) = attempt(open, true)?;
    // Only an odd core changes the parity. Otherwise the requested spin was invalid.
    if opened.core_electrons.iter().sum::<u32>().is_multiple_of(2) {
        open.uhf = asked;
        return Err(error);
    }
    Ok((session, opened))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn run(
    executable: &Path,
    job: Job,
    cancel: &Cancel,
    on_event: impl FnMut(Event),
) -> Result<Report, Failure> {
    run_with_spin(executable, job, cancel, on_event).map(|(report, _)| report)
}

/// Measured per-atom Cartesian gradient and optimizer-projected max component (Hartree/Bohr)
/// for one accepted optimizer step.
#[derive(Debug, Clone)]
pub struct StepGradient {
    pub gradient: Vec<[f64; 3]>,
    pub max_projected_gradient: f64,
}

/// Measured per-step gradients and optimizer convergence metrics for each accepted step.
pub type StepGradients = Vec<StepGradient>;

/// [`run`], with per-atom Cartesian gradients (Hartree/Bohr) for accepted steps.
/// A final gradient replaces the last sample at the same geometry. The projected
/// maximum always comes from the optimizer and is NaN for a single point.
/// Over-budget optimizations omit both the path and its step gradients.
/// The final geometry and gradient are still available in the report.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_with_step_gradients(
    executable: &Path,
    job: Job,
    cancel: &Cancel,
    on_event: impl FnMut(Event),
) -> Result<(Report, StepGradients), Failure> {
    let result = execute(
        executable,
        Run {
            job,
            capture: Capture::WithGradients,
        },
        cancel,
        on_event,
    )?;
    Ok((result.report, result.gradients))
}

/// [`run`], with [`crate::method::valence_spin_warning`] for the spin the worker ran at.
///
/// ML Potential jobs run on a process-wide warm worker when it is free, so the
/// second and later jobs skip the worker start and the checkpoint load.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_with_spin(
    executable: &Path,
    job: Job,
    cancel: &Cancel,
    on_event: impl FnMut(Event),
) -> Result<(Report, Option<String>), Failure> {
    execute(executable, job.into(), cancel, on_event).map(Completed::with_spin)
}

/// Keep a scheme's optimized electronic minimum if its optional vibrational
/// analysis fails. Both evaluations use the same coordinates and worker.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_minimum(
    executable: &Path,
    job: Job,
    cancel: &Cancel,
) -> Result<(Report, Option<String>), Failure> {
    execute(
        executable,
        Run {
            job,
            capture: Capture::KeepMinimum,
        },
        cancel,
        |_| {},
    )
    .map(|completed| (completed.report, completed.frequency_error))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Capture {
    FinalOnly,
    Coordinates,
    #[cfg(not(target_arch = "wasm32"))]
    KeepMinimum,
    WithGradients,
}

pub(crate) struct Run {
    pub job: Job,
    pub capture: Capture,
}

impl From<Job> for Run {
    fn from(job: Job) -> Self {
        Self {
            job,
            capture: Capture::Coordinates,
        }
    }
}

pub(crate) struct Completed {
    report: Report,
    #[cfg(not(target_arch = "wasm32"))]
    frequency_error: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    spin_warning: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    gradients: StepGradients,
}

#[cfg(not(target_arch = "wasm32"))]
impl Completed {
    pub(crate) fn with_spin(self) -> (Report, Option<String>) {
        (self.report, self.spin_warning)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn execute(
    executable: &Path,
    run: Run,
    cancel: &Cancel,
    mut on_event: impl FnMut(Event),
) -> Result<Completed, Failure> {
    let run = if run.job.method == Method::Mlip {
        match crate::warm::try_hosted(executable, run, cancel, &mut on_event) {
            Ok(outcome) => return outcome,
            Err(run) => *run,
        }
    } else {
        run
    };
    let limits = if run.job.optimize {
        Limits::for_trajectory(run.job.threads, run.job.max_steps.unwrap_or(300))
    } else {
        Limits::default()
    };
    let (mut session, hello) =
        Session::start(executable, limits, cancel).map_err(worker_failure)?;
    let outcome = run_on(
        executable,
        limits,
        &mut session,
        &hello,
        run,
        cancel,
        &mut on_event,
    )?;
    // The result is complete; a worker that fails to exit cleanly is reaped.
    let _ = session.close(cancel);
    Ok(outcome)
}

/// The worker `Open` request for `job`.
pub(crate) fn job_open(job: &Job, heap_bytes: u64) -> Open {
    Open {
        numbers: job.numbers.clone(),
        positions: job.positions.clone(),
        units: Units::Angstrom,
        charge: job.charge,
        uhf: Some(job.uhf),
        method: job.method,
        conventions: job.conventions,
        solvent: job.effective_solvent(),
        scf: job.scf.clone(),
        gfnff: job.topology.clone().map(|positions| protocol::GfnFfOpen {
            reference_positions: Some(positions),
            fragment_charges: None,
        }),
        mlip: job.mlip.clone(),
        threads: job.threads,
        heap_bytes,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn open_molecule(
    executable: &Path,
    limits: Limits,
    session: &mut Session,
    job: &Job,
    cancel: &Cancel,
) -> Result<Option<String>, Failure> {
    let mut open = job_open(job, limits.heap_bytes);
    let opened =
        open_valence(executable, limits, session, &mut open, cancel).map_err(worker_failure)?;
    let spin_warning = crate::method::valence_spin_warning(
        job.method.xtb_method(),
        &open.numbers,
        &opened.core_electrons,
        opened.uhf,
    );

    Ok(spin_warning)
}

/// One open molecule and model for the entire dynamics trajectory, retaining
/// the same valence spin, solvent, GFN-FF topology and worker error handling
/// as an ordinary optimization.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn with_potential<T>(
    executable: &Path,
    job: &Job,
    cancel: &Cancel,
    sample: impl FnOnce(&mut dyn Potential) -> Result<T, EvalError>,
) -> Result<(T, Option<String>), Failure> {
    let limits = Limits::default();
    let (mut session, _) = Session::start(executable, limits, cancel).map_err(worker_failure)?;
    let warning = open_molecule(executable, limits, &mut session, job, cancel)?;
    let mut potential = Xtb {
        compute: &mut |request| session.compute(request, cancel),
        evaluations: &mut Vec::new(),
        last_gradient: None,
        failure: None,
    };
    let result = sample(&mut potential).map_err(|error| {
        potential.failure.unwrap_or_else(|| match error {
            EvalError::Cancelled => canceled(),
            EvalError::Failed(message) => Failure::Other(message),
            EvalError::Scf(message) => Failure::Scf(message),
        })
    })?;
    let _ = session.close(cancel);
    Ok((result, warning))
}

/// Runs a job on a started worker `session`, opening the job's molecule. The
/// session stays open for the caller to close or reuse.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn run_on(
    executable: &Path,
    limits: Limits,
    session: &mut Session,
    hello: &Hello,
    run: Run,
    cancel: &Cancel,
    on_event: &mut impl FnMut(Event),
) -> Result<Completed, Failure> {
    let engine = hello
        .engine_for(run.job.method)
        .ok_or_else(|| worker_failure(Error::Unavailable))?;
    let spin_warning = open_molecule(executable, limits, session, &run.job, cancel)?;
    drive(run, engine, spin_warning, cancel, on_event, |request| {
        session.compute(request, cancel)
    })
}

/// Execute inside one disposable Web Worker. The caller cancels by terminating
/// the worker, so this synchronous path needs no clock, subprocess or event loop.
#[cfg(target_arch = "wasm32")]
pub fn run_browser(job: Job) -> Result<Report, Failure> {
    validate_browser_job(&job)?;
    let engine = browser::hello()
        .engine
        .ok_or_else(|| Failure::Other("xTB engine unavailable".into()))?;
    let mut open = job_open(&job, browser::HEAP_BYTES as u64);
    let (mut session, _) =
        with_valence_spin(&mut open, |open, _| browser::Session::open(open.clone()))
            .map_err(worker_failure)?;
    drive(job.into(), engine, |request| session.compute(request)).map(|result| result.report)
}

/// Validate the optimizer inputs before opening a session. The worker owns
/// validation of molecule, SCF, solvent and final electronic requests.
#[cfg(any(target_arch = "wasm32", test))]
fn validate_browser_job(job: &Job) -> Result<(), Failure> {
    use reshiki_xtb_worker::browser;
    let count = job.numbers.len();
    let limit = if job.frequencies {
        browser::MAX_HESSIAN_ATOMS
    } else {
        browser::MAX_ATOMS
    };
    if count > limit {
        return Err(Failure::TooMany { count, limit });
    }
    if job.method == Method::Mlip || job.mlip.is_some() {
        return Err(Failure::Other(
            "ML Potential is unavailable in the browser".into(),
        ));
    }
    if job.threads != 1 {
        return Err(Failure::Other("Browser xTB requires one thread".into()));
    }
    if job
        .max_steps
        .is_some_and(|steps| !(1..reshiki_qcdata::MAX_FRAMES).contains(&steps))
    {
        return Err(Failure::Other(format!(
            "Browser optimization requires 1 to {} steps",
            reshiki_qcdata::MAX_FRAMES - 1
        )));
    }
    let mut fixed = std::collections::HashSet::new();
    if job
        .fixed
        .iter()
        .any(|&index| index >= count || !fixed.insert(index))
    {
        return Err(Failure::Other(
            "Fixed atoms must be distinct, zero-based indices in the molecule".into(),
        ));
    }
    if let Some(masses) = &job.masses
        && (masses.len() != count
            || masses.iter().any(|&m| !m.is_finite() || m <= 0.)
            || job.isotope_labels.len() != count
            || job
                .isotope_labels
                .iter()
                .zip(&job.numbers)
                .any(|(&label, &z)| label / 1000 != u32::from(z)))
    {
        return Err(Failure::Other(
            "Expected a positive mass and matching isotope label for each atom".into(),
        ));
    }
    Ok(())
}

fn drive(
    Run { job, capture }: Run,
    engine: Engine,
    #[cfg(not(target_arch = "wasm32"))] spin_warning: Option<String>,
    #[cfg(not(target_arch = "wasm32"))] cancel: &Cancel,
    #[cfg(not(target_arch = "wasm32"))] on_event: &mut impl FnMut(Event),
    mut compute: impl FnMut(&Compute) -> Result<Computed, Error>,
) -> Result<Completed, Failure> {
    let mut history = History::default();
    let mut evaluations = Vec::new();
    let mut last_gradient = None;
    let outcome = if job.optimize {
        let xyz = job.positions.as_flattened();
        let positions: Vec<_> = xyz.iter().map(|x| x / ANGSTROM_PER_BOHR).collect();
        let options = options(&job);
        let mut xtb = Xtb {
            compute: &mut compute,
            evaluations: &mut evaluations,
            last_gradient: (job.method == Method::Mlip
                && !job.frequencies
                && job
                    .mlip
                    .as_ref()
                    .is_some_and(|m| m.cell_ang.is_some() && m.electronic_properties.is_none()))
            .then_some(&mut last_gradient),
            failure: None,
        };
        #[cfg(not(target_arch = "wasm32"))]
        let mut batch = Batch::default();
        let outcome = optimize(&mut xtb, &job.numbers, &positions, &options, |step| {
            let positions = angstroms(step.positions);
            history.push(
                capture,
                step.index,
                &positions,
                step.gradient,
                step.max_gradient,
            );
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(event) = batch.push(step.index, step.energy, positions, Instant::now()) {
                on_event(event);
            }
            #[cfg(not(target_arch = "wasm32"))]
            if cancel.is_cancelled() {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(event) = batch.flush() {
            on_event(event);
        }
        match outcome.status {
            Status::Converged | Status::MaxSteps => {}
            Status::ScfFailure(message) => {
                return Err(xtb.failure.unwrap_or(Failure::Scf(message)));
            }
            Status::Failed(message) => return Err(xtb.failure.unwrap_or(Failure::Other(message))),
            Status::Cancelled => return Err(canceled()),
        }
        if history.path.len() != job.numbers.len() * 3 * outcome.energies.len() {
            history = History::default();
        }
        Some(outcome)
    } else {
        None
    };
    let final_xyz = outcome.as_ref().map(|outcome| outcome.positions.as_slice());
    let request = final_request(&job, final_xyz);
    let mut evaluate = |request: &Compute| {
        // Periodic MLIP optimization already computed this gradient. Reuse
        // the full answer only for the same geometry and requested properties.
        if let Some((previous, computed)) = last_gradient.take()
            && request.positions == previous.positions
            && request.units == previous.units
            && request.cell_ang == previous.cell_ang
            && request.gradient
            && !request.bond_orders
            && request.orbitals == OrbitalOutput::None
            && request.hessian.is_none()
        {
            // The final progress callback may have canceled the job. There
            // is no worker call left to check the cancellation token.
            #[cfg(not(target_arch = "wasm32"))]
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            return Ok(computed);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if request.hessian.is_some() {
            on_event(Event::Hessian);
        }
        let computed = compute(request)?;
        evaluations.push(Evaluation::from(&computed));
        Ok::<_, Error>(computed)
    };
    // A separate electronic result lets the scheme keep a minimum if the
    // optional Hessian fails. Use the same worker, coordinates and GFN-FF topology.
    #[cfg(not(target_arch = "wasm32"))]
    let (computed, frequency_error) = {
        let mut request = request;
        let minimum = if capture == Capture::KeepMinimum
            && let Some(hessian) = request.hessian.take()
        {
            let electronic = evaluate(&request).map_err(worker_failure)?;
            request.hessian = Some(hessian);
            Some(electronic)
        } else {
            None
        };
        final_properties(evaluate(&request), minimum).map_err(worker_failure)?
    };
    #[cfg(target_arch = "wasm32")]
    let computed = evaluate(&request).map_err(worker_failure)?;
    let energy = computed.energy;
    let positions = final_xyz.map_or_else(|| job.positions, angstroms);
    let converged = outcome
        .as_ref()
        .is_none_or(|out| out.status == Status::Converged);
    let steps = outcome.as_ref().map_or(0, |outcome| outcome.steps);
    let (optimizers, mut energies) = outcome
        .map(|outcome| (outcome.methods, outcome.energies))
        .unwrap_or_default();
    match energies.last_mut() {
        Some(last) => *last = energy,
        None => energies.push(energy),
    }
    if capture == Capture::WithGradients
        && let Some(grad) = &computed.gradient
    {
        if let Some(last) = history.gradients.last_mut() {
            last.gradient.clone_from(grad);
        } else if !job.optimize {
            history.gradients.push(StepGradient {
                gradient: grad.clone(),
                max_projected_gradient: f64::NAN,
            });
        }
    }
    let report = Report {
        engine,
        computed,
        energy,
        converged,
        positions,
        steps,
        optimizers,
        energies,
        path: history.path,
        evaluations,
    };
    Ok(Completed {
        report,
        #[cfg(not(target_arch = "wasm32"))]
        frequency_error,
        #[cfg(not(target_arch = "wasm32"))]
        spin_warning,
        #[cfg(not(target_arch = "wasm32"))]
        gradients: history.gradients,
    })
}

fn options(job: &Job) -> Options {
    let periodic = job.mlip.as_ref().is_some_and(|m| m.cell_ang.is_some());
    let mut options = Options {
        method: if job.numbers.len() > MAX_HESSIAN_ATOMS {
            Optimizer::Lbfgs
        } else {
            Optimizer::for_system(job.numbers.len(), periodic)
        },
        level: if job.tight || job.frequencies {
            Level::Tight
        } else {
            Level::Normal
        },
        fixed_atoms: job.fixed.clone(),
        periodic,
        tight_final: job.frequencies,
        ..Options::default()
    };
    #[cfg(not(target_arch = "wasm32"))]
    if job.method == Method::Mlip
        && let Some(model) = &job.mlip
        && let Some(cell) = model.cell_ang
    {
        crate::periodic::configure_crystal_ions(&mut options, cell);
        if model.model_id == "orb-v3-conservative-20-omat" {
            options.line_search = reshiki_optimize::LineSearch::NeighborSwitches;
        }
    }
    if let Some(max_steps) = job.max_steps {
        options.max_steps = max_steps;
    }
    options
}

#[cfg(not(target_arch = "wasm32"))]
fn final_properties(
    result: Result<Computed, Error>,
    minimum: Option<Computed>,
) -> Result<(Computed, Option<String>), Error> {
    // The electronic result was validated before the optional Hessian ran.
    // Report a failed frequency job even if its worker reached a resource limit.
    match (result, minimum) {
        (
            Err(
                error @ (Error::Engine { .. }
                | Error::Limit(_)
                | Error::Unsupported(_)
                | Error::Timeout
                | Error::Exited { .. }),
            ),
            Some(electronic),
        ) => Ok((electronic, Some(error.to_string()))),
        (result, _) => result.map(|value| (value, None)),
    }
}

fn final_request(job: &Job, positions: Option<&[f64]>) -> Compute {
    let capabilities = job.method.xtb_method().capabilities();
    let hybrid_electronic = job
        .mlip
        .as_ref()
        .and_then(|m| m.electronic_properties)
        .is_some();
    let properties = job.properties.clone().unwrap_or_else(|| Properties {
        gradient: positions.is_some(),
        bond_orders: capabilities.bond_orders || hybrid_electronic,
        orbitals: if capabilities.orbitals || hybrid_electronic {
            OrbitalOutput::Levels
        } else {
            OrbitalOutput::None
        },
    });
    Compute {
        positions: positions.map(|xyz| xyz.as_chunks::<3>().0.to_vec()),
        units: Units::Bohr,
        gradient: properties.gradient,
        hessian: job.frequencies.then(|| HessianRequest {
            masses_amu: job.masses.clone(),
            thermo: protocol::ThermoRequest {
                symmetry_number: job.thermo.symmetry_number.or_else(|| {
                    job.masses.as_ref().map(|masses| {
                        let final_angstrom = positions.map(angstroms);
                        let geometry = final_angstrom.as_deref().unwrap_or(&job.positions);
                        rotational_symmetry_number(&job.isotope_labels, geometry, masses)
                    })
                }),
                ..job.thermo.clone()
            },
        }),
        bond_orders: properties.bond_orders,
        orbitals: properties.orbitals,
        ..Compute::default()
    }
}

fn angstroms(positions: &[f64]) -> Vec<[f64; 3]> {
    let (atoms, _) = positions.as_chunks::<3>();
    let scale = |coordinate| coordinate * ANGSTROM_PER_BOHR;
    atoms.iter().map(|xyz| xyz.map(scale)).collect()
}

struct Xtb<'a> {
    compute: &'a mut dyn FnMut(&Compute) -> Result<Computed, Error>,
    evaluations: &'a mut Vec<Evaluation>,
    last_gradient: Option<&'a mut Option<(Compute, Computed)>>,
    // The optimizer's Failed status carries only a string.
    failure: Option<Failure>,
}

impl Potential for Xtb<'_> {
    fn evaluate(
        &mut self,
        positions: &[f64],
        gradient: &mut [f64],
        _accuracy: Accuracy,
    ) -> Result<f64, EvalError> {
        let request = Compute {
            positions: Some(positions.as_chunks::<3>().0.to_vec()),
            units: Units::Bohr,
            gradient: true,
            ..Compute::default()
        };
        let computed = (self.compute)(&request).map_err(|error| {
            let evaluation = eval_error(&error);
            self.failure = Some(worker_failure(error));
            evaluation
        })?;
        self.failure = None;
        self.evaluations.push(Evaluation::from(&computed));
        let rows = computed
            .gradient
            .as_ref()
            .ok_or_else(|| EvalError::Failed("the xTB worker returned no gradient".into()))?;
        gradient.copy_from_slice(rows.as_flattened());
        let energy = computed.energy;
        if let Some(cache) = &mut self.last_gradient {
            **cache = Some((request, computed));
        }
        Ok(energy)
    }

    fn hessian(&mut self, positions: &[f64], out: &mut [f64]) -> Option<Result<(), EvalError>> {
        if positions.len() / 3 > MAX_HESSIAN_ATOMS {
            return None;
        }
        let request = Compute {
            positions: Some(positions.as_chunks::<3>().0.to_vec()),
            units: Units::Bohr,
            hessian: Some(HessianRequest::default()),
            ..Compute::default()
        };
        Some(
            (self.compute)(&request)
                .map(|computed| out.copy_from_slice(&computed.hessian))
                .map_err(|error| eval_error(&error)),
        )
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn eval_error(error: &Error) -> EvalError {
    match error {
        Error::Cancelled => EvalError::Cancelled,
        Error::Engine {
            kind: ErrorKind::Scf,
            message,
        } => EvalError::Scf(message.clone()),
        error => EvalError::Failed(error.to_string()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn with_worker_error(error: Error, reason: Failure) -> Failure {
    Failure::Worker {
        error: error.into(),
        reason: Box::new(reason),
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn worker_failure(error: Error) -> Failure {
    let reason = worker_failure_reason(&error);
    with_worker_error(error, reason)
}

#[cfg(not(target_arch = "wasm32"))]
fn worker_failure_reason(error: &Error) -> Failure {
    let summary = match error {
        Error::Engine {
            kind: ErrorKind::Scf,
            message,
        } => return Failure::Scf(message.clone()),
        Error::Engine {
            kind: ErrorKind::UnsupportedElement,
            message,
        } => {
            return unsupported_element(message);
        }
        Error::Engine {
            kind: ErrorKind::Limit,
            message,
        }
        | Error::Limit(message) => return Failure::Other(message.clone()),
        Error::Exited { status, .. } => format!("xTB worker exited with {status}"),
        Error::Protocol(_) => "xTB worker protocol error".into(),
        Error::Timeout => "xTB worker reached its request deadline".into(),
        Error::Spawn(_) => "could not start the xTB worker".into(),
        Error::Cancelled => return canceled(),
        error => return Failure::Other(error.to_string()),
    };
    Failure::crashed(summary)
}

fn unsupported_element(message: &str) -> Failure {
    message
        .trim_end()
        .rsplit_once("Z=")
        .and_then(|(_, number)| number.parse::<u8>().ok())
        .map_or_else(
            || Failure::Other(message.to_owned()),
            |z| Failure::Element {
                z,
                // g-xTB in solvent also runs GFN2-xTB.
                by: Method::ALL
                    .into_iter()
                    .map(Method::xtb_method)
                    .find(|method| message.starts_with(method.label())),
            },
        )
}

#[cfg(target_arch = "wasm32")]
fn eval_error(error: &Error) -> EvalError {
    match error.kind {
        ErrorKind::Scf => EvalError::Scf(error.message.clone()),
        _ => EvalError::Failed(error.message.clone()),
    }
}

#[cfg(target_arch = "wasm32")]
fn worker_failure(error: Error) -> Failure {
    match error.kind {
        ErrorKind::Scf => Failure::Scf(error.message),
        ErrorKind::UnsupportedElement => unsupported_element(&error.message),
        _ => Failure::Other(error.message),
    }
}

pub(crate) fn canceled() -> Failure {
    Failure::Other("Calculation canceled".into())
}

#[derive(Default)]
struct History {
    path: Vec<f64>,
    gradients: StepGradients,
}

impl History {
    fn push(
        &mut self,
        capture: Capture,
        index: usize,
        positions: &[[f64; 3]],
        gradient: &[f64],
        max_gradient: f64,
    ) {
        if capture == Capture::FinalOnly {
            return;
        }
        // A partial path cannot be paired with the full energy trace. Release
        // both buffers as soon as the next accepted frame no longer fits.
        if (index + 1) * positions.len() > reshiki_qcdata::MAX_TRAJECTORY_ATOMS {
            *self = Self::default();
            return;
        }
        // The Tight recheck replaces an existing step at the same index.
        self.path.truncate(index * positions.len() * 3);
        self.path.extend_from_slice(positions.as_flattened());
        if capture == Capture::WithGradients {
            self.gradients.truncate(index);
            self.gradients.push(StepGradient {
                gradient: gradient.as_chunks::<3>().0.to_vec(),
                max_projected_gradient: max_gradient,
            });
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Batch {
    first: usize,
    energies: Vec<f64>,
    positions: Vec<[f64; 3]>,
    sent_at: Option<Instant>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Batch {
    fn push(
        &mut self,
        index: usize,
        energy: f64,
        positions: Vec<[f64; 3]>,
        now: Instant,
    ) -> Option<Event> {
        if self.energies.is_empty() {
            self.first = index;
        }
        self.energies.truncate(index - self.first);
        self.energies.push(energy);
        self.positions = positions;
        let elapsed = self.sent_at.map(|sent| now.duration_since(sent));
        if elapsed.is_some_and(|elapsed| elapsed < Duration::from_millis(100)) {
            return None;
        }
        self.sent_at = Some(now);
        self.flush()
    }

    fn flush(&mut self) -> Option<Event> {
        (!self.energies.is_empty()).then(|| Event::Steps {
            first: self.first,
            energies: std::mem::take(&mut self.energies),
            positions: std::mem::take(&mut self.positions),
        })
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn job() -> Job {
        Job {
            optimize: true,
            frequencies: false,
            masses: None,
            isotope_labels: Vec::new(),
            numbers: vec![8, 1, 1],
            positions: vec![[0.; 3]; 3],
            charge: 0,
            uhf: 0,
            method: Method::Gfn2,
            conventions: Conventions::Axtb,
            scf: ScfSettings::default(),
            solvent: None,
            threads: 1,
            fixed: vec![0],
            tight: false,
            topology: None,
            max_steps: None,
            properties: None,
            thermo: Default::default(),
            mlip: None,
        }
    }

    fn periodic_job() -> Job {
        let mut job = job();
        job.method = Method::Mlip;
        job.positions = vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let cell = [[6., 0., 0.], [1., 7., 0.], [0., 0., 8.]];
        job.mlip = Some(protocol::MlipOpen {
            weights_path: "model.safetensors".into(),
            model_id: "orb-v3-conservative-20-omat".into(),
            model_name: "Orb".into(),
            weights_sha256: None,
            device: protocol::MlipDevice::Auto,
            low_memory: false,
            electronic_properties: None,
            cell_ang: Some(cell),
        });
        job.tight = true;
        job.max_steps = Some(17);
        job
    }

    #[test]
    fn final_step_callback_can_cancel_a_cached_periodic_job() {
        let cancel = Cancel::default();
        let mut calls = 0;
        let outcome = drive(
            periodic_job().into(),
            example_engine(),
            None,
            &cancel,
            &mut |event| {
                if let Event::Steps { first: 1, .. } = event {
                    cancel.cancel();
                }
            },
            |_| {
                calls += 1;
                let mut result = example_computed(-5. - calls as f64, 3.);
                let mut gradient = vec![[0.; 3]; 3];
                if calls == 1 {
                    gradient[1][0] = 0.01;
                }
                result.gradient = Some(gradient);
                Ok(result)
            },
        );
        assert_eq!(outcome.err().unwrap().to_string(), canceled().to_string());
        assert_eq!(calls, 2);
    }

    #[test]
    fn periodic_worker_uses_the_lattice_and_reuses_only_matching_gradients() {
        let mut job = periodic_job();
        let cell = job.mlip.as_ref().unwrap().cell_ang.unwrap();
        let opts = options(&job);
        assert_eq!(opts.method, Optimizer::Lbfgs);
        assert_eq!(opts.fixed_atoms, [0]);
        assert_eq!(opts.level, Level::Tight);
        assert_eq!(opts.max_steps, 17);
        assert_eq!(
            opts.line_search,
            reshiki_optimize::LineSearch::NeighborSwitches
        );
        assert_eq!(
            opts.preconditioner_cell_bohr,
            Some(cell.map(|row| row.map(|v| v / ANGSTROM_PER_BOHR)))
        );
        let check = |job: Job, expected_calls| {
            let mut calls = 0;
            let report = drive(
                job.into(),
                example_engine(),
                None,
                &Cancel::default(),
                &mut |_| {},
                |request| {
                    calls += 1;
                    let mut result = example_computed(-5., 3.);
                    result.gradient = request.gradient.then(|| vec![[0.; 3]; 3]);
                    Ok(result)
                },
            )
            .unwrap()
            .report;
            assert!(report.converged);
            assert_eq!(report.steps, 0);
            assert_eq!(calls, expected_calls);
            assert_eq!(report.evaluations.len(), expected_calls);
        };
        check(job.clone(), 1);
        job.properties = Some(Properties {
            gradient: true,
            bond_orders: true,
            orbitals: OrbitalOutput::None,
        });
        check(job.clone(), 2);
        job.properties = None;
        job.mlip.as_mut().unwrap().cell_ang = None;
        assert_eq!(
            options(&job).line_search,
            reshiki_optimize::LineSearch::Armijo
        );
        assert!(options(&job).preconditioner_cell_bohr.is_none());
        check(job, 2);
    }

    #[test]
    fn browser_rejects_invalid_optimization_and_symmetry_inputs() {
        let mut request = d2o_job();
        assert!(validate_browser_job(&request).is_ok());
        request.fixed = vec![0, 0];
        assert!(validate_browser_job(&request).is_err());
        request.fixed = vec![3];
        assert!(validate_browser_job(&request).is_err());
        request.fixed.clear();
        request.max_steps = Some(reshiki_qcdata::MAX_FRAMES);
        assert!(validate_browser_job(&request).is_err());
        request.max_steps = Some(0);
        assert!(validate_browser_job(&request).is_err());
        request.max_steps = None;
        request.isotope_labels.pop();
        assert!(validate_browser_job(&request).is_err());
    }

    fn d2o_job() -> Job {
        Job {
            frequencies: true,
            masses: Some(vec![15.999, 2.014101778, 2.014101778]),
            isotope_labels: vec![8000, 1002, 1002],
            positions: vec![[0., 0., 0.], [0.7586, 0., 0.5043], [-0.7586, 0., 0.5043]],
            ..job()
        }
    }

    #[test]
    fn d2o_hessian_uses_the_symmetry_of_its_geometry() {
        let mut job = d2o_job();
        let final_bohr: Vec<_> = job
            .positions
            .iter()
            .map(|xyz| xyz.map(|coordinate| coordinate / ANGSTROM_PER_BOHR))
            .collect();
        job.positions[1][0] = 0.8586;

        let start = final_request(&job, None);
        assert!(start.positions.is_none());
        let start_hessian = start.hessian.expect("frequency request");
        assert_eq!(start_hessian.masses_amu, job.masses);
        assert_eq!(start_hessian.thermo.symmetry_number, Some(1));

        let optimized = final_request(&job, Some(final_bohr.as_flattened()));
        assert_eq!(optimized.positions.as_deref(), Some(final_bohr.as_slice()));
        assert_eq!(optimized.units, Units::Bohr);
        let optimized_hessian = optimized.hessian.expect("frequency request");
        assert_eq!(optimized_hessian.masses_amu, job.masses);
        assert_eq!(optimized_hessian.thermo.symmetry_number, Some(2));
    }

    #[test]
    fn final_frequency_request_keeps_electronic_properties() {
        let positions = [0., 1., 2., 3., 4., 5.];
        let mut job = job();
        job.frequencies = true;
        for method in [Method::Gfn2, Method::Gxtb, Method::Gfnff] {
            job.method = method;
            let request = final_request(&job, Some(&positions));
            assert_eq!(request.positions, Some(vec![[0., 1., 2.], [3., 4., 5.]]));
            assert_eq!(request.units, Units::Bohr);
            assert!(request.gradient);
            assert!(request.hessian.is_some());
            let electronic = method != Method::Gfnff;
            assert_eq!(request.bond_orders, electronic);
            assert_eq!(
                request.orbitals,
                if electronic {
                    OrbitalOutput::Levels
                } else {
                    OrbitalOutput::None
                }
            );
        }
        job.optimize = false;
        let request = final_request(&job, None);
        assert!(request.positions.is_none());
        assert!(!request.gradient);
        let hessian = request.hessian.expect("frequency request");
        assert!(hessian.masses_amu.is_none());
        assert!(hessian.thermo.symmetry_number.is_none());

        job.frequencies = false;
        let request = final_request(&job, None);
        assert!(request.positions.is_none());
        assert!(!request.gradient);
        assert!(request.hessian.is_none());
    }

    #[test]
    fn history_releases_coordinates_and_gradients_at_the_first_excess_step() {
        let mut history = History::default();
        let xyz = vec![[1.; 3]; reshiki_qcdata::MAX_FRAME_ATOMS];
        let frames = reshiki_qcdata::MAX_TRAJECTORY_ATOMS / xyz.len();
        for index in 0..frames {
            history.push(Capture::WithGradients, index, &xyz, xyz.as_flattened(), 1.);
        }
        history.push(
            Capture::WithGradients,
            frames - 1,
            &xyz,
            xyz.as_flattened(),
            2.,
        );
        assert_eq!(history.path.len(), frames * xyz.len() * 3);
        assert_eq!(history.gradients.len(), frames);
        assert_eq!(history.gradients.last().unwrap().max_projected_gradient, 2.);
        for index in frames..=frames + 1 {
            history.push(Capture::WithGradients, index, &xyz, xyz.as_flattened(), 1.);
            assert_eq!(history.path.capacity(), 0);
            assert_eq!(history.gradients.capacity(), 0);
        }
    }

    #[test]
    fn conformer_ranking_skips_history_from_the_first_step() {
        let mut history = History::default();
        history.push(Capture::FinalOnly, 0, &[[1.; 3]], &[2.; 3], 2.);
        assert_eq!(history.path.capacity(), 0);
        assert_eq!(history.gradients.capacity(), 0);
    }

    #[test]
    fn large_jobs_use_limited_memory_optimization() {
        let mut job = job();
        assert_eq!(options(&job).method, Optimizer::Internal);
        job.numbers.resize(protocol::MAX_HESSIAN_ATOMS + 1, 2);
        assert_eq!(options(&job).method, Optimizer::Lbfgs);
        assert_eq!(
            Optimizer::for_system(job.numbers.len(), true),
            Optimizer::Lbfgs
        );
    }

    #[test]
    fn scheme_keeps_the_minimum_only_on_a_frequency_calculation_failure() {
        let run = |response| final_properties(response, Some(example_computed(-5., 3.)));
        for error in [
            Error::Engine {
                kind: ErrorKind::Scf,
                message: "Hessian failed".into(),
            },
            Error::Limit("Memory limit".into()),
            Error::Timeout,
        ] {
            let message = error.to_string();
            let (minimum, warning) = run(Err(error)).unwrap();
            assert_eq!(minimum.energy, -5.);
            assert_eq!(warning, Some(message));
        }
        let (full, warning) = run(Ok(example_computed(-5.1, 3.))).unwrap();
        assert_eq!(full.energy, -5.1);
        assert!(warning.is_none());
        assert!(matches!(run(Err(Error::Cancelled)), Err(Error::Cancelled)));
        assert!(matches!(
            run(Err(Error::Protocol("bad response".into()))),
            Err(Error::Protocol(_))
        ));
        assert!(final_properties(Err(Error::Timeout), None).is_err());
    }

    #[test]
    fn frequencies_require_tight_optimization_and_final_recheck() {
        let mut job = job();
        let normal = options(&job);
        assert_eq!(normal.level, Level::Normal);
        assert!(!normal.tight_final);
        assert_eq!(normal.fixed_atoms, job.fixed);

        job.frequencies = true;
        let frequencies = options(&job);
        assert_eq!(frequencies.level, Level::Tight);
        assert!(frequencies.tight_final);
        assert_eq!(frequencies.fixed_atoms, job.fixed);

        job.frequencies = false;
        job.tight = true;
        let tight = options(&job);
        assert_eq!(tight.level, Level::Tight);
        assert!(!tight.tight_final);
    }

    #[test]
    fn job_can_override_the_step_limit_properties_and_thermochemistry() {
        let mut job = d2o_job();
        job.max_steps = Some(12);
        assert_eq!(options(&job).max_steps, 12);

        job.optimize = false;
        job.thermo.temperature_k = Some(310.0);
        job.thermo.pressure_pa = Some(101_000.0);
        job.properties = Some(Properties {
            gradient: true,
            bond_orders: false,
            orbitals: OrbitalOutput::None,
        });
        let request = final_request(&job, None);
        assert!(request.gradient);
        assert!(!request.bond_orders);
        assert_eq!(request.orbitals, OrbitalOutput::None);
        let hessian = request.hessian.unwrap();
        assert_eq!(hessian.masses_amu, job.masses);
        assert_eq!(hessian.thermo.temperature_k, Some(310.0));
        assert_eq!(hessian.thermo.pressure_pa, Some(101_000.0));
        assert_eq!(hessian.thermo.symmetry_number, Some(2));

        job.thermo.symmetry_number = Some(1);
        let hessian = final_request(&job, None).hessian.unwrap();
        assert_eq!(hessian.thermo.symmetry_number, Some(1));
    }

    #[test]
    fn worker_failures_keep_spawn_and_protocol_diagnostics() {
        let cases = [
            (
                Error::Spawn(std::io::Error::from(std::io::ErrorKind::NotFound)),
                "could not start the xTB worker",
            ),
            (
                Error::Protocol("reply ID did not match".into()),
                "xTB worker protocol error",
            ),
        ];
        for (error, summary) in cases {
            let diagnostic = error.to_string();
            let failure = worker_failure(error);
            assert_eq!(failure.to_string(), summary);
            assert!(matches!(
                failure,
                Failure::Worker { error, .. } if error.to_string() == diagnostic
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn unexpected_worker_exit_keeps_stderr() {
        use std::{os::unix::process::ExitStatusExt, process::ExitStatus};

        let status = ExitStatus::from_raw(1 << 8);
        let failure = worker_failure(Error::Exited {
            status,
            stderr: "worker stderr".into(),
        });
        assert_eq!(
            failure.to_string(),
            format!("xTB worker exited with {status}")
        );
        assert!(matches!(
            failure,
            Failure::Worker { error, .. }
                if error.to_string() == format!("xTB worker exited with {status}: worker stderr")
        ));
    }

    #[test]
    fn hessian_limit_keeps_the_client_error_and_card_reason() {
        let message = format!(
            "expected at most {} Hessian atoms",
            protocol::MAX_HESSIAN_ATOMS
        );
        let failure = worker_failure(Error::Limit(message.clone()));
        assert_eq!(failure.to_string(), message);
        assert!(matches!(failure, Failure::Worker { error, .. }
            if matches!(error.as_ref(), Error::Limit(detail) if detail == &message)
                && error.to_string() == format!("xTB resource limit: {message}")));
    }

    #[test]
    fn batches_accepted_steps_and_flushes_the_remainder() {
        let mut batch = Batch::default();
        let now = Instant::now();
        let mut push = |index, energy, ms| {
            let time = now + Duration::from_millis(ms);
            batch.push(index, energy, vec![[energy, 0., 0.]], time)
        };
        assert!(matches!(
            push(0, -1., 0),
            Some(Event::Steps { first: 0, .. })
        ));
        assert!(push(1, -2., 99).is_none());
        assert!(push(1, -2.1, 99).is_none());
        assert!(
            matches!(push(2, -3., 100), Some(Event::Steps { first: 1, energies, positions })
            if energies == [-2.1, -3.] && positions == [[-3., 0., 0.]])
        );
        assert!(push(3, -4., 100).is_none());
        assert!(
            matches!(batch.flush(), Some(Event::Steps { first: 3, energies, .. })
            if energies == [-4.])
        );
        assert!(batch.flush().is_none());
    }
}
