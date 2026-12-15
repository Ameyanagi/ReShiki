//! Studio adapter for Wilson-B/SHAKE relaxations on atomic-unit potentials.

use super::super::structure::{self, CoordMoveMode};
use super::local::{CellMotion, evaluate_potential_cancellable, is_canceled, working_copy};
use super::{
    ANGSTROM_PER_BOHR, BackendFamily, CleanOutcome, ComputeConfig, ComputeTask,
    EV_PER_ANG_PER_HA_BOHR, EV_PER_KCAL, ForceFieldKind, HARTREE_TO_EV, InternalConstraint,
    MlipModel, Structure, TrajectoryFrame, element_info, forcefield_request, native_job, scale3,
    validate_clean_frame,
};
use reshiki_optimize::{Accuracy, EvalError, Level, Options, Potential, Status};
use std::{ops::ControlFlow, sync::atomic::AtomicBool};

type Target = reshiki_optimize::InternalConstraint;

impl InternalConstraint {
    fn from_atoms(atoms: &[usize]) -> Result<Self, String> {
        match *atoms {
            [a, b] => Ok(Self::Bond { a, b }),
            [a, b, c] => Ok(Self::Angle { a, b, c }),
            [a, b, c, d] => Ok(Self::Dihedral { a, b, c, d }),
            _ => Err("Select two, three, or four atoms for an internal coordinate.".into()),
        }
    }

    fn atoms(self) -> Vec<usize> {
        match self {
            Self::Bond { a, b } => vec![a, b],
            Self::Angle { a, b, c } => vec![a, b, c],
            Self::Dihedral { a, b, c, d } => vec![a, b, c, d],
        }
    }

    fn value(self, structure: &Structure) -> Result<f64, String> {
        if structure.cell.is_some() {
            structure.require_same_image(&self.atoms())?;
        }
        match self {
            Self::Bond { a, b } => structure.measure_distance(a, b),
            Self::Angle { a, b, c } => structure.measure_angle_deg(a, b, c),
            Self::Dihedral { a, b, c, d } => structure.measure_dihedral_deg(a, b, c, d),
        }
        .ok_or_else(|| format!("Could not measure the {} constraint.", self.label()))
    }

    fn at(self, value: f64) -> Target {
        match self {
            Self::Bond { a, b } => Target::Bond {
                a,
                b,
                target_bohr: value / ANGSTROM_PER_BOHR,
            },
            Self::Angle { a, b, c } => Target::Angle {
                a,
                b,
                c,
                target_rad: value.to_radians(),
            },
            Self::Dihedral { a, b, c, d } => Target::Dihedral {
                a,
                b,
                c,
                d,
                target_rad: value.to_radians(),
            },
        }
    }

    fn seed(self, structure: &mut Structure, value: f64, mode: CoordMoveMode) -> bool {
        match self {
            Self::Bond { a, b } => structure.set_bond_length_with_modes(a, b, value, mode, mode),
            Self::Angle { a, b, c } => {
                structure.set_bond_angle_deg_with_modes(a, b, c, value, mode, mode)
            }
            Self::Dihedral { a, b, c, d } => {
                structure.set_dihedral_deg_with_modes([a, b, c, d], value, mode, mode)
            }
        }
    }
}

fn frozen_targets(structure: &Structure, excluded: &[usize]) -> Result<Vec<Target>, String> {
    structure
        .constraints
        .iter()
        .filter(|c| {
            c.scan.is_none() && c.atoms.as_slice() != excluded && !c.atoms.iter().rev().eq(excluded)
        })
        .map(|c| {
            let coordinate = InternalConstraint::from_atoms(&c.atoms)?;
            Ok(coordinate.at(coordinate.value(structure)?))
        })
        .collect()
}

struct LocalPotential<'a> {
    structure: Structure,
    cancel: Option<&'a AtomicBool>,
}

