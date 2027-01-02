//! Native periodic drivers for direct and worker-backed potentials:
//! variable-cell "Cell + ions" relaxation from the analytical MLIP stress, and
//! NVT Langevin (BAOAB) molecular dynamics for molecules and crystals.

use crate::Failure;
use crate::run::{Job, canceled, job_open, open_valence, worker_failure};
use reshiki_qcdata::{ANGSTROM_PER_BOHR, HARTREE_TO_EV};
use reshiki_xtb_worker::{
    client::{Cancel, Error, Limits, Session},
    protocol::{Compute, Engine, Method, Units},
};
use std::num::NonZeroUsize;
use std::path::Path;

mod fixed;
mod search_worker;
pub(crate) use search_worker::{InputResponse, Relaxed, SearchWorker};
pub use search_worker::{OrbBatch, orb_batch_energies};
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
mod mace;
#[cfg(all(target_os = "macos", target_arch = "aarch64", feature = "mace-metal"))]
pub use mace::prepare_mace_metal;
mod pet;
#[cfg(feature = "pet-native")]
pub(crate) use pet::PetBatch;
pub use pet::{PET_WEIGHTS_SHA256, PetConfig, PetOptimizer};
mod polymer;
pub use fixed::FixedModel;

/// SHA-256 of the original MACE-MP-0b3 Medium checkpoint.
pub const MACE_WEIGHTS_SHA256: &str =
    "2f2be696351ac9e94fbe01cdfb6f017679acdbd2db7645209ef55fec9826b012";

type Mat3 = [[f64; 3]; 3];

/// eV/Å³ → GPa.
const GPA_PER_EV_PER_ANG3: f64 = 160.217_663_4;
/// 1 eV/(Å·amu) in Å/fs² (equivalently 1 eV/amu in Å²/fs²).
const ACCEL_PER_EV_ANG_AMU: f64 = 9.648_533_212e-3;
const BOLTZMANN_EV_PER_K: f64 = 8.617_333_262e-5;

#[derive(Debug, Clone, Copy)]
pub struct CellOptOptions {
    /// Relax only the in-plane strain (`xx`, `yy`, `xy`) so the vacuum axis is kept.
    pub is_slab: bool,
    pub fmax_ev_per_ang: f64,
    pub smax_gpa: f64,
    pub max_steps: usize,
}

