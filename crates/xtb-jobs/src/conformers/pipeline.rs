//! Conformer sampling, clustering and xTB ranking.

use super::{Config, Diversity, Effort, Minimizer, Phase, Sampler};
use crate::{Failure, method, run, warm::WarmWorker};
use reshiki_io::geometry::{self, Client, Conformer, Ensemble, ForceField, Prepared};
use reshiki_model::{
    document::Document,
    models3d::Model3d,
    science::{self, Launch},
};
use reshiki_optimize::{
    KCAL_PER_HARTREE,
    conformers::{
        self, Candidate, Clustering, Metadynamics, PerCluster, Ranked, Settings, Start, Topology,
    },
};
use reshiki_qcdata::{Frame, MAX_SAVED_CONFORMERS, SearchSummary, Trajectory};
use reshiki_xtb_worker::{
    client::Cancel,
    protocol::{Engine, Method},
};
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc as sync_channel,
    },
    thread,
    time::{Duration, Instant},
};

const CANCELED: &str = "Calculation canceled";
const FRAME_MISMATCH: &str =
    "The 3D model does not match the generated conformers. Update the 3D model and run again.";

pub struct Search {
    /// The drawing component as the geometry worker sees it.
    prepared: Option<Prepared>,
    /// Atomic numbers in frame order (the model's atoms, then added hydrogens).
    numbers: Vec<u8>,
    /// Drawing atom of each frame atom, or `None` for model hydrogens.
    atoms: Vec<Option<u64>>,
    /// Drawing atom each model hydrogen is bonded to, or `None` elsewhere.
    parents: Vec<Option<u64>>,
    /// Bonds in frame order, for clustering.
    bonds: Vec<(usize, usize, u8)>,
    config: Config,
    unpinned_stereo: Vec<u64>,
    /// An inference error or a caller's note naming the unpinned centres.
    stereo_note: Option<String>,
    geometry: Client,
    executable: Option<PathBuf>,
    /// Template for every xTB optimization. The pipeline replaces positions,
    /// enables optimization, clears fixed atoms and uses one thread per job.
    job: run::Job,
}

impl Search {
    /// Build the search in the atom order of the molecule's 3D model.
    /// With no explicit xTB executable, resolve the current executable at the first xTB job.
    pub fn from_launch(
        doc: &Document,
        ids: &[u64],
        launch: &Launch,
        config: Config,
        mut job: run::Job,
        geometry: Client,
        executable: Option<PathBuf>,
    ) -> Result<Self, Failure> {
        // Report the method's spin restriction before preparing the drawing.
        let selected = config.effective_method(job.method.xtb_method());
        if !method::accepts_spin(selected, job.uhf) {
            return Err(Failure::Other(super::CLOSED_SHELL.into()));
        }
        let (prepared, parents, unpinned_stereo, stereo_note, bonds) = if config.sampler
            == Sampler::Metadynamics
        {
            // The launch is authoritative, including imported complexes and staged
            // models whose bridging hydrogens have no single drawing parent.
            job.positions.clone_from(&launch.frame.positions_angstrom);
            if job.masses.is_none() {
                job.masses = science::isotope_masses(&launch.frame);
            }
            if let Some(mlip) = &mut job.mlip {
                mlip.electronic_properties = None;
            }
            let bonds = science::frame_bonds(doc, &launch.atoms)
                .unwrap_or_else(|_| science::frame_drawing_bonds(doc, &launch.atoms));
            (None, vec![], vec![], None, bonds)
        } else {
            let mut prepared =
                Prepared::new(doc, ids).map_err(|error| Failure::Other(error.to_string()))?;
            let positions = launch
                .atoms
                .iter()
                .zip(&launch.frame.positions_angstrom)
                .filter_map(|(&id, &[x, y, z])| id.map(|id| (id, geometry::Point3 { x, y, z })))
                .collect();
            let (unpinned_stereo, stereo_note) = match prepared
                .pin_undefined_stereo(&positions, config.invert_undefined_stereo)
            {
                Ok(pinning) => (pinning.unpinned, None),
                Err(error) => (
                    vec![],
                    Some(format!(
                        "Could not preserve undefined stereocenters from the 3D model: {error}. Starts used the drawing's stereochemistry."
                    )),
                ),
            };
            let parents = science::hydrogen_parents(doc, launch).ok_or_else(|| {
                Failure::Other(
                    "The 3D model's hydrogens cannot be matched; update the 3D model".into(),
                )
            })?;
            let bonds = science::frame_bonds(doc, &launch.atoms)
                .map_err(|error| Failure::Other(error.to_string()))?;
            (Some(prepared), parents, unpinned_stereo, stereo_note, bonds)
        };
        job.method = run::worker_method(selected);
        job.scf = method::scf_options(selected, || job.scf).unwrap_or_default();
        job.solvent = job.solvent.filter(|_| method::supports_solvent(selected));
        // GFN-FF keeps one topology, from the 3D model, for every start.
        job.topology =
            (job.method == Method::Gfnff).then(|| launch.frame.positions_angstrom.clone());
        if job.method != Method::Mlip {
            job.mlip = None;
        }
        Ok(Self {
            prepared,
            numbers: launch.frame.numbers.clone(),
            atoms: launch.atoms.clone(),
            parents,
            bonds,
            config,
            unpinned_stereo,
            stereo_note,
            job,
            geometry,
            executable,
        })
    }

    /// The prepared drawing component used to sample conformer starts.
    pub fn prepared(&self) -> Option<&Prepared> {
        self.prepared.as_ref()
    }

    /// Describe the affected centres by name when the caller has labels for them.
    pub fn describe_unpinned_stereo(&mut self, describe: impl FnOnce(&[u64]) -> String) {
        if !self.unpinned_stereo.is_empty() {
            self.stereo_note = Some(describe(&self.unpinned_stereo));
        }
    }

