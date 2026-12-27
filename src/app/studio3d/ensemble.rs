//! Native 3D Studio Conformer Search (torsion sampling + native optimization +
//! Kabsch RMSD deduplication + Boltzmann ensemble ranking) and Climbing-Image
//! Nudged Elastic Band (IDPP interpolation + CI-NEB barrier paths).

#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

use super::compute::{ComputeResult, ComputeTask, TrajectoryFrame, VibrationalMode};
use super::structure::{Lattice, Structure, add3, cross3, dot3, element_info, len3, scale3, sub3};
use reshiki_optimize::{
    Accuracy, KCAL_PER_HARTREE, Options as OptOptions, Potential, Status, optimize,
};
use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};

const BOHR_PER_ANG: f64 = 1.0 / 0.529_177_210_903;
const ANG_PER_BOHR: f64 = 0.529_177_210_903;
const EV_PER_HARTREE: f64 = 27.211_386_245_988;
const EV_PER_KCAL: f64 = EV_PER_HARTREE / KCAL_PER_HARTREE;

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = len3(v);
    if l > 1e-12 {
        scale3(v, 1.0 / l)
    } else {
        [0.0, 0.0, 0.0]
    }
}

fn rotate_around_axis(
    point: [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    angle_rad: f64,
) -> [f64; 3] {
    let v = sub3(point, origin);
    let c = angle_rad.cos();
    let s = angle_rad.sin();
    let k_dot_v = dot3(axis, v);
    let k_cross_v = cross3(axis, v);
    let rotated = add3(
        add3(scale3(v, c), scale3(k_cross_v, s)),
        scale3(axis, k_dot_v * (1.0 - c)),
    );
    add3(origin, rotated)
}

fn atomic_numbers(structure: &Structure) -> Vec<u8> {
    structure
        .atoms
        .iter()
        .map(|a| element_info(&a.element).0)
        .collect()
}

fn coords_to_bohr_flat(coords: &[[f64; 3]]) -> Vec<f64> {
    let mut out = Vec::with_capacity(coords.len() * 3);
    for &[x, y, z] in coords {
        out.push(x * BOHR_PER_ANG);
        out.push(y * BOHR_PER_ANG);
        out.push(z * BOHR_PER_ANG);
    }
    out
}

fn bohr_flat_to_coords(flat: &[f64]) -> Vec<[f64; 3]> {
    flat.as_chunks::<3>()
        .0
        .iter()
        .map(|&[x, y, z]| [x * ANG_PER_BOHR, y * ANG_PER_BOHR, z * ANG_PER_BOHR])
        .collect()
}

fn eval_angstrom(
    potential: &mut dyn Potential,
    coords: &[[f64; 3]],
) -> Result<(f64, Vec<[f64; 3]>), String> {
    let xyz_bohr = coords_to_bohr_flat(coords);
    let mut grad_bohr = vec![0.0_f64; xyz_bohr.len()];
    let e_ha = potential
        .evaluate(&xyz_bohr, &mut grad_bohr, Accuracy::Normal)
        .map_err(|e| format!("{e:?}"))?;
    let mut forces_ev_a = Vec::with_capacity(coords.len());
    // Force = -dE/dr; 1 Ha/bohr = EV_PER_HARTREE / ANG_PER_BOHR eV/Å.
    let f_scale = -(EV_PER_HARTREE / ANG_PER_BOHR);
    for &[gx, gy, gz] in grad_bohr.as_chunks::<3>().0 {
        forces_ev_a.push([gx * f_scale, gy * f_scale, gz * f_scale]);
    }
    Ok((e_ha, forces_ev_a))
}

fn heavy_rmsd_ang(structure: &Structure, a: &[[f64; 3]], b: &[[f64; 3]]) -> f64 {
    if !structure.conformer_heavy_fit() {
        return reshiki::materials3d::kabsch_align(a, b).map_or(f64::INFINITY, |fit| fit.rmsd_ang);
    }
    let heavy_a: Vec<[f64; 3]> = structure
        .atoms
        .iter()
        .zip(a)
        .filter_map(|(at, &p)| (at.element != "H").then_some(p))
        .collect();
    let heavy_b: Vec<[f64; 3]> = structure
        .atoms
        .iter()
        .zip(b)
        .filter_map(|(at, &p)| (at.element != "H").then_some(p))
        .collect();
    reshiki::materials3d::kabsch_align(&heavy_a, &heavy_b).map_or(f64::INFINITY, |fit| fit.rmsd_ang)
}

// ---------------------------------------------------------------------------
// Conformer Search & Boltzmann Ensemble
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(super) struct ConformerConfig {
    pub num_starts: usize,
    pub window_kcal: f64,
    pub rmsd_cutoff_ang: f64,
    pub temperature_k: f64,
}

impl Default for ConformerConfig {
    fn default() -> Self {
        Self {
            num_starts: 12,
            window_kcal: 10.0,
            rmsd_cutoff_ang: 0.30,
            temperature_k: 298.15,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConformerEntry {
    pub rank: usize,
    pub frame_index: usize,
    pub rel_kcal: f64,
    pub boltzmann_pct: f64,
    pub rmsd_to_best_ang: f64,
    pub converged: bool,
}

#[derive(Debug, Clone)]
pub struct ConformerEnsemble {
    pub backend_label: String,
    pub temperature_k: f64,
    pub rotatable_bonds: usize,
    pub generated_starts: usize,
    pub entries: Vec<ConformerEntry>,
}

#[derive(Debug, Clone)]
pub(super) struct RotatableBond {
    pub a: usize,
    pub b: usize,
    /// Indices of atoms on the `b` side of the cut bond (rotated together).
    pub side_b: Vec<usize>,
}

/// Finds all acyclic single bonds between two non-terminal heavy atoms.
pub(super) fn find_rotatable_bonds(structure: &Structure) -> Vec<RotatableBond> {
    let n = structure.atoms.len();
    if n < 4 {
        return Vec::new();
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for bond in &structure.bonds {
        if let Some(list) = adj.get_mut(bond.a) {
            list.push(bond.b);
        }
        if let Some(list) = adj.get_mut(bond.b) {
            list.push(bond.a);
        }
    }

    let mut out = Vec::new();
    for bond in &structure.bonds {
        if bond.order != 1 {
            continue;
        }
        let (Some(atom_a), Some(atom_b)) =
            (structure.atoms.get(bond.a), structure.atoms.get(bond.b))
        else {
            continue;
        };
        if atom_a.element == "H" || atom_b.element == "H" {
            continue;
        }
        let deg_a = adj.get(bond.a).map_or(0, Vec::len);
        let deg_b = adj.get(bond.b).map_or(0, Vec::len);
        if deg_a < 2 || deg_b < 2 {
            continue;
        }
        // BFS from `b` without traversing (a, b). If `a` is reached, bond is in a ring.
        let mut visited = vec![false; n];
        let mut queue = VecDeque::new();
        if let Some(slot) = visited.get_mut(bond.b) {
            *slot = true;
        }
        queue.push_back(bond.b);
        let mut cyclic = false;
        while let Some(u) = queue.pop_front() {
            if let Some(neighbors) = adj.get(u) {
                for &v in neighbors {
                    if (u == bond.b && v == bond.a) || (u == bond.a && v == bond.b) {
                        continue;
                    }
                    if v == bond.a {
                        cyclic = true;
                        break;
                    }
                    if let Some(seen) = visited.get_mut(v)
                        && !*seen
                    {
                        *seen = true;
                        queue.push_back(v);
                    }
                }
            }
            if cyclic {
                break;
            }
        }
        if cyclic {
            continue;
        }
        let side_b: Vec<usize> = visited
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| v.then_some(i))
            .collect();
        // Skip trivial symmetric methyl rotors (-CH3) when other heavy atoms exist on both sides?
        // Actually keep non-H-only rotors OR keep if at least one heavy substituent on both ends;
        // fallback below handles terminal -OH / -NH2 rotors (e.g. ethanol) which ARE real conformers!
        let heavy_on_b = side_b
            .iter()
            .filter(|&&i| i != bond.b && structure.atoms.get(i).is_some_and(|a| a.element != "H"))
            .count();
        let h_on_b = side_b
            .iter()
            .filter(|&&i| i != bond.b && structure.atoms.get(i).is_some_and(|a| a.element == "H"))
            .count();
        // Skip C-CH3 (3 identical H's on C) to avoid redundant C3 symmetry starts,
        // while keeping -OH, -SH, -NH2, and all heavy-heavy torsions.
        if heavy_on_b == 0 && atom_b.element == "C" && h_on_b == 3 {
            continue;
        }
        let heavy_on_a = (0..n)
            .filter(|&i| {
                i != bond.a
                    && !visited.get(i).copied().unwrap_or(false)
                    && structure.atoms.get(i).is_some_and(|a| a.element != "H")
            })
            .count();
        let h_on_a = (0..n)
            .filter(|&i| {
                i != bond.a
                    && !visited.get(i).copied().unwrap_or(false)
                    && structure.atoms.get(i).is_some_and(|a| a.element == "H")
            })
            .count();
        if heavy_on_a == 0 && atom_a.element == "C" && h_on_a == 3 {
            continue;
        }
        out.push(RotatableBond {
            a: bond.a,
            b: bond.b,
            side_b,
        });
    }
    out
}

fn has_severe_clash(structure: &Structure, coords: &[[f64; 3]]) -> bool {
    let n = structure.atoms.len();
    let mut bonded = vec![vec![false; n]; n];
    for b in &structure.bonds {
        if let Some(row) = bonded.get_mut(b.a)
            && let Some(slot) = row.get_mut(b.b)
        {
            *slot = true;
        }
        if let Some(row) = bonded.get_mut(b.b)
            && let Some(slot) = row.get_mut(b.a)
        {
            *slot = true;
        }
    }
    for i in 0..n {
        let (Some(ai), Some(&pi)) = (structure.atoms.get(i), coords.get(i)) else {
            continue;
        };
        let ri = f64::from(element_info(&ai.element).1);
        for j in (i + 1)..n {
            if bonded
                .get(i)
                .and_then(|r| r.get(j))
                .copied()
                .unwrap_or(false)
            {
                continue;
            }
            let (Some(aj), Some(&pj)) = (structure.atoms.get(j), coords.get(j)) else {
                continue;
            };
            let rj = f64::from(element_info(&aj.element).1);
            let min_d = 0.62 * (ri + rj);
            let d = sub3(pi, pj);
            if dot3(d, d) < min_d * min_d {
                return true;
            }
        }
    }
    false
}

/// Deterministic quasi-random torsion sampling (Halton-like angles around rotatable bonds).
pub(super) fn generate_conformer_starts(
    structure: &Structure,
    rotors: &[RotatableBond],
    count: usize,
) -> Vec<Vec<[f64; 3]>> {
    let base: Vec<[f64; 3]> = structure.atoms.iter().map(|a| a.xyz).collect();
    let target = count.clamp(2, 48);
    let mut starts = vec![base.clone()];
    if structure.atoms.len() < 3 {
        return starts;
    }

    // Standard staggered dihedral increments (degrees).
    const GRID_DEG: [f64; 6] = [60.0, 120.0, 180.0, -120.0, -60.0, 90.0];
    let golden = (1.0_f64 + 5.0_f64.sqrt()) * 0.5;

    let max_attempts = target * 4;
    for attempt in 1..=max_attempts {
        if starts.len() >= target {
            break;
        }
        let mut coords = base.clone();
        if rotors.is_empty() {
            // Rigid or cyclic system: apply gentle deterministic out-of-plane puckering kicks.
            let seed = attempt as f64;
            for (i, p) in coords.iter_mut().enumerate() {
                if structure.atoms.get(i).is_some_and(|a| a.frozen) {
                    continue;
                }
                let fi = (i + 1) as f64;
                p[0] += 0.14 * (seed * 1.7 + fi * golden).sin();
                p[1] += 0.14 * (seed * 2.3 + fi * 1.3).cos();
                p[2] += 0.18 * (seed * 1.1 + fi * 2.1).sin();
            }
        } else {
            for (r_idx, rotor) in rotors.iter().enumerate() {
                let (Some(&pa), Some(&pb)) = (coords.get(rotor.a), coords.get(rotor.b)) else {
                    continue;
                };
                let axis = norm3(sub3(pb, pa));
                if len3(axis) < 1e-6 {
                    continue;
                }
                let angle_deg = if rotors.len() == 1 {
                    360.0 * (attempt as f64) / (target as f64)
                } else {
                    let slot = (attempt + r_idx * 2 + (attempt / 3) * r_idx) % GRID_DEG.len();
                    let jitter =
                        ((attempt as f64 * golden + (r_idx as f64) * 0.73).fract() - 0.5) * 35.0;
                    GRID_DEG.get(slot).copied().unwrap_or(120.0) + jitter
                };
                let rad = angle_deg.to_radians();
                for &atom_idx in &rotor.side_b {
                    if atom_idx == rotor.b
                        || structure.atoms.get(atom_idx).is_some_and(|a| a.frozen)
                    {
                        continue;
                    }
                    if let Some(slot) = coords.get_mut(atom_idx) {
                        *slot = rotate_around_axis(*slot, pb, axis, rad);
                    }
                }
            }
        }
        if !has_severe_clash(structure, &coords) {
            starts.push(coords);
        }
    }
    starts
}

/// Runs conformer search using any `reshiki_optimize::Potential` (MMFF/UFF/xTB/MLIP/Local).
pub(super) fn run_conformer_search_with_potential(
    structure: &Structure,
    potential: &mut dyn Potential,
    config: &ConformerConfig,
    backend_label: String,
    cancel: Option<&AtomicBool>,
) -> Result<(ComputeResult, ConformerEnsemble), String> {
    if structure.atoms.len() < 2 {
        return Err("Conformer search needs at least 2 atoms.".into());
    }
    if structure.cell.is_some() {
        return Err(
            "Conformer search is for isolated molecules (switch off Periodic mode).".into(),
        );
    }

    let numbers = atomic_numbers(structure);
    let rotors = find_rotatable_bonds(structure);
    let starts = generate_conformer_starts(structure, &rotors, config.num_starts);
    let generated_starts = starts.len();

    let fixed_atoms: Vec<usize> = structure
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, a)| a.frozen.then_some(i))
        .collect();
    let opt_opts = OptOptions {
        max_steps: 80,
        fixed_atoms: fixed_atoms.clone(),
        ..OptOptions::default()
    };

    // Optimize each start and collect (energy_ha, coords_ang, fmax_ev_a, converged).
    let mut relaxed: Vec<(f64, Vec<[f64; 3]>, f64, bool)> = Vec::new();
    for start_coords in &starts {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("Conformer search canceled".into());
        }
        let xyz_bohr = coords_to_bohr_flat(start_coords);
        let mut last_fmax = 0.0_f64;
        let outcome = optimize(potential, &numbers, &xyz_bohr, &opt_opts, |step| {
            last_fmax = step.max_gradient * (EV_PER_HARTREE / ANG_PER_BOHR);
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        });
        match outcome.status {
            Status::Converged => {
                let coords_ang = bohr_flat_to_coords(&outcome.positions);
                relaxed.push((outcome.energy, coords_ang, last_fmax, true));
            }
            Status::MaxSteps => {
                let coords_ang = bohr_flat_to_coords(&outcome.positions);
                relaxed.push((outcome.energy, coords_ang, last_fmax, false));
            }
            Status::Cancelled => return Err("Conformer search canceled".into()),
            Status::Failed(_) | Status::ScfFailure(_) => {
                // Exclude failed / SCF-failed starts so unoptimized geometries never enter Boltzmann ranking.
            }
        }
    }

    if relaxed.is_empty() {
        return Err("No conformer candidates succeeded on the selected engine.".into());
    }

    relaxed.sort_by(|a, b| a.0.total_cmp(&b.0));
    let best_e = relaxed.first().map_or(0.0, |x| x.0);

    // Deduplicate by heavy-atom Kabsch RMSD and filter by energy window.
    let mut unique: Vec<(f64, Vec<[f64; 3]>, f64, bool)> = Vec::new();
    for cand in relaxed {
        let rel_kcal = (cand.0 - best_e) * KCAL_PER_HARTREE;
        if rel_kcal > config.window_kcal && !unique.is_empty() {
            continue;
        }
        let is_dup = unique.iter().any(|kept| {
            ((cand.0 - kept.0).abs() * KCAL_PER_HARTREE) < 0.15
                && heavy_rmsd_ang(structure, &cand.1, &kept.1) < config.rmsd_cutoff_ang
        });
        if !is_dup {
            unique.push(cand);
        }
    }

    let all_converged = unique.iter().all(|x| x.3);
    let energies_ha: Vec<f64> = unique.iter().map(|x| x.0).collect();
    let weights =
        reshiki_optimize::conformers::boltzmann_weights(&energies_ha, config.temperature_k)
            .unwrap_or_else(|_| vec![1.0 / (energies_ha.len().max(1) as f64); energies_ha.len()]);

    let best_coords = unique.first().map(|x| x.1.as_slice()).unwrap_or(&[]);

    let mut entries = Vec::with_capacity(unique.len());
    let mut frames = Vec::with_capacity(unique.len());
    for (i, ((e_ha, coords, fmax, converged), &w)) in unique.iter().zip(&weights).enumerate() {
        let rel_kcal = (*e_ha - best_e) * KCAL_PER_HARTREE;
        let rel_ev = (*e_ha - best_e) * EV_PER_HARTREE;
        let rmsd = if i == 0 {
            0.0
        } else {
            heavy_rmsd_ang(structure, coords, best_coords)
        };
        // Superpose every conformer onto the lowest-energy conformer so browsing is visually rock-steady,
        // unless atoms are frozen (in which case preserve exact frozen coordinates).
        let display_coords = if i == 0 || !fixed_atoms.is_empty() {
            coords.clone()
        } else {
            reshiki::materials3d::kabsch_align(coords, best_coords)
                .map_or_else(|| coords.clone(), |fit| fit.aligned)
        };
        entries.push(ConformerEntry {
            rank: i + 1,
            frame_index: i,
            rel_kcal,
            boltzmann_pct: w * 100.0,
            rmsd_to_best_ang: rmsd,
            converged: *converged,
        });
        frames.push(TrajectoryFrame {
            energy_ev: Some(*e_ha * EV_PER_HARTREE),
            delta_e_ev: Some(rel_ev),
            fmax_ev_a: Some(*fmax),
            fmax_comp_ev_a: Some(*fmax),
            coords: display_coords,
            ..TrajectoryFrame::default()
        });
    }

    let result = ComputeResult {
        executed_backend: format!("{backend_label} · Conformers"),
        target_engine: backend_label.clone(),
        task: ComputeTask::Conformers,
        fmax_target: 0.05,
        smax_target_gpa: None,
        fmax_is_component: false,
        converged: all_converged,
        frames,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
        active_frame: 0,
        applied_frame: None,
    };

    let ensemble = ConformerEnsemble {
        backend_label,
        temperature_k: config.temperature_k,
        rotatable_bonds: rotors.len(),
        generated_starts,
        entries,
    };

    Ok((result, ensemble))
}

/// Formats all conformers in a `ComputeResult` + `ConformerEnsemble` as a multi-frame XYZ string.
pub(super) fn format_conformer_multixyz(
    structure: &Structure,
    result: &ComputeResult,
    ensemble: &ConformerEnsemble,
) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let atoms = if structure.conformer_heavy_fit() {
        "heavy atoms"
    } else {
        "all atoms"
    };
    let energy = if result.is_local_preview() {
        "preview strain"
    } else {
        "energy"
    };
    for entry in &ensemble.entries {
        let Some(frame) = result.frames.get(entry.frame_index) else {
            continue;
        };
        let status = if entry.converged {
            "converged"
        } else {
            "step limit reached"
        };
        let _ = writeln!(
            out,
            "{}\nConformer #{} | dE = {:+.2} kcal/mol | Pop = {:.1}% ({energy} weights at {} K) | RMSD = {:.3} A ({atoms} vs #1) | {} | {status}",
            structure.atoms.len(),
            entry.rank,
            entry.rel_kcal,
            entry.boltzmann_pct,
            ensemble.temperature_k,
            entry.rmsd_to_best_ang,
            ensemble.backend_label,
        );
        for (atom, [x, y, z]) in structure.atoms.iter().zip(&frame.coords) {
            let _ = writeln!(
                out,
                "{:<2} {x:>12.6} {y:>12.6} {z:>12.6}",
                atom.xyz_species()
            );
        }
    }
    out
}