impl Default for CellOptOptions {
    fn default() -> Self {
        Self {
            is_slab: false,
            fmax_ev_per_ang: 0.05,
            smax_gpa: 0.1,
            max_steps: 300,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CellOptFrame {
    pub step: usize,
    pub energy_ev: f64,
    pub delta_e_ev: f64,
    /// Largest force norm on a free atom.
    pub fmax_ev_per_ang: f64,
    /// Largest projected gradient component for fixed-cell atomic optimization.
    pub max_gradient_ev_per_ang: Option<f64>,
    /// `-tr(σ)/3`, positive under compression.
    pub pressure_gpa: f64,
    /// Largest `|σ_αβ|` over the relaxed strain components.
    pub stress_max_gpa: f64,
    pub positions_ang: Vec<[f64; 3]>,
    pub cell_ang: Mat3,
    pub forces_ev_per_ang: Vec<[f64; 3]>,
}

#[derive(Debug)]
pub struct CellOptReport {
    pub engine: Engine,
    pub uhf: u32,
    pub backend_label: String,
    pub converged: bool,
    /// Includes the initial geometry and any rejected trials.
    pub evaluations: usize,
    /// Accepted steps before the first fixed-cell Cartesian L-BFGS trial.
    pub lbfgs_start: Option<usize>,
    /// PET interaction graph on the final geometry, including periodic edges.
    pub pet_component_sizes: Option<Vec<usize>>,
    pub frames: Vec<CellOptFrame>,
}

/// Bath targets at integer integration steps. A single point is a constant bath.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct MdTemperature(Vec<(usize, f64)>);

impl MdTemperature {
    pub fn constant(kelvin: f64) -> Self {
        Self(vec![(0, kelvin)])
    }

    pub fn scheduled_steps(&self) -> Option<usize> {
        self.0.last().map(|p| p.0).filter(|&step| step != 0)
    }

    pub fn target_k(&self, step: usize) -> f64 {
        let right = self.0.partition_point(|&(s, _)| s <= step);
        let (start, from) = self.0[right - 1];
        let Some(&(end, to)) = self.0.get(right) else {
            return from;
        };
        from + (to - from) * ((step - start) as f64 / (end - start) as f64)
    }
}

impl std::str::FromStr for MdTemperature {
    type Err = &'static str;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let mut points = Vec::new();
        for pair in input.split(',') {
            let (step, kelvin) = pair
                .trim()
                .split_once(':')
                .ok_or("Use step:K pairs, e.g. 0:300,500:500,1000:300.")?;
            let step = step
                .trim()
                .parse::<usize>()
                .map_err(|_| "Use whole step numbers.")?;
            if points.last().map_or(step != 0, |&(last, _)| step <= last) {
                return Err("Start at step 0 and use strictly increasing steps.");
            }
            let kelvin = kelvin
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|t| t.is_finite() && *t >= 0.)
                .ok_or("Use finite temperatures of at least 0 K.")?;
            points.push((step, kelvin));
        }
        if points.len() < 2 {
            return Err("Enter at least two step:K pairs.");
        }
        Ok(Self(points))
    }
}

#[derive(Debug, Clone)]
pub struct MdOptions {
    pub temperature: MdTemperature,
    pub timestep_fs: f64,
    /// Langevin friction γ; 0 gives plain velocity-Verlet NVE.
    pub friction_per_fs: f64,
    pub steps: usize,
    pub seed: u64,
}

#[derive(Debug, Clone)]
pub struct MdFrame {
    pub step: usize,
    pub time_fs: f64,
    pub potential_ev: f64,
    pub kinetic_ev: f64,
    pub temperature_k: f64,
    pub fmax_ev_per_ang: f64,
    /// Periodic systems only: virial plus kinetic pressure.
    pub pressure_gpa: Option<f64>,
    pub positions_ang: Vec<[f64; 3]>,
    pub forces_ev_per_ang: Vec<[f64; 3]>,
}

#[derive(Debug)]
pub struct MdReport {
    pub engine: Engine,
    pub uhf: u32,
    /// Accuracy passed to the SCF solver, if explicitly set by the caller or MD driver.
    pub scf_accuracy: Option<f64>,
    pub backend_label: String,
    pub frames: Vec<MdFrame>,
}

/// One evaluation in eV and Å.
pub struct Point {
    pub energy_ev: f64,
    pub forces_ev_per_ang: Vec<[f64; 3]>,
    pub stress_gpa: Option<Mat3>,
}

/// Relax atoms and lattice of the periodic ML Potential `job` (its `mlip.cell_ang`).
pub fn run_cell_opt(
    executable: &Path,
    job: Job,
    opts: CellOptOptions,
    cancel: &Cancel,
    mut on_frame: impl FnMut(&CellOptFrame),
) -> Result<CellOptReport, Failure> {
    let cell = job.mlip.as_ref().and_then(|m| m.cell_ang).ok_or_else(|| {
        Failure::Other("Cell + ions relaxation needs a periodic ML Potential cell".into())
    })?;
    check_fixed(&job)?;
    let (mut session, engine, mut backend_label, uhf) =
        start(executable, &job, opts.max_steps, cancel)?;
    let mut evaluations = 0;
    let (converged, frames) = cell_opt(
        job.positions.clone(),
        cell,
        &job.fixed,
        &opts,
        cancel,
        &mut on_frame,
        |positions, cell| {
            evaluations += 1;
            evaluate(
                &mut session,
                &mut backend_label,
                positions,
                Some(cell),
                false,
                cancel,
            )
        },
    )?;
    let _ = session.close(cancel);
    Ok(CellOptReport {
        engine,
        uhf,
        backend_label,
        evaluations,
        lbfgs_start: None,
        pet_component_sizes: None,
        converged,
        frames,
    })
}

/// Fixed-cell MD has its own evaluator. The existing worker handles Orb and xTB.
pub struct MdJob {
    pub job: Job,
    pub fixed_cell: Option<(FixedModel, Mat3)>,
}

impl From<Job> for MdJob {
    fn from(job: Job) -> Self {
        Self {
            job,
            fixed_cell: None,
        }
    }
}

/// Langevin NVT dynamics of `job`, periodic when `job.mlip.cell_ang` is set.
pub fn run_nvt_md(
    executable: &Path,
    job: Job,
    opts: MdOptions,
    cancel: &Cancel,
    mut on_frame: impl FnMut(&MdFrame),
) -> Result<MdReport, Failure> {
    run_nvt_md_sampled(executable, job, opts, 1, cancel, |step| {
        on_frame(step.saved.expect("every step is saved at interval one"));
    })
}

/// Borrowed live state. Only retained steps allocate a trajectory frame.
pub struct MdStep<'a> {
    pub step: usize,
    pub positions_ang: &'a [[f64; 3]],
    pub temperature_k: f64,
    pub saved: Option<&'a MdFrame>,
}

