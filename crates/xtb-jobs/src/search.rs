//! Zero-pressure crystal search. Each atom list has its own worker and breeding pool.
//! Energies are comparable within one model. Binary rankings use a sampled hull.
mod composition;
mod geometry;
mod hull;
mod matching;
pub use composition::Composition;

use crate::{
    Failure,
    periodic::{CellOptOptions, SearchWorker},
};
use reshiki_model::chemistry::ELEMENTS;
use reshiki_xtb_worker::{client::Cancel, protocol::MlipOpen};
use serde::Serialize;
use std::{path::Path, time::Instant};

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
    pub max_relaxations_per_size: usize,
    pub steps: usize,
    pub seed: u64,
    pub random_only: bool,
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

#[derive(Debug, Serialize)]
pub struct Attempt {
    pub id: usize,
    pub numbers: Vec<u8>,
    pub generation: usize,
    pub operator: &'static str,
    pub parents: Vec<usize>,
    pub evaluations: usize,
    pub steps: usize,
    pub status: &'static str,
    pub energy_ev_per_atom: Option<f64>,
    pub duplicate_of: Option<usize>,
}

#[derive(Debug, Serialize)]
pub struct Report {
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
    /// Candidate IDs of the pure phases used for binary formation energies, in element order.
    pub elemental_references: Option<[usize; 2]>,
    pub warnings: Vec<String>,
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
    pool: &[Candidate],
    other: Option<&Candidate>,
    rng: &mut Rng,
) -> Option<(Structure, &'static str, Vec<usize>)> {
    for _ in 0..64 {
        let p = rng.unit();
        if p < 0.1
            && let Some(parent) = other
        {
            // The atom lists are sorted. Randomize equivalent parent sites before
            // changing the boundary between the two species.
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
            let a = &pool[i];
            if p < 0.45 && pool.len() > 1 {
                let b = &pool[(i + 1 + rng.index(pool.len() - 1)) % pool.len()];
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

fn rank(report: &mut Report, composition: &Composition) {
    let candidates = &mut report.candidates;
    if !composition.variable {
        candidates.sort_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom));
        return;
    }
    let fraction = |c: &Candidate| {
        let numbers = &c.structure.numbers;
        numbers
            .iter()
            .filter(|&&z| z == composition.elements[1])
            .count() as f64
            / numbers.len() as f64
    };
    let Some(hull) = hull::Hull::build(
        candidates
            .iter()
            .map(|c| (fraction(c), c.energy_ev_per_atom))
            .collect(),
    ) else {
        report.warnings.push("Missing converged elemental references. Formation energies and the binary hull are unavailable.".into());
        return;
    };
    report.elemental_references = Some([0., 1.].map(|x| {
        candidates
            .iter()
            .filter(|c| fraction(c) == x)
            .min_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom))
            .expect("hull includes both endpoints")
            .id
    }));
    for c in candidates.iter_mut() {
        let (formation, above) = hull.distances(fraction(c), c.energy_ev_per_atom);
        c.formation_ev_per_atom = Some(formation);
        c.above_hull_ev_per_atom = Some(above);
    }
    candidates.sort_by(|a, b| {
        a.above_hull_ev_per_atom
            .unwrap()
            .total_cmp(&b.above_hull_ev_per_atom.unwrap())
            .then_with(|| fraction(a).total_cmp(&fraction(b)))
    });
}