// ---------------------------------------------------------------------------
// NEB / Transition-State Reaction Path (IDPP Interpolation + CI-NEB)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub(super) struct NebConfig {
    pub num_images: usize,
    pub spring_ev_a2: f64,
    pub max_steps: usize,
    pub fmax_target_ev_a: f64,
}

impl Default for NebConfig {
    fn default() -> Self {
        Self {
            num_images: 9,
            spring_ev_a2: 1.5,
            max_steps: 45,
            fmax_target_ev_a: 0.08,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NebPathSummary {
    pub backend_label: String,
    pub ts_image: usize,
    /// The modes belong to the refined 2D saddle. A saved NEB image can differ.
    pub(super) mode_saddle: Option<std::sync::Arc<TrajectoryFrame>>,
    /// A saved interior guess is usable independently of the energy profile.
    pub(super) saved_ts_guess: bool,
    pub reaction_energy_kcal: f64,
    /// Empty for geometry-only paths. Those have no barrier or reaction energy to display.
    pub energies_kcal: Vec<f64>,
    pub arc_lengths_a: Vec<f64>,
    pub is_idpp_only: bool,
}

impl NebPathSummary {
    /// Both barrier estimates must come from one image above both endpoints.
    /// Clamping each direction separately can contradict the reaction energy.
    pub(super) fn barriers_kcal(&self) -> Option<(f64, f64)> {
        let candidate = self.energies_kcal.get(self.ts_image)?;
        let forward = candidate - self.energies_kcal.first()?;
        let reverse = candidate - self.energies_kcal.last()?;
        (forward > 0.0 && reverse > 0.0).then_some((forward, reverse))
    }

    pub(super) fn has_ts_guess(&self) -> bool {
        self.saved_ts_guess || self.barriers_kcal().is_some()
    }

    pub(super) fn barrier_label(&self) -> String {
        match self.barriers_kcal() {
            Some((forward, _)) => format!("Estimated barrier {forward:.1} kcal/mol"),
            None if self.energies_kcal.is_empty() => "Geometry only".into(),
            None => "No barrier estimate".into(),
        }
    }

    /// CI-NEB selects the highest *interior* image. An imported IRC may
    /// instead point at a saved geometry, independent of its energy.
    pub(super) fn target_label(&self) -> String {
        let number = self.ts_image + 1;
        if self.is_idpp_only {
            return format!("IDPP midpoint · Image {number}");
        }
        if let [_, interior @ .., _] = self.energies_kcal.as_slice()
            && self.ts_image > 0
            && let Some(energy) = interior.get(self.ts_image - 1)
            && interior.iter().all(|e| e <= energy)
        {
            return format!("Highest interior image {number}");
        }
        format!("Saved path · Image {number}")
    }

    pub(super) fn energy_label(&self, index: usize, precision: usize) -> String {
        self.energies_kcal
            .get(index)
            .map_or_else(|| "—".into(), |e| format!("{e:+.precision$} kcal/mol"))
    }
}

pub(super) type EndpointCoords = (Vec<[f64; 3]>, Vec<[f64; 3]>);

/// Preflight the saved pair and the structure that will display the path.
pub(super) fn validate_neb_endpoints(
    working: &Structure,
    reactant: &Structure,
    product: &Structure,
) -> Result<(), String> {
    validate_endpoints_match_working(working, reactant)?;
    validate_and_align_endpoints(reactant, product)?;
    Ok(())
}

fn same_fixed_cell(a: Lattice, b: Lattice) -> bool {
    a.vectors
        .iter()
        .zip(b.vectors)
        .all(|(&u, v)| len3(sub3(u, v)) <= 1e-3)
}

pub(super) fn validate_and_align_endpoints(
    reactant: &Structure,
    product: &Structure,
) -> Result<EndpointCoords, String> {
    if reactant.atoms.len() < 2 {
        return Err("Reactant needs at least 2 atoms.".into());
    }
    if reactant.atoms.len() != product.atoms.len() {
        return Err(format!(
            "Atom count mismatch: Reactant has {}, Product has {}.",
            reactant.atoms.len(),
            product.atoms.len()
        ));
    }
    for (i, (ra, pa)) in reactant.atoms.iter().zip(&product.atoms).enumerate() {
        if ra.element != pa.element {
            return Err(format!(
                "Element mismatch at atom #{}: Reactant has {}, Product has {}.",
                i + 1,
                ra.element,
                pa.element
            ));
        }
        if ra.isotope != pa.isotope {
            return Err(format!(
                "Isotope mismatch at atom #{} ({}). Check the Product isotope and atom order.",
                i + 1,
                ra.element
            ));
        }
    }
    let r_charge = reactant.total_charge();
    let p_charge = product.total_charge();
    if r_charge != p_charge {
        return Err(format!(
            "Reactant ({r_charge:+}) and Product ({p_charge:+}) must have the same total charge. Correct the charges and capture the changed endpoint again."
        ));
    }
    if reactant.cell.is_some() != product.cell.is_some() {
        return Err(
            "Reactant and Product must both be periodic or both be non-periodic for NEB.".into(),
        );
    }
    if let (Some(rc), Some(pc)) = (reactant.cell, product.cell)
        && !same_fixed_cell(rc, pc)
    {
        return Err(
            "Reactant and Product must share the same unit cell for fixed-cell NEB.".into(),
        );
    }
    let r_coords: Vec<[f64; 3]> = reactant.atoms.iter().map(|a| a.xyz).collect();
    let mut p_coords: Vec<[f64; 3]> = product.atoms.iter().map(|a| a.xyz).collect();

    // Frozen atoms define a Cartesian reference. Fitting the whole molecule would
    // move them even when the supplied sites coincide exactly.
    let mut fixed = false;
    for (i, (atom, p)) in reactant.atoms.iter().zip(&mut p_coords).enumerate() {
        if !atom.frozen {
            continue;
        }
        fixed = true;
        if len3(sub3(atom.xyz, *p)) > 1e-6 {
            return Err(format!(
                "Frozen atom #{} moves in Product. Match its coordinates or unfreeze it and capture Reactant again.",
                i + 1
            ));
        }
        *p = atom.xyz;
    }

    // Exclude rigid copies even when pins prevent rotating the actual product.
    // In a fixed cell a displacement into another image can be a diffusion path.
    let same = if reactant.cell.is_none() {
        let fit = reshiki::materials3d::kabsch_align(&p_coords, &r_coords)
            .ok_or("Could not align the NEB endpoint coordinates.")?;
        if !fixed {
            p_coords = fit.aligned;
        }
        fit.max_deviation_ang <= 1e-6
    } else {
        r_coords
            .iter()
            .zip(&p_coords)
            .all(|(&r, &p)| len3(sub3(r, p)) <= 1e-6)
    };
    if same {
        return Err(
            "Reactant and Product have the same geometry. Choose a different endpoint.".into(),
        );
    }
    Ok((r_coords, p_coords))
}

/// Ensures saved NEB endpoints match the current working structure's atom ordering and periodicity.
pub(super) fn validate_endpoints_match_working(
    working: &Structure,
    reactant: &Structure,
) -> Result<(), String> {
    if working.atoms.len() != reactant.atoms.len() {
        return Err(format!(
            "This tab has {} atoms and the reactant has {}. Open the pair in a new tab.",
            working.atoms.len(),
            reactant.atoms.len()
        ));
    }
    for (i, (wa, ra)) in working.atoms.iter().zip(&reactant.atoms).enumerate() {
        if wa.element != ra.element {
            return Err(format!(
                "Atom #{} is {} here and {} in the reactant. Open the pair in a new tab.",
                i + 1,
                wa.element,
                ra.element
            ));
        }
        if wa.isotope != ra.isotope {
            return Err(format!(
                "Isotope mismatch at atom #{} ({}). Check the Reactant isotope and atom order.",
                i + 1,
                wa.element
            ));
        }
    }
    let charge = working.total_charge();
    let r_charge = reactant.total_charge();
    if charge != r_charge {
        return Err(format!(
            "Working structure ({charge:+}) and Reactant ({r_charge:+}) have different total charges. Restore the working charge or capture matching endpoints."
        ));
    }
    if working.cell.is_some() != reactant.cell.is_some() {
        return Err(
            "The working structure and reactant differ in periodicity. Open the pair in a new tab."
                .into(),
        );
    }
    if let (Some(wc), Some(rc)) = (working.cell, reactant.cell)
        && !same_fixed_cell(wc, rc)
    {
        return Err(
            "The working cell differs from the reactant cell. Open the pair in a new tab.".into(),
        );
    }
    Ok(())
}

/// Approximate Image-Dependent Pair Potential interpolation (Smidstrup et al., JCP 2014).
/// Relax each interior image toward its interpolated pair distances to reduce close contacts.
pub(super) fn interpolate_idpp_path(
    reactant: &Structure,
    product: &Structure,
    num_images: usize,
    cancel: Option<&AtomicBool>,
) -> Result<Vec<Vec<[f64; 3]>>, String> {
    let check_cancel = || {
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            Err("NEB calculation canceled")
        } else {
            Ok(())
        }
    };
    check_cancel()?;
    let n_img = num_images.clamp(5, 19);
    let (r_coords, p_coords) = validate_and_align_endpoints(reactant, product)?;
    let n = r_coords.len();

    // Linearly interpolated initial band.
    let mut images: Vec<Vec<[f64; 3]>> = (0..n_img)
        .map(|k| {
            let t = (k as f64) / ((n_img - 1) as f64);
            r_coords
                .iter()
                .zip(&p_coords)
                .zip(&reactant.atoms)
                .map(|((&r, &p), atom)| {
                    if atom.frozen {
                        r
                    } else {
                        add3(scale3(r, 1.0 - t), scale3(p, t))
                    }
                })
                .collect()
        })
        .collect();

    // Use periodic images for pair interactions only. The unwrapped Cartesian
    // endpoints above specify the direction and length of a diffusion hop.
    let nearest = reshiki::materials3d::minimum_image_search(reactant.cell.map(|c| c.vectors));
    // Reuse a single upper triangle of target distances across interior images.
    let mut targets = vec![Vec::<f64>::new(); n];
    for (k, img) in images.iter_mut().enumerate().take(n_img - 1).skip(1) {
        let t = (k as f64) / ((n_img - 1) as f64);
        let pairs = r_coords.iter().zip(&p_coords);
        for (i, ((&r, &p), row)) in pairs.clone().zip(&mut targets).enumerate() {
            check_cancel()?;
            row.clear();
            row.extend(pairs.clone().skip(i + 1).map(|(&rj, &pj)| {
                (1. - t) * len3(nearest(sub3(rj, r))) + t * len3(nearest(sub3(pj, p)))
            }));
        }
        for _iter in 0..40 {
            let mut forces = vec![[0.0_f64; 3]; n];
            let mut max_f = 0.0_f64;
            for (i, (&pi, row)) in img.iter().zip(&targets).enumerate() {
                check_cancel()?;
                for ((j, &pj), &target_d) in img.iter().enumerate().skip(i + 1).zip(row) {
                    let diff = nearest(sub3(pj, pi));
                    let cur_d = len3(diff).max(0.15);
                    let w = 1.0 / cur_d.powi(4);
                    // Derivative of 0.5 * w * (cur_d - target_d)^2 (keeping weight locally constant).
                    let f_mag = w * (cur_d - target_d);
                    let fv = scale3(diff, f_mag / cur_d);
                    if let Some(fi) = forces.get_mut(i) {
                        *fi = add3(*fi, fv);
                    }
                    if let Some(fj) = forces.get_mut(j) {
                        *fj = sub3(*fj, fv);
                    }
                }
            }
            for (atom, f) in reactant.atoms.iter().zip(&forces) {
                if !atom.frozen {
                    max_f = max_f.max(len3(*f));
                }
            }
            if max_f < 1e-3 {
                break;
            }
            let step = (0.04 / max_f.max(0.2)).min(0.05);
            for (i, (pos, &f)) in img.iter_mut().zip(&forces).enumerate() {
                if reactant.atoms.get(i).is_some_and(|a| a.frozen) {
                    continue;
                }
                *pos = add3(*pos, scale3(f, step));
            }
        }
    }

    // At an exact crossing the repulsion has no direction. Report the bad
    // image before evaluating its energy, including periodic coincidences.
    for (k, image) in images.iter().enumerate() {
        for (i, &a) in image.iter().enumerate() {
            check_cancel()?;
            for (j, &b) in image.iter().enumerate().skip(i + 1) {
                if len3(nearest(sub3(b, a))) <= 1e-6 {
                    return Err(format!(
                        "NEB image {}: atoms #{} and #{} overlap. Check atom order or adjust the endpoint coordinates.",
                        k + 1,
                        i + 1,
                        j + 1
                    ));
                }
            }
        }
    }
    Ok(images)
}

fn path_arc_lengths(images: &[Vec<[f64; 3]>]) -> Vec<f64> {
    let mut arcs = Vec::with_capacity(images.len());
    let mut acc = 0.0_f64;
    arcs.push(0.0);
    for pair in images.windows(2) {
        if let [prev, next] = pair {
            let sq: f64 = prev
                .iter()
                .zip(next)
                .map(|(&a, &b)| {
                    let d = sub3(b, a);
                    dot3(d, d)
                })
                .sum();
            acc += sq.sqrt();
            arcs.push(acc);
        }
    }
    arcs
}

fn flat_dot(a: &[[f64; 3]], b: &[[f64; 3]]) -> f64 {
    a.iter().zip(b).map(|(&x, &y)| dot3(x, y)).sum()
}

fn flat_norm(a: &[[f64; 3]]) -> f64 {
    flat_dot(a, a).sqrt()
}

fn flat_sub(a: &[[f64; 3]], b: &[[f64; 3]]) -> Vec<[f64; 3]> {
    a.iter().zip(b).map(|(&x, &y)| sub3(x, y)).collect()
}

fn improved_tangent(
    prev: &[[f64; 3]],
    cur: &[[f64; 3]],
    next: &[[f64; 3]],
    e_prev: f64,
    e_cur: f64,
    e_next: f64,
) -> Vec<[f64; 3]> {
    let tau_plus = flat_sub(next, cur);
    let tau_minus = flat_sub(cur, prev);
    let raw = if e_next > e_cur && e_cur > e_prev {
        tau_plus
    } else if e_prev > e_cur && e_cur > e_next {
        tau_minus
    } else {
        let de_max = (e_next - e_cur).abs().max((e_prev - e_cur).abs());
        let de_min = (e_next - e_cur).abs().min((e_prev - e_cur).abs());
        let (w_plus, w_minus) = if e_next > e_prev {
            (de_max, de_min)
        } else {
            (de_min, de_max)
        };
        tau_plus
            .iter()
            .zip(&tau_minus)
            .map(|(&tp, &tm)| add3(scale3(tp, w_plus), scale3(tm, w_minus)))
            .collect()
    };
    let n = flat_norm(&raw);
    if n > 1e-12 {
        raw.into_iter().map(|v| scale3(v, 1.0 / n)).collect()
    } else {
        let fallback = flat_sub(next, prev);
        let fn_ = flat_norm(&fallback).max(1e-12);
        fallback.into_iter().map(|v| scale3(v, 1.0 / fn_)).collect()
    }
}

/// IDPP interpolates coordinates without evaluating energies.
pub(super) fn build_idpp_preview(
    reactant: &Structure,
    product: &Structure,
    num_images: usize,
    cancel: Option<&AtomicBool>,
) -> Result<(ComputeResult, NebPathSummary), String> {
    let images = interpolate_idpp_path(reactant, product, num_images, cancel)?;
    let arcs = path_arc_lengths(&images);
    let n_img = images.len();
    let mid = n_img / 2;
    let frames: Vec<TrajectoryFrame> = images
        .into_iter()
        .map(|coords| TrajectoryFrame {
            coords,
            cell: reactant.cell,
            ..TrajectoryFrame::default()
        })
        .collect();

    let result = ComputeResult {
        executed_backend: "IDPP Path Preview".into(),
        target_engine: "IDPP".into(),
        task: ComputeTask::Neb,
        fmax_target: 0.08,
        smax_target_gpa: None,
        fmax_is_component: false,
        converged: false,
        frames,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
        active_frame: mid,
        applied_frame: None,
    };
    let summary = NebPathSummary {
        backend_label: "IDPP Interpolation".into(),
        ts_image: mid,
        mode_saddle: None,
        saved_ts_guess: false,
        reaction_energy_kcal: 0.0,
        energies_kcal: Vec::new(),
        arc_lengths_a: arcs,
        is_idpp_only: true,
    };
    Ok((result, summary))
}

/// Runs Climbing-Image NEB (Henkelman-Jónsson improved tangent + damped velocity Verlet)
/// over any native `reshiki_optimize::Potential`.
pub(super) fn run_neb_with_potential(
    reactant: &Structure,
    product: &Structure,
    potential: &mut dyn Potential,
    config: &NebConfig,
    backend_label: String,
    cancel: Option<&AtomicBool>,
) -> Result<(ComputeResult, NebPathSummary), String> {
    let mut images = interpolate_idpp_path(reactant, product, config.num_images, cancel)?;
    let n_img = images.len();
    let n_atoms = reactant.atoms.len();

    let mut energies_ha = vec![0.0_f64; n_img];
    let mut true_forces: Vec<Vec<[f64; 3]>> = vec![vec![[0.0; 3]; n_atoms]; n_img];

    // Evaluate endpoint energies once (endpoints stay fixed).
    let (e_first, f_first) = eval_angstrom(potential, images.first().ok_or("Empty band")?)?;
    let (e_last, f_last) = eval_angstrom(potential, images.last().ok_or("Empty band")?)?;
    if let Some(slot) = energies_ha.first_mut() {
        *slot = e_first;
    }
    if let Some(slot) = true_forces.first_mut() {
        *slot = f_first;
    }
    if let Some(slot) = energies_ha.last_mut() {
        *slot = e_last;
    }
    if let Some(slot) = true_forces.last_mut() {
        *slot = f_last;
    }

    let mut velocities: Vec<Vec<[f64; 3]>> = vec![vec![[0.0; 3]; n_atoms]; n_img];
    let mut converged = false;
    let dt = 0.08_f64;

    for step in 0..config.max_steps {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Err("NEB calculation canceled".into());
        }
        // Evaluate all interior images.
        for k in 1..(n_img - 1) {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err("NEB calculation canceled".into());
            }
            let Some(coords) = images.get(k) else {
                continue;
            };
            let (e_ha, forces) = eval_angstrom(potential, coords)?;
            if let Some(es) = energies_ha.get_mut(k) {
                *es = e_ha;
            }
            if let Some(fs) = true_forces.get_mut(k) {
                *fs = forces;
            }
        }

        // Identify highest-energy interior image for climbing image after initial 4 smoothing steps.
        let mut ts_idx = 1_usize;
        let mut ts_e = f64::NEG_INFINITY;
        for k in 1..(n_img - 1) {
            let e = energies_ha.get(k).copied().unwrap_or(f64::NEG_INFINITY);
            if e > ts_e {
                ts_e = e;
                ts_idx = k;
            }
        }
        let climb_active = step >= 4;

        // Compute NEB forces for every interior image.
        let mut neb_forces: Vec<Vec<[f64; 3]>> = vec![vec![[0.0; 3]; n_atoms]; n_img];
        let mut max_perp_force = 0.0_f64;

        for k in 1..(n_img - 1) {
            let (Some(prev), Some(cur), Some(next), Some(f_true)) = (
                images.get(k - 1),
                images.get(k),
                images.get(k + 1),
                true_forces.get(k),
            ) else {
                continue;
            };
            let e_prev = energies_ha.get(k - 1).copied().unwrap_or(0.0);
            let e_cur = energies_ha.get(k).copied().unwrap_or(0.0);
            let e_next = energies_ha.get(k + 1).copied().unwrap_or(0.0);
            let tau = improved_tangent(prev, cur, next, e_prev, e_cur, e_next);
            let f_dot_tau = flat_dot(f_true, &tau);

            let mut neb_f: Vec<[f64; 3]> = if climb_active && k == ts_idx {
                // Climbing image: invert true force component along tangent, no spring force.
                f_true
                    .iter()
                    .zip(&tau)
                    .map(|(&f, &t)| sub3(f, scale3(t, 2.0 * f_dot_tau)))
                    .collect()
            } else {
                let d_plus = flat_norm(&flat_sub(next, cur));
                let d_minus = flat_norm(&flat_sub(cur, prev));
                let f_spring = config.spring_ev_a2 * (d_plus - d_minus);
                f_true
                    .iter()
                    .zip(&tau)
                    .map(|(&f, &t)| add3(sub3(f, scale3(t, f_dot_tau)), scale3(t, f_spring)))
                    .collect()
            };

            // Fixed sites have zero tangent, but their physical forces still enter
            // QuickMin's velocity projection unless removed from the optimizer force.
            for (f, atom) in neb_f.iter_mut().zip(&reactant.atoms) {
                if atom.frozen {
                    *f = [0.0; 3];
                } else {
                    max_perp_force = max_perp_force.max(len3(*f));
                }
            }
            if let Some(slot) = neb_forces.get_mut(k) {
                *slot = neb_f;
            }
        }

        if max_perp_force <= config.fmax_target_ev_a && step >= 4 {
            converged = true;
            break;
        }
        // Stop before taking an unevaluated step so returned coordinates, energies,
        // forces, barriers, and ts_image always describe the exact same images.
        if step + 1 >= config.max_steps {
            break;
        }

        // QuickMin / damped velocity Verlet step on interior images.
        for k in 1..(n_img - 1) {
            let (Some(img), Some(vel), Some(nf)) =
                (images.get_mut(k), velocities.get_mut(k), neb_forces.get(k))
            else {
                continue;
            };
            let power = flat_dot(vel, nf);
            if power <= 0.0 {
                for v in vel.iter_mut() {
                    *v = [0.0; 3];
                }
            } else {
                let f_sq = flat_dot(nf, nf).max(1e-12);
                let proj = power / f_sq;
                for (v, &f) in vel.iter_mut().zip(nf) {
                    *v = scale3(f, proj);
                }
            }
            for (i, ((pos, v), &f)) in img.iter_mut().zip(vel.iter_mut()).zip(nf).enumerate() {
                if reactant.atoms.get(i).is_some_and(|a| a.frozen) {
                    continue;
                }
                *v = add3(*v, scale3(f, dt));
                let mut disp = scale3(*v, dt);
                let d_len = len3(disp);
                if d_len > 0.08 {
                    disp = scale3(disp, 0.08 / d_len);
                }
                *pos = add3(*pos, disp);
            }
        }
    }