/// Run the same dynamics as [`run_nvt_md`] and retain step zero, each multiple
/// of `save_every`, and the final step. The save interval must be at least one.
/// `on_step` receives every step starting at zero, including the unsaved
/// coordinates for live display between widely spaced snapshots.
pub fn run_nvt_md_sampled(
    executable: &Path,
    job: impl Into<MdJob>,
    opts: MdOptions,
    save_every: usize,
    cancel: &Cancel,
    on_step: impl FnMut(MdStep<'_>),
) -> Result<MdReport, Failure> {
    run_md(
        executable,
        job.into(),
        opts,
        save_every,
        false,
        cancel,
        on_step,
    )
}

/// Deliver the same saved frames as [`run_nvt_md_sampled`] to a file writer,
/// keeping only the initial and final frames in memory after the run.
pub fn run_nvt_md_streaming(
    executable: &Path,
    job: impl Into<MdJob>,
    opts: MdOptions,
    save_every: usize,
    cancel: &Cancel,
    on_step: impl FnMut(MdStep<'_>),
) -> Result<MdReport, Failure> {
    run_md(
        executable,
        job.into(),
        opts,
        save_every,
        true,
        cancel,
        on_step,
    )
}

fn run_md(
    executable: &Path,
    MdJob {
        mut job,
        fixed_cell,
    }: MdJob,
    opts: MdOptions,
    save_every: usize,
    stream: bool,
    cancel: &Cancel,
    mut on_step: impl FnMut(MdStep<'_>),
) -> Result<MdReport, Failure> {
    let save_every = NonZeroUsize::new(save_every).ok_or_else(|| {
        Failure::Other("the molecular dynamics save interval must be at least one step".into())
    })?;
    check_fixed(&job)?;
    let masses = masses(&job)?;
    if let Some((model, cell)) = fixed_cell {
        let mut evaluator = model.open(&job, cell, cancel)?;
        let frames = nvt_md(
            &masses,
            job.positions,
            Some(cell),
            &job.fixed,
            &opts,
            save_every,
            stream,
            cancel,
            &mut on_step,
            |positions| evaluator.evaluate(positions, cancel),
        )?;
        return Ok(MdReport {
            engine: model.engine(),
            uhf: job.uhf,
            scf_accuracy: None,
            backend_label: model.backend().into(),
            frames,
        });
    }
    // Small residual force errors can accumulate into systematic energy drift.
    // Set this before opening the calculator so integral screening matches the SCF.
    if job.method == Method::Gfn2 {
        job.scf.accuracy.get_or_insert(0.01);
    }
    let cell = job.mlip.as_ref().and_then(|m| m.cell_ang);
    let (mut session, engine, mut backend_label, uhf) =
        start(executable, &job, opts.steps, cancel)?;
    let md_step = job.method == Method::Gfn2 && uhf == 0;
    let frames = nvt_md(
        &masses,
        job.positions,
        cell,
        &job.fixed,
        &opts,
        save_every,
        stream,
        cancel,
        &mut on_step,
        |positions| {
            evaluate(
                &mut session,
                &mut backend_label,
                positions,
                None,
                md_step,
                cancel,
            )
        },
    )?;
    let _ = session.close(cancel);
    Ok(MdReport {
        engine,
        uhf,
        scf_accuracy: job.scf.accuracy,
        backend_label,
        frames,
    })
}

fn start(
    executable: &Path,
    job: &Job,
    steps: usize,
    cancel: &Cancel,
) -> Result<(Session, Engine, String, u32), Failure> {
    let limits = Limits::for_trajectory(job.threads, steps);
    let (mut session, hello) =
        Session::start(executable, limits, cancel).map_err(worker_failure)?;
    let engine = hello
        .engine_for(job.method)
        .ok_or_else(|| worker_failure(Error::Unavailable))?;
    let mut open = job_open(job, limits.heap_bytes);
    let opened = open_valence(executable, limits, &mut session, &mut open, cancel)
        .map_err(worker_failure)?;
    Ok((session, engine, opened.numerics, opened.uhf))
}

fn evaluate(
    session: &mut Session,
    backend_label: &mut String,
    positions: &[[f64; 3]],
    cell_ang: Option<Mat3>,
    md_step: bool,
    cancel: &Cancel,
) -> Result<Point, Failure> {
    let request = Compute {
        positions: Some(positions.to_vec()),
        units: Units::Angstrom,
        gradient: true,
        cell_ang,
        md_step,
        ..Compute::default()
    };
    let computed = session.compute(&request, cancel).map_err(worker_failure)?;
    computed.backend_label().clone_into(backend_label);
    let gradient = computed
        .gradient
        .ok_or_else(|| Failure::Other("the worker returned no gradient".into()))?;
    let to_force = -HARTREE_TO_EV / ANGSTROM_PER_BOHR;
    Ok(Point {
        energy_ev: computed.energy * HARTREE_TO_EV,
        forces_ev_per_ang: gradient.iter().map(|g| g.map(|x| x * to_force)).collect(),
        stress_gpa: computed.stress_gpa,
    })
}

fn check_fixed(job: &Job) -> Result<(), Failure> {
    if job.fixed.iter().any(|&i| i >= job.numbers.len()) {
        return Err(Failure::Other("a fixed atom index is out of range".into()));
    }
    Ok(())
}

fn masses(job: &Job) -> Result<Vec<f64>, Failure> {
    let masses = match &job.masses {
        Some(masses) if masses.len() == job.numbers.len() => masses.clone(),
        Some(_) => return Err(Failure::Other("expected one mass per atom".into())),
        None => job
            .numbers
            .iter()
            .map(|&z| {
                reshiki_model::chemistry::ELEMENTS
                    .get(usize::from(z))
                    .map_or(0.0, |element| element.average_mass_amu())
            })
            .collect(),
    };
    if masses.iter().any(|m| !m.is_finite() || *m <= 0.0) {
        return Err(Failure::Other(
            "molecular dynamics needs a positive mass for every atom".into(),
        ));
    }
    Ok(masses)
}

// ---------------------------------------------------------------- Cell + ions

/// Largest strain component change per step.
const MAX_STRAIN_STEP: f64 = 0.025;
/// Largest atomic displacement per step (Å).
const MAX_ATOM_STEP: f64 = 0.2;
/// Consecutive rejected trial steps before giving up unconverged.
const MAX_REJECTIONS: usize = 12;
/// The volume stays within this factor of the input volume.
const MAX_VOLUME_RATIO: f64 = 2.0;
/// Strain components a slab may relax: in-plane `xx`, `yy`, `xy`.
const SLAB_MASK: [[bool; 3]; 3] = [[true, true, false], [true, true, false], [false; 3]];

/// FIRE (Bitzek et al., PRL 97, 170201) on generalized coordinates.
struct Fire {
    velocity: Vec<f64>,
    dt: f64,
    alpha: f64,
    positive: usize,
}

impl Fire {
    const DT_START: f64 = 0.1;
    const DT_MAX: f64 = 1.0;
    const ALPHA_START: f64 = 0.1;
    const N_MIN: usize = 5;

    fn new(len: usize) -> Self {
        Self {
            velocity: vec![0.0; len],
            dt: Self::DT_START,
            alpha: Self::ALPHA_START,
            positive: 0,
        }
    }

    /// The displacement for generalized `force`.
    fn step(&mut self, force: &[f64]) -> Vec<f64> {
        let power: f64 = force.iter().zip(&self.velocity).map(|(f, v)| f * v).sum();
        if power > 0.0 {
            let v_norm = norm(&self.velocity);
            let f_norm = norm(force);
            if f_norm > 0.0 {
                for (v, f) in self.velocity.iter_mut().zip(force) {
                    *v = (1.0 - self.alpha) * *v + self.alpha * v_norm * f / f_norm;
                }
            }
            if self.positive > Self::N_MIN {
                self.dt = (self.dt * 1.1).min(Self::DT_MAX);
                self.alpha *= 0.99;
            }
            self.positive += 1;
        } else if power < 0.0 {
            self.reset();
        }
        for (v, f) in self.velocity.iter_mut().zip(force) {
            *v += self.dt * f;
        }
        self.velocity.iter().map(|v| v * self.dt).collect()
    }

    /// Stop and shorten the step after an overshoot.
    fn reset(&mut self) {
        self.velocity.fill(0.0);
        self.alpha = Self::ALPHA_START;
        self.dt *= 0.5;
        self.positive = 0;
    }
}

fn cell_opt(
    positions: Vec<[f64; 3]>,
    cell: Mat3,
    fixed: &[usize],
    opts: &CellOptOptions,
    cancel: &Cancel,
    on_frame: &mut impl FnMut(&CellOptFrame),
    evaluate: impl FnMut(&[[f64; 3]], Mat3) -> Result<Point, Failure>,
) -> Result<(bool, Vec<CellOptFrame>), Failure> {
    let mut frames = Vec::new();
    // Retain the small-slab driver for Orb. Bulk cells, including primitive
    // cells with very few sites, benefit from the elastic strain block.
    let method = if opts.is_slab && positions.len() <= 4 {
        CellMethod::Fire
    } else {
        CellMethod::CrystalLbfgs
    };
    let converged = minimize_cell(
        positions,
        cell,
        fixed,
        opts,
        method,
        cancel,
        |frame| {
            on_frame(&frame);
            frames.push(frame);
        },
        evaluate,
    )?;
    Ok((converged == CellStop::Converged, frames))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellStop {
    Converged,
    AtomOverlap,
    StepLimit,
    VolumeLimit,
    RejectedSteps,
    Stalled,
}

/// The solver's Cartesian coordinates and the neighbor graph must use
/// the same length unit. Leave convergence, frozen atoms and budgets intact.
pub(crate) fn configure_crystal_ions(options: &mut reshiki_optimize::Options, cell: Mat3) {
    options.method = reshiki_optimize::Method::Lbfgs;
    options.line_search = reshiki_optimize::LineSearch::Float32;
    options.preconditioner_cell_bohr = Some(cell.map(|row| row.map(|x| x / ANGSTROM_PER_BOHR)));
}

enum CellMethod {
    Fire,
    CrystalLbfgs,
    // Only a search may discard a candidate on a trial overlap.
    SearchLbfgs,
}

/// Variable-cell relaxation: atoms move in Cartesian space while the lattice takes a
/// homogeneous deformation `D` (`cell ← cell·(I+D)`, atoms follow affinely),
/// driven by the generalized strain force `-V·σ`. Its coordinate scale is
/// applied reciprocally to force and strain. Fixed atoms keep their
/// fractional coordinates. Slabs relax symmetric in-plane strain while keeping
/// `c` and slab-normal heights fixed, even when `c` is oblique.
#[allow(clippy::too_many_arguments)]
fn minimize_cell(
    mut positions: Vec<[f64; 3]>,
    mut cell: Mat3,
    fixed: &[usize],
    opts: &CellOptOptions,
    method: CellMethod,
    cancel: &Cancel,
    mut on_frame: impl FnMut(CellOptFrame),
    mut evaluate: impl FnMut(&[[f64; 3]], Mat3) -> Result<Point, Failure>,
) -> Result<CellStop, Failure> {
    if !(opts.fmax_ev_per_ang > 0.0 && opts.smax_gpa > 0.0)
        || !opts.fmax_ev_per_ang.is_finite()
        || !opts.smax_gpa.is_finite()
    {
        return Err(Failure::Other(
            "Cell + ions needs positive force and stress thresholds".into(),
        ));
    }
    let n = positions.len();
    let free: Vec<bool> = (0..n).map(|i| !fixed.contains(&i)).collect();
    let mask = if opts.is_slab {
        SLAB_MASK
    } else {
        [[true; 3]; 3]
    };
    let slab_basis = if opts.is_slab {
        Some(slab_frame(cell)?)
    } else {
        None
    };
    let input_volume = volume(cell);
    // An equivalent repeated cell has strain curvature proportional to N.
    // In coordinates 2√N ε its stiffness stays constant as the cell grows.
    // For related lattice-coordinate scaling see [Gubler2023Cell].
    let scale = if matches!(method, CellMethod::Fire) {
        n.max(1) as f64
    } else {
        2. * (n.max(1) as f64).sqrt()
    };
    // Uphill tolerance of a trial step; far above periodic-MLIP neighbour-list noise.
    let uphill = (2e-3 * n as f64).max(0.02);

    if cancel.is_cancelled() {
        return Err(canceled());
    }
    let mut point = evaluate(&positions, cell)?;
    let mut stress = point_stress(&point)?;
    let first = cell_frame(
        0,
        &point,
        stress,
        0.0,
        &positions,
        cell,
        &free,
        &mask,
        slab_basis.as_ref(),
    );
    let converged = |frame: &CellOptFrame| {
        frame.fmax_ev_per_ang <= opts.fmax_ev_per_ang && frame.stress_max_gpa <= opts.smax_gpa
    };
    let mut done = converged(&first);
    let mut step = 0;
    on_frame(first);
    let mut fire = Fire::new(3 * n + 9);
    let mut history = reshiki_optimize::Lbfgs::default();
    let mut previous: Option<(Vec<f64>, Vec<f64>)> = None;
    let mut lowest_energy = point.energy_ev;
    let mut best_energy = point.energy_ev;
    let mut best_step = 0;
    let search = matches!(method, CellMethod::SearchLbfgs);
    let mut use_lbfgs = !matches!(method, CellMethod::Fire);
    let mut tiny_steps = 0;
    let mut rejections = 0;
    loop {
        // The frame callback can cancel on the converged or last allowed step.
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        if done {
            return Ok(CellStop::Converged);
        }
        if step >= opts.max_steps {
            return Ok(CellStop::StepLimit);
        }
        if tiny_steps >= 6 {
            return Ok(CellStop::Stalled);
        }
        let cell_volume = volume(cell);
        let stress_frame = match &slab_basis {
            Some(frame) => slab_stress(frame, &stress),
            None => stress,
        };
        let mut force: Vec<f64> = (0..n)
            .flat_map(|i| {
                if free[i] {
                    point.forces_ev_per_ang[i]
                } else {
                    [0.0; 3]
                }
            })
            .collect();
        for a in 0..3 {
            for b in 0..3 {
                force.push(if mask[a][b] {
                    -cell_volume * stress_frame[a][b] / GPA_PER_EV_PER_ANG3 / scale
                } else {
                    0.0
                });
            }
        }
        let displacement = if use_lbfgs {
            // Use the accepted non-affine atomic step and scaled strain as
            // local coordinates. Rejected trials never enter the history.
            if let Some((step, old_force)) = previous.take() {
                history.update(
                    step,
                    old_force.iter().zip(&force).map(|(a, b)| a - b).collect(),
                );
            }
            let gradient: Vec<_> = force.iter().map(|f| -f).collect();
            // The physical displacement and strain limits below act on
            // different units. Don't cap a strain row as if it were an atom.
            let bulk_scale = (!opts.is_slab).then_some(scale);
            let direction =
                history.cell_direction(&gradient, &positions, cell, &free, bulk_scale, 1. / 35.);
            let Some(direction) = direction else {
                return Ok(CellStop::Stalled);
            };
            direction
        } else {
            fire.step(&force)
        };
        let (atoms, strain) = displacement.split_at(3 * n);
        let atoms = atoms.as_chunks::<3>().0;
        let atom_max = atoms.iter().map(|d| norm(d)).fold(0.0_f64, f64::max);
        let strain_max = strain.iter().fold(0.0_f64, |m, d| m.max(d.abs())) / scale;
        let shrink = 1.0_f64
            .min(MAX_ATOM_STEP / atom_max.max(f64::MIN_POSITIVE))
            .min(MAX_STRAIN_STEP / strain_max.max(f64::MIN_POSITIVE));
        let shrink = if use_lbfgs {
            shrink * 0.5_f64.powi(rejections as i32)
        } else {
            shrink
        };
        let local_strain: Mat3 = std::array::from_fn(|a| {
            std::array::from_fn(|b| {
                if mask[a][b] {
                    shrink * strain[3 * a + b] / scale
                } else {
                    0.0
                }
            })
        });
        let cart_strain = match &slab_basis {
            Some(frame) => slab_deformation(frame, local_strain),
            None => local_strain,
        };
        let deformation: Mat3 = std::array::from_fn(|a| {
            std::array::from_fn(|b| f64::from(u8::from(a == b)) + cart_strain[a][b])
        });
        let trial_cell = if opts.is_slab {
            [
                row_mul(&cell[0], &deformation),
                row_mul(&cell[1], &deformation),
                cell[2],
            ]
        } else {
            mat_mul(&cell, &deformation)
        };
        let trial_positions: Vec<[f64; 3]> = positions
            .iter()
            .zip(atoms)
            .map(|(r, d)| {
                let moved = [
                    r[0] + shrink * d[0],
                    r[1] + shrink * d[1],
                    r[2] + shrink * d[2],
                ];
                row_mul(&moved, &deformation)
            })
            .collect();
        let ratio = volume(trial_cell) / input_volume;
        let trial = if (1.0 / MAX_VOLUME_RATIO..=MAX_VOLUME_RATIO).contains(&ratio) {
            match evaluate(&trial_positions, trial_cell) {
                Err(Failure::AtomOverlap(_)) if search => return Ok(CellStop::AtomOverlap),
                result => Some(result?),
            }
        } else {
            None
        };
        match trial {
            Some(trial) if trial.energy_ev <= lowest_energy + uphill => {
                // A run of individually small uphill steps must not accumulate
                // beyond the allowance, even after switching to FIRE.
                lowest_energy = lowest_energy.min(trial.energy_ev);
                if use_lbfgs {
                    // A noisy gradient can leave the inverse Hessian cycling near
                    // a minimum. Finish from this cell with damped dynamics if a
                    // full history passes without a meaningful energy decrease.
                    if trial.energy_ev < best_energy - 1e-5 * n as f64 {
                        best_energy = trial.energy_ev;
                        best_step = step + 1;
                    }
                    if step + 1 - best_step >= 20 {
                        use_lbfgs = false;
                    } else {
                        previous = Some((displacement.iter().map(|d| shrink * d).collect(), force));
                    }
                }
                // A sharp change of the neighbour graph can repeatedly halve
                // the FIRE timestep. End an immobile search trajectory without
                // promoting it to a minimum or changing either tolerance.
                if search && !use_lbfgs && shrink * atom_max < 1e-8 && shrink * strain_max < 1e-9 {
                    tiny_steps += 1;
                } else {
                    tiny_steps = 0;
                }
                rejections = 0;
                stress = point_stress(&trial)?;
                let delta = trial.energy_ev - point.energy_ev;
                point = trial;
                positions = trial_positions;
                cell = trial_cell;
                step += 1;
                let frame = cell_frame(
                    step,
                    &point,
                    stress,
                    delta,
                    &positions,
                    cell,
                    &free,
                    &mask,
                    slab_basis.as_ref(),
                );
                done = converged(&frame);
                on_frame(frame);
            }
            rejected => {
                rejections += 1;
                if rejections > MAX_REJECTIONS {
                    return Ok(if rejected.is_none() {
                        CellStop::VolumeLimit
                    } else {
                        CellStop::RejectedSteps
                    });
                }
                if !use_lbfgs {
                    fire.reset();
                }
            }
        }
    }
}

fn point_stress(point: &Point) -> Result<Mat3, Failure> {
    let stress = point.stress_gpa.ok_or_else(|| {
        Failure::Other(
            "the worker returned no stress; Cell + ions needs a periodic ML Potential".into(),
        )
    })?;
    if stress.iter().flatten().any(|v| !v.is_finite()) {
        return Err(Failure::Other(
            "the worker returned a non-finite stress".into(),
        ));
    }
    Ok(stress)
}

#[allow(clippy::too_many_arguments)]
fn cell_frame(
    step: usize,
    point: &Point,
    stress: Mat3,
    delta_e_ev: f64,
    positions: &[[f64; 3]],
    cell: Mat3,
    free: &[bool],
    mask: &[[bool; 3]; 3],
    slab_basis: Option<&SlabFrame>,
) -> CellOptFrame {
    let stress_eval = match slab_basis {
        Some(frame) => slab_stress(frame, &stress),
        None => stress,
    };
    let stress_max_gpa = (0..9)
        .filter(|&k| mask[k / 3][k % 3])
        .map(|k| stress_eval[k / 3][k % 3].abs())
        .fold(0.0, f64::max);
    CellOptFrame {
        step,
        energy_ev: point.energy_ev,
        delta_e_ev,
        fmax_ev_per_ang: fmax(&point.forces_ev_per_ang, free),
        max_gradient_ev_per_ang: None,
        pressure_gpa: -(stress[0][0] + stress[1][1] + stress[2][2]) / 3.0,
        stress_max_gpa,
        positions_ang: positions.to_vec(),
        cell_ang: cell,
        forces_ev_per_ang: point.forces_ev_per_ang.clone(),
    }
}

// ---------------------------------------------------------------- NVT MD

/// Deterministic xorshift64* stream with Box–Muller normal deviates.
struct Rng {
    state: u64,
    spare: Option<f64>,
}

impl Rng {
    fn new(seed: u64) -> Self {
        // SplitMix64 scrambles the seed into a non-zero xorshift state.
        let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        Self {
            state: if z == 0 { 0x9E37_79B9_7F4A_7C15 } else { z },
            spare: None,
        }
    }

    /// Uniform in the open interval (0, 1).
    fn uniform(&mut self) -> f64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        let bits = x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
        (bits as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn gaussian(&mut self) -> f64 {
        if let Some(spare) = self.spare.take() {
            return spare;
        }
        let radius = (-2.0 * self.uniform().ln()).sqrt();
        let angle = std::f64::consts::TAU * self.uniform();
        self.spare = Some(radius * angle.sin());
        radius * angle.cos()
    }
}

/// BAOAB Langevin dynamics (Leimkuhler & Matthews 2013) with velocities in Å/fs.
#[allow(clippy::too_many_arguments)]
fn nvt_md(
    masses: &[f64],
    mut positions: Vec<[f64; 3]>,
    cell: Option<Mat3>,
    fixed: &[usize],
    opts: &MdOptions,
    save_every: NonZeroUsize,
    stream: bool,
    cancel: &Cancel,
    on_step: &mut impl FnMut(MdStep<'_>),
    mut evaluate: impl FnMut(&[[f64; 3]]) -> Result<Point, Failure>,
) -> Result<Vec<MdFrame>, Failure> {
    let valid = |x: f64| x.is_finite() && x >= 0.0;
    let mut bath_k = opts.temperature.target_k(0);
    if opts
        .temperature
        .scheduled_steps()
        .is_some_and(|steps| steps != opts.steps || opts.friction_per_fs == 0.)
    {
        return Err(Failure::Other(
            "a temperature schedule requires Langevin friction and must end at the final step"
                .into(),
        ));
    }
    if !valid(bath_k)
        || !valid(opts.friction_per_fs)
        || !(opts.timestep_fs.is_finite() && opts.timestep_fs > 0.0)
    {
        return Err(Failure::Other(
            "molecular dynamics needs a finite temperature, friction and positive time step".into(),
        ));
    }
    let n = positions.len();
    let free: Vec<bool> = (0..n).map(|i| !fixed.contains(&i)).collect();
    let n_free = free.iter().filter(|&&f| f).count();
    // Thermal velocity spread per atom (Å/fs). Keep the same array across ramps.
    let thermal_sigma =
        |kelvin: f64, mass: f64| (BOLTZMANN_EV_PER_K * kelvin * ACCEL_PER_EV_ANG_AMU / mass).sqrt();
    let mut sigma: Vec<f64> = masses.iter().map(|&m| thermal_sigma(bath_k, m)).collect();
    let mut rng = Rng::new(opts.seed);
    let mut velocities: Vec<[f64; 3]> = (0..n)
        .map(|i| {
            if free[i] {
                [0; 3].map(|_| sigma[i] * rng.gaussian())
            } else {
                [0.0; 3]
            }
        })
        .collect();
    let drift_free = fixed.is_empty() && n > 1;
    if drift_free {
        let total: f64 = masses.iter().sum();
        let momentum: [f64; 3] = std::array::from_fn(|k| {
            velocities
                .iter()
                .zip(masses)
                .map(|(v, m)| v[k] * m)
                .sum::<f64>()
                / total
        });
        for v in &mut velocities {
            for k in 0..3 {
                v[k] -= momentum[k];
            }
        }
    }
    // Plain NVE conserves the centre-of-mass momentum; Langevin thermalizes it too.
    let dof = 3 * n_free
        - if drift_free && opts.friction_per_fs == 0.0 {
            3
        } else {
            0
        };
    let dt = opts.timestep_fs;
    let c1 = (-opts.friction_per_fs * dt).exp();
    let c2 = (1.0 - c1 * c1).max(0.0).sqrt();

    let mut point = evaluate(&positions)?;
    let mut frames = Vec::new();
    let mut record =
        |step: usize, point: &Point, positions: &[[f64; 3]], velocities: &[[f64; 3]]| {
            let kinetic_ev = velocities
                .iter()
                .zip(masses)
                .map(|(v, m)| 0.5 * m * (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]))
                .sum::<f64>()
                / ACCEL_PER_EV_ANG_AMU;
            let temperature_k = if dof == 0 {
                0.0
            } else {
                2.0 * kinetic_ev / (dof as f64 * BOLTZMANN_EV_PER_K)
            };
            let saved = if step == opts.steps || step.is_multiple_of(save_every.get()) {
                let pressure_gpa = cell.zip(point.stress_gpa).map(|(cell, s)| {
                    -(s[0][0] + s[1][1] + s[2][2]) / 3.0
                        + 2.0 * kinetic_ev / (3.0 * volume(cell)) * GPA_PER_EV_PER_ANG3
                });
                frames.push(MdFrame {
                    step,
                    time_fs: step as f64 * dt,
                    potential_ev: point.energy_ev,
                    kinetic_ev,
                    temperature_k,
                    fmax_ev_per_ang: fmax(&point.forces_ev_per_ang, &free),
                    pressure_gpa,
                    positions_ang: positions.to_vec(),
                    forces_ev_per_ang: point.forces_ev_per_ang.clone(),
                });
                frames.last()
            } else {
                None
            };
            on_step(MdStep {
                step,
                positions_ang: positions,
                temperature_k,
                saved,
            });
            if stream && saved.is_some() && step != 0 && step != opts.steps {
                frames.pop();
            }
        };
    record(0, &point, &positions, &velocities);

    let kick = |velocities: &mut [[f64; 3]], point: &Point| {
        for i in (0..n).filter(|&i| free[i]) {
            let a = ACCEL_PER_EV_ANG_AMU / masses[i];
            for (v, f) in velocities[i].iter_mut().zip(point.forces_ev_per_ang[i]) {
                *v += 0.5 * dt * a * f;
            }
        }
    };
    let drift = |positions: &mut [[f64; 3]], velocities: &[[f64; 3]]| {
        for i in (0..n).filter(|&i| free[i]) {
            for k in 0..3 {
                positions[i][k] += 0.5 * dt * velocities[i][k];
            }
        }
    };
    for step in 1..=opts.steps {
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        kick(&mut velocities, &point);
        drift(&mut positions, &velocities);
        // Change only the Langevin noise amplitude. Never reseed or rescale velocities.
        let target = opts.temperature.target_k(step);
        if target != bath_k {
            bath_k = target;
            for (spread, &mass) in sigma.iter_mut().zip(masses) {
                *spread = thermal_sigma(bath_k, mass);
            }
        }
        for i in (0..n).filter(|&i| free[i]) {
            for v in &mut velocities[i] {
                *v = c1 * *v + c2 * sigma[i] * rng.gaussian();
            }
        }
        drift(&mut positions, &velocities);
        point = evaluate(&positions)?;
        kick(&mut velocities, &point);
        record(step, &point, &positions, &velocities);
    }
    Ok(frames)
}

// ---------------------------------------------------------------- helpers

fn norm(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum::<f64>().sqrt()
}

fn fmax(forces: &[[f64; 3]], free: &[bool]) -> f64 {
    forces
        .iter()
        .zip(free)
        .filter(|(_, free)| **free)
        .map(|(f, _)| norm(f))
        .fold(0.0, f64::max)
}

fn volume(cell: Mat3) -> f64 {
    let [a, b, c] = cell;
    (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
        + a[2] * (b[0] * c[1] - b[1] * c[0]))
        .abs()
}

/// Row vector times matrix.
fn row_mul(r: &[f64; 3], m: &Mat3) -> [f64; 3] {
    std::array::from_fn(|b| r[0] * m[0][b] + r[1] * m[1][b] + r[2] * m[2][b])
}

fn mat_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    a.map(|row| row_mul(&row, b))
}

fn transpose(m: &Mat3) -> Mat3 {
    std::array::from_fn(|r| std::array::from_fn(|c| m[c][r]))
}

struct SlabFrame {
    /// Orthonormal rows `[e1; e2; n]` with normal `n ∥ a × b`.
    basis: Mat3,
    /// In this frame, `c = h·(tilt[0], tilt[1], 1)`.
    tilt: [f64; 2],
}

fn slab_frame(cell: Mat3) -> Result<SlabFrame, Failure> {
    let a = cell[0];
    let b = cell[1];
    let la = norm(&a);
    let n_raw = [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ];
    let ln = norm(&n_raw);
    if la <= 1e-12 || ln <= 1e-12 {
        return Err(Failure::Other("degenerate slab lattice vectors".into()));
    }
    let e1 = a.map(|x| x / la);
    let n = n_raw.map(|x| x / ln);
    let e2 = [
        n[1] * e1[2] - n[2] * e1[1],
        n[2] * e1[0] - n[0] * e1[2],
        n[0] * e1[1] - n[1] * e1[0],
    ];
    let basis = [e1, e2, n];
    let [u, v, h] = row_mul(&cell[2], &transpose(&basis));
    if h.abs() <= 1e-12 {
        return Err(Failure::Other("degenerate slab height".into()));
    }
    Ok(SlabFrame {
        basis,
        tilt: [u / h, v / h],
    })
}

/// Complete the in-plane increment so that `c·D = 0`, then rotate back to Cartesian.
fn slab_deformation(frame: &SlabFrame, mut d: Mat3) -> Mat3 {
    let [x, y] = frame.tilt;
    d[2] = std::array::from_fn(|j| -x * d[0][j] - y * d[1][j]);
    let r = &frame.basis;
    mat_mul(&mat_mul(&transpose(r), &d), r)
}

/// Contract the stress with the third row of `slab_deformation` and symmetrize
/// the in-plane block because both off-diagonal entries share one shear strain.
fn slab_stress(frame: &SlabFrame, stress: &Mat3) -> Mat3 {
    let r = &frame.basis;
    let mut s = mat_mul(&mat_mul(r, stress), &transpose(r));
    for (i, &ti) in frame.tilt.iter().enumerate() {
        for (j, &tj) in frame.tilt.iter().enumerate() {
            s[i][j] -= 0.5 * (ti * s[2][j] + tj * s[2][i]);
        }
    }
    s
}

#[cfg(test)]
mod tests;