/// Each completed attempt is streamed to the caller, including failures.
pub fn run(
    exe: &Path,
    composition: Composition,
    model: MlipOpen,
    options: Options,
    cancel: &Cancel,
    mut record: impl FnMut(&Attempt) -> Result<(), Failure>,
) -> Result<Report, Failure> {
    let started = Instant::now();
    if options.population < 2
        || options.steps == 0
        || options.max_relaxations_per_size == 0
        || model.model_id != "orb-v3-conservative-20-omat"
    {
        return Err(Failure::Other(
            "invalid crystal search settings or unsupported model".into(),
        ));
    }
    let mut rng = Rng(options.seed);
    let atom_counts = composition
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
    let mut report = Report {
        experimental: true,
        atom_counts,
        model: model.model_id.clone(),
        weights_sha256: model.weights_sha256.clone(),
        elements: symbols(&composition.elements),
        variable_composition: composition.variable,
        options: options.clone(),
        attempts: 0,
        evaluations: 0,
        elapsed_seconds: 0.,
        elemental_references: None,
        warnings: vec![],
        candidates: vec![],
    };
    let opts = CellOptOptions {
        max_steps: options.steps,
        ..Default::default()
    };
    for numbers in &composition.groups {
        let mut worker: Option<SearchWorker> = None;
        let mut minima: Vec<Candidate> = vec![];
        let mut pool = vec![];
        let other = if composition.variable && !options.random_only {
            // Transfer the best packing from the nearest earlier stoichiometry.
            report
                .candidates
                .iter()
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
                    report
                        .candidates
                        .iter()
                        .filter(|c| c.structure.numbers == nearest.structure.numbers)
                        .min_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom))
                })
        } else {
            None
        };
        for index in 0..options.max_relaxations_per_size {
            if cancel.is_cancelled() {
                return Err(crate::run::canceled());
            }
            if index % options.population == 0 && !options.random_only {
                minima.sort_by(|a, b| a.energy_ev_per_atom.total_cmp(&b.energy_ev_per_atom));
                let keep = (7 * minima.len().min(options.population)).div_ceil(10);
                pool = minima[..keep].to_vec();
            }
            report.attempts += 1;
            let mut attempt = Attempt {
                id: report.attempts,
                numbers: numbers.clone(),
                generation: index / options.population,
                operator: "random",
                parents: vec![],
                evaluations: 0,
                steps: 0,
                status: "generation_failed",
                energy_ev_per_atom: None,
                duplicate_of: None,
            };
            let Some((start, operator, parents)) = propose(numbers, &pool, other, &mut rng) else {
                record(&attempt)?;
                continue;
            };
            attempt.operator = operator;
            attempt.parents = parents;
            if worker.is_none() {
                worker = Some(SearchWorker::open(
                    exe,
                    &start,
                    model.clone(),
                    options
                        .steps
                        .saturating_mul(options.max_relaxations_per_size),
                    cancel,
                )?);
            }
            let w = worker.as_mut().unwrap();
            let before = w.evaluations;
            let (converged, last) = w.relax(start, &opts, cancel)?;
            attempt.evaluations = w.evaluations - before;
            report.evaluations += attempt.evaluations;
            attempt.steps = last.step;
            let energy = last.energy_ev / numbers.len() as f64;
            attempt.energy_ev_per_atom = Some(energy);
            let structure = Structure {
                numbers: numbers.clone(),
                positions_ang: last.positions_ang,
                cell_ang: last.cell_ang,
            };
            if !converged {
                attempt.status = "unconverged"
            } else if !geometry::valid(&structure) {
                attempt.status = "invalid_geometry"
            } else {
                let c = Candidate {
                    id: attempt.id,
                    species: symbols(numbers),
                    structure,
                    energy_ev_per_atom: energy,
                    formation_ev_per_atom: None,
                    above_hull_ev_per_atom: None,
                    fmax_ev_per_ang: last.fmax_ev_per_ang,
                    stress_max_gpa: last.stress_max_gpa,
                    backend: w.backend.clone(),
                };
                if let Some(old) = minima
                    .iter_mut()
                    .find(|m| matching::equivalent(&m.structure, &c.structure))
                {
                    attempt.duplicate_of = Some(old.id);
                    attempt.status = "duplicate";
                    if energy < old.energy_ev_per_atom {
                        *old = c
                    }
                } else {
                    attempt.status = "converged";
                    minima.push(c);
                }
            }
            record(&attempt)?;
        }
        if let Some(w) = worker {
            w.close(cancel)?;
        }
        if minima.is_empty() {
            report.warnings.push(format!(
                "No converged candidates for {:?}.",
                symbols(numbers)
            ));
        }
        for c in minima {
            if let Some(old) = report.candidates.iter_mut().find(|m| {
                m.structure.numbers.len() != numbers.len()
                    && matching::equivalent(&m.structure, &c.structure)
            }) {
                if c.energy_ev_per_atom < old.energy_ev_per_atom {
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