    // Build final summary and frames.
    let e0_ha = energies_ha.first().copied().unwrap_or(0.0);
    let e_last_ha = energies_ha.last().copied().unwrap_or(e0_ha);
    let energies_kcal: Vec<f64> = energies_ha
        .iter()
        .map(|&e| (e - e0_ha) * KCAL_PER_HARTREE)
        .collect();
    let mut ts_image = n_img / 2;
    let mut ts_kcal = f64::NEG_INFINITY;
    for (k, &ek) in energies_kcal
        .iter()
        .enumerate()
        .take(n_img.saturating_sub(1))
        .skip(1)
    {
        if ek > ts_kcal {
            ts_kcal = ek;
            ts_image = k;
        }
    }
    let rxn_kcal = (e_last_ha - e0_ha) * KCAL_PER_HARTREE;
    let arcs = path_arc_lengths(&images);

    let frames: Vec<TrajectoryFrame> = images
        .into_iter()
        .enumerate()
        .map(|(k, coords)| {
            let e_ha = energies_ha.get(k).copied().unwrap_or(e0_ha);
            let forces = true_forces.get(k).cloned().unwrap_or_default();
            let fmax = forces.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
            TrajectoryFrame {
                energy_ev: Some(e_ha * EV_PER_HARTREE),
                delta_e_ev: Some((e_ha - e0_ha) * EV_PER_HARTREE),
                fmax_ev_a: Some(fmax),
                fmax_comp_ev_a: Some(fmax),
                coords,
                cell: reactant.cell,
                forces,
                ..TrajectoryFrame::default()
            }
        })
        .collect();