impl Potential for LocalPotential<'_> {
    fn evaluate(
        &mut self,
        positions: &[f64],
        gradient: &mut [f64],
        _: Accuracy,
    ) -> Result<f64, EvalError> {
        if is_canceled(self.cancel) {
            return Err(EvalError::Cancelled);
        }
        for (atom, xyz) in self
            .structure
            .atoms
            .iter_mut()
            .zip(positions.as_chunks::<3>().0)
        {
            atom.xyz = scale3(*xyz, ANGSTROM_PER_BOHR);
        }
        let (energy, forces, _) =
            evaluate_potential_cancellable(&self.structure, CellMotion::Fixed, self.cancel)
                .map_err(|_| EvalError::Cancelled)?;
        for (g, &force) in gradient.as_chunks_mut::<3>().0.iter_mut().zip(&forces) {
            *g = scale3(force, -1.0 / EV_PER_ANG_PER_HA_BOHR);
        }
        Ok(energy / HARTREE_TO_EV)
    }
}

struct ForceFieldPotential<'a> {
    request: reshiki_geometry::Request,
    cancel: Option<&'a AtomicBool>,
}

impl Potential for ForceFieldPotential<'_> {
    fn evaluate(
        &mut self,
        positions: &[f64],
        gradient: &mut [f64],
        _: Accuracy,
    ) -> Result<f64, EvalError> {
        if is_canceled(self.cancel) {
            return Err(EvalError::Cancelled);
        }
        for (xyz, x) in self
            .request
            .coordinates
            .iter_mut()
            .zip(positions.as_chunks::<3>().0)
        {
            *xyz = scale3(*x, ANGSTROM_PER_BOHR);
        }
        let response = reshiki_geometry::solve(&self.request).map_err(EvalError::Failed)?;
        let rows = response
            .gradient
            .ok_or_else(|| EvalError::Failed("Force field returned no gradient.".into()))?;
        if rows.len() * 3 != gradient.len() {
            return Err(EvalError::Failed(
                "Force field returned a mismatched gradient.".into(),
            ));
        }
        for (g, row) in gradient.as_chunks_mut::<3>().0.iter_mut().zip(rows) {
            *g = scale3(row, EV_PER_KCAL / EV_PER_ANG_PER_HA_BOHR);
        }
        Ok(response.energy * EV_PER_KCAL / HARTREE_TO_EV)
    }
}

fn relax_point(
    potential: &mut dyn Potential,
    structure: &Structure,
    options: &Options,
    canceled: impl Fn() -> bool,
) -> Result<(TrajectoryFrame, bool), String> {
    relax_point_with_trace(potential, structure, options, canceled, None)
}

fn relax_point_with_trace(
    potential: &mut dyn Potential,
    structure: &Structure,
    options: &Options,
    canceled: impl Fn() -> bool,
    mut trace: Option<&mut Vec<TrajectoryFrame>>,
) -> Result<(TrajectoryFrame, bool), String> {
    if canceled() {
        return Err("Canceled".into());
    }
    let numbers: Vec<_> = structure
        .atoms
        .iter()
        .map(|a| element_info(&a.element).0)
        .collect();
    let xyz: Vec<_> = structure
        .atoms
        .iter()
        .flat_map(|a| a.xyz.map(|x| x / ANGSTROM_PER_BOHR))
        .collect();
    let mut projected = 0.0;
    let frame = |positions: &[f64], gradient: &[f64], energy: f64, projected: f64, initial: f64| {
        let coords = positions
            .as_chunks::<3>()
            .0
            .iter()
            .zip(&structure.atoms)
            .map(|(&p, atom)| {
                if atom.frozen {
                    atom.xyz
                } else {
                    scale3(p, ANGSTROM_PER_BOHR)
                }
            })
            .collect();
        let (forces, fmax_ev_a) = super::forces_from_gradient(
            structure,
            ComputeTask::GeometryOpt,
            gradient.as_chunks::<3>().0,
        );
        TrajectoryFrame {
            energy_ev: Some(energy * HARTREE_TO_EV),
            delta_e_ev: Some((energy - initial) * HARTREE_TO_EV),
            fmax_ev_a,
            fmax_comp_ev_a: Some(projected),
            coords,
            cell: structure.cell,
            forces,
            ..TrajectoryFrame::default()
        }
    };
    let mut initial = 0.0;
    let out = reshiki_optimize::optimize(potential, &numbers, &xyz, options, |step| {
        projected = step.max_gradient * EV_PER_ANG_PER_HA_BOHR;
        if step.index == 0 {
            initial = step.energy;
        }
        if let Some(frames) = trace.as_mut() {
            // Accuracy rechecks replace the same accepted point.
            frames.truncate(step.index);
            frames.push(frame(
                step.positions,
                step.gradient,
                step.energy,
                projected,
                initial,
            ));
        }
        if canceled() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
    match &out.status {
        Status::Converged | Status::MaxSteps => {}
        Status::Cancelled => return Err("Canceled".into()),
        Status::Failed(message) | Status::ScfFailure(message) => return Err(message.clone()),
    }
    let converged = out.status == Status::Converged;
    let mut final_frame = frame(
        &out.positions,
        &out.gradient,
        out.energy,
        projected,
        initial,
    );
    final_frame.point_converged = Some(converged);
    Ok((final_frame, converged))
}

fn options_for(structure: &Structure, config: &ComputeConfig) -> Options {
    Options {
        internal_constraints: Vec::new(),
        fixed_atoms: structure
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, atom)| atom.frozen.then_some(i))
            .collect(),
        periodic: structure.cell.is_some(),
        max_steps: config.max_steps(),
        level: if config.native_tight {
            Level::Tight
        } else {
            Level::Normal
        },
        ..Options::default()
    }
}

