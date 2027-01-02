//! Zero-pressure crystal search. Each atom list has its own breeding pool. Workers share no mutable state.
//! Energies are comparable within one model. Variable-composition rankings use a sampled hull.
mod campaign;
pub use campaign::{Campaign, Refinement, combine};
mod composition;
mod diversity;
mod geometry;
mod hull;
mod matching;
mod restack;
mod schedule;
mod workers;
pub use composition::Composition;

use crate::{
    Failure,
    periodic::{CellOptOptions, MACE_WEIGHTS_SHA256, PET_WEIGHTS_SHA256, PetConfig, SearchWorker},
};
use reshiki_model::chemistry::ELEMENTS;
use reshiki_xtb_worker::{client::Cancel, protocol::MlipOpen};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Clone)]
pub enum SearchModel {
    Orb(MlipOpen),
    MaceMetal(PathBuf),
    Pet(PetConfig),
}

impl SearchModel {
    /// Model and checkpoint used for ranking, including campaign refinements.
    pub fn identity(&self) -> (&str, Option<&str>) {
        match self {
            Self::Orb(model) => (&model.model_id, model.weights_sha256.as_deref()),
            Self::MaceMetal(_) => ("mace-mp-0b3", Some(MACE_WEIGHTS_SHA256)),
            Self::Pet(_) => ("pet-oam-l", Some(PET_WEIGHTS_SHA256)),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Structure {
    pub numbers: Vec<u8>,
    pub cell_ang: [[f64; 3]; 3],
    pub positions_ang: Vec<[f64; 3]>,
}

// SplitMix64. Keep proposal sequences reproducible across platforms.
struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    fn index(&mut self, n: usize) -> usize {
        (self.unit() * n as f64) as usize
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Options {
    pub population: usize,
    pub workers: usize,
    pub max_relaxations_per_size: usize,
    pub steps: usize,
    pub seed: u64,
    pub random_only: bool,
    pub explore: bool,
    pub budget: Option<usize>,
    pub grow_to: Option<usize>,
    pub restack: bool,
    pub space_groups: bool,
    pub live: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub id: usize,
    pub species: Vec<&'static str>,
    #[serde(flatten)]
    pub structure: Structure,
    pub energy_ev_per_atom: f64,
    pub formation_ev_per_atom: Option<f64>,
    pub above_hull_ev_per_atom: Option<f64>,
    pub fmax_ev_per_ang: f64,
    pub stress_max_gpa: f64,
    pub backend: String,
}

impl Candidate {
    // Preserve the actual minimum for the live and final hulls. Break exact
    // degeneracies in favour of the smaller periodic representation.
    fn preferred_over(&self, other: &Self) -> bool {
        (self.energy_ev_per_atom, self.structure.numbers.len())
            < (other.energy_ev_per_atom, other.structure.numbers.len())
    }
}

#[derive(Debug, Serialize)]
pub struct Attempt {
    pub id: usize,
    pub numbers: Vec<u8>,
    pub generation: usize,
    pub operator: &'static str,
    pub parents: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requested_space_group: Option<u16>,
    pub evaluations: usize,
    pub steps: usize,
    pub status: &'static str,
    pub energy_ev_per_atom: Option<f64>,
    pub duplicate_of: Option<usize>,
    pub stop: Option<crate::periodic::CellStop>,
    pub fmax_ev_per_ang: Option<f64>,
    pub stress_max_gpa: Option<f64>,
    pub volume_ratio: Option<f64>,
}

#[derive(Debug, Serialize)]
pub struct Report {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub campaign: Option<Campaign>,
    pub experimental: bool,
    pub atom_counts: Vec<Vec<usize>>,
    pub model: String,
    pub weights_sha256: Option<String>,
    pub elements: Vec<&'static str>,
    pub variable_composition: bool,
    pub options: Options,
    pub attempts: usize,
    pub evaluations: usize,
    pub elapsed_seconds: f64,
    /// Candidate IDs of the pure phases used for formation energies, in element order.
    pub elemental_references: Option<Vec<usize>>,
    pub warnings: Vec<String>,
    // Keep size coverage before merging equivalent supercells. A second
    // model can fill a missing size only after primary-model relaxation.
    #[serde(skip)]
    missing_cells: std::collections::BTreeSet<Vec<u8>>,
    pub candidates: Vec<Candidate>,
}

fn symbols(numbers: &[u8]) -> Vec<&'static str> {
    numbers
        .iter()
        .map(|&z| ELEMENTS[usize::from(z)].symbol)
        .collect()
}

fn propose(
    numbers: &[u8],
    pool: &[&Candidate],
    other: Option<&Candidate>,
    rng: &mut Rng,
) -> Option<(Structure, &'static str, Vec<usize>)> {
    for _ in 0..64 {
        let p = rng.unit();
        if p < 0.1
            && let Some(parent) = other
        {
            // The atom lists are sorted. Randomize equivalent parent sites before
            // changing the boundary between species.
            let mut child = parent.structure.clone();
            let mut start = 0;
            for group in child.numbers.chunk_by(|a, b| a == b) {
                for j in 1..group.len() {
                    child
                        .positions_ang
                        .swap(start + j, start + rng.index(j + 1));
                }
                start += group.len();
            }
            child.numbers.copy_from_slice(numbers);
            if geometry::valid(&child) {
                return Some((child, "substitution", vec![parent.id]));
            }
        } else if pool.is_empty() || p >= 0.75 {
            if let Some(s) = geometry::random(numbers, rng) {
                return Some((s, "random", vec![]));
            }
        } else {
            let i = rng.index(pool.len());
            let a = pool[i];
            if p < 0.45 && pool.len() > 1 {
                let b = pool[(i + 1 + rng.index(pool.len() - 1)) % pool.len()];
                if let Some(s) = geometry::crossover(&a.structure, &b.structure, rng) {
                    return Some((s, "crossover", vec![a.id, b.id]));
                }
            } else if let Some(s) = geometry::mutate(&a.structure, rng) {
                return Some((s, "mutation", vec![a.id]));
            }
        }
    }
    None
}

fn restart_seed(
    numbers: &[u8],
    scale: f64,
    space_group: bool,
    rng: &mut Rng,
) -> Option<(Structure, Option<u16>)> {
    // If previous cells hit the volume guard, shift the next starting density.
    // Scale the atoms with the cell and recheck periodic contacts after shrinking.
    for _ in 0..8 {
        let (mut s, group) = if space_group
            && let Some((crystal, group)) = geometry::space_group_seed(numbers, rng)
        {
            (crystal, Some(group))
        } else if let Some(crystal) =
            geometry::symmetry_seed(numbers, rng).or_else(|| geometry::random(numbers, rng))
        {
            (crystal, None)
        } else {
            continue;
        };
        for v in s.cell_ang.iter_mut().chain(&mut s.positions_ang).flatten() {
            *v *= scale;
        }
        if geometry::valid(&s) {
            return Some((s, group));
        }
    }
    None
}

fn rank(report: &mut Report, composition: &Composition) {
    for numbers in &report.missing_cells {
        report.warnings.push(format!(
            "No converged candidates for {:?}.",
            symbols(numbers)
        ));
    }
    let candidates = &mut report.candidates;
    #[cfg(feature = "pet-native")]
    if report.model == "pet-oam-l" {
        let mut examples = Vec::new();
        let mut count = 0;
        for candidate in candidates.iter() {
            let s = &candidate.structure;
            if let Ok(sizes) = reshiki_pet::component_sizes(&s.positions_ang, s.cell_ang)
                && sizes.len() > 1
            {
                count += 1;
                if examples.len() < 4 {
                    examples.push(format!("#{} ({sizes:?})", candidate.id));
                }
            }
        }
        if count > 0 {
            report.warnings.push(format!(
                "PET sees disconnected groups in {count} retained structures at its {} Å cutoff. Check fragment placement before interpreting the ranking. Example IDs and group sizes in atoms include {}.",
                reshiki_pet::CUTOFF_ANG,
                examples.join(", ")
            ));
        }
    }
    if !composition.variable {
        candidates.sort_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom));
        return;
    }
    let references: Option<Vec<_>> = composition
        .elements
        .iter()
        .map(|z| {
            candidates
                .iter()
                .filter(|c| c.structure.numbers.iter().all(|n| n == z))
                .min_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom))
                .map(|c| c.id)
        })
        .collect();
    if references.is_none() {
        report.warnings.push("Missing converged elemental references. Formation energies and the sampled hull are unavailable.".into());
        return;
    }
    for (&z, &id) in composition
        .elements
        .iter()
        .zip(references.as_ref().unwrap())
    {
        let Some((_, cutoff)) = geometry::diatomic(z) else {
            continue;
        };
        let endpoint = candidates.iter().find(|c| c.id == id).unwrap();
        if !geometry::paired(&endpoint.structure, cutoff) {
            let symbol = ELEMENTS[usize::from(z)].symbol;
            let name = if z == 8 { "Oxygen" } else { symbol };
            report.warnings.push(format!("{name} reference #{id} is non-molecular by the {cutoff:.1} Å {symbol}–{symbol} contact check. Verify its energy independently before interpreting stability."));
        }
    }
    report.elemental_references = references;
    let counts = |c: &Candidate| {
        let mut counts = [0; 3];
        for (n, z) in counts.iter_mut().zip(&composition.elements) {
            *n = c.structure.numbers.iter().filter(|&atom| atom == z).count();
        }
        counts
    };
    let fractions = |c: &Candidate| counts(c).map(|n| n as f64 / c.structure.numbers.len() as f64);
    if composition.elements.len() == 3 {
        let points = candidates.iter().map(|c| (counts(c), c.energy_ev_per_atom));
        let Some(hull) = hull::TernaryHull::build(points.collect()) else {
            report
                .warnings
                .push("Energies exceed the range of the sampled hull.".into());
            return;
        };
        for (c, sample) in candidates.iter_mut().zip(hull.samples) {
            let (formation, above) = sample.distances(c.energy_ev_per_atom);
            c.formation_ev_per_atom = Some(formation);
            c.above_hull_ev_per_atom = Some(above);
        }
    } else {
        let points = candidates
            .iter()
            .map(|c| (fractions(c)[1], c.energy_ev_per_atom));
        let hull = hull::Hull::build(points.collect()).expect("both elemental references");
        for c in candidates.iter_mut() {
            let (formation, above) = hull.distances(fractions(c)[1], c.energy_ev_per_atom);
            c.formation_ev_per_atom = Some(formation);
            c.above_hull_ev_per_atom = Some(above);
        }
    }
    candidates.sort_by(|a, b| {
        a.above_hull_ev_per_atom
            .unwrap()
            .total_cmp(&b.above_hull_ev_per_atom.unwrap())
            .then_with(|| fractions(a)[1..].partial_cmp(&fractions(b)[1..]).unwrap())
            .then_with(|| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom))
    });
}