    let result = ComputeResult {
        executed_backend: format!("{backend_label} · CI-NEB"),
        target_engine: backend_label.clone(),
        task: ComputeTask::Neb,
        fmax_target: config.fmax_target_ev_a,
        smax_target_gpa: None,
        fmax_is_component: false,
        converged,
        frames,
        modes: Vec::new(),
        zpe_ev: None,
        enthalpy_correction_ev: None,
        gibbs_correction_ev: None,
        active_frame: ts_image,
        applied_frame: None,
    };

    let summary = NebPathSummary {
        backend_label,
        ts_image,
        mode_saddle: None,
        saved_ts_guess: false,
        reaction_energy_kcal: rxn_kcal,
        energies_kcal,
        arc_lengths_a: arcs,
        is_idpp_only: false,
    };

    // Keep EV_PER_KCAL referenced cleanly for future barrier-in-eV displays.
    let _ = EV_PER_KCAL;
    Ok((result, summary))
}

fn structure_from_numbers_and_coords(
    name: impl Into<String>,
    numbers: &[u8],
    coords: &[[f64; 3]],
) -> Structure {
    let mut s = Structure::empty();
    s.name = name.into();
    for (&z, &xyz) in numbers.iter().zip(coords) {
        let sym = reshiki::chemistry::ELEMENTS
            .get(usize::from(z))
            .map_or("C", |e| e.symbol);
        s.add_atom(sym, xyz, None);
    }
    s.detect_bonds();
    s
}