struct WorkerPotential<'a> {
    backend: String,
    session: reshiki_xtb_worker::client::Session,
    cancel: &'a reshiki_xtb_worker::client::Cancel,
}

impl Potential for WorkerPotential<'_> {
    fn evaluate(
        &mut self,
        positions: &[f64],
        gradient: &mut [f64],
        _: Accuracy,
    ) -> Result<f64, EvalError> {
        use reshiki_xtb_worker::{
            client::Error,
            protocol::{Compute, Units},
        };
        let request = Compute {
            positions: Some(positions.as_chunks::<3>().0.to_vec()),
            units: Units::Bohr,
            gradient: true,
            ..Compute::default()
        };
        let answer = self
            .session
            .compute(&request, self.cancel)
            .map_err(|error| match error {
                Error::Cancelled => EvalError::Cancelled,
                error => EvalError::Failed(error.to_string()),
            })?;
        answer.backend_label().clone_into(&mut self.backend);
        let rows = answer
            .gradient
            .filter(|rows| rows.len() * 3 == gradient.len())
            .ok_or_else(|| {
                EvalError::Failed("Native worker returned a mismatched gradient.".into())
            })?;
        gradient.copy_from_slice(rows.as_flattened());
        Ok(answer.energy)
    }
}

/// Open a persistent gradient session for a constrained optimization or full scan.
/// The job runner's optimizer doesn't take internal constraints, so the Studio
/// owns the optimizer and supplies gradients from the same worker protocol.
fn with_worker<T>(
    structure: &Structure,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
    operation: impl FnOnce(&mut dyn Potential) -> Result<T, String>,
) -> Result<(T, String), String> {
    use reshiki_xtb_worker::{
        client::{Limits, Session},
        protocol::{Open, Units},
    };
    let (job, label, _) = native_job(structure, config)?;
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let limits = Limits::default();
    let (mut session, _) =
        Session::start(&executable, limits, cancel).map_err(|e| e.to_string())?;
    let mut open = Open {
        numbers: job.numbers,
        positions: job.positions,
        units: Units::Angstrom,
        charge: job.charge,
        uhf: Some(job.uhf),
        method: job.method,
        conventions: job.conventions,
        solvent: None,
        scf: job.scf,
        gfnff: None,
        mlip: job.mlip,
        threads: job.threads,
        heap_bytes: limits.heap_bytes,
    };
    let opened =
        reshiki_xtb_jobs::run::open_valence(&executable, limits, &mut session, &mut open, cancel)
            .map_err(|e| e.to_string())?;
    let mut potential = WorkerPotential {
        session,
        cancel,
        backend: opened.numerics,
    };
    let result = operation(&mut potential);
    let _ = potential.session.close(cancel);
    let resolved = super::format_native_backend_tag(
        &label,
        &potential.backend,
        config.family,
        structure.cell.is_some(),
    );
    Ok((result?, resolved))
}