/// Each completed attempt is streamed to the caller, including failures.
pub fn run(
    exe: &Path,
    composition: Composition,
    model: SearchModel,
    options: Options,
    cancel: &Cancel,
    mut record: impl FnMut(
        &Attempt,
        Option<&Candidate>,
        &str,
        &std::collections::BTreeMap<String, f64>,
    ) -> Result<(), Failure>,
) -> Result<Report, Failure> {
    let started = Instant::now();
    if (options.restack && (!options.explore || options.grow_to.is_none()))
        || (options.space_groups && !options.explore)
        || (options.random_only && options.explore)
        || !(1..=8).contains(&options.workers)
        || options.population < 2
        || options.steps == 0
        || options.max_relaxations_per_size == 0
        || matches!(&model, SearchModel::Orb(orb) if orb.model_id != "orb-v3-conservative-20-omat")
    {
        return Err(Failure::Other(
            "invalid crystal search settings or unsupported model".into(),
        ));
    }
    let mut rng = Rng(options.seed);
    let total = options.total(&composition).map_err(Failure::Other)?;
    let atom_counts: Vec<Vec<usize>> = composition
        .groups
        .iter()
        .map(|g| {
            composition
                .elements
                .iter()
                .map(|z| g.iter().filter(|a| *a == z).count())
                .collect()
        })
        .collect();
    let (model_id, weights_sha256) = model.identity();
    let labels: Vec<_> = atom_counts
        .iter()
        .map(|counts| {
            if let Some(formula) = &composition.formula {
                return formula.clone();
            }
            let n = counts.iter().sum::<usize>();
            let gcd = (1..=n)
                .rev()
                .find(|&k| counts.iter().all(|v| v % k == 0))
                .unwrap();
            let mut label = String::new();
            for (&z, &count) in composition.elements.iter().zip(counts) {
                if count > 0 {
                    label.push_str(ELEMENTS[z as usize].symbol);
                    if count > gcd {
                        label.push_str(&(count / gcd).to_string());
                    }
                }
            }
            label
        })
        .collect();
    let mut report = Report {
        campaign: None,
        experimental: true,
        atom_counts,
        model: model_id.to_owned(),
        weights_sha256: weights_sha256.map(str::to_owned),
        elements: composition.symbols(),
        variable_composition: composition.variable,
        options: options.clone(),
        attempts: 0,
        evaluations: 0,
        elapsed_seconds: 0.,
        elemental_references: None,
        warnings: vec![],
        missing_cells: Default::default(),
        candidates: vec![],
    };
    let mut groups: Vec<_> = (0..composition.sizes())
        .map(|_| schedule::Population::default())
        .collect();
    let mut frontier = schedule::Frontier::default();
    let mut batch = 0;
    let mut run_batch = |workers: &workers::Workers| -> Result<bool, Failure> {
        let group = if batch < groups.len() {
            batch
        } else {
            frontier.choose(&groups, &labels, &options, batch - groups.len())
        };
        batch += 1;
        let numbers = &composition.groups[group];
        let label = &labels[group];
        let dimensions = if composition.variable {
            composition.elements.len()
        } else {
            1
        };
        let mut counts = [0; 3];
        for (x, &count) in counts.iter_mut().zip(&report.atom_counts[group]) {
            *x = count;
        }
        let mut population = std::mem::take(&mut groups[group]);
        let minima = &mut population.minima;
        let archive = || groups.iter().flat_map(|g| g.minima.iter());
        let other = if composition.variable && !options.random_only {
            // Transfer the best packing from the nearest earlier stoichiometry.
            archive()
                .filter(|c| c.structure.numbers.len() == numbers.len())
                .min_by_key(|c| {
                    c.structure
                        .numbers
                        .iter()
                        .zip(numbers)
                        .filter(|(a, b)| a != b)
                        .count()
                })
                .and_then(|nearest| {
                    archive()
                        .filter(|c| c.structure.numbers == nearest.structure.numbers)
                        .min_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom))
                })
        } else {
            None
        };
        // Transfer only from smaller cells discovered earlier in this run.
        // Keep all references, including the MP snapshot, outside the search.
        // Grow from a commensurate previous cell. Keep the lowest energy
        // parent and a geometrically different packing from that same size.
        let mut seeds = Vec::new();
        if options.grow_to.is_some() && population.spent == 0 {
            let compatible = groups.iter().enumerate().filter(|(i, g)| {
                let n = composition.groups[*i].len();
                labels[*i] == *label
                    && n < numbers.len()
                    && numbers.len().is_multiple_of(n)
                    && !g.minima.is_empty()
            });
            if let Some((i, source)) = compatible.max_by_key(|(i, _)| composition.groups[*i].len())
            {
                let copies = numbers.len() / composition.groups[i].len();
                let keep = if options.restack && copies == 2 { 6 } else { 2 };
                seeds = diversity::parents(
                    &source.minima,
                    keep.min(source.minima.len()),
                    &mut Default::default(),
                )
                .into_iter()
                .map(|p| (p, copies))
                .collect();
            }
        }
        // A separate stream keeps unsuccessful restacking trials from
        // changing the random starts in this generation.
        let stacking = options.restack && seeds.first().is_some_and(|(_, copies)| *copies == 2);
        let mut restacker = stacking.then(|| {
            restack::Restacker::new(
                &seeds,
                options.seed ^ (group as u64).wrapping_mul(0x9e3779b97f4a7c15),
            )
        });
        {
            let budget = if options.budget.is_some() {
                options
                    .max_relaxations_per_size
                    .min(population.spent + options.population.min(total - report.attempts))
            } else {
                options.max_relaxations_per_size
            };
            let mut fingerprints = Default::default();
            for first in (population.spent..budget).step_by(options.population) {
                let count = options.population.min(budget - first);
                if !options.random_only {
                    minima.sort_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom));
                }
                let keep = if options.random_only {
                    0
                } else {
                    (7 * minima.len().min(options.population)).div_ceil(10)
                };
                let pool = if options.explore {
                    diversity::parents(minima, keep, &mut fingerprints)
                } else {
                    minima[..keep].iter().collect()
                };
                let mut pending = Vec::with_capacity(count);
                for slot in 0..count {
                    if cancel.is_cancelled() {
                        return Err(crate::run::canceled());
                    }
                    let index = first + slot;
                    report.attempts += 1;
                    let mut attempt = Attempt {
                        id: report.attempts,
                        numbers: numbers.clone(),
                        generation: index / options.population,
                        operator: "random",
                        parents: vec![],
                        requested_space_group: None,
                        evaluations: 0,
                        steps: 0,
                        status: "generation_failed",
                        energy_ev_per_atom: None,
                        duplicate_of: None,
                        stop: None,
                        fmax_ev_per_ang: None,
                        stress_max_gpa: None,
                        volume_ratio: None,
                    };
                    let seed = if options.random_only {
                        None
                    } else if let Some(scale) =
                        population.restart.filter(|_| slot < count.div_ceil(2))
                    {
                        restart_seed(
                            numbers,
                            scale,
                            options.space_groups && slot % 4 == 0,
                            &mut rng,
                        )
                        .map(|(s, group)| {
                            attempt.requested_space_group = group;
                            (
                                s,
                                if group.is_some() {
                                    "space_group_restart"
                                } else {
                                    "restart"
                                },
                                vec![],
                            )
                        })
                    } else if index < 2
                        && geometry::diatomic(numbers[0]).is_some()
                        && numbers.first() == numbers.last()
                        && numbers.len().is_multiple_of(2)
                    {
                        geometry::molecular_seed(numbers, &mut rng)
                            .map(|s| (s, "molecular", vec![]))
                    } else if first == 0
                        // Keep an independent orbit at slot 2, a displaced
                        // supercell at 3 and a long-wave ripple at 7.
                        && slot != 2
                        && slot.is_multiple_of(2)
                        && slot < 16
                        && let Some(trial) = restacker.as_mut().and_then(|r| r.propose(slot / 2))
                    {
                        Some(trial)
                    } else if first == 0
                        && !seeds.is_empty()
                        && (if stacking {
                            matches!(slot, 3 | 7)
                        } else {
                            matches!(slot, 0 | 4)
                        })
                    {
                        let (parent, copies) = seeds[(slot / 4) % seeds.len()];
                        let local = slot < 4;
                        (0..8)
                            .find_map(|_| {
                                geometry::ripple(&parent.structure, copies, local, &mut rng)
                            })
                            .map(|s| {
                                (
                                    s,
                                    if local {
                                        "supercell_displacement"
                                    } else {
                                        "supercell_ripple"
                                    },
                                    vec![parent.id],
                                )
                            })
                    } else if options.explore
                        && first > 0
                        && slot % 6 == 2
                        && !pool.is_empty()
                        && numbers.len() > 1
                    {
                        let parent = pool[rng.index(pool.len())];
                        geometry::ripple(&parent.structure, 1, false, &mut rng)
                            .map(|s| (s, "ripple", vec![parent.id]))
                    } else if options.space_groups
                        && ((first == 0 && (slot % 4 == 1 || count == 1))
                            || (first > 0 && slot % 4 == 0))
                    {
                        geometry::space_group_seed(numbers, &mut rng)
                            .map(|(s, group)| {
                                attempt.requested_space_group = Some(group);
                                (s, "space_group", vec![])
                            })
                            .or_else(|| {
                                geometry::orbit_seed(numbers, &mut rng)
                                    .map(|s| (s, "orbit", vec![]))
                            })
                    } else if options.explore
                        && ((first == 0 && slot % 4 == 2)
                            || (first > 0
                                && if options.space_groups {
                                    slot % 8 == 3
                                } else {
                                    slot % 4 == 0
                                }))
                    {
                        geometry::orbit_seed(numbers, &mut rng).map(|s| (s, "orbit", vec![]))
                    } else if options.explore
                        && options.population >= 8
                        && index % 8 == 3
                        && numbers.first() != numbers.last()
                    {
                        geometry::decorate(numbers, &mut rng).map(|s| (s, "decoration", vec![]))
                    } else if first == 0 && slot % 2 == 1 {
                        geometry::symmetry_seed(numbers, &mut rng).map(|s| (s, "symmetry", vec![]))
                    } else {
                        None
                    };
                    let proposal = seed.or_else(|| propose(numbers, &pool, other, &mut rng));
                    let job = if let Some((start, operator, parents)) = proposal {
                        attempt.operator = operator;
                        attempt.parents = parents;
                        let initial_volume =
                            glam::DMat3::from_cols_array_2d(&start.cell_ang).determinant();
                        Some((initial_volume, workers.submit(start)?))
                    } else {
                        None
                    };
                    pending.push((attempt, job));
                }
                let before = minima.len();
                let mut expansion = 0_i32;
                for (mut attempt, job) in pending {
                    let Some((initial_volume, reply)) = job else {
                        record(&attempt, None, label, &Default::default())?;
                        continue;
                    };
                    let crate::periodic::Relaxed {
                        stop,
                        frame: last,
                        evaluations,
                        backend,
                        ..
                    } = reply
                        .recv()
                        .map_err(|_| Failure::crashed("Missing crystal relaxation result"))??;
                    attempt.evaluations = evaluations;
                    report.evaluations += attempt.evaluations;
                    attempt.steps = last.step;
                    attempt.stop = Some(stop);
                    if stop == crate::periodic::CellStop::AtomOverlap {
                        // The last accepted frame predates the failed trial.
                        attempt.status = "invalid_geometry";
                        record(&attempt, None, label, &Default::default())?;
                        continue;
                    }
                    let energy = last.energy_ev / numbers.len() as f64;
                    attempt.energy_ev_per_atom = Some(energy);
                    let structure = Structure {
                        numbers: numbers.clone(),
                        positions_ang: last.positions_ang,
                        cell_ang: last.cell_ang,
                    };
                    let ratio = glam::DMat3::from_cols_array_2d(&structure.cell_ang).determinant()
                        / initial_volume;
                    attempt.volume_ratio = Some(ratio);
                    attempt.fmax_ev_per_ang = Some(last.fmax_ev_per_ang);
                    attempt.stress_max_gpa = Some(last.stress_max_gpa);
                    let c = Candidate {
                        id: attempt.id,
                        species: symbols(numbers),
                        structure,
                        energy_ev_per_atom: energy,
                        formation_ev_per_atom: None,
                        above_hull_ev_per_atom: None,
                        fmax_ev_per_ang: last.fmax_ev_per_ang,
                        stress_max_gpa: last.stress_max_gpa,
                        backend,
                    };
                    if stop != crate::periodic::CellStop::Converged {
                        if ratio > 1.9 {
                            expansion += 1;
                        }
                        if ratio < 1. / 1.9 {
                            expansion -= 1;
                        }
                        attempt.status = "unconverged";
                        record(&attempt, Some(&c), label, &Default::default())?;
                        continue;
                    }
                    let retained = if !geometry::valid(&c.structure) {
                        attempt.status = "invalid_geometry";
                        None
                    } else if let Some(old) = minima
                        .iter_mut()
                        .find(|m| matching::equivalent(&m.structure, &c.structure))
                    {
                        attempt.duplicate_of = Some(old.id);
                        attempt.status = "duplicate";
                        if energy < old.energy_ev_per_atom {
                            *old = c;
                            Some(&*old)
                        } else {
                            None
                        }
                    } else {
                        attempt.status = "converged";
                        minima.push(c);
                        minima.last()
                    };
                    let changes = if (options.live || options.budget.is_some())
                        && let Some(c) = retained
                    {
                        frontier.update(label, counts, dimensions, c.energy_ev_per_atom)
                    } else {
                        Default::default()
                    };
                    record(&attempt, retained, label, &changes)?;
                }
                // Keep the elite pool but replace half the next generation after
                // a whole generation of failures or duplicates.
                population.spent += count;
                population.yield_fraction = (minima.len() - before) as f64 / count as f64;
                population.restart =
                    (minima.len() == before).then_some(1.15_f64.powi(expansion.signum()));
            }
        }
        if options.grow_to.is_some() {
            minima.sort_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom));
        }
        groups[group] = population;
        Ok(report.attempts < total)
    };
    // Worker-local weights survive changes of composition. Each proposal
    // still has a fresh optimizer and is recorded in submission order.
    workers::with_workers(exe, &model, &options, total, cancel, |workers| {
        while run_batch(workers)? {}
        Ok(())
    })?;
    for (numbers, schedule::Population { minima, .. }) in composition.groups.iter().zip(groups) {
        if minima.is_empty() {
            report.missing_cells.insert(numbers.clone());
        }
        for c in minima {
            if let Some(old) = report.candidates.iter_mut().find(|m| {
                m.structure.numbers.len() != numbers.len()
                    && matching::equivalent(&m.structure, &c.structure)
            }) {
                if c.preferred_over(old) {
                    *old = c
                }
            } else {
                report.candidates.push(c)
            }
        }
    }
    rank(&mut report, &composition);
    report.elapsed_seconds = started.elapsed().as_secs_f64();
    Ok(report)
}

#[test]
fn symmetry_restarts_retain_group_provenance_and_valid_density() {
    let mut rng = Rng(1234);
    let numbers = [8, 8, 46, 79];
    let trials: Vec<_> = (0..8)
        .filter_map(|_| restart_seed(&numbers, 1.15, true, &mut rng))
        .collect();
    assert!(trials.iter().any(|(_, group)| group.is_some()));
    assert!(
        trials
            .iter()
            .all(|(s, _)| s.numbers == numbers && geometry::valid(s))
    );
    assert!(
        restart_seed(&numbers, 1., false, &mut rng)
            .unwrap()
            .1
            .is_none()
    );
}