/// Imports a completed 2D Transition-State search (`doc.science.results`) directly
/// into 3D Studio's NEB/TS path, endpoints, barrier summary, and harmonic modes.
pub(super) fn import_from_2d_ts_result(
    doc: &reshiki::document::Document,
    calc: &reshiki::qcdata::CalcResult,
) -> Result<(Structure, Structure, ComputeResult, NebPathSummary), String> {
    if calc.task != reshiki::qcdata::Task::TransitionState {
        return Err("Selected 2D result is not a transition-state search.".into());
    }
    let saddle = doc
        .science
        .frame(&calc.frame)
        .ok_or("2D TS saddle geometry is missing.")?;
    // The result validates its trajectory against the saddle. Separately
    // stored endpoint frames must describe that same ordered system too.
    let saved_endpoints = if let Some(ids) = calc.endpoints {
        let reactant = doc
            .science
            .frame(&ids.reactant)
            .ok_or("2D TS reactant geometry is missing.")?;
        let product = doc
            .science
            .frame(&ids.product)
            .ok_or("2D TS product geometry is missing.")?;
        for (role, frame) in [("reactant", reactant), ("product", product)] {
            if frame.numbers != saddle.numbers {
                return Err(format!(
                    "The saved 2D TS {role} and saddle have different atoms or atom order."
                ));
            }
            // An omitted isotope list means natural abundance at every site.
            if let Some(i) = (0..saddle.numbers.len()).find(|&i| {
                frame.isotopes.get(i).copied().unwrap_or(0)
                    != saddle.isotopes.get(i).copied().unwrap_or(0)
            }) {
                return Err(format!(
                    "The saved 2D TS {role} and saddle have different isotopes at atom #{}.",
                    i + 1
                ));
            }
            if frame.charge != saddle.charge || frame.multiplicity != saddle.multiplicity {
                return Err(format!(
                    "2D TS {role} has charge {:+}, multiplicity {}. The saddle has charge {:+}, multiplicity {}.",
                    frame.charge, frame.multiplicity, saddle.charge, saddle.multiplicity
                ));
            }
        }
        Some((&reactant.positions_angstrom, &product.positions_angstrom))
    } else {
        None
    };
    let ts_run = calc
        .run
        .as_ref()
        .and_then(|r| r.transition_state.as_deref());

    let mut path_coords: Vec<Vec<[f64; 3]>> = Vec::new();
    let mut energies_ha: Vec<f64> = Vec::new();
    let mut numbers: Vec<u8> = Vec::new();
    let mut ts_hint: Option<usize> = None;
    let mut path_kind = "2D TS";

    // Prefer the IRC path if present, otherwise the NEB band trajectory, otherwise [R, TS, P].
    let chosen_traj = ts_run
        .and_then(|t| t.irc.as_ref())
        .filter(|irc| irc.trajectory.steps() >= 2 && !irc.trajectory.positions_angstrom.is_empty())
        .map(|irc| (&irc.trajectory, Some(irc.ts_index), "2D TS IRC"))
        .or_else(|| {
            calc.trajectory
                .as_ref()
                .filter(|tr| tr.steps() >= 2 && !tr.positions_angstrom.is_empty())
                .map(|tr| (tr, ts_run.map(|t| t.climbing_image), "2D TS NEB"))
        });

    if let Some((traj, hint, kind)) = chosen_traj {
        numbers = traj.numbers.clone();
        ts_hint = hint;
        path_kind = kind;
        for i in 0..traj.steps() {
            let frame = traj
                .frame(i)
                .ok_or("Missing geometry in the saved 2D path.")?;
            path_coords.push(frame.positions_angstrom);
        }
        // A saddle energy is not a substitute for the energy of every image.
        if traj.energies_hartree.len() == path_coords.len() {
            energies_ha.clone_from(&traj.energies_hartree);
        }
    } else if let Some((r_coords, p_coords)) = saved_endpoints {
        numbers = saddle.numbers.clone();
        path_coords = vec![
            r_coords.clone(),
            saddle.positions_angstrom.clone(),
            p_coords.clone(),
        ];
        if let (Some([er, ep]), Some(ts)) = (
            ts_run.and_then(|t| t.endpoint_energies_hartree),
            calc.energy_hartree,
        ) {
            energies_ha = vec![er, ts, ep];
        }
        ts_hint = Some(1);
    }

    let (r_coords, p_coords) = match path_coords.as_slice() {
        [first, .., last] if numbers.len() >= 2 => saved_endpoints.unwrap_or((first, last)),
        _ => return Err("2D TS search has no usable 3D path geometries.".into()),
    };
    if numbers != saddle.numbers {
        return Err("The 2D trajectory and saddle have different atom orders.".into());
    }
    let mut reactant = structure_from_numbers_and_coords("2D TS Reactant", &numbers, r_coords);
    let mut product = structure_from_numbers_and_coords("2D TS Product", &numbers, p_coords);
    // Studio creates detached atoms from coordinates. Total charge alone does
    // not tell us how to assign formal charges or represent a different spin.
    let charge = reactant.total_charge();
    let spin = reactant.recommended_multiplicity();
    if charge != saddle.charge || spin != saddle.multiplicity {
        return Err(format!(
            "2D charge {:+}, multiplicity {}. Studio would use charge {charge:+}, multiplicity {spin}. Keep this path in 2D.",
            saddle.charge, saddle.multiplicity
        ));
    }
    for structure in [&mut reactant, &mut product] {
        for (atom, &mass) in structure.atoms.iter_mut().zip(&saddle.isotopes) {
            atom.isotope = (mass != 0).then_some(mass);
        }
    }

    let n_img = path_coords.len();
    let e0_ha = energies_ha.first().copied().unwrap_or(0.0);
    let e_last_ha = energies_ha.last().copied().unwrap_or(e0_ha);
    let energies_kcal: Vec<f64> = energies_ha
        .iter()
        .map(|&e| (e - e0_ha) * KCAL_PER_HARTREE)
        .collect();

    // A geometry-only trajectory may lack run metadata. Its midpoint alone
    // is not a guess, but an exact copy of the stored saddle is.
    if ts_hint.is_none() && energies_kcal.is_empty() {
        ts_hint = path_coords
            .iter()
            .position(|p| p == &saddle.positions_angstrom);
    }
    let saved_ts = ts_hint.filter(|&idx| idx > 0 && idx < n_img - 1);
    let ts_image = saved_ts.unwrap_or_else(|| {
        energies_kcal
            .iter()
            .enumerate()
            .take(n_img - 1)
            .skip(1)
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or(n_img / 2, |(idx, _)| idx)
    });
    let rxn_kcal = (e_last_ha - e0_ha) * KCAL_PER_HARTREE;
    let arcs = path_arc_lengths(&path_coords);

    let frames: Vec<TrajectoryFrame> = path_coords
        .into_iter()
        .enumerate()
        .map(|(k, coords)| {
            let e_ha = energies_ha.get(k);
            TrajectoryFrame {
                energy_ev: e_ha.map(|e| e * EV_PER_HARTREE),
                delta_e_ev: e_ha.map(|e| (e - e0_ha) * EV_PER_HARTREE),
                coords,
                ..TrajectoryFrame::default()
            }
        })
        .collect();

    // Carry over harmonic vibrational modes (including the imaginary TS mode) if present.
    let mut modes = Vec::new();
    if let Some(vib) = calc.vibrations.as_ref() {
        let stride = numbers.len() * 3;
        for (m, &freq_cm1) in vib.frequencies_cm1.iter().enumerate() {
            let start = m * stride;
            let end = start + stride;
            let displacements = if stride > 0 {
                vib.modes
                    .get(start..end)
                    .map_or_else(Vec::new, |slice| slice.as_chunks::<3>().0.to_vec())
            } else {
                Vec::new()
            };
            modes.push(VibrationalMode {
                freq_cm1,
                ir_intensity_km_mol: vib.ir_intensities_km_mol.get(m).copied(),
                displacements,
            });
        }
    }

    let method_label = if !calc.provenance.program.is_empty() {
        format!("{} ({path_kind})", calc.provenance.program)
    } else {
        path_kind.to_owned()
    };

    let result = ComputeResult {
        executed_backend: method_label.clone(),
        target_engine: method_label.clone(),
        task: ComputeTask::Neb,
        fmax_target: 0.05,
        smax_target_gpa: None,
        fmax_is_component: false,
        converged: ts_run.is_none_or(|t| t.saddle_converged),
        frames,
        modes,
        zpe_ev: calc
            .thermo
            .as_ref()
            .map(|t| t.zero_point_energy_hartree * EV_PER_HARTREE),
        enthalpy_correction_ev: calc
            .thermo
            .as_ref()
            .map(|t| t.enthalpy_correction_hartree * EV_PER_HARTREE),
        gibbs_correction_ev: calc
            .thermo
            .as_ref()
            .map(|t| t.gibbs_correction_hartree * EV_PER_HARTREE),
        active_frame: ts_image,
        applied_frame: None,
    };

    let summary = NebPathSummary {
        backend_label: method_label,
        ts_image,
        mode_saddle: (!result.modes.is_empty()).then(|| {
            std::sync::Arc::new(TrajectoryFrame {
                coords: saddle.positions_angstrom.clone(),
                ..TrajectoryFrame::default()
            })
        }),
        saved_ts_guess: saved_ts.is_some(),
        reaction_energy_kcal: rxn_kcal,
        energies_kcal,
        arc_lengths_a: arcs,
        is_idpp_only: false,
    };

    Ok((reactant, product, result, summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::compute::{ComputeConfig, ForceFieldKind};
    use crate::app::studio3d::input::{InputConfig, InputFormat, generate_neb_files};
    use crate::app::studio3d::structure::{FragmentKind, Preset};

    #[test]
    fn rotatable_bond_detection_and_conformer_search_rank_boltzmann_ensemble() {
        // Build n-butane from ethyl + ethyl so there is a clear central rotatable C-C bond.
        let mut s = Structure::preset(Preset::Ethanol);
        let rotors = find_rotatable_bonds(&s);
        assert!(
            !rotors.is_empty(),
            "ethanol C-O bond should be detected as rotatable"
        );
        // Add an ethyl chain onto C so we have a multi-rotor molecule too.
        let _ = s.attach_fragment_with_site(Some(0), [1.0, 0.0, 0.0], FragmentKind::Ethyl, None);
        let conf_cfg = ConformerConfig {
            num_starts: 6,
            window_kcal: 15.0,
            rmsd_cutoff_ang: 0.20,
            temperature_k: 298.15,
        };
        let cancel_flag = AtomicBool::new(false);
        let cancel_xtb = reshiki_xtb_worker::client::Cancel::default();
        let cfg = ComputeConfig {
            force_field: ForceFieldKind::Mmff94s,
            ..ComputeConfig::default()
        };
        let (res, ens) = crate::app::studio3d::compute::run_conformer_search_cancellable(
            &s,
            &cfg,
            conf_cfg,
            true, // fast local harmonic+LJ potential for deterministic unit test
            &cancel_xtb,
            &cancel_flag,
        )
        .expect("conformer search");

        assert!(!ens.entries.is_empty());
        assert_eq!(res.frames.len(), ens.entries.len());
        let first = ens.entries.first().expect("best conformer");
        assert!(first.rel_kcal.abs() < 1e-6);
        assert!(first.rmsd_to_best_ang.abs() < 1e-6);
        let total_pop: f64 = ens.entries.iter().map(|e| e.boltzmann_pct).sum();
        assert!(
            (total_pop - 100.0).abs() < 1e-3,
            "Boltzmann populations must sum to 100%, got {total_pop}"
        );
        // Energies must be sorted non-decreasing.
        for pair in ens.entries.windows(2) {
            if let [a, b] = pair {
                assert!(a.rel_kcal <= b.rel_kcal + 1e-6);
            }
        }
        let multixyz = format_conformer_multixyz(&s, &res, &ens);
        assert!(multixyz.contains("Conformer #1"));
        assert!(multixyz.contains("heavy atoms vs #1"));
        assert_eq!(
            ens.entries.iter().all(|entry| entry.converged),
            res.converged
        );
    }

    #[test]
    fn neb_requires_distinct_geometries_and_matching_atom_order() {
        let mut r = Structure::empty();
        r.add_atom("C", [0.; 3], None);
        r.add_atom("O", [1.2, 0., 0.], None);
        let mut p = r.clone();
        p.atoms[0].xyz = [3., 1., 0.];
        p.atoms[1].xyz = [3., 2.2, 0.];
        assert!(validate_neb_endpoints(&r, &r, &p).is_err());
        p.atoms[1].xyz[1] += 0.2;
        validate_neb_endpoints(&r, &r, &p).unwrap();
        let (preview, summary) = build_idpp_preview(&r, &p, 5, None).unwrap();
        assert!(summary.energies_kcal.is_empty());
        assert!(
            preview
                .frames
                .iter()
                .all(|f| f.energy_ev.is_none() && f.delta_e_ev.is_none())
        );
        p.atoms.swap(0, 1);
        assert!(validate_neb_endpoints(&r, &r, &p).is_err());
    }

    #[test]
    fn neb_stretch_preserves_the_frozen_site_and_can_be_canceled() {
        let mut r = Structure::empty();
        r.add_atom("C", [0.; 3], None);
        r.add_atom("O", [1.2, 0., 0.], None);
        r.atoms[0].frozen = true;
        let mut p = r.clone();
        p.atoms[1].xyz[0] = 1.6;
        let band = interpolate_idpp_path(&r, &p, 5, None).unwrap();
        for image in &band {
            assert_eq!(image[0], r.atoms[0].xyz);
        }
        assert_eq!(band[4][1], p.atoms[1].xyz);
        let stop = AtomicBool::new(true);
        let err = build_idpp_preview(&r, &p, 5, Some(&stop)).unwrap_err();
        assert!(err.contains("canceled"));
        p.atoms[0].xyz[0] = 0.2;
        assert!(
            validate_neb_endpoints(&r, &r, &p)
                .unwrap_err()
                .contains("Frozen atom #1")
        );
    }

    #[test]
    fn frozen_forces_do_not_change_the_climbing_image_or_prevent_convergence() {
        // The mobile site climbs a parabola with a maximum at 1.6 Å. An independent
        // force on the fixed origin changes neither the path energy nor the free force.
        struct Stretch {
            load: f64,
        }
        impl Potential for Stretch {
            fn evaluate(
                &mut self,
                positions: &[f64],
                gradient: &mut [f64],
                _: Accuracy,
            ) -> Result<f64, reshiki_optimize::EvalError> {
                let x = positions[0] * ANG_PER_BOHR;
                let dx = positions[3] * ANG_PER_BOHR - 1.6;
                gradient.fill(0.);
                gradient[0] = -self.load * ANG_PER_BOHR / EV_PER_HARTREE;
                gradient[3] = -6. * dx * ANG_PER_BOHR / EV_PER_HARTREE;
                Ok((-self.load * x - 3. * dx * dx) / EV_PER_HARTREE)
            }
        }
        let mut r = Structure::empty();
        r.add_atom("C", [0.; 3], None);
        r.add_atom("O", [1., 0., 0.], None);
        r.atoms[0].frozen = true;
        let mut p = r.clone();
        p.atoms[1].xyz[0] = 2.;
        let config = NebConfig {
            num_images: 5,
            max_steps: 24,
            ..Default::default()
        };
        let run = |load| {
            run_neb_with_potential(
                &r,
                &p,
                &mut Stretch { load },
                &config,
                "Stretch".into(),
                None,
            )
            .unwrap()
            .0
        };
        let free = run(0.);
        let loaded = run(20.);
        assert!(free.converged && loaded.converged);
        assert_eq!(loaded.active_frame, 2);
        assert!(loaded.frames[2].coords[1][0] > 1.55);
        for (a, b) in free.frames.iter().zip(&loaded.frames) {
            assert_eq!(a.coords, b.coords);
            assert_eq!(a.energy_ev, b.energy_ev);
            assert_eq!(a.forces[1], b.forces[1]);
            assert_eq!(b.coords[0], [0.; 3]);
            assert!((b.forces[0][0] - 20.).abs() < 1e-10);
        }
    }

    #[test]
    fn intentional_exchange_of_identical_sites_keeps_the_specified_atom_order() {
        let mut r = Structure::empty();
        r.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
        for xyz in [[6.6, 5., 5.], [4.2, 6.39, 5.], [4.2, 3.61, 5.]] {
            r.add_atom("Pt", xyz, None);
        }
        let mut p = r.clone();
        p.atoms.rotate_left(1);
        let band = interpolate_idpp_path(&r, &p, 9, None).unwrap();
        assert_eq!(band[0][0], r.atoms[0].xyz);
        assert_eq!(band[8][0], r.atoms[1].xyz);
    }

    #[test]
    fn idpp_identifies_a_site_exchange_with_coincident_nuclei() {
        let mut r = Structure::empty();
        for xyz in [[-1., 0., 0.], [1., 0., 0.], [0., 3., 0.], [0., 0., 3.]] {
            r.add_atom("C", xyz, None);
        }
        let mut p = r.clone();
        p.atoms.swap(0, 1);
        let err = interpolate_idpp_path(&r, &p, 5, None).unwrap_err();
        assert!(err.contains("image 3: atoms #1 and #2 overlap"), "{err}");
    }

    #[test]
    fn idpp_checks_periodic_coincidences_without_wrapping_the_hop() {
        let mut r = Structure::empty();
        r.cell = Lattice::from_parameters(4., 4., 4., 90., 90., 90.);
        r.add_atom("C", [0.; 3], None);
        r.add_atom("O", [1., 0., 0.], None);
        let mut p = r.clone();
        p.atoms[1].xyz[0] = 5.;
        let err = interpolate_idpp_path(&r, &p, 5, None).unwrap_err();
        assert!(err.contains("image 4: atoms #1 and #2 overlap"), "{err}");

        r.atoms[1].xyz[1] = 1.;
        p.atoms[1].xyz[1] = 1.;
        let band = interpolate_idpp_path(&r, &p, 5, None).unwrap();
        assert_eq!(band[4][1], p.atoms[1].xyz);
        // The endpoints differ by one full cell. Do not replace the hop by zero.
        assert!(band.windows(2).all(|pair| pair[1][1][0] > pair[0][1][0]));
    }

    #[test]
    fn periodic_idpp_relaxes_the_same_contacts_across_cell_faces() {
        for vectors in [
            [[10., 0., 0.], [0., 10., 0.], [0., 0., 10.]],
            [[10., 0., 0.], [4., 8., 0.], [3., -2., 20.]],
        ] {
            let path = |shift| {
                let mut r = Structure::empty();
                r.cell = Some(Lattice { vectors });
                r.add_atom("C", [0.; 3], None);
                r.atoms[0].frozen = true;
                r.add_atom("O", add3([-1.2, 0.05, 0.], shift), None);
                let mut p = r.clone();
                p.atoms[1].xyz = add3([1.2, 0.05, 0.], shift);
                interpolate_idpp_path(&r, &p, 5, None).unwrap()
            };
            let reference = path([0.; 3]);
            assert!(reference[2][1][1] > 1.);
            for shift in [vectors[0], scale3(vectors[0], -1.), vectors[2]] {
                for (expected, image) in reference.iter().zip(path(shift)) {
                    assert_eq!(image[0], [0.; 3]);
                    assert!(len3(sub3(image[1], add3(expected[1], shift))) < 1e-8);
                }
            }
        }
    }

    #[test]
    fn neb_preserves_periodic_hops_and_requires_one_fixed_cell() {
        let r = Structure::preset(Preset::NaCl);
        let mut p = r.clone();
        let shift = r.cell.unwrap().vectors[0];
        p.atoms[0].xyz = add3(p.atoms[0].xyz, shift);
        validate_neb_endpoints(&r, &r, &p).unwrap();
        let mut other = p.clone();
        other.cell.as_mut().unwrap().vectors[0][0] += 0.1;
        assert!(validate_neb_endpoints(&other, &r, &p).is_err());
        assert!(validate_neb_endpoints(&r, &r, &other).is_err());
    }

    #[test]
    fn neb_requires_a_peak_above_both_endpoints_for_barriers_and_automatic_ts_guesses() {
        // The free atom moves along x from 1 to 2 Å. Evaluate one band before relaxation.
        struct Stretch(f64);
        impl Potential for Stretch {
            fn evaluate(
                &mut self,
                positions: &[f64],
                gradient: &mut [f64],
                _: Accuracy,
            ) -> Result<f64, reshiki_optimize::EvalError> {
                let t = positions[3] * ANG_PER_BOHR - 1.;
                gradient.fill(0.);
                gradient[3] = (2. + self.0 * (1. - 2. * t)) * ANG_PER_BOHR / KCAL_PER_HARTREE;
                Ok((2. * t + self.0 * t * (1. - t)) / KCAL_PER_HARTREE)
            }
        }
        let mut a = Structure::empty();
        a.add_atom("C", [0.; 3], None);
        a.add_atom("O", [1., 0., 0.], None);
        a.atoms[0].frozen = true;
        let mut b = a.clone();
        b.atoms[1].xyz[0] = 2.;
        let config = NebConfig {
            num_images: 5,
            max_steps: 1,
            ..Default::default()
        };
        for (r, p, curve, target, reaction) in [
            (&a, &b, 0., 3, 2.),
            (&b, &a, 0., 1, -2.),
            (&a, &b, 16., 2, 2.),
        ] {
            let (result, summary) =
                run_neb_with_potential(r, p, &mut Stretch(curve), &config, "Stretch".into(), None)
                    .unwrap();
            assert_eq!(summary.ts_image, target);
            assert_eq!(result.active_frame, target);
            assert_eq!(summary.energies_kcal.len(), 5);
            assert!((summary.reaction_energy_kcal - reaction).abs() < 1e-8);
            let peak = curve > 0.;
            if peak {
                let (forward, reverse) = summary.barriers_kcal().unwrap();
                assert!((forward - 5.).abs() < 1e-8 && (reverse - 3.).abs() < 1e-8);
            } else {
                assert_eq!(summary.barriers_kcal(), None);
                assert_eq!(summary.barrier_label(), "No barrier estimate");
            }
            let mut path = super::super::Studio::new(None, r.clone(), None, None, [1; 3]);
            path.neb_reactant = Some(r.clone());
            path.neb_product = Some(p.clone());
            path.neb_images_input = "5".into();
            path.neb_summary = Some(summary);
            path.compute_result = Some(result);
            path.neb_input_mode = true;
            path.input.format = InputFormat::Gaussian;
            let gaussian = path.generated_input_files().unwrap();
            assert!(
                gaussian[0]
                    .text
                    .contains(if peak { "QST3" } else { "QST2" })
            );
            path.input.format = InputFormat::Orca;
            let orca = path.generated_input_files().unwrap();
            assert_eq!(orca[0].text.contains("NEB_TS_XYZFile"), peak);
            assert_eq!(orca.len(), if peak { 3 } else { 2 });
        }
    }

    #[test]
    fn idpp_and_ci_neb_compute_smooth_reaction_path_and_barrier() {
        let reactant = Structure::preset(Preset::Ethanol);
        // Rotate the hydroxyl H around the C-O bond by 120° to form a distinct product conformer.
        let rotors = find_rotatable_bonds(&reactant);
        let rotor = rotors.first().expect("ethanol rotor");
        let mut product = reactant.clone();
        let pa = reactant.atoms.get(rotor.a).expect("a").xyz;
        let pb = reactant.atoms.get(rotor.b).expect("b").xyz;
        let axis = norm3(sub3(pb, pa));
        for &idx in &rotor.side_b {
            if idx != rotor.b
                && let Some(atom) = product.atoms.get_mut(idx)
            {
                atom.xyz = rotate_around_axis(atom.xyz, pb, axis, 120.0_f64.to_radians());
            }
        }

        let idpp = interpolate_idpp_path(&reactant, &product, 7, None).expect("idpp path");
        assert_eq!(idpp.len(), 7);

        let cancel_flag = AtomicBool::new(false);
        let cancel_xtb = reshiki_xtb_worker::client::Cancel::default();
        let cfg = ComputeConfig::default();
        let neb_cfg = NebConfig {
            num_images: 7,
            max_steps: 20,
            ..NebConfig::default()
        };
        let (res, summary) = crate::app::studio3d::compute::run_neb_cancellable(
            &reactant,
            &product,
            &cfg,
            neb_cfg,
            true,
            &cancel_xtb,
            &cancel_flag,
        )
        .expect("ci-neb run");
        assert_eq!(res.frames.len(), 7);
        assert_eq!(summary.energies_kcal.len(), 7);
        assert!(!summary.is_idpp_only);
        assert!(summary.arc_lengths_a.last().copied().unwrap_or(0.0) > 0.1);
        assert!(
            summary
                .energies_kcal
                .iter()
                .all(|energy| energy.is_finite())
        );

        // Verify QC TS/NEB input generation across Gaussian QST2/QST3, ORCA NEB-TS, VASP, and QE.
        let mut inp = InputConfig {
            format: InputFormat::Gaussian,
            ..InputConfig::default()
        };
        let qst2 = generate_neb_files(&reactant, &product, None, &inp, 7).expect("QST2");
        assert!(
            qst2.first()
                .expect("qst2 file")
                .text
                .contains("Opt=(QST2,Tight,CalcFC)")
        );

        let ts_coords = res
            .frames
            .get(summary.ts_image)
            .expect("ts frame")
            .coords
            .as_slice();
        let qst3 = generate_neb_files(&reactant, &product, Some(ts_coords), &inp, 7).expect("QST3");
        assert!(
            qst3.first()
                .expect("qst3 file")
                .text
                .contains("Opt=(QST3,Tight,CalcFC)")
        );

        inp.format = InputFormat::Orca;
        let orca =
            generate_neb_files(&reactant, &product, Some(ts_coords), &inp, 7).expect("ORCA NEB");
        assert_eq!(orca.len(), 3);
        assert!(orca.first().expect("orca inp").text.contains("NEB-TS"));

        inp.format = InputFormat::Vasp;
        let vasp = generate_neb_files(&reactant, &product, None, &inp, 7).expect("VASP NEB");
        assert!(
            vasp.first()
                .expect("incar")
                .text
                .contains("LCLIMB = .TRUE.")
        );

        inp.format = InputFormat::QuantumEspresso;
        let qe = generate_neb_files(&reactant, &product, None, &inp, 7).expect("QE NEB");
        let qe_text = &qe.first().expect("qe neb").text;
        assert!(qe_text.contains("BEGIN_PATH_INPUT"));
        assert!(qe_text.contains("ntyp ="));
        assert!(qe_text.contains("ATOMIC_SPECIES"));
        assert!(qe_text.contains("CELL_PARAMETERS angstrom"));
        assert!(qe_text.contains("K_POINTS automatic"));

        // Mismatched periodic cells must be rejected by endpoint validation.
        let mut p_periodic = product.clone();
        p_periodic.enable_default_cell();
        assert!(validate_and_align_endpoints(&reactant, &p_periodic).is_err());
    }

    #[test]
    fn conformer_search_pins_frozen_atoms_and_excludes_failed_starts() {
        let mut s = Structure::preset(Preset::Ethanol);
        s.atoms[0].frozen = true;
        s.atoms[1].frozen = true;
        let pinned0 = s.atoms[0].xyz;
        let pinned1 = s.atoms[1].xyz;

        struct FailingPotential;
        impl Potential for FailingPotential {
            fn evaluate(
                &mut self,
                _positions_bohr: &[f64],
                _gradient_out: &mut [f64],
                _accuracy: Accuracy,
            ) -> Result<f64, reshiki_optimize::EvalError> {
                Err(reshiki_optimize::EvalError::Failed("boom".into()))
            }
        }
        let conf_cfg = ConformerConfig {
            num_starts: 3,
            window_kcal: 15.0,
            rmsd_cutoff_ang: 0.2,
            temperature_k: 298.15,
        };
        let err = run_conformer_search_with_potential(
            &s,
            &mut FailingPotential,
            &conf_cfg,
            "Fail".into(),
            None,
        )
        .expect_err("all failed starts must fail rather than rank unoptimized starts");
        assert!(err.contains("No conformer candidates"));

        // With a working potential, frozen atoms must keep exact coordinates across all frames.
        let cancel_flag = AtomicBool::new(false);
        let cancel_xtb = reshiki_xtb_worker::client::Cancel::default();
        let cfg = ComputeConfig::default();
        let (res, _ens) = crate::app::studio3d::compute::run_conformer_search_cancellable(
            &s,
            &cfg,
            conf_cfg,
            true,
            &cancel_xtb,
            &cancel_flag,
        )
        .expect("frozen conformer search");
        for frame in &res.frames {
            assert!(len3(sub3(frame.coords[0], pinned0)) < 1e-6);
            assert!(len3(sub3(frame.coords[1], pinned1)) < 1e-6);
        }
    }

    fn stored_ts(
        charge: i32,
        multiplicity: u32,
    ) -> (reshiki::document::Document, reshiki::qcdata::CalcResult) {
        use reshiki::qcdata::{
            CalcResult, Endpoints, Frame, IrcEndpoint, IrcPath, Provenance, RunSummary, Settings,
            Source, Status as QcStatus, Task as QcTask, Trajectory, TransitionStateMapping,
            TransitionStateRun, Vibrations, XtbMethod,
        };

        let mut doc = reshiki::document::Document::default();
        let numbers = vec![6_u8, 8, 1];
        let r_pos = vec![[0.0, 0.0, 0.0], [1.4, 0.0, 0.0], [2.2, 0.4, 0.0]];
        let ts_pos = vec![[0.0, 0.0, 0.0], [1.5, 0.0, 0.0], [1.5, 1.0, 0.0]];
        let p_pos = vec![[0.0, 0.0, 0.0], [1.4, 0.0, 0.0], [-0.4, 0.8, 0.0]];

        let mk_frame = |positions_angstrom: Vec<[f64; 3]>| Frame {
            numbers: numbers.clone(),
            positions_angstrom,
            isotopes: vec![13, 0, 0],
            masses_amu: Vec::new(),
            charge,
            multiplicity,
            drawing_atoms: Vec::new(),
        };
        let r_frame = mk_frame(r_pos.clone());
        let ts_frame = mk_frame(ts_pos.clone());
        let p_frame = mk_frame(p_pos.clone());
        let r_hash = r_frame.hash();
        let ts_hash = ts_frame.hash();
        let p_hash = p_frame.hash();
        doc.science.frames.push(std::sync::Arc::new(r_frame));
        doc.science.frames.push(std::sync::Arc::new(ts_frame));
        doc.science.frames.push(std::sync::Arc::new(p_frame));

        let mut positions = Vec::new();
        for pos in [&r_pos, &ts_pos, &p_pos] {
            for p in pos {
                positions.extend_from_slice(p);
            }
        }
        let traj = Trajectory {
            numbers: numbers.clone(),
            isotopes: vec![13, 0, 0],
            masses_amu: Vec::new(),
            charge,
            multiplicity,
            positions_angstrom: positions,
            energies_hartree: vec![-10.0, -9.97, -10.01],
            labels: vec!["R".into(), "TS".into(), "P".into()],
            minimizer_energies_hartree: Vec::new(),
            cluster_sizes: Vec::new(),
            rmsd_to_best_angstrom: Vec::new(),
        };
        let irc = IrcPath {
            trajectory: traj.clone(),
            arc_lengths_sqrt_amu_bohr: vec![-1.0, 0.0, 1.0],
            neb_arc_lengths_sqrt_amu_bohr: Vec::new(),
            orbitals: Default::default(),
            orbital_geometries: Vec::new(),
            forming_distances_angstrom: Vec::new(),
            product_projection_angstrom: None,
            ts_index: 1,
            reached: [IrcEndpoint::Reactant, IrcEndpoint::Product],
            relaxed_ends: None,
            completed: [true, true],
        };
        let ts_run = TransitionStateRun {
            method: XtbMethod::default(),
            refined_from: None,
            irc: Some(irc),
            arrow: None,
            context: None,
            free_energy: false,
            endpoint_energies_hartree: Some([-10.0, -10.01]),
            independent_endpoints: None,
            separated_reactants_hartree: None,
            endpoint_thermo: None,
            reached_positions_angstrom: Vec::new(),
            saddle_converged: true,
            imaginary: 1,
            imaginary_cm1: Some(-420.0),
            climbing_image: 1,
            forming_bonds: Vec::new(),
            breaking_bonds: Vec::new(),
            mapping: TransitionStateMapping {
                formed: Vec::new(),
                broken: Vec::new(),
                hydrogen_moves: Vec::new(),
                automatic: true,
            },
            diagnostics: Vec::new(),
        };
        let calc = CalcResult {
            frame: ts_hash,
            input_frame: None,
            task: QcTask::TransitionState,
            endpoints: Some(Endpoints {
                reactant: r_hash,
                product: p_hash,
            }),
            settings: Settings::Imported {
                keywords: Vec::new(),
            },
            provenance: Provenance {
                source: Source::Calculated {
                    engine_revision: "test".into(),
                },
                program: "gfn2-xtb".into(),
                program_version: None,
                method: None,
                basis: None,
            },
            status: QcStatus::Converged,
            energy_hartree: Some(-9.97),
            energy_terms: Default::default(),
            gradient_hartree_per_bohr: Vec::new(),
            hessian_hartree_per_bohr2: Vec::new(),
            charges: Vec::new(),
            dipole_e_bohr: None,
            bond_orders: Vec::new(),
            orbitals: None,
            excited_states: Vec::new(),
            vibrations: Some(Vibrations {
                frequencies_cm1: vec![-420.0],
                ir_intensities_km_mol: vec![12.5],
                modes: vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0],
                reduced_masses_amu: vec![1.0],
                masses_amu: vec![13.0, 16.0, 1.0],
            }),
            thermo: None,
            trajectory: Some(traj),
            keep_full: true,
            omitted_bytes: None,
            run: Some(RunSummary {
                seconds: 1.0,
                scf_iterations: Vec::new(),
                finished: None,
                search: None,
                transition_state: Some(Box::new(ts_run)),
            }),
        };

        (doc, calc)
    }

    #[test]
    fn imported_paths_must_keep_the_same_charge_and_multiplicity() {
        for (charge, spin) in [(1, 1), (0, 4)] {
            let (doc, calc) = stored_ts(charge, spin);
            let reason = import_from_2d_ts_result(&doc, &calc).unwrap_err();
            assert!(
                reason.contains("Studio would use charge +0, multiplicity 2"),
                "{reason}"
            );
        }
    }

    #[test]
    fn saved_2d_ts_endpoints_must_match_the_saddle_even_with_an_irc() {
        use std::sync::Arc;
        type Edit = fn(&mut reshiki::qcdata::Frame);
        let cases: [(&str, Edit); 4] = [
            ("atom order", |f| f.numbers.swap(1, 2)),
            ("isotopes at atom #1", |f| f.isotopes.clear()),
            ("charge +2, multiplicity 2", |f| f.charge = 2),
            ("charge +0, multiplicity 4", |f| f.multiplicity = 4),
        ];
        for (index, role) in [(0, "reactant"), (2, "product")] {
            for (detail, edit) in cases {
                let (mut doc, mut calc) = stored_ts(0, 2);
                let frame = Arc::make_mut(&mut doc.science.frames[index]);
                edit(frame);
                frame.validate().unwrap();
                let ids = calc.endpoints.as_mut().unwrap();
                if index == 0 {
                    ids.reactant = frame.hash();
                } else {
                    ids.product = frame.hash();
                }
                // Full IRC, NEB trajectory only, then the three stored frames.
                let check = |candidate: &reshiki::qcdata::CalcResult| {
                    let error = import_from_2d_ts_result(&doc, candidate).unwrap_err();
                    assert!(error.contains(role) && error.contains(detail), "{error}");
                };
                check(&calc);
                calc.run = None;
                check(&calc);
                calc.trajectory = None;
                check(&calc);
            }
        }
    }

    #[test]
    fn saved_2d_ts_endpoints_treat_omitted_isotopes_as_natural() {
        use std::sync::Arc;
        let (mut doc, mut calc) = stored_ts(0, 2);
        calc.run = None;
        calc.trajectory = None;
        let frames = &mut doc.science.frames;
        Arc::make_mut(&mut frames[0]).isotopes.clear();
        Arc::make_mut(&mut frames[1]).isotopes.fill(0);
        Arc::make_mut(&mut frames[2]).isotopes.clear();
        calc.frame = frames[1].hash();
        let ids = calc.endpoints.as_mut().unwrap();
        ids.reactant = frames[0].hash();
        ids.product = frames[2].hash();
        let (r, p, result, _) = import_from_2d_ts_result(&doc, &calc).unwrap();
        assert_eq!(result.frames.len(), 3);
        assert!(r.atoms.iter().chain(&p.atoms).all(|a| a.isotope.is_none()));
    }

    fn saved_search(
        calc: &mut reshiki::qcdata::CalcResult,
    ) -> &mut reshiki::qcdata::TransitionStateRun {
        calc.run
            .as_mut()
            .unwrap()
            .transition_state
            .as_deref_mut()
            .unwrap()
    }

    #[test]
    fn saved_2d_ts_guesses_survive_export_without_a_barrier() {
        let (doc, mut calc) = stored_ts(0, 2);
        let profile = [-10., -9.97, -9.95];
        calc.trajectory.as_mut().unwrap().energies_hartree = profile.to_vec();
        let search = saved_search(&mut calc);
        search.endpoint_energies_hartree = Some([profile[0], profile[2]]);
        search.irc.as_mut().unwrap().trajectory.energies_hartree = profile.to_vec();

        let check = |calc: &reshiki::qcdata::CalcResult, expect_guess: bool| {
            let (r, p, result, summary) = import_from_2d_ts_result(&doc, calc).unwrap();
            assert_eq!(summary.ts_image, 1);
            assert_eq!(summary.has_ts_guess(), expect_guess);
            assert_eq!(summary.barrier_label(), "No barrier estimate");
            assert_eq!(summary.barriers_kcal(), None);
            assert!((summary.reaction_energy_kcal - 0.05 * KCAL_PER_HARTREE).abs() < 1e-8);

            let mut path = super::super::Studio::new(None, r.clone(), None, None, [1; 3]);
            path.neb_reactant = Some(r);
            path.neb_product = Some(p);
            path.neb_summary = Some(summary);
            path.compute_result = Some(result);
            path.neb_input_mode = true;
            path.input.format = InputFormat::Gaussian;
            let gaussian = path.generated_input_files().unwrap();
            assert!(
                gaussian[0]
                    .text
                    .contains(if expect_guess { "QST3" } else { "QST2" })
            );
            path.input.format = InputFormat::Orca;
            let orca = path.generated_input_files().unwrap();
            assert_eq!(orca[0].text.contains("NEB_TS_XYZFile"), expect_guess);
            assert_eq!(orca.len(), if expect_guess { 3 } else { 2 });
            if expect_guess {
                for text in [&gaussian[0].text, &orca[2].text] {
                    assert!(text.lines().any(|line| {
                        line.split_whitespace()
                            .eq(["H", "1.50000000", "1.00000000", "0.00000000"])
                    }));
                }
            }
        };
        check(&calc, true); // Saved IRC saddle.
        saved_search(&mut calc).irc = None;
        check(&calc, true); // Saved climbing image.
        let trajectory = calc.trajectory.take();
        check(&calc, true); // Separate reactant, saddle and product frames.
        calc.trajectory = trajectory;
        calc.endpoints = None;
        check(&calc, true); // The complete band itself supplies both endpoints.
        calc.run = None;
        check(&calc, false); // Automatic maximum only.
    }

    #[test]
    fn saved_2d_guesses_require_an_interior_geometry_and_available_endpoints() {
        for index in [0, 2, usize::MAX] {
            let (doc, mut calc) = stored_ts(0, 2);
            let search = saved_search(&mut calc);
            search.irc = None;
            search.climbing_image = index;
            calc.trajectory.as_mut().unwrap().energies_hartree.clear();
            let (_, _, result, summary) = import_from_2d_ts_result(&doc, &calc).unwrap();
            assert_eq!(result.active_frame, 1);
            assert!(!summary.has_ts_guess());
        }
        let (doc, mut calc) = stored_ts(0, 2);
        calc.run = None;
        let band = calc.trajectory.as_mut().unwrap();
        band.energies_hartree.clear();
        band.positions_angstrom[9] += 0.1; // Its midpoint is not the saved saddle.
        let (_, _, _, summary) = import_from_2d_ts_result(&doc, &calc).unwrap();
        assert!(!summary.has_ts_guess());

        for (index, role) in [(0, "reactant"), (2, "product")] {
            let (mut doc, calc) = stored_ts(0, 2);
            doc.science.frames.remove(index);
            let reason = import_from_2d_ts_result(&doc, &calc).unwrap_err();
            assert!(
                reason.contains(role) && reason.contains("missing"),
                "{reason}"
            );
        }
    }

    #[test]
    fn incomplete_2d_energies_keep_the_path_without_inventing_a_barrier() {
        let (doc, mut calc) = stored_ts(0, 2);
        let check = |calc: &reshiki::qcdata::CalcResult| {
            let (r, p, result, summary) = import_from_2d_ts_result(&doc, calc).unwrap();
            assert!(!summary.is_idpp_only && summary.energies_kcal.is_empty());
            assert!(summary.has_ts_guess() && summary.barriers_kcal().is_none());
            assert_eq!(result.frames.len(), 3);
            assert_eq!(result.active_frame, 1);
            assert_eq!(result.frames[0].coords[2], r.atoms[2].xyz);
            assert_eq!(result.frames[2].coords[2], p.atoms[2].xyz);
            assert!(
                result
                    .frames
                    .iter()
                    .all(|f| f.energy_ev.is_none() && f.delta_e_ev.is_none())
            );
        };
        calc.run = None;
        calc.trajectory.as_mut().unwrap().energies_hartree.clear();
        check(&calc);
        calc.trajectory = None;
        check(&calc);
    }

    #[test]
    fn a_2d_path_opens_only_the_chosen_result_and_preserves_the_parent() {
        use super::super::{Action, NebSource};
        use crate::app::App;
        use reshiki::science::Stored;

        let (mut app, _) = App::new();
        let (mut doc, mut calc) = stored_ts(0, 2);
        let chosen = Stored::new(1, false, std::sync::Arc::new(calc.clone()));
        let row = chosen.row;
        doc.science.results.push(chosen);
        calc.provenance.program = "Different result".into();
        doc.science
            .results
            .push(Stored::new(1, false, std::sync::Arc::new(calc)));
        let drawing = app.tab.id;
        app.tab.doc = doc;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        let _ = app.studio3d_action(Action::SetNebReactant);
        let parent = app.tab.id;
        let s = app.tab.studio3d.as_deref().unwrap();
        let original = s.structure.clone();
        let history = s.undo_stack.len();
        assert_eq!(
            app.neb_sources()
                .iter()
                .filter(|s| matches!(s, NebSource::Drawing(..)))
                .count(),
            2
        );

        let _ = app.studio3d_action(Action::Import2dTsResult(drawing, row));
        assert_ne!(app.tab.id, parent);
        let path = app.tab.studio3d.as_deref().unwrap();
        assert!(
            path.compute_result
                .as_ref()
                .unwrap()
                .executed_backend
                .starts_with("gfn2-xtb")
        );
        assert!(path.has_neb_endpoints() && !path.can_undo());
        assert_eq!(path.structure.atoms[0].isotope, Some(13));
        let old = app
            .strip()
            .find(|t| t.id == parent)
            .unwrap()
            .studio3d
            .as_deref()
            .unwrap();
        assert_eq!(old.structure, original);
        assert_eq!(old.undo_stack.len(), history);
        assert_eq!(old.neb_reactant.as_ref(), Some(&original));
        assert!(old.neb_product.is_none());

        // A stale row must not fall back to the other result.
        let active = app.tab.id;
        app.in_tab(drawing, |app| {
            app.tab.doc.science.results.remove(0);
        })
        .unwrap();
        let _ = app.studio3d_action(Action::Import2dTsResult(drawing, row));
        assert_eq!(app.tab.id, active);
        assert!(
            app.tab
                .studio3d
                .as_deref()
                .unwrap()
                .status
                .contains("no longer available")
        );
    }

    fn path_with_modes(
        doc: reshiki::document::Document,
        calc: reshiki::qcdata::CalcResult,
    ) -> crate::app::App {
        use super::super::Action;
        let (mut app, _) = crate::app::App::new();
        app.tab.busy = false;
        app.tab.doc = doc;
        let saved = reshiki::science::Stored::new(1, false, std::sync::Arc::new(calc));
        let row = saved.row;
        app.tab.doc.science.results.push(saved);
        let drawing = app.tab.id;
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::Import2dTsResult(drawing, row));
        let _ = app.studio3d_action(Action::SetModeAmplitude(0.25));
        app
    }

    #[test]
    fn applying_a_numbered_image_from_input_never_installs_the_cached_vibration_saddle() {
        use super::super::{Action, InspectorPage};
        let (doc, mut calc) = stored_ts(0, 2);
        saved_search(&mut calc).irc = None;
        calc.trajectory.as_mut().unwrap().positions_angstrom[15] = 1.9;
        let mut app = path_with_modes(doc, calc);
        let _ = app.studio3d_action(Action::ToggleModeAnimation);
        let path = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(path.displayed_structure().atoms[2].xyz, [1.5, 1., 0.]);
        assert_eq!(path.compute_result.as_ref().unwrap().active_frame, 1);
        let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Input));
        let _ = app.studio3d_action(Action::ApplyTrajectoryFrame);
        let path = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(path.structure.atoms[2].xyz, [1.9, 1., 0.]);
        assert_eq!(path.compute_result.as_ref().unwrap().applied_frame, Some(1));
    }

    #[test]
    fn imported_ts_vibration_returns_to_the_refined_saddle_after_scrubbing() {
        use super::super::{Action, view};
        use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
        let (doc, mut calc) = stored_ts(0, 2);
        saved_search(&mut calc).irc = None;
        // The NEB climbing image was saved before the saddle was refined.
        calc.trajectory.as_mut().unwrap().positions_angstrom[15] = 1.9;
        let mut app = path_with_modes(doc, calc);
        let original = app.tab.studio3d.as_ref().unwrap().structure.clone();
        for action in [
            Action::ScrubTrajectory(0),
            Action::ReturnToWorkingStructure,
            Action::ToggleModeAnimation,
        ] {
            let _ = app.studio3d_action(action);
        }
        let path = app.tab.studio3d.as_mut().unwrap();
        assert!(path.mode_animating);
        path.mode_phase = std::f64::consts::FRAC_PI_2;
        let _ = app.studio3d_action(Action::ToggleModeAnimation);
        let path = app.tab.studio3d.as_ref().unwrap();
        let vp = view::viewport(path, CanvasTheme::Light, ColorTheme::default());
        assert_eq!(vp.preview_coords.unwrap()[2], [1.5, 1., 0.]);
        assert_eq!(path.displayed_structure().atoms[2].xyz, [1.25, 1., 0.]);
        assert_eq!(path.structure, original);
        assert_eq!(
            path.compute_result.as_ref().unwrap().frames[1].coords[2],
            [1.9, 1., 0.]
        );
        let _ = app.studio3d_action(Action::ScrubTrajectory(1));
        let path = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(path.displayed_structure().atoms[2].xyz, [1.9, 1., 0.]);

        for action in [Action::ScrubTrajectory(2), Action::ApplyTrajectoryFrame] {
            let _ = app.studio3d_action(action);
        }
        assert_ne!(app.tab.studio3d.as_ref().unwrap().structure, original);
        for action in [Action::RevertTrajectory, Action::ToggleModeAnimation] {
            let _ = app.studio3d_action(action);
        }
        let path = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(path.structure, original);
        assert_eq!(path.displayed_structure().atoms[2].xyz, [1.5, 1., 0.]);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn imported_ts_vibration_export_is_independent_of_the_selected_path_image() {
        use super::super::{Action, analyze::AnimationExportSpec};
        use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
        let (doc, calc) = stored_ts(0, 2);
        let mut app = path_with_modes(doc, calc);
        for action in [Action::ScrubTrajectory(2), Action::ReturnToWorkingStructure] {
            let _ = app.studio3d_action(action);
        }
        let path = app.tab.studio3d.as_ref().unwrap();
        let export =
            AnimationExportSpec::from_studio(path, CanvasTheme::Light, ColorTheme::default())
                .unwrap();
        assert_eq!(export.frame_coords[0][2], [1.5, 1., 0.]);
        assert_eq!(export.frame_coords[4][2], [1.25, 1., 0.]);
        assert_eq!(path.compute_result.as_ref().unwrap().active_frame, 2);
    }

    #[test]
    fn imported_ts_vibration_alignment_rotates_the_mode_only_with_its_saddle() {
        use super::super::Action;
        let (doc, calc) = stored_ts(0, 2);
        let mut app = path_with_modes(doc, calc);
        let result = app
            .tab
            .studio3d
            .as_mut()
            .unwrap()
            .compute_result
            .as_mut()
            .unwrap();
        // For an exact fit, make the first frame the saddle rotated 90 degrees and translated.
        result.frames[0].coords = result.frames[1]
            .coords
            .iter()
            .map(|&[x, y, z]| [4. - y, 2. + x, z])
            .collect();
        let expected = result.frames[0].coords[2];
        for action in [Action::ScrubTrajectory(2), Action::AlignFrameToStart] {
            let _ = app.studio3d_action(action);
        }
        let result = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .compute_result
            .as_ref()
            .unwrap();
        assert_eq!(result.modes[0].displacements[2], [-1., 0., 0.]);
        for action in [
            Action::ScrubTrajectory(1),
            Action::AlignFrameToStart,
            Action::ToggleModeAnimation,
        ] {
            let _ = app.studio3d_action(action);
        }
        let path = app.tab.studio3d.as_mut().unwrap();
        path.mode_phase = std::f64::consts::FRAC_PI_2;
        let actual = path.displayed_structure().atoms[2].xyz;
        assert!(
            len3(sub3(actual, add3(expected, [0., -0.25, 0.]))) < 1e-9,
            "{actual:?}"
        );
    }

    #[test]
    fn import_from_2d_ts_result_populates_neb_endpoints_path_and_imaginary_mode() {
        let (doc, calc) = stored_ts(0, 2);
        let (r_struct, p_struct, comp, summary) =
            import_from_2d_ts_result(&doc, &calc).expect("import 2D TS");
        assert_eq!(r_struct.atoms.len(), 3);
        assert_eq!(p_struct.atoms.len(), 3);
        assert_eq!(comp.frames.len(), 3);
        assert_eq!(summary.ts_image, 1);
        assert!(summary.barriers_kcal().unwrap().0 > 15.0);
        assert!(summary.reaction_energy_kcal < 0.0);
        assert_eq!(comp.modes.len(), 1);
        assert!((comp.modes[0].freq_cm1 - (-420.0)).abs() < 1e-6);
    }
}