/// Evaluate an operation using strictly the user's selected backend family (honoring
/// explicit ForceField, xTB, or MLIP selection rather than silently switching engines).
fn with_selected_potential<T>(
    structure: &Structure,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &AtomicBool,
    mut operation: impl FnMut(&mut dyn Potential) -> Result<T, String>,
) -> Result<(T, String, Option<String>), String> {
    if cancel.is_cancelled() {
        return Err("Canceled".into());
    }
    if is_canceled(Some(cancel_flag)) {
        return Err("Canceled".into());
    }
    let periodic = structure.cell.is_some();
    match config.family {
        BackendFamily::ForceField => {
            if periodic {
                return Err(
                    "Classical MMFF94s/UFF does not support periodic cells — switch to ML Potential."
                        .into(),
                );
            }
            let first = config.force_field;
            let req = forcefield_request(
                structure,
                &ComputeConfig {
                    force_field: first,
                    task: ComputeTask::SinglePoint,
                    ..config.clone()
                },
            );
            match operation(&mut ForceFieldPotential {
                request: req,
                cancel: Some(cancel_flag),
            }) {
                Ok(result) => Ok((
                    result,
                    format!("Native {} (COSMolKit)", first.label()),
                    None,
                )),
                Err(error) if error == "Canceled" => Err(error),
                Err(first_err) if first == ForceFieldKind::Mmff94s => {
                    let uff_req = forcefield_request(
                        structure,
                        &ComputeConfig {
                            force_field: ForceFieldKind::Uff,
                            task: ComputeTask::SinglePoint,
                            ..config.clone()
                        },
                    );
                    let result = operation(&mut ForceFieldPotential {
                        request: uff_req,
                        cancel: Some(cancel_flag),
                    })?;
                    Ok((
                        result,
                        "Native UFF (COSMolKit · MMFF94s fallback)".into(),
                        Some(format!("MMFF94s: {first_err}")),
                    ))
                }
                Err(error) => Err(error),
            }
        }
        BackendFamily::Mlip if config.mlip_model == MlipModel::LocalDemo => {
            let mut local = LocalPotential {
                structure: working_copy(structure),
                cancel: Some(cancel_flag),
            };
            let result = operation(&mut local)?;
            Ok((result, "Local Preview (Harmonic+LJ)".into(), None))
        }
        BackendFamily::Xtb => {
            if periodic {
                return Err(
                    "Built-in xTB runs molecular systems — switch to ML Potential for periodic cells."
                        .into(),
                );
            }
            let mut engine = config.clone();
            engine.task = ComputeTask::GeometryOpt;
            let (result, label) = with_worker(structure, &engine, cancel, operation)?;
            Ok((result, label, None))
        }
        BackendFamily::Mlip => {
            let mut engine = config.clone();
            engine.task = ComputeTask::GeometryOpt;
            if engine.mlip_model.is_native_mlip() {
                let (result, label) = with_worker(structure, &engine, cancel, operation)?;
                Ok((result, label, None))
            } else {
                Err(format!(
                    "{} does not support native Wilson-B constrained optimization — select a native MLIP, xTB, or Force Field.",
                    config.mlip_model.label()
                ))
            }
        }
    }
}

/// Geometry optimization honoring all active frozen internal coordinates via Wilson-B / SHAKE.
pub(in super::super) fn run_constrained_opt_cancellable(
    structure: &Structure,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &AtomicBool,
) -> Result<super::ComputeResult, String> {
    let mut options = options_for(structure, config);
    options.internal_constraints = frozen_targets(structure, &[])?;
    let canceled = || cancel.is_cancelled() || is_canceled(Some(cancel_flag));
    let ((frames, converged), engine, _) =
        with_selected_potential(structure, config, cancel, cancel_flag, |potential| {
            let mut trace = Vec::new();
            let (final_frame, converged) =
                relax_point_with_trace(potential, structure, &options, canceled, Some(&mut trace))?;
            if trace.is_empty() {
                trace.push(final_frame);
            }
            Ok((trace, converged))
        })?;
    let active_frame = frames.len().saturating_sub(1);
    Ok(super::ComputeResult {
        executed_backend: format!("{engine} · Wilson-B / SHAKE"),
        target_engine: config.target_engine_label(structure),
        task: ComputeTask::GeometryOpt,
        fmax_target: options.level.criteria().max_gradient * EV_PER_ANG_PER_HA_BOHR,
        smax_target_gpa: None,
        fmax_is_component: true,
        converged,
        active_frame,
        applied_frame: None,
        frames,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
    })
}

