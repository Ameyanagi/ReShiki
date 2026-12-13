//! Harmonic bonds and short-range repulsion for the Local Preview engine.
use super::super::structure::{add3, cross3, dot3};
#[cfg(target_arch = "wasm32")]
use super::BROWSER_CONSTRAINT_ERROR;
use super::{
    BackendFamily, CONSTRAINT_TASK_ERROR, ComputeConfig, ComputeResult, ComputeTask, Lattice,
    MlipModel, Pressure, Structure, TrajectoryFrame, element_info, has_frozen_internal, len3,
    run_constrained_opt_cancellable, scale3, sub3,
};

/// Resolve the same image network used for drawing before the first force
/// evaluation. Keep it fixed while the optimizer moves the atoms.
pub(super) fn working_copy(original: &Structure) -> Structure {
    let mut work = original.clone();
    work.store_periodic_bonds();
    work
}

fn ideal_bond_length(e1: &str, e2: &str, order: u8) -> f64 {
    match (e1, e2) {
        ("Pb", "I") | ("I", "Pb") => 3.145,
        ("Na", "Cl") | ("Cl", "Na") => 2.820,
        ("Ti", "O") | ("O", "Ti") => 1.960,
        ("Si", "Si") => 2.352,
        ("Pt", "Pt") => 2.775,
        ("Pt", "C") | ("C", "Pt") => 1.860,
        ("C", "O") | ("O", "C") if order == 3 => 1.150,
        ("C", "O") | ("O", "C") if order == 2 => 1.220,
        _ => {
            let ra = f64::from(element_info(e1).1);
            let rb = f64::from(element_info(e2).1);
            let shrink = match order {
                2 => 0.89,
                3 => 0.81,
                _ => 1.0,
            };
            (ra + rb) * shrink
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum CellMotion {
    Fixed,
    Bulk,
    Slab,
}

impl CellMotion {
    fn for_task(task: ComputeTask, is_slab: bool) -> Self {
        match task {
            ComputeTask::CellOpt if is_slab => Self::Slab,
            ComputeTask::CellOpt => Self::Bulk,
            _ => Self::Fixed,
        }
    }

    /// Only a and b change length in a slab. Exclude the displacement
    /// along the fixed c vector from the derivative with respect to strain.
    fn pair_virial(self, cell: Option<Lattice>, delta: [f64; 3], force: [f64; 3]) -> f64 {
        let mut strained = delta;
        if self == Self::Slab
            && let Some(cell) = cell
            && let Some(frac) = cell.fractional(delta)
        {
            strained = sub3(delta, scale3(cell.vectors[2], frac[2]));
        }
        -dot3(strained, force)
    }
}

struct PotentialEval {
    motion: CellMotion,
    bonded_pairs: std::collections::HashSet<(usize, usize)>,
    forces: Vec<[f64; 3]>,
    energy: f64,
    virial: f64,
    next_i: usize,
    next_j: usize,
}

impl PotentialEval {
    fn begin(structure: &Structure, motion: CellMotion) -> Self {
        let n = structure.atoms.len();
        let mut forces = vec![[0.0_f64; 3]; n];
        let mut energy = 0.0_f64;
        let mut virial = 0.0_f64;

        let mut bonded_pairs = std::collections::HashSet::new();
        for (bond, image) in structure.bonded_images() {
            let (Some(a), Some(b)) = (structure.atoms.get(bond.a), structure.atoms.get(bond.b))
            else {
                continue;
            };
            let (lo, hi) = if bond.a < bond.b {
                (bond.a, bond.b)
            } else {
                (bond.b, bond.a)
            };
            bonded_pairs.insert((lo, hi));
            let r0 = ideal_bond_length(&a.element, &b.element, bond.order);
            // Imported crystals identify every image explicitly. A direct
            // bond and a crossing of the same pair are different springs.
            let d = match (structure.cell, image) {
                (Some(cell), Some(offset)) => {
                    add3(sub3(b.xyz, a.xyz), cell.cartesian(offset.map(f64::from)))
                }
                (Some(cell), None) => cell.minimum_image(a.xyz, b.xyz),
                (None, _) => sub3(b.xyz, a.xyz),
            };
            let r = len3(d).max(1e-4);
            let dr = r - r0;
            let k = if a.element == "Pt" && b.element == "Pt" {
                8.0
            } else {
                match bond.order {
                    3 => 18.0,
                    2 => 14.0,
                    _ => 10.0,
                }
            };
            energy += 0.5 * k * dr * dr;
            let f_mag = k * dr;
            let f_vec = scale3(d, f_mag / r);
            virial += motion.pair_virial(structure.cell, d, f_vec);
            if let Some(fa) = forces.get_mut(bond.a) {
                *fa = add3(*fa, f_vec);
            }
            if let Some(fb) = forces.get_mut(bond.b) {
                *fb = sub3(*fb, f_vec);
            }
        }

        Self {
            motion,
            bonded_pairs,
            forces,
            energy,
            virial,
            next_i: 0,
            next_j: 1,
        }
    }

    /// Evaluates at most `max_pairs` non-bonded atom pairs, returning `true` when complete.
    fn advance(&mut self, structure: &Structure, max_pairs: usize) -> bool {
        let n = structure.atoms.len();
        let image =
            reshiki::materials3d::minimum_image_search(structure.cell.map(|cell| cell.vectors));
        let mut checked = 0usize;
        while self.next_i < n {
            let i = self.next_i;
            let Some(ai) = structure.atoms.get(i) else {
                self.next_i += 1;
                self.next_j = self.next_i + 1;
                continue;
            };
            let ri = f64::from(element_info(&ai.element).1);
            let mut j = self.next_j.max(i + 1);
            while j < n {
                checked += 1;
                if !self.bonded_pairs.contains(&(i, j))
                    && let Some(aj) = structure.atoms.get(j)
                {
                    let rj = f64::from(element_info(&aj.element).1);
                    let d = image(sub3(aj.xyz, ai.xyz));
                    let r = len3(d).max(0.55);
                    // Smooth C1 Weeks-Chandler-Andersen (WCA) short-range steric repulsion (zero beyond r_cut).
                    let sigma = (ri + rj) * 0.78;
                    let r_cut = sigma * 1.122_462_048; // 2^(1/6) * sigma
                    if r < r_cut {
                        let sr = sigma / r;
                        let sr6 = sr.powi(6);
                        let sr12 = sr6 * sr6;
                        let eps = 0.04_f64;
                        self.energy += 4.0 * eps * (sr12 - sr6) + eps;
                        let d_e_dr = 4.0 * eps * (-12.0 * sr12 + 6.0 * sr6) / r;
                        let f_vec = scale3(d, d_e_dr / r);
                        self.virial += self.motion.pair_virial(structure.cell, d, f_vec);
                        if let Some(fi) = self.forces.get_mut(i) {
                            *fi = add3(*fi, f_vec);
                        }
                        if let Some(fj) = self.forces.get_mut(j) {
                            *fj = sub3(*fj, f_vec);
                        }
                    }
                }
                j += 1;
                if checked >= max_pairs {
                    self.next_j = j;
                    return false;
                }
            }
            self.next_i += 1;
            self.next_j = self.next_i + 1;
        }
        true
    }

    fn finish(mut self, structure: &Structure) -> (f64, Vec<[f64; 3]>, f64) {
        // Zero forces on frozen atoms; remove rigid-body drift only when no atoms are anchored/frozen.
        let mut any_frozen = false;
        let mut free_count = 0usize;
        let mut net_f = [0.0_f64; 3];
        for (atom, f) in structure.atoms.iter().zip(&mut self.forces) {
            if atom.frozen {
                any_frozen = true;
                *f = [0.0, 0.0, 0.0];
            } else {
                free_count += 1;
                net_f = add3(net_f, *f);
            }
        }
        if !any_frozen && free_count > 1 {
            let drift = scale3(net_f, 1.0 / (free_count as f64));
            for (atom, f) in structure.atoms.iter().zip(&mut self.forces) {
                if !atom.frozen {
                    *f = sub3(*f, drift);
                }
            }
        }

        // Physical Harmonic + WCA strain energy with no per-element baseline offset.
        (self.energy, self.forces, self.virial)
    }
}

pub(super) fn is_canceled(cancel: Option<&std::sync::atomic::AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
}

pub(super) fn evaluate_potential_cancellable(
    structure: &Structure,
    motion: CellMotion,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(f64, Vec<[f64; 3]>, f64), String> {
    let mut eval = PotentialEval::begin(structure, motion);
    while !eval.advance(structure, 32_768) {
        if is_canceled(cancel) {
            return Err("Local preview canceled".into());
        }
    }
    Ok(eval.finish(structure))
}

#[cfg(target_arch = "wasm32")]
async fn evaluate_potential_async(
    structure: &Structure,
    motion: CellMotion,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<(f64, Vec<[f64; 3]>, f64), String> {
    let mut eval = PotentialEval::begin(structure, motion);
    while !eval.advance(structure, 16_384) {
        if is_canceled(cancel) {
            return Err("Local preview canceled".into());
        }
        crate::web::yield_now().await;
    }
    Ok(eval.finish(structure))
}

fn apply_trial_step(
    work: &mut Structure,
    prev_atoms: &[[f64; 3]],
    prev_cell: Option<Lattice>,
    forces: &[[f64; 3]],
    virial: f64,
    alpha: f64,
    motion: CellMotion,
) {
    for (atom, (prev_xyz, f)) in work.atoms.iter_mut().zip(prev_atoms.iter().zip(forces)) {
        if atom.frozen {
            atom.xyz = *prev_xyz;
            continue;
        }
        let flen = len3(*f);
        let raw_step = flen * alpha;
        let disp = if raw_step > 0.06 {
            scale3(*f, 0.06 / flen.max(1e-9))
        } else {
            scale3(*f, alpha)
        };
        atom.xyz = add3(*prev_xyz, disp);
    }
    if motion != CellMotion::Fixed
        && let Some(mut cell) = prev_cell
    {
        let strain = (virial * 0.0012 * (alpha / 0.022)).clamp(-0.02, 0.02);
        let factor = 1.0 + strain;
        let old = cell;
        let axes = if motion == CellMotion::Slab { 2 } else { 3 };
        for vec in cell.vectors.iter_mut().take(axes) {
            *vec = scale3(*vec, factor);
        }
        // Frozen sites follow cell strain at fixed fractional coordinates.
        for atom in &mut work.atoms {
            if let Some(frac) = old.fractional(atom.xyz) {
                atom.xyz = cell.cartesian(frac);
            }
        }
        work.cell = Some(cell);
    }
}

fn wrap_frame_coords(work: &Structure) -> Vec<[f64; 3]> {
    if let Some(cell) = work.cell {
        work.atoms
            .iter()
            .map(|a| {
                if a.frozen {
                    a.xyz
                } else {
                    cell.fractional(a.xyz).map_or(a.xyz, |f| {
                        cell.cartesian(f.map(|x| {
                            let w = x.rem_euclid(1.0);
                            if w > 0.999_999 { 0.0 } else { w }
                        }))
                    })
                }
            })
            .collect()
    } else {
        work.atoms.iter().map(|a| a.xyz).collect()
    }
}

const CELL_PRESSURE_TOL_GPA: f64 = 0.05;
const SLAB_PRESSURE_TOL_N_PER_M: f64 = 0.05;

fn local_pressure(s: &Structure, v: f64, is_slab: bool, task: ComputeTask) -> Option<Pressure> {
    let cell = s.cell?;
    if is_slab {
        // The in-plane strain derivative is defined only for CellOpt. Use
        // area so adding vacuum changes neither the readout nor convergence.
        if task != ComputeTask::CellOpt {
            return None;
        }
        let [a, b, _] = cell.vectors;
        let area = len3(cross3(a, b));
        return Some(Pressure::InPlaneNPerM(v / (2.0 * area) * 16.021_766_34));
    }
    Some(Pressure::CellGpa(v / (3.0 * cell.volume()) * 160.217_663_4))
}

fn local_cell_converged(s: &Structure, v: f64, is_slab: bool, task: ComputeTask) -> bool {
    if task != ComputeTask::CellOpt {
        return true;
    }
    match local_pressure(s, v, is_slab, task) {
        Some(Pressure::InPlaneNPerM(p)) => p.abs() <= SLAB_PRESSURE_TOL_N_PER_M,
        Some(Pressure::CellGpa(p)) => p.abs() <= CELL_PRESSURE_TOL_GPA,
        None => true,
    }
}

/// Run Local Preview on a working copy, using Wilson-B / SHAKE for frozen
/// coordinates and a backtracking line search for unconstrained relaxation.
#[cfg(test)]
pub(in super::super) fn run_local_calculation(
    original: &Structure,
    config: &ComputeConfig,
) -> ComputeResult {
    run_local_calculation_cancellable(original, config, None)
        .expect("uncanceled non-MD local calculation should succeed")
}

/// Cancellable variant of [`run_local_calculation`] safe to run on a background thread.
pub(in super::super) fn run_local_calculation_cancellable(
    original: &Structure,
    config: &ComputeConfig,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ComputeResult, String> {
    if config.task != ComputeTask::SinglePoint && has_frozen_internal(original) {
        if config.task != ComputeTask::GeometryOpt {
            return Err(CONSTRAINT_TASK_ERROR.into());
        }
        let local = ComputeConfig {
            family: BackendFamily::Mlip,
            mlip_model: MlipModel::LocalDemo,
            ..config.clone()
        };
        return run_constrained_opt_cancellable(
            original,
            &local,
            #[cfg(not(target_arch = "wasm32"))]
            &reshiki_xtb_worker::client::Cancel::default(),
            cancel.unwrap_or(&std::sync::atomic::AtomicBool::new(false)),
        );
    }
    if config.task == ComputeTask::MolecularDynamics {
        return Err(
            "NVT MD requires an external MLIP/xTB worker (not available in Local preview).".into(),
        );
    }
    if is_canceled(cancel) {
        return Err("Local preview canceled".into());
    }
    let mut work = working_copy(original);
    let is_slab = work.is_slab();
    let motion = CellMotion::for_task(config.task, is_slab);
    let fmax_target = config.fmax();
    let max_steps = config.max_steps();

    let (mut energy, mut forces, mut virial) =
        evaluate_potential_cancellable(&work, motion, cancel)?;
    let e0 = energy;
    let mut fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);

    let mut frames = vec![TrajectoryFrame {
        energy_ev: Some(energy),
        delta_e_ev: Some(0.0),
        fmax_ev_a: Some(fmax),
        fmax_comp_ev_a: None,
        pressure: local_pressure(&work, virial, is_slab, config.task),
        stress_max_gpa: None,
        temperature_k: None,
        time_fs: None,
        scan_value: None,
        scan_unit: None,
        point_converged: None,
        coords: work.atoms.iter().map(|a| a.xyz).collect(),
        cell: work.cell,
        forces: forces.clone(),
    }];

    if matches!(config.task, ComputeTask::GeometryOpt | ComputeTask::CellOpt) {
        // Gentle conservative step size keeps both ΔE and Fmax decaying smoothly without oscillation.
        let mut alpha = 0.022_f64;
        for _ in 1..=max_steps {
            if is_canceled(cancel) {
                return Err("Local preview canceled".into());
            }
            if fmax <= fmax_target && local_cell_converged(&work, virial, is_slab, config.task) {
                break;
            }
            let prev_atoms: Vec<[f64; 3]> = work.atoms.iter().map(|a| a.xyz).collect();
            let prev_cell = work.cell;
            let mut accepted = false;

            // Monotonic backtracking line search ensures energy does not increase.
            for _bt in 0..8 {
                if is_canceled(cancel) {
                    return Err("Local preview canceled".into());
                }
                apply_trial_step(
                    &mut work,
                    &prev_atoms,
                    prev_cell,
                    &forces,
                    virial,
                    alpha,
                    motion,
                );
                let (e_try, f_try, v_try) = evaluate_potential_cancellable(&work, motion, cancel)?;
                if e_try <= energy + 1e-9 {
                    energy = e_try;
                    forces = f_try;
                    virial = v_try;
                    fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
                    alpha = (alpha * 1.04).min(0.026);
                    accepted = true;
                    break;
                }
                alpha *= 0.5;
            }
            if !accepted {
                // Restore last accepted geometry and stop cleanly.
                for (atom, prev_xyz) in work.atoms.iter_mut().zip(prev_atoms) {
                    atom.xyz = prev_xyz;
                }
                work.cell = prev_cell;
                break;
            }
            frames.push(TrajectoryFrame {
                energy_ev: Some(energy),
                delta_e_ev: Some(energy - e0),
                fmax_ev_a: Some(fmax),
                fmax_comp_ev_a: None,
                pressure: local_pressure(&work, virial, is_slab, config.task),
                stress_max_gpa: None,
                temperature_k: None,
                time_fs: None,
                scan_value: None,
                scan_unit: None,
                point_converged: None,
                coords: wrap_frame_coords(&work),
                cell: work.cell,
                forces: forces.clone(),
            });
        }
    }

    let converged = config.task == ComputeTask::SinglePoint
        || (fmax <= fmax_target && local_cell_converged(&work, virial, is_slab, config.task));
    let target_engine = config.target_engine_label(original);
    let executed_backend = "Local Preview (Harmonic+LJ)".to_owned();
    let active_frame = frames.len().saturating_sub(1);

    Ok(ComputeResult {
        executed_backend,
        target_engine,
        task: config.task,
        fmax_target,
        smax_target_gpa: None,
        fmax_is_component: false,
        converged,
        frames,
        active_frame,
        applied_frame: None,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
    })
}

/// Cooperatively chunked async variant for the browser (`wasm32`) that yields
/// to the event loop between pair-evaluation chunks and optimization steps so
/// the UI stays responsive and accepts cancellation.
#[cfg(target_arch = "wasm32")]
pub(in super::super) async fn run_local_calculation_async(
    original: &Structure,
    config: &ComputeConfig,
    cancel: Option<&std::sync::atomic::AtomicBool>,
) -> Result<ComputeResult, String> {
    // The synchronous constrained optimizer cannot yield between pair evaluations.
    if config.task != ComputeTask::SinglePoint && has_frozen_internal(original) {
        return Err(BROWSER_CONSTRAINT_ERROR.into());
    }
    if config.task == ComputeTask::MolecularDynamics {
        return Err(
            "NVT MD requires an external MLIP/xTB worker (not available in Local preview).".into(),
        );
    }
    crate::web::after_paint().await;
    if is_canceled(cancel) {
        return Err("Local preview canceled".into());
    }
    let mut work = working_copy(original);
    let is_slab = work.is_slab();
    let motion = CellMotion::for_task(config.task, is_slab);
    let fmax_target = config.fmax();
    let max_steps = config.max_steps();

    let (mut energy, mut forces, mut virial) =
        evaluate_potential_async(&work, motion, cancel).await?;
    let e0 = energy;
    let mut fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);

    let mut frames = vec![TrajectoryFrame {
        energy_ev: Some(energy),
        delta_e_ev: Some(0.0),
        fmax_ev_a: Some(fmax),
        fmax_comp_ev_a: None,
        pressure: local_pressure(&work, virial, is_slab, config.task),
        stress_max_gpa: None,
        temperature_k: None,
        time_fs: None,
        scan_value: None,
        scan_unit: None,
        point_converged: None,
        coords: work.atoms.iter().map(|a| a.xyz).collect(),
        cell: work.cell,
        forces: forces.clone(),
    }];

    if matches!(config.task, ComputeTask::GeometryOpt | ComputeTask::CellOpt) {
        let mut alpha = 0.022_f64;
        for _ in 1..=max_steps {
            if is_canceled(cancel) {
                return Err("Local preview canceled".into());
            }
            if fmax <= fmax_target && local_cell_converged(&work, virial, is_slab, config.task) {
                break;
            }
            let prev_atoms: Vec<[f64; 3]> = work.atoms.iter().map(|a| a.xyz).collect();
            let prev_cell = work.cell;
            let mut accepted = false;

            for _bt in 0..8 {
                if is_canceled(cancel) {
                    return Err("Local preview canceled".into());
                }
                apply_trial_step(
                    &mut work,
                    &prev_atoms,
                    prev_cell,
                    &forces,
                    virial,
                    alpha,
                    motion,
                );
                let (e_try, f_try, v_try) = evaluate_potential_async(&work, motion, cancel).await?;
                if e_try <= energy + 1e-9 {
                    energy = e_try;
                    forces = f_try;
                    virial = v_try;
                    fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
                    alpha = (alpha * 1.04).min(0.026);
                    accepted = true;
                    break;
                }
                alpha *= 0.5;
            }
            if !accepted {
                for (atom, prev_xyz) in work.atoms.iter_mut().zip(prev_atoms) {
                    atom.xyz = prev_xyz;
                }
                work.cell = prev_cell;
                break;
            }
            frames.push(TrajectoryFrame {
                energy_ev: Some(energy),
                delta_e_ev: Some(energy - e0),
                fmax_ev_a: Some(fmax),
                fmax_comp_ev_a: None,
                pressure: local_pressure(&work, virial, is_slab, config.task),
                stress_max_gpa: None,
                temperature_k: None,
                time_fs: None,
                scan_value: None,
                scan_unit: None,
                point_converged: None,
                coords: wrap_frame_coords(&work),
                cell: work.cell,
                forces: forces.clone(),
            });
            crate::web::yield_now().await;
        }
    }

    let converged = config.task == ComputeTask::SinglePoint
        || (fmax <= fmax_target && local_cell_converged(&work, virial, is_slab, config.task));
    let target_engine = config.target_engine_label(original);
    let executed_backend = "Local Preview (Harmonic+LJ)".to_owned();
    let active_frame = frames.len().saturating_sub(1);

    Ok(ComputeResult {
        executed_backend,
        target_engine,
        task: config.task,
        fmax_target,
        smax_target_gpa: None,
        fmax_is_component: false,
        converged,
        frames,
        active_frame,
        applied_frame: None,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
    })
}