    fn stereo_note(&self) -> Option<String> {
        self.stereo_note.clone().or_else(|| match self.unpinned_stereo.len() {
            0 => None,
            1 => Some(
                "1 undefined stereocentre could not be fixed from the 3D model. Both forms of it may appear among the conformers.".into(),
            ),
            count => Some(format!(
                "{count} undefined stereocentres could not be fixed from the 3D model. Both forms of each may appear among the conformers."
            )),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Found {
    pub sampler: Sampler,
    pub engine: Engine,
    /// Effective start minimizer, including MMFF-to-UFF fallback.
    pub minimizer: Minimizer,
    /// Algorithms selected for the converged representatives, including fallbacks.
    pub optimizers: Vec<reshiki_optimize::Method>,
    /// The report at exactly the final positions of `ranked[0]`.
    pub best: Arc<run::Report>,
    /// Lowest first, aligned onto the best.
    pub ranked: Vec<Ranked>,
    /// Valid minimized starts passed to clustering.
    pub starts: usize,
    pub clusters: usize,
    /// Representatives with successful xTB reports, out of those planned.
    pub reranked: usize,
    pub planned: usize,
    pub search: SearchSummary,
    /// Cancellation during re-ranking kept only completed representatives.
    pub stopped: bool,
    pub notes: Vec<String>,
    /// Seconds of the whole search.
    pub seconds: f64,
}

impl Found {
    /// The ensemble saved and exported by the Calculate card.
    pub fn trajectory(&self, frame: &Frame) -> Result<Trajectory, Failure> {
        let mut trajectory = conformers::trajectory(
            &self.ranked,
            &frame.numbers,
            frame.charge,
            frame.multiplicity,
        )
        .map_err(conformer_failure)?;
        if self.sampler == Sampler::Metadynamics {
            trajectory.minimizer_energies_hartree.clear();
        }
        trajectory.isotopes = frame.isotopes.clone();
        trajectory.masses_amu = frame.masses_amu.clone();
        Ok(trajectory)
    }
}

pub fn search_conformers(
    search: Search,
    cancel: &Cancel,
    mut on_event: impl FnMut(Phase),
) -> Result<Found, Failure> {
    let began = Instant::now();
    check_cancel(cancel)?;
    if search.atoms.len() != search.numbers.len() || search.numbers != search.job.numbers {
        return Err(frame_mismatch());
    }
    let dynamics = (search.config.sampler == Sampler::Metadynamics)
        .then(|| Metadynamics::new(&search.numbers, &search.bonds, &search.job.positions))
        .transpose()
        .map_err(conformer_failure)?;
    let mut notes: Vec<_> = search.stereo_note().into_iter().collect();
    let (mut starts, made, minimizer, used_unconverged_starts, outcomes) =
        if let Some(dynamics) = &dynamics {
            let results = explore(&search, dynamics, cancel, &mut on_event, &mut notes)?;
            (
                Vec::new(),
                results.len(),
                search.config.minimizer,
                false,
                Some(results),
            )
        } else {
            let Sampled {
                starts,
                made,
                minimizer,
                used_unconverged_starts,
            } = sample(&search, cancel, &mut on_event, &mut notes)?;
            let outcomes = if search.config.reranks() {
                None
            } else {
                let positions = starts
                    .iter()
                    .map(|start| start.positions.as_slice())
                    .collect();
                Some(optimize_all(
                    search.executable.as_deref(),
                    &search.job,
                    positions,
                    cancel,
                    &mut on_event,
                    |done, total| Phase::Minimizing { done, total },
                )?)
            };
            (starts, made, minimizer, used_unconverged_starts, outcomes)
        };
    let minimized = if let Some(outcomes) = outcomes {
        check_cancel(cancel)?;
        let mut finished = select_finished(outcomes, false)?;
        if let Some(dynamics) = &dynamics {
            let before = finished.reports.len();
            finished
                .reports
                .retain(|(_, report)| dynamics.accepts(&report.positions));
            if finished.reports.is_empty() {
                return Err(Failure::Other("No optimized conformer retained the initial connectivity, coordination and stereochemistry".into()));
            }
            let rejected = before - finished.reports.len();
            if rejected > 0 {
                notes.push(format!(
                    "{rejected} optimized starts failed the geometry screen and were left out."
                ));
            }
        }
        if finished.failed > 0 {
            let n = finished.failed;
            notes.push(format!(
                "{n} starts failed during optimization and were left out."
            ));
        }
        if finished.unconverged > 0 {
            let n = finished.unconverged;
            notes.push(format!(
                "{n} starts did not converge within the step limit and were left out."
            ));
        }
        starts = finished
            .reports
            .iter()
            .map(|(_, report)| Start {
                positions: report.positions.clone(),
                energy_hartree: report.energy,
            })
            .collect();
        Some(finished)
    } else {
        None
    };

    check_cancel(cancel)?;
    on_event(Phase::Clustering);
    let embedded_topology;
    let topology = if let Some(dynamics) = &dynamics {
        dynamics.topology()
    } else {
        let edges = search.bonds.into_iter().map(|(a, b, _)| [a, b]).collect();
        embedded_topology = Topology::new(search.numbers, edges).map_err(conformer_failure)?;
        &embedded_topology
    };
    let mut settings = Settings {
        diversity: match search.config.diversity {
            Diversity::Fine => conformers::Diversity::Fine,
            Diversity::Normal => conformers::Diversity::Normal,
            Diversity::Coarse => conformers::Diversity::Coarse,
        },
        per_cluster: if search.config.reranks() && search.config.three {
            PerCluster::Three
        } else {
            PerCluster::One
        },
        window_kcal: search.config.window_kcal,
        max_representatives: search.config.representatives,
        ..Settings::default()
    };
    // Two equivalent five-membered rings already give 2 × 10 × 10 mappings.
    if dynamics.is_some()
        && search
            .job
            .numbers
            .iter()
            .any(|&z| reshiki_qcdata::is_metal_atomic_number(z.into()))
    {
        settings.automorphism_cap = 256;
    }
    let clustering = conformers::cluster(topology, &starts, &settings);
    check_cancel(cancel)?;
    let clustering = clustering.map_err(conformer_failure)?;
    if clustering.truncated_automorphisms {
        notes.push(
            "Symmetry matching was truncated for this molecule; RMSDs may be slightly high.".into(),
        );
    }
    let representatives = representatives(&clustering, search.config.representatives)?;
    let planned = representatives.len();
    check_cancel(cancel)?;
    let missing_start = || Failure::Other("A conformer representative is missing its start".into());
    let start_for = |rep: &Representative| starts.get(rep.start).ok_or_else(missing_start);

    let reranking = minimized.is_none();
    let (engine, reports) = if let Some(minimized) = minimized {
        let reports = representatives
            .iter()
            .enumerate()
            .map(|(slot, rep)| {
                minimized
                    .reports
                    .get(rep.start)
                    .map(|(_, report)| (slot, report.clone()))
                    .ok_or_else(missing_start)
            })
            .collect::<Result<_, _>>()?;
        (minimized.engine, reports)
    } else {
        let positions = representatives
            .iter()
            .map(|rep| start_for(rep).map(|start| start.positions.as_slice()))
            .collect::<Result<_, _>>()?;
        let outcomes = optimize_all(
            search.executable.as_deref(),
            &search.job,
            positions,
            cancel,
            &mut on_event,
            |done, total| Phase::Reranking { done, total },
        );
        let stopped = cancel.is_cancelled();
        let finished = select_finished(outcomes?, stopped)?;
        if finished.failed > 0 {
            let n = finished.failed;
            notes.push(format!(
                "{n} representatives failed during optimization and were left out."
            ));
        }
        if finished.unconverged > 0 {
            let n = finished.unconverged;
            notes.push(format!(
                "{n} representatives did not converge within the step limit and were left out."
            ));
        }
        (finished.engine, finished.reports)
    };

    let candidates = reports
        .iter()
        .map(|(slot, report)| {
            let rep = representatives.get(*slot).ok_or_else(missing_start)?;
            Ok(Candidate {
                positions: report.positions.clone(),
                energy_hartree: report.energy,
                start_energy_hartree: start_for(rep)?.energy_hartree,
                cluster: rep.cluster,
                cluster_size: rep.cluster_size,
            })
        })
        .collect::<Result<_, Failure>>()?;
    let ranked = conformers::rank(topology, candidates, &settings).map_err(conformer_failure)?;
    let lowest = ranked.first().ok_or_else(no_representatives)?;
    // Ranking preserves the best coordinates. The energy distinguishes
    // reports at identical coordinates when their energies differ.
    let best = reports
        .iter()
        .map(|(_, report)| report)
        .find(|report| {
            report.positions == lowest.positions && report.energy == lowest.energy_hartree
        })
        .cloned()
        .ok_or_else(|| {
            Failure::Other("The lowest conformer's optimization report is missing".into())
        })?;
    if !reranking {
        check_cancel(cancel)?;
    }
    let counts = SearchSummary {
        requested: search.config.starts as usize,
        made,
        minimized: starts.len(),
        used_unconverged_starts,
        distinct: clustering.kept.len(),
        clusters: clustering.clusters.len(),
        rerank_planned: if reranking { planned } else { 0 },
        reranked: if reranking { reports.len() } else { 0 },
        kept: ranked.len().min(MAX_SAVED_CONFORMERS),
    };
    let mut optimizers = Vec::new();
    for (_, report) in &reports {
        for &method in &report.optimizers {
            if !optimizers.contains(&method) {
                optimizers.push(method);
            }
        }
    }
    Ok(Found {
        sampler: search.config.sampler,
        engine,
        minimizer,
        optimizers,
        best,
        ranked,
        starts: counts.minimized,
        clusters: counts.clusters,
        reranked: if dynamics.is_some() { 0 } else { reports.len() },
        planned: if dynamics.is_some() { 0 } else { planned },
        search: counts,
        stopped: reranking && cancel.is_cancelled(),
        notes,
        seconds: began.elapsed().as_secs_f64(),
    })
}

/// The force field used to prepare starting geometries for this minimizer.
pub fn starting_force_field(minimizer: Minimizer) -> ForceField {
    match minimizer {
        Minimizer::Mmff94 => ForceField::Mmff94,
        Minimizer::Uff => ForceField::Uff,
        Minimizer::Mmff94s | Minimizer::GfnFf | Minimizer::Gfn2 => ForceField::Mmff94s,
    }
}

struct Sampled {
    starts: Vec<Start>,
    made: usize,
    minimizer: Minimizer,
    used_unconverged_starts: bool,
}

fn sample(
    search: &Search,
    cancel: &Cancel,
    on_event: &mut impl FnMut(Phase),
    notes: &mut Vec<String>,
) -> Result<Sampled, Failure> {
    let prepared = search.prepared().ok_or_else(frame_mismatch)?;
    on_event(Phase::Starts);
    let minimizer = search.config.minimizer;
    let embedded = minimizer.xtb().is_some();
    let (field, mut effective) = sampling_minimizer(minimizer, prepared.mmff_available());
    if effective != minimizer {
        notes.push("MMFF cannot type this molecule (it has a metal); UFF minimized the starts. GFN-FF is recommended for metal complexes.".into());
    }
    let mode = if embedded {
        Ensemble::Embedded
    } else {
        Ensemble::Minimized
    };
    let total = search.config.starts as usize;
    let sampled = geometry_request(
        cancel,
        search.geometry.conformer_starts_with(
            prepared,
            field,
            search.config.starts,
            search.config.seed,
            mode,
            Instant::now() + Duration::from_secs(600),
            |done| on_event(Phase::Sampled { done, total }),
        ),
    )?;
    // The worker falls back to UFF when MMFF has no parameters (boron, O2, CO):
    // name the field that actually minimized the starts.
    if sampled.field != field && effective == minimizer && !embedded {
        effective = Minimizer::Uff;
        notes.push(format!(
            "MMFF has no parameters for this molecule; {} minimized the starts.",
            sampled.field.name()
        ));
    }
    let count = sampled.conformers.len();
    if let Some(reason) = sampled.stopped {
        notes.push(format!(
            "Sampling stopped early: {reason}. {count} starts were used."
        ));
    } else if count < total {
        notes.push(format!(
            "The geometry worker produced {count} of {total} requested starts."
        ));
    }
    if count == 0 {
        return Err(Failure::Other("No conformer starts were generated".into()));
    }
    // A start the force field left unconverged would cluster and rank by a
    // geometry and energy that are not a minimum; keep them only when no
    // start converged.
    let mut conformers = sampled.conformers;
    let used_unconverged_starts = !embedded && !conformers.iter().any(|entry| entry.converged);
    if used_unconverged_starts {
        notes.push(
            "No start converged with the force field: clustering used unconverged geometries, and the selected method re-optimized the representatives.".into(),
        );
    } else if !embedded {
        let before = conformers.len();
        conformers.retain(|entry| entry.converged);
        let dropped = before - conformers.len();
        if dropped > 0 {
            notes.push(format!(
                "{dropped} starts did not converge with the force field and were left out."
            ));
        }
    }
    let starts = conformers
        .into_iter()
        .map(|entry| {
            let positions = frame_positions(
                prepared.ids(),
                &search.atoms,
                &search.parents,
                &entry.conformer,
            )?;
            let energy_hartree = if embedded {
                0.0
            } else {
                entry.energy / KCAL_PER_HARTREE
            };
            Ok(Start {
                positions,
                energy_hartree,
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok(Sampled {
        starts,
        made: count,
        minimizer: effective,
        used_unconverged_starts,
    })
}

fn sampling_minimizer(minimizer: Minimizer, mmff_available: bool) -> (ForceField, Minimizer) {
    let field = starting_force_field(minimizer);
    if field != ForceField::Uff && !mmff_available {
        let effective = if minimizer.xtb().is_some() {
            minimizer
        } else {
            Minimizer::Uff
        };
        (ForceField::Uff, effective)
    } else {
        (field, minimizer)
    }
}

fn frame_positions(
    ids: &[u64],
    atoms: &[Option<u64>],
    parents: &[Option<u64>],
    conformer: &Conformer,
) -> Result<Vec<[f64; 3]>, Failure> {
    if ids.len() != conformer.original_atom_count
        || atoms.len() != parents.len()
        || atoms.len() != conformer.positions.len()
        || conformer.positions.len().checked_sub(ids.len())
            != Some(conformer.hydrogen_parents.len())
    {
        return Err(frame_mismatch());
    }
    let (originals, hydrogens) = conformer.positions.split_at(ids.len());
    let mut by_id: HashMap<_, _> = ids.iter().copied().zip(originals).collect();
    if by_id.len() != ids.len() {
        return Err(frame_mismatch());
    }
    let mut by_parent: HashMap<_, VecDeque<_>> = HashMap::new();
    for (&parent, point) in conformer.hydrogen_parents.iter().zip(hydrogens) {
        let id = *ids.get(parent).ok_or_else(frame_mismatch)?;
        by_parent.entry(id).or_default().push_back(point);
    }
    atoms
        .iter()
        .zip(parents)
        .map(|(&atom, &parent)| {
            let point = match (atom, parent) {
                (Some(id), None) => by_id.remove(&id),
                (None, Some(id)) => by_parent.get_mut(&id).and_then(VecDeque::pop_front),
                _ => None,
            }
            .ok_or_else(frame_mismatch)?;
            Ok([point.x, point.y, point.z])
        })
        .collect()
}

struct Representative {
    start: usize,
    cluster: usize,
    cluster_size: u32,
}

fn representatives(clustering: &Clustering, limit: usize) -> Result<Vec<Representative>, Failure> {
    clustering
        .representatives
        .iter()
        .take(limit)
        .map(|&start| {
            let (cluster, members) = clustering
                .clusters
                .iter()
                .enumerate()
                .find(|(_, members)| members.contains(&start))
                .ok_or_else(|| {
                    Failure::Other("A conformer representative is missing its cluster".into())
                })?;
            Ok(Representative {
                start,
                cluster,
                cluster_size: members.len() as u32,
            })
        })
        .collect()
}

type Optimization = (usize, Result<Arc<run::Report>, Failure>);

fn restart_parents<'a>(
    dynamics: &Metadynamics,
    results: &'a [Optimization],
    window_kcal: f64,
) -> Vec<&'a [[f64; 3]]> {
    if results.is_empty() {
        return Vec::new();
    }
    let topology = dynamics.topology();
    let identity = topology.automorphisms(1);
    // Tie-break by input order, independent of worker completion order.
    let mut minima: Vec<_> = results
        .iter()
        .filter_map(|(slot, result)| {
            let r = result.as_ref().ok()?;
            (r.converged && r.energy.is_finite() && dynamics.accepts(&r.positions)).then_some((
                r.energy,
                *slot,
                r.positions.as_slice(),
            ))
        })
        .collect();
    minima.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut parents = Vec::new();
    if let Some(&(best, _, _)) = minima.first() {
        for (energy, _, xyz) in minima {
            if parents.len() == 6 || (energy - best) * KCAL_PER_HARTREE > window_kcal {
                break;
            }
            // Keep atom correspondence during crossover. Full symmetry
            // matching is reserved for final clustering.
            if !parents
                .iter()
                .any(|&p| conformers::rmsd(topology, &identity, p, xyz).is_ok_and(|d| d < 0.2))
            {
                parents.push(xyz);
            }
        }
    }
    parents
}

/// Relax each batch without the bias before choosing parents for the next.
/// Keep all results for the usual global screening, clustering and ranking.
fn explore(
    search: &Search,
    dynamics: &Metadynamics,
    cancel: &Cancel,
    on_event: &mut impl FnMut(Phase),
    notes: &mut Vec<String>,
) -> Result<Vec<Optimization>, Failure> {
    let config = &search.config;
    let rounds = dynamics
        .rounds(config.effort, config.starts, config.seed)
        .map_err(conformer_failure)?;
    let total = config.starts as usize;
    let quick = config.effort == Effort::Quick;
    on_event(Phase::Exploring { done: 0, total });
    let masses = search.job.masses.clone().unwrap_or_else(|| {
        search
            .numbers
            .iter()
            .map(|&z| reshiki_model::chemistry::ELEMENTS[z as usize].average_mass_amu())
            .collect()
    });
    let executable = worker_path(search.executable.as_deref())?;
    let mut results: Vec<Optimization> = Vec::with_capacity(total);
    let mut offset = 0;
    let mut restarts = 0;
    for round in &rounds {
        check_cancel(cancel)?;
        let parents = restart_parents(dynamics, &results, config.window_kcal);
        restarts += usize::from(!parents.is_empty());
        let (pool, warning) = run::with_potential(&executable, &search.job, cancel, |potential| {
            dynamics.sample_round(potential, &masses, round, &parents, |done| {
                on_event(Phase::Exploring {
                    done: if quick { done } else { (offset + done) / 2 },
                    total,
                })
            })
        })?;
        if let Some(warning) = warning
            && !notes.contains(&warning)
        {
            notes.push(warning);
        }
        check_cancel(cancel)?;
        let end = round.completed();
        if !pool.is_empty() {
            let batch = optimize_all(
                Some(&executable),
                &search.job,
                pool.iter().map(Vec::as_slice).collect(),
                cancel,
                on_event,
                |done, count| {
                    if quick {
                        Phase::Minimizing { done, total: count }
                    } else {
                        Phase::Exploring {
                            done: offset + (end - offset) * (count + done) / (2 * count),
                            total,
                        }
                    }
                },
            )?;
            let base = results.len();
            results.extend(
                batch
                    .into_iter()
                    .map(|(slot, result)| (base + slot, result)),
            );
        } else {
            on_event(Phase::Exploring { done: end, total });
        }
        offset = end;
    }
    check_cancel(cancel)?;
    if !quick && rounds.len() > 1 {
        let steps: usize = rounds.iter().map(|r| r.dynamics_steps()).sum();
        notes.push(format!(
            "{} sampling · {} trajectories · {steps} MD steps · restarts from screened minima {restarts}",
            config.effort, rounds.len()
        ));
    }
    if results.len() < total {
        notes.push(format!(
            "Metadynamics retained {} of {total} starts after geometry screening.",
            results.len()
        ));
    }
    Ok(results)
}

fn worker_path(executable: Option<&Path>) -> Result<PathBuf, Failure> {
    match executable {
        Some(path) => Ok(path.to_owned()),
        None => {
            std::env::current_exe().map_err(|_| Failure::crashed("could not start the xTB worker"))
        }
    }
}

fn optimize_all(
    executable: Option<&Path>,
    template: &run::Job,
    positions: Vec<&[[f64; 3]]>,
    cancel: &Cancel,
    on_event: &mut impl FnMut(Phase),
    phase: impl Fn(usize, usize) -> Phase,
) -> Result<Vec<Optimization>, Failure> {
    let total = positions.len();
    if total == 0 {
        return Err(no_representatives());
    }
    on_event(phase(0, total));
    let path = worker_path(executable)?;
    let executable = path.as_path();
    // The card's Threads setting is how many xTB workers run at once.
    // For MLIP, keep a single worker so weights/GPU memory are never duplicated across workers,
    // and skip redundant per-conformer xTB single-point electronic-property passes.
    let is_mlip = template.method == Method::Mlip;
    let workers = if is_mlip {
        1
    } else {
        (template.threads.clamp(1, super::MAX_CONCURRENT_JOBS) as usize).min(total)
    };
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        let (completed_tx, completed) = sync_channel::channel();
        for index in 0..workers {
            let completed_tx = completed_tx.clone();
            let next = &next;
            let positions = &positions;
            let worker = thread::Builder::new()
                .name("conformer-xtb".into())
                .spawn_scoped(scope, move || {
                    // One ML Potential worker (and loaded model) serves every start.
                    let mut warm = is_mlip.then(|| WarmWorker::new(executable));
                    while !cancel.is_cancelled() {
                        let slot = next.fetch_add(1, Ordering::Relaxed);
                        let Some(xyz) = positions.get(slot) else {
                            break;
                        };
                        let mut job = template.clone();
                        job.positions = xyz.to_vec();
                        job.optimize = true;
                        job.fixed.clear();
                        job.threads = if is_mlip { template.threads.max(1) } else { 1 };
                        if let Some(mlip) = &mut job.mlip {
                            mlip.electronic_properties = None;
                        }
                        // Ranking needs each final geometry, never the optimization path.
                        let run = run::Run {
                            job,
                            capture: run::Capture::FinalOnly,
                        };
                        let result = match &mut warm {
                            Some(warm) => warm.execute(run, cancel, |_| {}),
                            None => run::execute(executable, run, cancel, |_| {}),
                        }
                        .map(|done| Arc::new(done.with_spin().0));
                        if completed_tx.send((slot, result)).is_err() {
                            break;
                        }
                    }
                });
            if let Err(error) = worker {
                if index == 0 {
                    return Err(Failure::Other(error.to_string()));
                }
                break;
            }
        }
        drop(completed_tx);
        let mut outcomes = Vec::with_capacity(total);
        let mut done = 0;
        for outcome in completed {
            done += 1;
            on_event(phase(done, total));
            outcomes.push(outcome);
        }
        Ok(outcomes)
    })
}

struct Finished {
    engine: Engine,
    reports: Vec<(usize, Arc<run::Report>)>,
    failed: usize,
    /// Optimizations that stopped at the step limit, left out.
    unconverged: usize,
}

fn select_finished(outcomes: Vec<Optimization>, stopped: bool) -> Result<Finished, Failure> {
    let mut reports = Vec::new();
    let mut first_failure = None;
    let mut failed = 0;
    let mut unconverged = 0;
    for (slot, result) in outcomes {
        match result {
            Ok(report) if !report.converged => {
                unconverged += 1;
                first_failure.get_or_insert(Failure::Other(
                    "The optimizations did not converge within the step limit".into(),
                ));
            }
            Ok(report) => reports.push((slot, report)),
            Err(error)
                if stopped
                    && matches!(error.reason(), Failure::Other(message) if message == CANCELED) => {
            }
            Err(error) => {
                failed += 1;
                first_failure.get_or_insert(error);
            }
        }
    }
    let engine = reports
        .first()
        .map(|(_, report)| report.engine.clone())
        .ok_or_else(|| {
            if stopped {
                canceled()
            } else {
                first_failure.unwrap_or_else(no_representatives)
            }
        })?;
    // Keep start and representative order independent of worker scheduling.
    reports.sort_unstable_by_key(|(slot, _)| *slot);
    Ok(Finished {
        engine,
        reports,
        failed,
        unconverged,
    })
}

/// Generate a starting model with the shared fresh/Update parameters.
pub fn generate_model(
    doc: &Document,
    ids: &[u64],
    generation: geometry::ModelGeneration,
    client: &Client,
    cancel: &Cancel,
) -> Result<Model3d, Failure> {
    let prepared = Prepared::new(doc, ids)
        .map_err(geometry_failure)?
        .without_retained_depth();
    let optimized = geometry_request(
        cancel,
        client.generate_seeded(&prepared, generation.force_field, generation.seed),
    )?;
    let mut model = prepared.model(&optimized).map_err(geometry_failure)?;
    model.seed = generation.seed;
    Ok(model)
}

fn geometry_request<T>(
    cancel: &Cancel,
    request: impl Future<Output = Result<T, geometry::Error>>,
) -> Result<T, Failure> {
    check_cancel(cancel)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Failure::Other(error.to_string()))?;
    let result = runtime.block_on(async {
        let wait_for_cancel = async {
            while !cancel.is_cancelled() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::select! {
            biased;
            () = wait_for_cancel => Err(canceled()),
            result = request => result.map_err(geometry_failure),
        }
    });
    check_cancel(cancel)?;
    result
}

fn check_cancel(cancel: &Cancel) -> Result<(), Failure> {
    if cancel.is_cancelled() {
        Err(canceled())
    } else {
        Ok(())
    }
}

fn canceled() -> Failure {
    Failure::Other(CANCELED.into())
}

fn frame_mismatch() -> Failure {
    Failure::Other(FRAME_MISMATCH.into())
}

fn no_representatives() -> Failure {
    Failure::Other("No conformer representatives were available to rank".into())
}

fn conformer_failure(error: conformers::Error) -> Failure {
    Failure::Other(error.to_string())
}

fn geometry_failure(error: geometry::Error) -> Failure {
    let summary = match &error {
        geometry::Error::Exit { code, .. } => match code {
            Some(code) => format!("Geometry worker exited with code {code}"),
            None => "Geometry worker stopped unexpectedly".into(),
        },
        geometry::Error::Timeout => "Geometry worker reached its request deadline".into(),
        geometry::Error::Protocol(_) => "Geometry worker protocol error".into(),
        geometry::Error::Io(_) => "Could not communicate with the geometry worker".into(),
        error => return Failure::Other(error.to_string()),
    };
    Failure::Crashed {
        summary,
        details: Some(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use geometry::Point3;
    use reshiki_model::{document::Point, models3d};

    #[test]
    fn starting_force_field_matches_the_minimizer() {
        for (minimizer, expected) in [
            (Minimizer::Mmff94s, ForceField::Mmff94s),
            (Minimizer::Mmff94, ForceField::Mmff94),
            (Minimizer::Uff, ForceField::Uff),
            (Minimizer::GfnFf, ForceField::Mmff94s),
            (Minimizer::Gfn2, ForceField::Mmff94s),
        ] {
            assert_eq!(starting_force_field(minimizer), expected, "{minimizer}");
        }
    }

    #[test]
    fn unavailable_mmff_records_uff_but_keeps_xtb_start_minimizers() {
        for minimizer in [Minimizer::Mmff94s, Minimizer::Mmff94] {
            assert_eq!(
                sampling_minimizer(minimizer, false),
                (ForceField::Uff, Minimizer::Uff)
            );
            assert_eq!(sampling_minimizer(minimizer, true).1, minimizer);
        }
        for minimizer in [Minimizer::GfnFf, Minimizer::Gfn2] {
            assert_eq!(
                sampling_minimizer(minimizer, false),
                (ForceField::Uff, minimizer)
            );
        }
        assert_eq!(
            sampling_minimizer(Minimizer::Uff, true),
            (ForceField::Uff, Minimizer::Uff)
        );
    }

    fn water_search(minimizer: Minimizer, geometry: Client) -> Search {
        let mut doc = Document::default();
        let oxygen = doc.add_atom("O", Point::default());
        let placed = vec![models3d::Placed {
            id: oxygen,
            xyz: [0.; 3],
        }];
        let hydrogens = vec![
            models3d::Hydrogen {
                parent: oxygen,
                xyz: [0.96, 0., 0.],
            },
            models3d::Hydrogen {
                parent: oxygen,
                xyz: [-0.24, 0.93, 0.],
            },
        ];
        doc.models.push(Model3d::new(
            &doc,
            placed,
            hydrogens,
            models3d::ForceField::Mmff94s,
        ));
        models3d::require_version(&mut doc);
        let launch = science::launch(&doc, oxygen, 0, 1).unwrap();
        let job = run::Job {
            optimize: false,
            frequencies: false,
            masses: None,
            isotope_labels: Vec::new(),
            numbers: launch.frame.numbers.clone(),
            positions: launch.frame.positions_angstrom.clone(),
            charge: 0,
            uhf: 0,
            method: Method::Gxtb,
            conventions: Default::default(),
            scf: reshiki_xtb_worker::protocol::ScfSettings {
                accuracy: Some(0.1),
                ..Default::default()
            },
            solvent: Some(method::solvent(reshiki_qcdata::SolventModel::Alpb, "water")),
            threads: 1,
            fixed: vec![],
            tight: false,
            topology: None,
            max_steps: None,
            properties: None,
            thermo: Default::default(),
            mlip: None,
        };
        let config = Config::new(1, minimizer, Diversity::Normal, 15., 20, 1).unwrap();
        Search::from_launch(&doc, &[oxygen], &launch, config, job, geometry, None).unwrap()
    }

    #[test]
    fn dynamics_uses_the_whole_model_and_the_requested_engine() {
        use reshiki_qcdata::XtbMethod;
        let (doc, _) =
            reshiki_io::crystal::read("xyz", "3\nion pair\nZn 0 0 0\nCl 2.2 0 0\nCl -2.2 0 0\n")
                .unwrap();
        let atom = doc.atoms[0].id;
        let launch = science::launch_model(&doc, atom, 0, 1).unwrap();
        let mut config = Config::new(5, Minimizer::Gfn2, Diversity::Fine, 10., 20, 1).unwrap();
        assert_eq!(config.sampler, Sampler::Etkdg);
        assert_eq!(config.effective_method(XtbMethod::Mlip), XtbMethod::Gfn2Xtb);
        config.sampler = Sampler::Metadynamics;
        assert!(!config.reranks());
        assert_eq!(config.effective_method(XtbMethod::Mlip), XtbMethod::Mlip);
        assert_eq!(
            config.describe(XtbMethod::Gfn2Xtb),
            "GFN2-xTB metadynamics 5 starts · Butina 0.5 Å"
        );
        let mut job = water_search(Minimizer::Uff, Client::default()).job;
        job.method = Method::Mlip;
        job.numbers.clone_from(&launch.frame.numbers);
        let search =
            Search::from_launch(&doc, &[atom], &launch, config, job, Client::default(), None)
                .unwrap();
        assert_eq!(search.job.method, Method::Mlip);
        assert_eq!(search.job.positions, launch.frame.positions_angstrom);
        assert!(search.prepared().is_none());
    }

    #[test]
    fn gfn2_metadynamics_accepts_a_thousand_atom_model() {
        use std::fmt::Write;

        let count = 1_000;
        let mut xyz = format!("{count}\nhelium cluster\n");
        for i in 0..count {
            writeln!(xyz, "He {} {} {}", i % 10 * 4, i / 10 % 10 * 4, i / 100 * 4).unwrap();
        }
        let (doc, _) = reshiki_io::crystal::read("xyz", &xyz).unwrap();
        let atom = doc.atoms[0].id;
        let launch = science::launch_model(&doc, atom, 0, 1).unwrap();
        let mut config = Config::new(5, Minimizer::Gfn2, Diversity::Fine, 10., 20, 1).unwrap();
        config.sampler = Sampler::Metadynamics;
        let mut job = water_search(Minimizer::Uff, Client::default()).job;
        job.method = Method::Gfn2;
        job.numbers.clone_from(&launch.frame.numbers);
        let search =
            Search::from_launch(&doc, &[atom], &launch, config, job, Client::default(), None)
                .unwrap();
        assert_eq!(search.job.positions.len(), count);
    }

    #[test]
    #[ignore = "requires RESHIKI_SEARCH_TEST_WORKER pointing to an xTB-enabled ReShiki binary"]
    fn metadynamics_discovers_and_ranks_pentane_minima_without_embedding() {
        let executable = PathBuf::from(std::env::var_os("RESHIKI_SEARCH_TEST_WORKER").unwrap());
        let (doc, _) = reshiki_io::crystal::read(
            "xyz",
            include_str!(
                "../../../../tests/fixtures/xtb/conformers-desktop-pentane-macos-arm64.xyz"
            ),
        )
        .unwrap();
        let atom = doc.atoms[0].id;
        let launch = science::launch_model(&doc, atom, 0, 1).unwrap();
        for effort in Effort::ALL {
            let mut config =
                Config::new(12, Minimizer::Mmff94s, Diversity::Fine, 10., 60, 1).unwrap();
            config.sampler = Sampler::Metadynamics;
            config.effort = effort;
            let mut job = water_search(Minimizer::Uff, Client::default()).job;
            job.method = Method::Gfn2;
            job.solvent = None;
            job.numbers.clone_from(&launch.frame.numbers);
            job.threads = 2;
            let mut geometry = Client::default();
            geometry.limits.timeout = Duration::ZERO;
            let search = Search::from_launch(
                &doc,
                &[atom],
                &launch,
                config,
                job,
                geometry,
                Some(executable.clone()),
            )
            .unwrap();
            let mut phases = vec![];
            let found =
                search_conformers(search, &Cancel::default(), |phase| phases.push(phase)).unwrap();
            assert_eq!(phases[0], Phase::Exploring { done: 0, total: 12 });
            assert!(phases.contains(&Phase::Exploring {
                done: 12,
                total: 12
            }));
            assert_eq!(phases.last(), Some(&Phase::Clustering));
            assert_eq!(found.search.rerank_planned, 0);
            assert_eq!((found.reranked, found.planned), (0, 0));
            assert!(found.best.path.is_empty());
            assert_eq!(found.best.energy, found.ranked[0].energy_hartree);
            let path = found.trajectory(&launch.frame).unwrap();
            assert!(path.minimizer_energies_hartree.is_empty());
            assert!(path.energies_hartree.is_sorted_by(|a, b| a <= b));
            assert!(path.steps() >= 2, "{:?} {:?}", found.search, found.notes);
            if effort != Effort::Quick {
                let progress: Vec<_> = phases
                    .iter()
                    .filter_map(|p| match p {
                        Phase::Exploring { done, total: 12 } => Some(*done),
                        Phase::Clustering => None,
                        _ => panic!("Unexpected phase {p:?}"),
                    })
                    .collect();
                assert!(progress.is_sorted());
                assert!(
                    found
                        .notes
                        .iter()
                        .any(|s| s.contains("restarts from screened minima") && !s.ends_with(" 0"))
                );
            }
            eprintln!("{effort} {:?} {:?}", found.search, path.energies_hartree);
        }
    }

    #[test]
    fn a_geometry_startup_failure_stops_the_search_in_sampling() {
        let mut geometry = Client::default();
        geometry.limits.timeout = Duration::ZERO;
        let search = water_search(Minimizer::Mmff94s, geometry);
        let mut phases = vec![];
        let error =
            search_conformers(search, &Cancel::default(), |phase| phases.push(phase)).unwrap_err();
        assert_eq!(phases, [Phase::Starts]);
        assert!(error.to_string().starts_with("3D geometry: Worker limits"));
    }

    #[test]
    #[ignore = "requires RESHIKI_SEARCH_TEST_WORKER pointing to an xTB-enabled ReShiki binary"]
    fn search_funnel_counts_follow_the_pipeline() {
        let executable = PathBuf::from(std::env::var_os("RESHIKI_SEARCH_TEST_WORKER").unwrap());
        let geometry = Client::new(executable.clone(), Default::default()).unwrap();
        for minimizer in [Minimizer::Mmff94s, Minimizer::Gfn2] {
            let mut search = water_search(minimizer, geometry.clone());
            search.executable = Some(executable.clone());
            search.config.starts = 8;
            search.job.method = Method::Gfn2;
            search.job.solvent = None;
            let found = search_conformers(search, &Cancel::default(), |_| {}).unwrap();
            let counts = &found.search;
            assert_eq!(counts.requested, 8);
            assert!(counts.requested >= counts.made);
            assert!(counts.made >= counts.minimized);
            assert!(counts.minimized >= counts.distinct);
            assert!(counts.distinct >= counts.clusters);
            assert!(counts.clusters > 0);
            assert_eq!(counts.kept, found.ranked.len().min(MAX_SAVED_CONFORMERS));
            if minimizer.xtb().is_none() {
                assert!(counts.kept <= counts.reranked);
                assert!(counts.reranked <= counts.rerank_planned);
                assert!(counts.rerank_planned <= counts.distinct);
            } else {
                assert_eq!((counts.rerank_planned, counts.reranked), (0, 0));
            }
        }
    }

    #[test]
    fn an_xtb_minimizer_sets_the_method_and_options_for_every_job() {
        let gfnff = water_search(Minimizer::GfnFf, Client::default()).job;
        assert_eq!(gfnff.method, Method::Gfnff);
        assert_eq!(gfnff.topology.as_ref(), Some(&gfnff.positions));
        assert_eq!(gfnff.scf, Default::default());
        assert_eq!(gfnff.solvent, None);

        let gfn2 = water_search(Minimizer::Gfn2, Client::default()).job;
        assert_eq!(gfn2.method, Method::Gfn2);
        assert_eq!(gfn2.topology, None);
        assert_eq!(gfn2.scf.accuracy, Some(0.1));
        assert!(gfn2.solvent.is_some());
    }

    fn undefined_stereo_search(invert: bool, planar: bool) -> (Document, Search) {
        let mut doc = Document::default();
        let centre = doc.add_atom("C", Point::default());
        let mut placed = vec![models3d::Placed {
            id: centre,
            xyz: [0.; 3],
        }];
        for (element, [x, y, z]) in [
            ("F", [1., 1., 1.]),
            ("Cl", [1., -1., -1.]),
            ("Br", [-1., 1., -1.]),
            ("H", [-1., -1., 1.]),
        ] {
            let atom = doc.add_atom(element, Point::new(x * 42., y * 42.));
            doc.add_bond(centre, atom, 1, "plain");
            placed.push(models3d::Placed {
                id: atom,
                xyz: [x, y, if planar { 0. } else { z }],
            });
        }
        // Launch order differs from both drawing and native graph atom order.
        placed.rotate_left(2);
        doc.models.push(Model3d::new(
            &doc,
            placed,
            vec![],
            models3d::ForceField::Uff,
        ));
        models3d::require_version(&mut doc);
        let launch = science::launch(&doc, centre, 0, 1).unwrap();
        let mut job = water_search(Minimizer::Uff, Client::default()).job;
        job.numbers.clone_from(&launch.frame.numbers);
        job.positions.clone_from(&launch.frame.positions_angstrom);
        let mut config = Config::new(8, Minimizer::Uff, Diversity::Normal, 15., 20, 1).unwrap();
        assert!(!config.invert_undefined_stereo);
        config.invert_undefined_stereo = invert;
        let search = Search::from_launch(
            &doc,
            &[centre],
            &launch,
            config,
            job,
            Client::default(),
            None,
        )
        .unwrap();
        (doc, search)
    }

    #[test]
    fn undefined_stereo_search_pins_launch_configuration_and_inverts_only_when_requested() {
        for invert in [false, true] {
            let (doc, search) = undefined_stereo_search(invert, false);
            let source = Prepared::new(&doc, &[]).unwrap();
            assert!(
                source
                    .molecule()
                    .state
                    .metadata
                    .atoms
                    .iter()
                    .all(|atom| atom.chiral_tag == 0)
            );
            let request = search
                .prepared()
                .unwrap()
                .ensemble_request(ForceField::Uff, search.config.seed, 8, Ensemble::Embedded)
                .unwrap();
            assert_eq!(request.atoms[0].chiral_tag, if invert { 1 } else { 2 });
            assert!(request.atoms[1..].iter().all(|atom| atom.chiral_tag == 0));
            assert!(search.stereo_note().is_none());
            assert_eq!(search.prepared().unwrap().source(), &doc);
        }
    }

    #[test]
    fn undefined_stereo_search_reports_an_unreadable_model_configuration() {
        let (doc, mut search) = undefined_stereo_search(true, true);
        assert!(
            search
                .prepared()
                .unwrap()
                .molecule()
                .state
                .metadata
                .atoms
                .iter()
                .all(|atom| atom.chiral_tag == 0)
        );
        let note = search.stereo_note().unwrap();
        assert_eq!(
            note,
            "1 undefined stereocentre could not be fixed from the 3D model. Both forms of it may appear among the conformers."
        );
        search.describe_unpinned_stereo(|ids| {
            assert_eq!(ids, [doc.atoms[0].id]);
            "named centre".into()
        });
        assert_eq!(search.stereo_note().as_deref(), Some("named centre"));
    }

    fn conformer() -> Conformer {
        Conformer {
            positions: (0..5)
                .map(|x| Point3 {
                    x: f64::from(x),
                    y: 0.0,
                    z: 0.0,
                })
                .collect(),
            original_atom_count: 2,
            hydrogen_parents: vec![0, 1, 0],
        }
    }

    #[test]
    fn maps_original_ids_and_each_parents_hydrogens_in_order() {
        let positions = frame_positions(
            &[10, 20],
            &[Some(20), Some(10), None, None, None],
            &[None, None, Some(10), Some(10), Some(20)],
            &conformer(),
        )
        .unwrap();
        assert_eq!(
            positions,
            [
                [1., 0., 0.],
                [0., 0., 0.],
                [2., 0., 0.],
                [4., 0., 0.],
                [3., 0., 0.]
            ]
        );
    }

    #[test]
    fn rejects_a_missing_hydrogen() {
        let mut sample = conformer();
        sample.positions.pop();
        sample.hydrogen_parents.pop();
        assert_eq!(
            frame_positions(
                &[10, 20],
                &[Some(10), Some(20), None, None, None],
                &[None, None, Some(10), Some(10), Some(20)],
                &sample,
            )
            .unwrap_err()
            .to_string(),
            FRAME_MISMATCH
        );
    }

    #[test]
    fn rejects_an_extra_hydrogen() {
        assert_eq!(
            frame_positions(
                &[10, 20],
                &[Some(10), Some(20), None, None],
                &[None, None, Some(10), Some(20)],
                &conformer(),
            )
            .unwrap_err()
            .to_string(),
            FRAME_MISMATCH
        );
    }

    #[test]
    fn rejects_unknown_and_reused_atom_ids_and_wrong_parent_counts() {
        for (atoms, parents) in [
            (
                [Some(30), Some(20), None, None, None],
                [None, None, Some(10), Some(10), Some(20)],
            ),
            (
                [Some(20), Some(20), None, None, None],
                [None, None, Some(10), Some(10), Some(20)],
            ),
            (
                [Some(10), Some(20), None, None, None],
                [None, None, Some(10), Some(20), Some(20)],
            ),
            (
                [Some(10), Some(20), None, None, None],
                [None, None, Some(99), Some(10), Some(20)],
            ),
        ] {
            assert_eq!(
                frame_positions(&[10, 20], &atoms, &parents, &conformer())
                    .unwrap_err()
                    .to_string(),
                FRAME_MISMATCH
            );
        }
    }

    #[test]
    fn representatives_keep_order_and_match_any_member_of_their_cluster() {
        let clustering = Clustering {
            kept: vec![3, 1, 2, 4],
            clusters: vec![vec![3, 2, 4], vec![1]],
            representatives: vec![1, 2, 4],
            truncated_automorphisms: false,
        };
        let plan = representatives(&clustering, 2).unwrap();
        let rows: Vec<_> = plan
            .iter()
            .map(|rep| (rep.start, rep.cluster, rep.cluster_size))
            .collect();
        assert_eq!(rows, [(1, 1, 1), (2, 0, 3)]);
    }

    fn report(engine_name: &str) -> Arc<run::Report> {
        let mut engine = run::example_engine();
        engine.name = engine_name.into();
        Arc::new(run::Report {
            engine,
            computed: run::example_computed(-1.0, 1.0),
            energy: -1.0,
            converged: true,
            positions: vec![[0.0; 3]],
            steps: 0,
            optimizers: vec![],
            energies: vec![-1.0],
            path: vec![],
            evaluations: vec![],
        })
    }

    #[test]
    fn restart_ignores_unconverged_rearranged_and_duplicate_minima() {
        let seed = [[0., 0., 0.], [1.5, 0., 0.], [2.1, 1.4, 0.], [3.6, 1.4, 0.]];
        let bonds = [(0, 1, 1), (1, 2, 1), (2, 3, 1)];
        let dynamics = Metadynamics::new(&[6; 4], &bonds, &seed).unwrap();
        let mut bent = seed;
        bent[3] = [2.1, 1.4, 1.5];
        let mut broken = seed;
        broken[3][0] = 8.;
        let outcome = |slot, geometry: [[f64; 3]; 4], energy, converged| {
            let mut r = report("test");
            let data = Arc::get_mut(&mut r).unwrap();
            data.positions = geometry.to_vec();
            data.energy = energy;
            data.converged = converged;
            (slot, Ok(r))
        };
        let mut results = vec![
            outcome(3, seed, -2., false),
            outcome(1, broken, -3., true),
            outcome(4, seed, -1., true),
            outcome(2, bent, -1., true),
            outcome(0, seed, -0.9999, true),
        ];
        assert_eq!(
            restart_parents(&dynamics, &results, 5.),
            [bent.as_slice(), seed.as_slice()]
        );
        results.reverse();
        assert_eq!(
            restart_parents(&dynamics, &results, 5.),
            [bent.as_slice(), seed.as_slice()]
        );
        results.push(outcome(5, seed, -1.02, true));
        assert_eq!(restart_parents(&dynamics, &results, 5.), [seed.as_slice()]);
    }

    #[test]
    fn restart_excludes_a_lower_energy_optimized_double_bond_isomer() {
        let seed = [
            [-0.7, 1.25, 0.],
            [0., 0., 0.],
            [1.33, 0., 0.],
            [2.03, -1.25, 0.],
        ];
        let bonds = [(0, 1, 1), (1, 2, 2), (2, 3, 1)];
        let dynamics = Metadynamics::new(&[6; 4], &bonds, &seed).unwrap();
        let mut flipped = seed;
        flipped[3][1] *= -1.;
        let results = [flipped, seed]
            .into_iter()
            .enumerate()
            .map(|(slot, positions)| {
                let mut r = report("test");
                let data = Arc::get_mut(&mut r).unwrap();
                data.positions = positions.to_vec();
                data.energy = [-1.01, -1.][slot];
                (slot, Ok(r))
            })
            .collect::<Vec<_>>();
        assert_eq!(restart_parents(&dynamics, &results, 5.), [seed.as_slice()]);
    }

    #[test]
    fn cancellation_keeps_completed_reports_in_plan_order() {
        let first = report("first finished");
        let second = report("second finished");
        let selected = select_finished(
            vec![
                (3, Ok(first.clone())),
                (0, Err(canceled())),
                (4, Err(Failure::Scf("SCF failed".into()))),
                (2, Ok(second.clone())),
            ],
            true,
        )
        .unwrap();
        assert_eq!(selected.engine.name, "first finished");
        assert_eq!(selected.failed, 1);
        assert_eq!(selected.reports.len(), 2);
        assert_eq!((selected.reports[0].0, selected.reports[1].0), (2, 3));
        assert!(Arc::ptr_eq(&selected.reports[0].1, &second));
        assert!(Arc::ptr_eq(&selected.reports[1].1, &first));
    }

    #[test]
    fn no_completed_reports_returns_cancellation_or_the_first_failure() {
        let failed = || Err(Failure::Scf("SCF failed".into()));
        assert!(
            matches!(select_finished(vec![(1, failed()), (0, Err(canceled()))], true), Err(Failure::Other(message)) if message == CANCELED)
        );
        assert!(
            matches!(select_finished(vec![(1, failed()), (0, Err(Failure::crashed("worker stopped")))], false), Err(Failure::Scf(message)) if message == "SCF failed")
        );
    }
}