fn with_classical_or_local<T>(
    structure: &Structure,
    config: &ComputeConfig,
    cancel: Option<&AtomicBool>,
    mut operation: impl FnMut(&mut dyn Potential) -> Result<T, String>,
) -> Result<(T, String), String> {
    if structure.cell.is_none() {
        let first = config.force_field;
        let other = match first {
            ForceFieldKind::Mmff94s => ForceFieldKind::Uff,
            ForceFieldKind::Uff => ForceFieldKind::Mmff94s,
        };
        for force_field in [first, other] {
            if is_canceled(cancel) {
                return Err("Canceled".into());
            }
            let req = forcefield_request(
                structure,
                &ComputeConfig {
                    force_field,
                    task: ComputeTask::SinglePoint,
                    ..config.clone()
                },
            );
            match operation(&mut ForceFieldPotential {
                request: req,
                cancel,
            }) {
                Ok(result) => {
                    return Ok((
                        result,
                        format!("Native {} (COSMolKit)", force_field.label()),
                    ));
                }
                Err(error) if error == "Canceled" => return Err(error),
                Err(_) => {}
            }
        }
    }
    let mut local = LocalPotential {
        structure: working_copy(structure),
        cancel,
    };
    operation(&mut local).map(|result| (result, "Local Preview (Harmonic+LJ)".into()))
}

fn with_best_potential<T>(
    structure: &Structure,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &AtomicBool,
    mut operation: impl FnMut(&mut dyn Potential) -> Result<T, String>,
) -> Result<(T, String, Option<String>), String> {
    let mut reasons = Vec::new();
    for engine in config.native_clean_engines(structure.cell.is_some()) {
        if cancel.is_cancelled() || is_canceled(Some(cancel_flag)) {
            return Err("Canceled".into());
        }
        match with_worker(structure, &engine, cancel, &mut operation) {
            Ok((result, label)) => {
                return Ok((
                    result,
                    label,
                    (!reasons.is_empty()).then(|| reasons.join(" · ")),
                ));
            }
            Err(error) => reasons.push(format!(
                "{}: {error}",
                engine.target_engine_label(structure)
            )),
        }
    }
    if cancel.is_cancelled() || is_canceled(Some(cancel_flag)) {
        return Err("Canceled".into());
    }
    let (result, label) = with_classical_or_local(structure, config, Some(cancel_flag), operation)?;
    Ok((
        result,
        label,
        (!reasons.is_empty()).then(|| reasons.join(" · ")),
    ))
}

pub(in super::super) fn run_relax_after_edit(
    structure: &Structure,
    constraint: InternalConstraint,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &AtomicBool,
) -> Result<CleanOutcome, String> {
    run_constrained_clean(
        structure,
        Some(constraint),
        config,
        30,
        2.5,
        cancel,
        cancel_flag,
    )
}

pub(super) fn run_constrained_clean(
    structure: &Structure,
    constraint: Option<InternalConstraint>,
    config: &ComputeConfig,
    max_steps: usize,
    max_jump_ang: f64,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &AtomicBool,
) -> Result<CleanOutcome, String> {
    let mut options = options_for(structure, config);
    options.max_steps = max_steps;
    let edited = constraint
        .map(InternalConstraint::atoms)
        .unwrap_or_default();
    options.internal_constraints = frozen_targets(structure, &edited)?;
    if let Some(constraint) = constraint {
        options
            .internal_constraints
            .push(constraint.at(constraint.value(structure)?));
    }
    let operation = |potential: &mut dyn Potential| {
        let (frame, _) = relax_point(potential, structure, &options, || {
            cancel.is_cancelled() || is_canceled(Some(cancel_flag))
        })?;
        validate_clean_frame(structure, &frame, max_jump_ang)
    };
    let ((coords, delta_e_ev), engine_label, fallback_note) =
        with_best_potential(structure, config, cancel, cancel_flag, operation)?;
    Ok(CleanOutcome {
        coords,
        engine_label,
        delta_e_ev,
        fallback_note,
        internal_constraint_count: options.internal_constraints.len(),
        held_frozen: options.fixed_atoms.len(),
    })
}

pub(in super::super) fn run_relaxed_scan_cancellable(
    structure: &Structure,
    scan: &structure::InternalConstraint,
    config: &ComputeConfig,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &AtomicBool,
) -> Result<super::ComputeResult, String> {
    let (steps, increment) = scan.scan.ok_or("Select a scan constraint.")?;
    if steps == 0 || !increment.is_finite() || increment == 0.0 {
        return Err("A scan needs a nonzero step size and at least one increment.".into());
    }
    let coordinate = InternalConstraint::from_atoms(&scan.atoms)?;
    let start = coordinate.value(structure)?;
    let end = start + f64::from(steps) * increment;
    let unit = match coordinate {
        InternalConstraint::Bond { .. } => "Å",
        _ => "°",
    };
    let valid = |value| match coordinate {
        InternalConstraint::Bond { .. } => (0.4..=12.0).contains(&value),
        InternalConstraint::Angle { .. } => (15.0..=179.5).contains(&value),
        InternalConstraint::Dihedral { .. } => f64::is_finite(value),
    };
    if !(valid(start) && valid(end)) {
        return Err(format!(
            "Scan endpoint {end:.3} {unit} is outside the {} editing range.",
            coordinate.label()
        ));
    }
    let mut options = options_for(structure, config);
    options.internal_constraints = frozen_targets(structure, &scan.atoms)?;
    let canceled = || cancel.is_cancelled() || is_canceled(Some(cancel_flag));

    let ((frames, converged), engine, fallback_note) =
        with_selected_potential(structure, config, cancel, cancel_flag, |potential| {
            // Restart at the original structure if an engine fails so energies in
            // a single profile always come from the same potential.
            let mut work = structure.clone();
            let mut options = options.clone();
            let mut e0 = None;
            let mut converged = true;
            let mut frames = Vec::with_capacity(usize::from(steps) + 1);
            for i in 0..=steps {
                let value = start + f64::from(i) * increment;
                if i > 0 && !coordinate.seed(&mut work, value, CoordMoveMode::Group) {
                    coordinate.seed(&mut work, value, CoordMoveMode::Atom);
                }
                options.internal_constraints.push(coordinate.at(value));
                let (mut frame, point_converged) =
                    relax_point(potential, &work, &options, canceled).map_err(|err| {
                        if err == "Canceled" {
                            err
                        } else {
                            format!("Scan point {} ({value:.3} {unit}): {err}", i + 1)
                        }
                    })?;
                options.internal_constraints.pop();
                for (atom, &xyz) in work.atoms.iter_mut().zip(&frame.coords) {
                    atom.xyz = xyz;
                }
                let error = coordinate.value(&work)? - value;
                let error = if matches!(coordinate, InternalConstraint::Dihedral { .. }) {
                    (error + 180.0).rem_euclid(360.0) - 180.0
                } else {
                    error
                };
                if error.abs() > 1e-6 {
                    return Err(format!(
                        "Scan point {} left the target {}. Check periodic images.",
                        i + 1,
                        coordinate.label()
                    ));
                }
                converged &= point_converged;
                frame.delta_e_ev = frame
                    .energy_ev
                    .map(|energy| energy - *e0.get_or_insert(energy));
                frame.scan_value = Some(value);
                frame.scan_unit = Some(unit.into());
                frame.point_converged = Some(point_converged);
                frames.push(frame);
            }
            Ok((frames, converged))
        })?;
    let executed_backend = match fallback_note {
        Some(note) => format!("{engine} · Wilson-B / SHAKE ({note})"),
        None => format!("{engine} · Wilson-B / SHAKE"),
    };
    Ok(super::ComputeResult {
        executed_backend,
        target_engine: engine,
        task: ComputeTask::GeometryOpt,
        fmax_target: options.level.criteria().max_gradient * EV_PER_ANG_PER_HA_BOHR,
        smax_target_gpa: None,
        fmax_is_component: true,
        converged,
        active_frame: 0,
        applied_frame: None,
        frames,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
    })
}

/// Runs native conformer search using the best available potential (MLIP / xTB / ForceField / Local).
pub(in super::super) fn run_conformer_search_cancellable(
    structure: &Structure,
    config: &ComputeConfig,
    conf_cfg: super::super::ensemble::ConformerConfig,
    force_local: bool,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &AtomicBool,
) -> Result<
    (
        super::ComputeResult,
        super::super::ensemble::ConformerEnsemble,
    ),
    String,
> {
    if force_local {
        let mut local = LocalPotential {
            structure: working_copy(structure),
            cancel: Some(cancel_flag),
        };
        return super::super::ensemble::run_conformer_search_with_potential(
            structure,
            &mut local,
            &conf_cfg,
            "Local Preview (Harmonic+LJ)".into(),
            Some(cancel_flag),
        );
    }
    let ((mut result, mut ensemble), engine, fallback_note) = if config.family
        == BackendFamily::ForceField
    {
        let (res, engine) = with_classical_or_local(structure, config, Some(cancel_flag), |pot| {
            super::super::ensemble::run_conformer_search_with_potential(
                structure,
                pot,
                &conf_cfg,
                config.target_engine_label(structure),
                Some(cancel_flag),
            )
        })?;
        (res, engine, None)
    } else {
        with_best_potential(structure, config, cancel, cancel_flag, |pot| {
            super::super::ensemble::run_conformer_search_with_potential(
                structure,
                pot,
                &conf_cfg,
                config.target_engine_label(structure),
                Some(cancel_flag),
            )
        })?
    };
    let label = match fallback_note {
        Some(note) => format!("{engine} ({note})"),
        None => engine,
    };
    result.executed_backend = format!("{label} · Conformers");
    result.target_engine = label.clone();
    ensemble.backend_label = label;
    Ok((result, ensemble))
}

/// Runs native Climbing-Image NEB using the best available potential (MLIP / xTB / ForceField / Local).
pub(in super::super) fn run_neb_cancellable(
    reactant: &Structure,
    product: &Structure,
    config: &ComputeConfig,
    neb_cfg: super::super::ensemble::NebConfig,
    force_local: bool,
    cancel: &reshiki_xtb_worker::client::Cancel,
    cancel_flag: &AtomicBool,
) -> Result<(super::ComputeResult, super::super::ensemble::NebPathSummary), String> {
    if force_local {
        let mut local = LocalPotential {
            structure: working_copy(reactant),
            cancel: Some(cancel_flag),
        };
        return super::super::ensemble::run_neb_with_potential(
            reactant,
            product,
            &mut local,
            &neb_cfg,
            "Local Preview (Harmonic+LJ)".into(),
            Some(cancel_flag),
        );
    }
    let ((mut result, mut summary), engine, fallback_note) = if config.family
        == BackendFamily::ForceField
    {
        let (res, engine) = with_classical_or_local(reactant, config, Some(cancel_flag), |pot| {
            super::super::ensemble::run_neb_with_potential(
                reactant,
                product,
                pot,
                &neb_cfg,
                config.target_engine_label(reactant),
                Some(cancel_flag),
            )
        })?;
        (res, engine, None)
    } else {
        with_best_potential(reactant, config, cancel, cancel_flag, |pot| {
            super::super::ensemble::run_neb_with_potential(
                reactant,
                product,
                pot,
                &neb_cfg,
                config.target_engine_label(reactant),
                Some(cancel_flag),
            )
        })?
    };
    let label = match fallback_note {
        Some(note) => format!("{engine} ({note})"),
        None => engine,
    };
    result.executed_backend = format!("{label} · CI-NEB");
    result.target_engine = label.clone();
    summary.backend_label = label;
    Ok((result, summary))
}
