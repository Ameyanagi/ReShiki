//! Reaction energies are ordinary, sequential molecule calculations. Their
//! results remain attached to each molecule; only the queue and summary live
//! with the open document.
use crate::app::workspace::accessible_command;
use crate::app::xtb::level::Level;
use crate::app::xtb::tone::{Tone, line};
use crate::app::xtb::{self, CalcTask, EnergyUnit, Outcome, Request, state};
use crate::app::{App, Message};
use iced::widget::column;
use iced::{Element, Task};
use reshiki::document::Document;
use reshiki::qcdata::{self, CalcResult, Frame};
use reshiki::reactions::ts_plan::Side;
use reshiki::science::{self, Freshness};
pub(in crate::app::xtb) use reshiki::xtb_data::species::Species;
use std::sync::{Arc, Weak};

use reshiki_xtb_jobs::conformers::KCAL_PER_HARTREE;
const TEMPERATURE_K: f64 = 298.15;

#[derive(Default)]
pub(in crate::app::xtb) struct State {
    batch: Option<Batch>,
    summaries: Vec<Summary>,
    stopped: Option<(u64, String)>,
}

struct Batch {
    arrow: u64,
    species: Vec<Species>,
    task: CalcTask,
    level: Level,
    snapshot: String,
    barrier_refusal: Option<String>,
    unverified_searches: Vec<Weak<CalcResult>>,
    next: usize,
    reused: usize,
    inputs: Vec<Input>,
    active: Option<u64>,
    review: bool,
    /// What starts once every species has its energy: a 2→2 search.
    then: Option<Then>,
}

pub(in crate::app::xtb) type Then = Box<dyn FnOnce(&mut App) -> Task<Message>>;

/// A reactant's optimized frame, with the drawing atom of each frame atom.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(in crate::app::xtb) type ReactantFrame = (Arc<Frame>, Vec<Option<u64>>);

impl Batch {
    fn is_current(&self, doc: &Document) -> bool {
        snapshot(doc, self.arrow, &self.species).as_ref() == Some(&self.snapshot)
    }
}

struct Summary {
    arrow: u64,
    species: Vec<Species>,
    task: CalcTask,
    level: Level,
    snapshot: String,
    barrier_refusal: Option<String>,
    reused: usize,
    inputs: Vec<Input>,
    preceding_ts: Vec<Weak<CalcResult>>,
}

/// The exact stored calculation used for one term, retained across later
/// calculations of the same species. Attachment IDs alone are not unique to
/// results, and a frame can have several calculations with different values.
pub(in crate::app::xtb) struct Input {
    pub(in crate::app::xtb) attachment: Option<u64>,
    pub(in crate::app::xtb) result: Arc<CalcResult>,
    previous: Vec<Weak<CalcResult>>,
    calculation_frame: Option<Arc<Frame>>,
}

impl Input {
    fn from_view(view: &science::ResultView<'_>) -> Self {
        Self {
            attachment: Some(view.stored.attachment),
            result: Arc::clone(&view.stored.result),
            previous: Vec::new(),
            calculation_frame: None,
        }
    }

    fn matches(&self, result: &Arc<CalcResult>) -> bool {
        Arc::ptr_eq(&self.result, result)
            || self
                .previous
                .iter()
                .any(|previous| xtb::is(previous, result))
    }

    pub(in crate::app::xtb) fn frame<'a>(&'a self, doc: &'a Document) -> Option<&'a Arc<Frame>> {
        self.calculation_frame
            .as_ref()
            .or_else(|| doc.science.frame(&self.result.frame))
    }
}

#[derive(Debug, PartialEq)]
pub(in crate::app::xtb) struct Totals {
    pub level: Level,
    pub energy: f64,
    pub gibbs: Option<f64>,
    /// The separated reactants' electronic energy and Gibbs free energy
    /// (hartree): the zero a 2→2 barrier is measured from. Not saved with
    /// a search's independent endpoints.
    pub reactants: Option<(f64, Option<f64>)>,
}

pub(super) struct EndpointResult {
    pub(super) totals: Totals,
    pub(super) frames: [Vec<Arc<Frame>>; 2],
}

impl EndpointResult {
    pub(super) fn from_search(doc: &Document, result: &CalcResult) -> Option<Self> {
        let endpoints = super::saved_search(result)?
            .independent_endpoints
            .as_ref()?;
        let qcdata::Settings::Xtb(settings) = &result.settings else {
            return None;
        };
        let frames = endpoints.frames.each_ref().map(|side| {
            side.iter()
                .filter_map(|hash| doc.science.frame(hash).cloned())
                .collect()
        });
        Some(Self {
            totals: Totals {
                level: Level::of(settings),
                energy: endpoints.energy_kcal,
                gibbs: endpoints.gibbs_kcal,
                reactants: None,
            },
            frames,
        })
    }
}

impl EndpointResult {
    /// The separated species saved with a 2→2 search.
    pub(super) fn saved_separated(doc: &Document, search: &CalcResult) -> Option<Self> {
        let reactants = saved_reactants(search)?;
        let mut saved = Self::from_search(doc, search)?;
        saved.totals.reactants = Some(reactants);
        Some(saved)
    }
}

impl Totals {
    /// A 2→2 search's barrier from these separated reactants, ΔE‡ and ΔG‡
    /// in kcal/mol; none when the saddle is at another method or solvent.
    pub(in crate::app::xtb) fn separated_barrier(
        &self,
        search: &CalcResult,
    ) -> Option<(f64, Option<f64>)> {
        let qcdata::Settings::Xtb(settings) = &search.settings else {
            return None;
        };
        if !self.level.matches(settings) {
            return None;
        }
        separated_barrier(search, self.reactants?)
    }

    fn line(&self, unit: EnergyUnit) -> String {
        format!(
            "Reaction energy · ΔE {} · {}",
            unit.format(self.energy),
            self.level.label()
        )
    }

    fn line_with_species(&self, unit: EnergyUnit, species: &[Species]) -> String {
        let mut line = self.line(unit);
        if let Some(note) = added_hydrogen_note(species) {
            line.push_str(&format!(" · {note}"));
        }
        line
    }
}

/// The separated reactants saved with a 2→2 search (hartree); a
/// free-energy search's only with a Gibbs energy.
fn saved_reactants(search: &CalcResult) -> Option<(f64, Option<f64>)> {
    let saved = super::saved_search(search)?;
    saved
        .separated_reactants_hartree
        .filter(|&(_, gibbs)| !saved.free_energy || gibbs.is_some())
}

/// Whether a batch has the species saved with a search: each molecule, by
/// its drawing atoms and elements, in its own charge and multiplicity.
/// Equal totals can hide a product pair in other states.
fn same_species(saved: &[Vec<Arc<Frame>>; 2], batch: &[Vec<Arc<Frame>>; 2]) -> bool {
    let species = |frames: &[Vec<Arc<Frame>>; 2]| {
        frames.each_ref().map(|side| {
            let mut species: Vec<_> = side
                .iter()
                .map(|frame| {
                    let mut atoms = frame.drawing_atoms.clone();
                    let mut numbers = frame.numbers.clone();
                    atoms.sort_unstable();
                    numbers.sort_unstable();
                    (atoms, numbers, frame.charge, frame.multiplicity)
                })
                .collect();
            species.sort_unstable();
            species
        })
    };
    species(saved) == species(batch)
}

/// Saves a 2→2 search's separated species with it: the reactants its
/// barrier is measured from and the reaction energy, so a reopened card
/// reads both as before.
pub(super) fn save_separated(
    science: &mut reshiki::science::Science,
    search: &Arc<CalcResult>,
    batch: EndpointResult,
) -> Result<(), String> {
    let Some(saved) = batch
        .totals
        .reactants
        .and_then(|reactants| science.record_separated_reactants(search, reactants))
    else {
        return Ok(());
    };
    // An electronic search saves no ΔG, even beside Opt+Freq species.
    let free_energy = super::saved_search(&saved).is_some_and(|search| search.free_energy);
    science.record_independent_endpoints(
        &saved,
        batch.totals.energy,
        batch.totals.gibbs.filter(|_| free_energy),
        batch.frames,
    )
}

/// A 2→2 search's barrier from the reactants saved with it, ΔE‡ and ΔG‡
/// in kcal/mol.
pub(super) fn saved_separated_barrier(search: &CalcResult) -> Option<(f64, Option<f64>)> {
    separated_barrier(search, saved_reactants(search)?)
}

/// A 2→2 search's barrier from separated reactants' electronic and Gibbs
/// energies (hartree), ΔE‡ and ΔG‡ in kcal/mol.
fn separated_barrier(
    search: &CalcResult,
    (energy, gibbs): (f64, Option<f64>),
) -> Option<(f64, Option<f64>)> {
    let ts = search.energy_hartree?;
    let gibbs = gibbs
        .zip(search.thermo.as_ref())
        .map(|(reactants, thermo)| {
            (ts + thermo.gibbs_correction_hartree - reactants) * KCAL_PER_HARTREE
        });
    Some(((ts - energy) * KCAL_PER_HARTREE, gibbs))
}

/// A conservative snapshot of roles and chemistry, independent of generated
/// 3D models and stored results. Edits never silently carry reviewed settings
/// over to a different species while the queue runs.
fn snapshot(doc: &Document, arrow: u64, species: &[Species]) -> Option<String> {
    if !super::review::reaction_arrow(doc, arrow) {
        return None;
    }
    let reaction = doc.reactions.iter().find(|r| r.arrow == arrow)?;
    let mut ids: Vec<_> = species
        .iter()
        .flat_map(|s| s.atoms.iter().copied())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let atoms: Option<Vec<_>> = ids
        .iter()
        .map(|&id| {
            let a = doc.atom(id)?;
            Some(serde_json::json!([
                a.id,
                a.element,
                a.charge,
                a.radical_electrons,
                a.singlet,
                a.isotope,
                a.explicit_h,
                a.no_implicit,
                a.aromatic,
                a.stereo,
                a.stereo_group,
                a.map_num,
                a.purpose,
                a.centroid,
                a.attachment,
            ]))
        })
        .collect();
    let bonds: Vec<_> = doc
        .bonds
        .iter()
        .filter(|b| ids.binary_search(&b.a).is_ok() || ids.binary_search(&b.b).is_ok())
        .map(|b| {
            serde_json::json!([
                b.a,
                b.b,
                b.order,
                b.stereo,
                b.stereo_atoms,
                b.stereo_authoritative,
                b.display,
                b.distance_derived,
            ])
        })
        .collect();
    let chemistry: Vec<_> = species
        .iter()
        .map(|species| science::baseline(doc, &species.atoms))
        .collect();
    let conditions = added_hydrogen_note(species)
        .map(|_| reshiki::reactions::calculation_condition_text(doc, reaction).collect::<Vec<_>>());
    Some(
        serde_json::json!([
            reaction.reactants,
            reaction.products,
            atoms?,
            bonds,
            chemistry,
            conditions
        ])
        .to_string(),
    )
}

fn valid_species(doc: &Document, species: &[Species]) -> bool {
    species.iter().any(|s| !s.product)
        && species.iter().any(|s| s.product)
        && species.iter().all(|s| {
            s.coefficient > 0
                && s.multiplicity > 0
                && s.atoms.first().map_or_else(
                    || !s.product && s.charge == 0 && s.multiplicity == 1,
                    |&atom| {
                        let molecule = reshiki::molecule_names::component(doc, atom);
                        molecule.len() == s.atoms.len()
                            && molecule.iter().all(|id| s.atoms.contains(id))
                    },
                )
        })
}

fn added_hydrogen_note(species: &[Species]) -> Option<String> {
    use super::scheme::plan::addition_note;
    use reshiki::reactions::review::HYDROGEN;
    let hydrogen = species.iter().find(|species| species.atoms.is_empty())?;
    Some(addition_note(HYDROGEN, hydrogen.coefficient))
}

fn hydrogen_launch() -> science::Launch {
    science::Launch {
        frame: Arc::new(Frame {
            numbers: vec![1, 1],
            positions_angstrom: vec![[0., 0., 0.], [0.7767, 0., 0.]],
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        }),
        atoms: vec![None, None],
        baseline: String::new(),
    }
}

/// axtb's automatic rotational symmetry number for its detected point group.
fn point_group_symmetry(group: &str) -> Option<u32> {
    match group.to_ascii_lowercase().as_str() {
        "c1" | "cs" | "ci" | "cinfv" | "kh" => Some(1),
        "dinfh" => Some(2),
        "t" | "td" | "th" => Some(12),
        "o" | "oh" => Some(24),
        "i" | "ih" => Some(60),
        group => {
            let (family, suffix) = group.split_at_checked(1)?;
            let order: u32 = suffix
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .parse()
                .ok()?;
            match family {
                "c" => Some(order),
                "d" => order.checked_mul(2),
                "s" => Some(order / 2),
                _ => None,
            }
        }
    }
}

/// Match both Calculate symmetry policies. For natural abundances the engine
/// reports the point group it detected. Isotope-labelled jobs request a
/// geometry-based override because the engine's detection ignores isotopes.
pub(in crate::app::xtb) fn matching_thermo(result: &CalcResult, frame: &Frame) -> bool {
    let (Some(thermo), Some(vibrations)) = (&result.thermo, &result.vibrations) else {
        return false;
    };
    let masses = &vibrations.masses_amu;
    if masses.len() != frame.numbers.len()
        || masses.iter().any(|mass| !mass.is_finite() || *mass <= 0.)
        || !frame.masses_amu.is_empty() && *masses != frame.masses_amu
    {
        return false;
    }
    let symmetry = if let Some(expected_masses) = reshiki::science::isotope_masses(frame) {
        if masses != &expected_masses {
            return false;
        }
        let labels: Vec<_> = frame
            .numbers
            .iter()
            .enumerate()
            .map(|(index, &number)| {
                u32::from(number) * 1000
                    + u32::from(frame.isotopes.get(index).copied().unwrap_or(0))
            })
            .collect();
        Some(qcdata::vibrational::rotational_symmetry_number(
            &labels,
            &frame.positions_angstrom,
            masses,
        ))
    } else if frame.masses_amu.is_empty() {
        thermo.point_group.as_deref().and_then(point_group_symmetry)
    } else {
        None
    };
    (thermo.temperature_k - TEMPERATURE_K).abs() < 1e-6
        && (thermo.pressure_pa - 101_325.).abs() < 1e-3
        && (thermo.frequency_scale - 1.).abs() < 1e-12
        && (thermo.rotor_cutoff_cm1 - 50.).abs() < 1e-12
        && (thermo.imaginary_cutoff_cm1 - 20.).abs() < 1e-12
        && symmetry == Some(thermo.symmetry_number)
        && thermo.gibbs_correction_hartree.is_finite()
}

/// Keep the entire reaction on the selected level (method and solvent), with
/// unconstrained optimized minima. Threads do not change result eligibility.
fn matching(
    result: &CalcResult,
    frame: &Frame,
    species: &Species,
    task: CalcTask,
    level: Level,
) -> bool {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return false;
    };
    optimized_at_level(result, frame, species, level)
        && settings.convergence
            == Some(if task == CalcTask::OptFreq {
                qcdata::Convergence::Tight
            } else {
                qcdata::Convergence::Normal
            })
        && (task != CalcTask::OptFreq || matching_thermo(result, frame))
}

/// Common chemistry and Hamiltonian checks. A scheme may reuse a Tight
/// electronic optimization even when no frequencies were requested with it.
fn optimized_at_level(result: &CalcResult, frame: &Frame, species: &Species, level: Level) -> bool {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return false;
    };
    let optimized = result.task == qcdata::Task::Optimize
        && result.status == qcdata::Status::Converged
        && result.energy_hartree.is_some_and(f64::is_finite);
    let settings_match = level.matches(settings)
        && settings.conventions == qcdata::XtbConventions::Axtb
        && settings.electronic_temperature_k.is_none()
        && settings.accuracy.is_none()
        && settings.max_iterations.is_none()
        && settings.scf_retries.is_empty()
        && settings.fixed_atoms.is_empty();
    optimized
        && settings_match
        && frame.charge == species.charge
        && frame.multiplicity == species.multiplicity
}

fn eligible(
    view: &science::ResultView<'_>,
    species: &Species,
    task: CalcTask,
    level: Level,
) -> bool {
    view.freshness == Freshness::Current
        && view.attachment.atoms.iter().flatten().count() == species.atoms.len()
        && species
            .atoms
            .iter()
            .all(|id| view.attachment.atoms.contains(&Some(*id)))
        && matching(&view.stored.result, view.frame, species, task, level)
}

fn reusable(doc: &Document, species: &Species, task: CalcTask, level: Level) -> Option<Input> {
    let &atom = species.atoms.first()?;
    science::results_for(doc, atom)
        .into_iter()
        .rev()
        .find(|view| eligible(view, species, task, level))
        .map(|view| Input::from_view(&view))
}

/// The scheme uses the same conservative eligibility rules as a single arrow.
/// A Tight optimization with frequencies is also a valid electronic-energy
/// input; asking for ΔE must not force a second optimization of that molecule.
#[cfg_attr(
    not(all(not(target_arch = "wasm32"), feature = "xtb")),
    allow(dead_code)
)]
pub(in crate::app::xtb) fn scheme_reusable(
    doc: &Document,
    atoms: &[u64],
    charge: i32,
    multiplicity: u32,
    level: Level,
    frequencies: bool,
) -> Option<(Arc<Frame>, Arc<CalcResult>, science::Launch)> {
    let species = Species {
        atoms: atoms.to_vec(),
        coefficient: 1,
        product: false,
        charge,
        multiplicity,
    };
    science::results_for(doc, *atoms.first()?)
        .into_iter()
        .rev()
        .find(|view| {
            eligible(view, &species, CalcTask::OptFreq, level)
                && view.stored.result.vibrations.as_ref().is_some_and(|v| {
                    v.frequencies_cm1
                        .iter()
                        .all(|frequency| frequency.is_finite() && *frequency >= -20.)
                })
                || !frequencies && eligible(view, &species, CalcTask::Optimize, level)
                || !frequencies
                    && view.freshness == Freshness::Current
                    && view.attachment.atoms.iter().flatten().count() == species.atoms.len()
                    && species
                        .atoms
                        .iter()
                        .all(|id| view.attachment.atoms.contains(&Some(*id)))
                    && matches!(&view.stored.result.settings, qcdata::Settings::Xtb(settings)
                        if settings.convergence == Some(qcdata::Convergence::Tight))
                    && optimized_at_level(&view.stored.result, view.frame, &species, level)
        })
        .and_then(|view| {
            Some((
                Arc::clone(view.frame),
                Arc::clone(&view.stored.result),
                science::Launch {
                    frame: Arc::clone(doc.science.frame(&view.attachment.frame)?),
                    atoms: view.attachment.atoms.clone(),
                    baseline: view.attachment.baseline.clone(),
                },
            ))
        })
}

/// Called immediately after ordinary storage. Only that newly stored result
/// can finish the active term, even if another eligible result exists.
fn completed(doc: &Document, species: &Species, task: CalcTask, level: Level) -> Option<Input> {
    let index = doc.science.results.len().checked_sub(1)?;
    science::results_for(doc, *species.atoms.first()?)
        .into_iter()
        .find(|view| view.index == index && eligible(view, species, task, level))
        .map(|view| Input::from_view(&view))
}

fn totals<'a>(
    values: impl IntoIterator<Item = (&'a Species, &'a CalcResult)>,
    task: CalcTask,
    level: Level,
) -> Option<Totals> {
    let mut energy = 0.;
    let mut gibbs = (task == CalcTask::OptFreq).then_some(0.);
    let mut reactants = (0., gibbs);
    for (species, result) in values {
        if result.status != qcdata::Status::Converged
            || !matches!(&result.settings, qcdata::Settings::Xtb(settings) if level.matches(settings))
        {
            return None;
        }
        let coefficient = f64::from(species.coefficient) * if species.product { 1. } else { -1. };
        let electronic = result.energy_hartree.filter(|e| e.is_finite())?;
        energy += coefficient * electronic;
        if !species.product {
            reactants.0 -= coefficient * electronic;
        }
        if let Some(total) = &mut gibbs {
            let correction = result.thermo.as_ref()?.gibbs_correction_hartree;
            *total += coefficient * (electronic + correction);
            if let Some(reactants) = reactants.1.as_mut().filter(|_| !species.product) {
                *reactants -= coefficient * (electronic + correction);
            }
        }
    }
    let energy = energy * KCAL_PER_HARTREE;
    let gibbs = gibbs.map(|g| g * KCAL_PER_HARTREE);
    (energy.is_finite() && gibbs.is_none_or(f64::is_finite)).then_some(Totals {
        level,
        energy,
        gibbs,
        reactants: Some(reactants),
    })
}

fn input_totals(
    doc: &Document,
    species: &[Species],
    inputs: &[Input],
    task: CalcTask,
    level: Level,
) -> Option<Totals> {
    current_totals(doc, species, inputs.iter(), task, level)
}

fn current_totals<'a>(
    doc: &Document,
    species: &[Species],
    inputs: impl Iterator<Item = &'a Input> + Clone,
    task: CalcTask,
    level: Level,
) -> Option<Totals> {
    let science = &doc.science;
    if inputs.clone().count() != species.len()
        || !inputs.clone().all(|input| {
            input.frame(doc).is_some()
                && input.attachment.is_none_or(|id| {
                    science
                        .results
                        .iter()
                        .any(|stored| stored.attachment == id && input.matches(&stored.result))
                        && science.attachment(id).is_some_and(|attachment| {
                            attachment.freshness(doc) == Freshness::Current
                        })
                })
        })
    {
        return None;
    }
    totals(
        species
            .iter()
            .zip(inputs.map(|input| input.result.as_ref())),
        task,
        level,
    )
}

fn profile_data<'a>(
    doc: &Document,
    species: &[Species],
    inputs: impl Iterator<Item = &'a Input> + Clone,
    task: CalcTask,
    level: Level,
) -> Option<EndpointResult> {
    let totals = current_totals(doc, species, inputs.clone(), task, level)?;
    let mut frames = [vec![], vec![]];
    for (species, input) in species.iter().zip(inputs) {
        frames
            .get_mut(usize::from(species.product))?
            .push(Arc::clone(input.frame(doc)?));
    }
    Some(EndpointResult { totals, frames })
}

impl State {
    /// Whether run `serial` is a species of a reaction energy run that no
    /// search follows.
    pub(in crate::app::xtb) fn energy_only(&self, serial: u64) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|batch| batch.active == Some(serial) && batch.then.is_none())
    }

    pub(in crate::app::xtb) fn placement_arrow(&self, doc: &Document, serial: u64) -> Option<u64> {
        let batch = self.batch.as_ref().filter(|b| b.active == Some(serial))?;
        batch.is_current(doc).then_some(batch.arrow)
    }

    /// The last stored result can finish the batch along with cached terms.
    /// Build the picture before committing so Undo restores the previous one.
    fn finishing_result(&self, doc: &Document, arrow: u64, serial: u64) -> Option<EndpointResult> {
        let batch = self
            .batch
            .as_ref()
            .filter(|b| b.arrow == arrow && b.active == Some(serial) && b.is_current(doc))?;
        let (current, remaining) = batch.species.get(batch.next..)?.split_first()?;
        let mut tail = vec![completed(doc, current, batch.task, batch.level)?];
        for species in remaining {
            tail.push(reusable(doc, species, batch.task, batch.level)?);
        }
        profile_data(
            doc,
            &batch.species,
            batch.inputs.iter().chain(&tail),
            batch.task,
            batch.level,
        )
    }

    /// Follow light or pinned copies while keeping Undo's original identity.
    pub(in crate::app::xtb) fn follow_result(
        &mut self,
        old: &science::Stored,
        new: &science::Stored,
    ) {
        let searches = self
            .batch
            .iter_mut()
            .map(|batch| &mut batch.unverified_searches)
            .chain(
                self.summaries
                    .iter_mut()
                    .map(|summary| &mut summary.preceding_ts),
            );
        for searches in searches {
            if searches
                .iter()
                .any(|previous| xtb::is(previous, &old.result))
            {
                searches.retain(|previous| previous.strong_count() > 0);
                searches.push(Arc::downgrade(&new.result));
            }
        }
        let inputs = self
            .batch
            .iter_mut()
            .flat_map(|batch| &mut batch.inputs)
            .chain(
                self.summaries
                    .iter_mut()
                    .flat_map(|summary| &mut summary.inputs),
            );
        for input in inputs {
            if input.attachment == Some(old.attachment) && input.matches(&old.result) {
                input
                    .previous
                    .retain(|previous| previous.strong_count() > 0);
                input.previous.push(Arc::downgrade(&input.result));
                input.result = Arc::clone(&new.result);
            }
        }
    }

    /// Each reactant's optimized geometry at `level` from a current
    /// summary, with the drawing atom of each frame atom.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(in crate::app::xtb) fn reactant_frames(
        &self,
        doc: &Document,
        arrow: u64,
        level: Level,
    ) -> Option<Vec<ReactantFrame>> {
        let summary = self.summaries.iter().rev().find(|summary| {
            summary.arrow == arrow
                && summary.level == level.effective()
                && snapshot(doc, arrow, &summary.species).as_ref() == Some(&summary.snapshot)
        })?;
        summary
            .species
            .iter()
            .zip(&summary.inputs)
            .filter(|(species, _)| !species.product)
            .map(|(_, input)| {
                let atoms = doc.science.attachment(input.attachment?)?.atoms.clone();
                Some((Arc::clone(input.frame(doc)?), atoms))
            })
            .collect()
    }

    /// The search a summary's energies were calculated for.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(in crate::app::xtb) fn link_search(
        &mut self,
        arrow: u64,
        level: Level,
        search: &Arc<CalcResult>,
    ) {
        if let Some(summary) = self
            .summaries
            .iter_mut()
            .rev()
            .find(|summary| summary.arrow == arrow && summary.level == level.effective())
        {
            summary.preceding_ts.push(Arc::downgrade(search));
        }
    }

    pub(in crate::app::xtb) fn in_progress(&self) -> bool {
        self.batch.is_some()
    }

    pub(in crate::app::xtb) fn running(&self, serial: u64) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|b| b.active == Some(serial))
    }

    pub(in crate::app::xtb) fn stop(&mut self, reason: &str) -> bool {
        let Some(batch) = self.batch.take() else {
            return false;
        };
        self.stopped = Some((batch.arrow, reason.into()));
        true
    }

    pub(in crate::app::xtb) fn progress(&self) -> Option<String> {
        let batch = self.batch.as_ref()?;
        Some(if batch.review {
            format!(
                "Reaction energy · review species {} of {}",
                batch.next + 1,
                batch.species.len()
            )
        } else {
            format!(
                "Reaction energy · species {} of {}",
                batch.next + 1,
                batch.species.len()
            )
        })
    }
}

impl App {
    /// Entered only after the shared review has validated every species.
    pub(in crate::app::xtb) fn xtb_reaction_energy_begin(
        &mut self,
        arrow: u64,
        species: Vec<Species>,
        task: CalcTask,
        barrier_refusal: Option<String>,
    ) -> Task<Message> {
        let level = self.xtb_level();
        self.xtb_reaction_energy_begin_at_level(
            arrow,
            species,
            task,
            barrier_refusal,
            level,
            (None, None),
        )
    }

    pub(super) fn xtb_reaction_energy_begin_at_level(
        &mut self,
        arrow: u64,
        species: Vec<Species>,
        task: CalcTask,
        barrier_refusal: Option<String>,
        level: Level,
        (unverified_search, then): (Option<Arc<CalcResult>>, Option<Then>),
    ) -> Task<Message> {
        // GFN-FF in any solvent is the gas phase, one level.
        let level = level.effective();
        if !xtb::available() || !self.xtb_can_start() {
            return Task::none();
        }
        if !matches!(task, CalcTask::Optimize | CalcTask::OptFreq)
            || !valid_species(&self.tab.doc, &species)
        {
            self.status = "Review the reaction species before calculating its energy".into();
            self.error = false;
            return Task::none();
        }
        let Some(snapshot) = snapshot(&self.tab.doc, arrow, &species) else {
            return Task::none();
        };
        self.tab.xtb.energy_state.stopped = None;
        self.tab.xtb.energy_state.batch = Some(Batch {
            arrow,
            species,
            task,
            level,
            snapshot,
            barrier_refusal,
            unverified_searches: unverified_search.iter().map(Arc::downgrade).collect(),
            next: 0,
            reused: 0,
            inputs: Vec::new(),
            active: None,
            review: false,
            then,
        });
        self.xtb_reaction_energy_next()
    }

    fn xtb_reaction_energy_next(&mut self) -> Task<Message> {
        loop {
            let Some(mut batch) = self.tab.xtb.energy_state.batch.take() else {
                return Task::none();
            };
            if !batch.is_current(&self.tab.doc) {
                self.status = "Reaction energy stopped: the reaction changed".into();
                self.tab.xtb.energy_state.stopped = Some((batch.arrow, self.status.clone()));
                self.error = false;
                return Task::none();
            }
            let Some(species) = batch.species.get(batch.next).cloned() else {
                let then = batch.then.take();
                let Some(totals) = input_totals(
                    &self.tab.doc,
                    &batch.species,
                    &batch.inputs,
                    batch.task,
                    batch.level,
                ) else {
                    self.status = "Reaction energy stopped: a species result is stale".into();
                    self.tab.xtb.energy_state.stopped = Some((batch.arrow, self.status.clone()));
                    self.error = false;
                    return Task::none();
                };
                self.status = totals.line_with_species(self.appearance.energy_unit, &batch.species);
                if self.xtb_selected_reaction() == Some(batch.arrow) {
                    self.tab.xtb.ts_card.status = Some((
                        batch.arrow,
                        super::card::Status::ReactionEnergy,
                        self.status.clone(),
                    ));
                }
                let preceding_ts = match self.xtb_ts_card_display_result(batch.arrow) {
                    super::card::ArrowResult::Found(result) => vec![Arc::downgrade(result)],
                    _ => Vec::new(),
                };
                self.error = false;
                // Species in another electronic state or without free
                // energies are another reference, which a 2→2 saddle may
                // still need.
                let states = |species: &[Species]| {
                    species
                        .iter()
                        .map(|species| (species.charge, species.multiplicity))
                        .collect::<Vec<_>>()
                };
                let replaced = states(&batch.species);
                self.tab.xtb.energy_state.summaries.retain(|s| {
                    s.arrow != batch.arrow
                        || s.level != batch.level
                        || s.task != batch.task
                        || states(&s.species) != replaced
                });
                // The last species calculated with atoms stored a result;
                // the added H₂ is never reused and stores none.
                let hydrogen = batch.species.iter().filter(|s| s.atoms.is_empty()).count();
                let continuing = batch.reused + hydrogen < batch.species.len();
                self.tab.xtb.energy_state.summaries.push(Summary {
                    arrow: batch.arrow,
                    species: batch.species,
                    task: batch.task,
                    level: batch.level,
                    snapshot: batch.snapshot,
                    barrier_refusal: batch.barrier_refusal,
                    reused: batch.reused,
                    inputs: batch.inputs,
                    preceding_ts,
                });
                self.xtb_follow_energy_batch_profile(
                    batch.arrow,
                    &batch.unverified_searches,
                    continuing,
                );
                self.xtb_show_reaction_energy(batch.arrow, batch.level);
                return then.map_or_else(Task::none, |then| then(self));
            };
            if let Some(input) = reusable(&self.tab.doc, &species, batch.task, batch.level) {
                batch.inputs.push(input);
                batch.next += 1;
                batch.reused += 1;
                self.tab.xtb.energy_state.batch = Some(batch);
                continue;
            }
            let config = state::Config {
                task: batch.task,
                method: batch.level.method,
                charge: species.charge,
                unpaired: species.multiplicity - 1,
                solvent: batch.level.solvent(),
                xtb68: false,
                accuracy: None,
                temperature_k: None,
                max_iterations: None,
                threads: self.xtb.settings.threads(),
                tight: false,
                fixed: vec![],
            };
            let arrow = batch.arrow;
            self.tab.xtb.energy_state.batch = Some(batch);
            let launch = species.atoms.is_empty().then(hydrogen_launch);
            let task = self.xtb_begin_from(
                Request {
                    atoms: species.atoms,
                    config,
                    spin_typed: true,
                    keep_full: false,
                    start: None,
                    search: None,
                    ts: None,
                    reaction: Some(arrow),
                },
                launch,
            );
            let serial = self.tab.xtb.run.as_ref().map(|r| r.serial);
            if let Some(batch) = &mut self.tab.xtb.energy_state.batch {
                batch.active = serial;
            }
            if let Some(progress) = self.tab.xtb.energy_state.progress() {
                self.status = format!("{progress} · {}", self.status);
            }
            return task;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::app::xtb) fn xtb_complete_added_hydrogen(
        &mut self,
        serial: u64,
        pending: super::super::Pending,
    ) -> Task<Message> {
        let Some(batch) = &mut self.tab.xtb.energy_state.batch else {
            return Task::none();
        };
        if !batch.is_current(&self.tab.doc) {
            let reason = "Reaction energy stopped: the reaction changed";
            self.tab.xtb.energy_state.stop(reason);
            self.status = reason.into();
            return Task::none();
        }
        let frame = batch
            .species
            .get(batch.next)
            .filter(|species| batch.active == Some(serial) && species.atoms.is_empty())
            .and_then(|species| {
                pending.frames.into_iter().next().filter(|frame| {
                    matching(&pending.result, frame, species, batch.task, batch.level)
                })
            });
        let Some(frame) = frame else {
            let reason = "Reaction energy stopped: the H₂ optimization did not converge";
            self.tab.xtb.energy_state.stop(reason);
            self.status = reason.into();
            return Task::none();
        };
        batch.inputs.push(Input {
            attachment: None,
            result: Arc::new(pending.result),
            previous: Vec::new(),
            calculation_frame: Some(Arc::new(frame)),
        });
        batch.next += 1;
        batch.active = None;
        self.xtb_reaction_energy_next()
    }

    /// Called after ordinary storage (including Apply anyway). A stereo
    /// question keeps the queue paused until that same result is accepted.
    pub(in crate::app::xtb) fn xtb_reaction_energy_continue(&mut self) -> Task<Message> {
        if self.tab.xtb.run.is_some() {
            return Task::none();
        }
        let Some(batch) = &mut self.tab.xtb.energy_state.batch else {
            return Task::none();
        };
        if !batch.is_current(&self.tab.doc) {
            let reason = "Reaction energy stopped: the reaction changed";
            self.tab.xtb.energy_state.stop(reason);
            self.status = reason.into();
            self.error = false;
            return Task::none();
        }
        if matches!(self.tab.xtb.outcome, Some(Outcome::Review(_))) {
            batch.review = true;
            self.status = format!("Reaction energy paused · {}", self.status);
            return Task::none();
        }
        let input = matches!(self.tab.xtb.outcome, Some(Outcome::Done { .. }))
            .then(|| {
                batch
                    .species
                    .get(batch.next)
                    .and_then(|species| completed(&self.tab.doc, species, batch.task, batch.level))
            })
            .flatten();
        let Some(input) = input else {
            let reason = "Reaction energy stopped: the species optimization did not converge";
            self.tab.xtb.energy_state.stop(reason);
            self.status = reason.into();
            self.error = false;
            return Task::none();
        };
        batch.inputs.push(input);
        batch.next += 1;
        batch.active = None;
        batch.review = false;
        self.xtb_reaction_energy_next()
    }

    #[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn xtb_energy_result(
        &self,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
    ) -> (Option<Totals>, Option<&str>) {
        let (result, refusal, _) = self.xtb_endpoint_result(&self.tab.doc, arrow, newer_ts, None);
        (result.map(|result| result.totals), refusal)
    }

    /// The energies a card can show for `arrow`, one per level, the one at
    /// the drawing's level first (else the newest): unchanged chemistry,
    /// inputs that still validate and, after a newer search `newer_ts`, only
    /// energies calculated with it. The rest are the card's Also links.
    fn xtb_energy_candidates<'a>(
        &'a self,
        doc: &Document,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
    ) -> Vec<(&'a Summary, EndpointResult)> {
        let mut valid: Vec<(&Summary, EndpointResult)> = Vec::new();
        for (summary, result) in self.xtb_energy_summaries(doc, arrow, newer_ts) {
            if valid.iter().all(|(kept, _)| kept.level != summary.level) {
                valid.push((summary, result));
            }
        }
        let level = self.xtb_level().effective();
        if let Some(index) = valid.iter().position(|(summary, _)| summary.level == level) {
            let shown = valid.remove(index);
            valid.insert(0, shown);
        }
        valid
    }

    /// Every summary for `arrow` that still holds, newest first: unchanged
    /// chemistry, inputs that still validate and, after a newer search
    /// `newer_ts`, only energies calculated with it.
    fn xtb_energy_summaries<'a>(
        &'a self,
        doc: &Document,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
    ) -> Vec<(&'a Summary, EndpointResult)> {
        self.tab
            .xtb
            .energy_state
            .summaries
            .iter()
            .rev()
            .filter(|summary| {
                summary.arrow == arrow
                    && newer_ts.is_none_or(|result| {
                        summary
                            .preceding_ts
                            .iter()
                            .any(|previous| xtb::is(previous, result))
                    })
                    && snapshot(doc, arrow, &summary.species).as_ref() == Some(&summary.snapshot)
            })
            .filter_map(|summary| {
                let result = profile_data(
                    doc,
                    &summary.species,
                    summary.inputs.iter(),
                    summary.task,
                    summary.level,
                )?;
                Some((summary, result))
            })
            .collect()
    }

    /// The newest species energies this session that are a 2→2 search's
    /// separated reference: at its level, in the saddle's electronic state
    /// by the reviewed charges and spins, and with a Gibbs energy when the
    /// search has one.
    pub(super) fn xtb_separated_batch(
        &self,
        doc: &Document,
        arrow: u64,
        search: &CalcResult,
    ) -> Option<EndpointResult> {
        let free_energy = super::saved_search(search)?.free_energy;
        let state = doc
            .science
            .frame(&search.frame)
            .map(|frame| (frame.charge, frame.multiplicity));
        let saved = EndpointResult::from_search(doc, search);
        self.xtb_energy_summaries(doc, arrow, None)
            .into_iter()
            .find(|(summary, result)| {
                result.totals.separated_barrier(search).is_some()
                    && result
                        .totals
                        .reactants
                        .is_some_and(|(_, gibbs)| !free_energy || gibbs.is_some())
                    && reshiki::reactions::review::ts_state(&summary.species, Side::Reactant).ok()
                        == state
                    && saved
                        .as_ref()
                        .is_none_or(|saved| same_species(&saved.frames, &result.frames))
            })
            .map(|(_, result)| result)
    }

    /// The species a 2→2 search is measured from: this session's in the
    /// saddle's state, else those saved with it.
    pub(super) fn xtb_separated_reference(
        &self,
        doc: &Document,
        arrow: u64,
        search: &CalcResult,
    ) -> Option<EndpointResult> {
        self.xtb_separated_batch(doc, arrow, search)
            .or_else(|| EndpointResult::saved_separated(doc, search))
    }

    /// The separated reactants of a 2→2 search on `arrow`, at the search's
    /// level (hartree): the species calculated at that level this session,
    /// whose reviewed charges and spins give the saddle's own state, else
    /// as saved with the search. A free-energy search takes only reactants
    /// with a Gibbs energy. The reaction energy shown beside the barrier
    /// comes from those same species.
    pub(in crate::app::xtb) fn xtb_separated_reactants(
        &self,
        doc: &Document,
        arrow: u64,
        search: &CalcResult,
    ) -> Option<(f64, Option<f64>)> {
        self.xtb_separated_batch(doc, arrow, search)
            .and_then(|batch| batch.totals.reactants)
            .or_else(|| saved_reactants(search))
    }

    /// A 2→2 search's barrier from its separated reactants, ΔE‡ and ΔG‡ in
    /// kcal/mol.
    pub(in crate::app::xtb) fn xtb_separated_barrier(
        &self,
        doc: &Document,
        arrow: u64,
        search: &CalcResult,
    ) -> Option<(f64, Option<f64>)> {
        separated_barrier(search, self.xtb_separated_reactants(doc, arrow, search)?)
    }

    /// The energy shown for `arrow` and the other levels the card links.
    #[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn xtb_energy_levels(
        &self,
        doc: &Document,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
    ) -> (Option<EndpointResult>, Vec<Level>) {
        let mut candidates = self.xtb_energy_candidates(doc, arrow, newer_ts).into_iter();
        let shown = candidates.next().map(|(_, result)| result);
        (
            shown,
            candidates.map(|(summary, _)| summary.level).collect(),
        )
    }

    pub(super) fn xtb_endpoint_result<'a>(
        &'a self,
        doc: &'a Document,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
        finishing_serial: Option<u64>,
    ) -> (Option<EndpointResult>, Option<&'a str>, Vec<Level>) {
        let state = &self.tab.xtb.energy_state;
        let mut candidates = self.xtb_energy_candidates(doc, arrow, newer_ts).into_iter();
        let shown = candidates.next();
        let others = candidates.map(|(summary, _)| summary.level).collect();
        let summary = shown.as_ref().map(|(summary, _)| *summary);
        let result = if let Some(serial) = finishing_serial {
            state.finishing_result(doc, arrow, serial)
        } else {
            shown.map(|(_, result)| result)
        };
        // Like a summary, a running batch speaks only for unchanged chemistry.
        let refusal = match state.batch.as_ref().filter(|batch| {
            batch.arrow == arrow
                && snapshot(doc, arrow, &batch.species).as_ref() == Some(&batch.snapshot)
        }) {
            Some(batch) => batch.barrier_refusal.as_deref(),
            None => summary.and_then(|summary| summary.barrier_refusal.as_deref()),
        };
        (result, refusal, others)
    }

    pub(super) fn xtb_energy_has_summary(&self, arrow: u64) -> bool {
        self.tab
            .xtb
            .energy_state
            .summaries
            .iter()
            .any(|summary| summary.arrow == arrow)
    }

    pub(in crate::app::xtb) fn xtb_energy_status(&self, arrow: u64) -> Option<String> {
        let (summary, result) = self
            .xtb_energy_candidates(&self.tab.doc, arrow, None)
            .into_iter()
            .next()?;
        Some(
            result
                .totals
                .line_with_species(self.appearance.energy_unit, &summary.species),
        )
    }

    pub(in crate::app::xtb) fn xtb_reaction_species_result(
        &self,
        arrow: u64,
        level: Level,
        index: usize,
    ) -> Option<Arc<CalcResult>> {
        let (_, inputs, _) = self.xtb_reaction_energy_for_dock(arrow, level)?;
        let input = inputs.get(index)?;
        self.tab
            .doc
            .science
            .results
            .iter()
            .find(|stored| {
                input.attachment == Some(stored.attachment) && input.matches(&stored.result)
            })
            .map(|stored| Arc::clone(&stored.result))
    }

    pub(in crate::app::xtb) fn xtb_reaction_energy_for_dock(
        &self,
        arrow: u64,
        level: Level,
    ) -> Option<(&[Species], &[Input], Totals)> {
        // On reopen without a newer search, the newest summary at each level wins.
        let (summary, result) = self
            .xtb_dock_energy_candidates(arrow, None)
            .into_iter()
            .find(|(summary, _)| summary.level == level)?;
        Some((&summary.species, &summary.inputs, result.totals))
    }

    pub(in crate::app::xtb) fn xtb_available_reaction_energy_level(
        &self,
        arrow: u64,
        preferred: Option<Level>,
        newer_ts: Option<&Arc<CalcResult>>,
    ) -> Option<Level> {
        let candidates = self.xtb_dock_energy_candidates(arrow, newer_ts);
        preferred
            .filter(|level| {
                candidates
                    .iter()
                    .any(|(summary, _)| summary.level == *level)
            })
            .or_else(|| candidates.first().map(|(summary, _)| summary.level))
    }

    fn xtb_dock_energy_candidates(
        &self,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
    ) -> Vec<(&Summary, EndpointResult)> {
        let newer_ts = newer_ts.or_else(|| {
            self.xtb_palette_path_energy(arrow)
                .map(|(shown, _)| &shown.stored.result)
        });
        self.xtb_energy_candidates(&self.tab.doc, arrow, newer_ts)
    }

    /// `others`: the levels with energies the card can show instead, after
    /// the same checks as the energy it shows.
    pub(super) fn xtb_energy_feedback(
        &self,
        arrow: u64,
        showing_batch: bool,
        others: Vec<Level>,
    ) -> Option<Element<'_, Message>> {
        let state = &self.tab.xtb.energy_state;
        if let Some(batch) = state.batch.as_ref().filter(|batch| batch.arrow == arrow) {
            let mut body =
                column![line(state.progress().unwrap_or_default(), Tone::Muted)].spacing(6);
            if batch.review
                && let Some(outcome @ Outcome::Review(_)) = &self.tab.xtb.outcome
            {
                body = body.push(xtb::view::outcome_view(self, outcome));
            }
            return Some(
                body.push(
                    accessible_command(
                        "xtb-reaction-energy-cancel",
                        "Cancel reaction energy",
                        "Cancel",
                    )
                    .on_press(Message::Xtb(xtb::Action::Cancel)),
                )
                .into(),
            );
        }
        let stopped = state.stopped.as_ref().filter(|(at, _)| *at == arrow);
        let any = state.summaries.iter().any(|summary| summary.arrow == arrow);
        if stopped.is_none() && !any {
            return None;
        }
        let mut body = column![].spacing(4);
        if let Some((_, reason)) = stopped {
            body = body.push(line(reason, Tone::Warning));
        }
        if any {
            let shown = self
                .xtb_energy_candidates(&self.tab.doc, arrow, None)
                .into_iter()
                .next();
            match shown {
                None if !showing_batch => {
                    body = body.push(line(
                        "The reaction or a species result changed; calculate again for current energies.",
                        Tone::Warning,
                    ));
                }
                Some((summary, _)) if showing_batch && summary.reused > 0 => {
                    body = body.push(line(
                        format!(
                            "Reused {} current species result{}",
                            summary.reused,
                            if summary.reused == 1 { "" } else { "s" }
                        ),
                        Tone::Muted,
                    ));
                }
                _ => {}
            }
        }
        // Energies at other levels stay; one click on a level shows its energy.
        if !others.is_empty() {
            let idle = !self.tab.busy && self.tab.xtb.run.is_none();
            let mut also = iced::widget::row![line("Also:", Tone::Muted)]
                .spacing(4)
                .align_y(iced::Alignment::Center);
            for (index, level) in others.into_iter().enumerate() {
                also = also.push(
                    accessible_command(
                        format!("xtb-energy-also-{index}"),
                        format!("Show the reaction energy at {}", level.label()),
                        level.label(),
                    )
                    .style(iced::widget::button::text)
                    .padding([1, 4])
                    .on_press_maybe(idle.then_some(Message::Xtb(xtb::Action::Level(level)))),
                );
            }
            body = body.push(also.wrap());
        }
        Some(body.into())
    }
}

#[cfg(test)]
mod tests;
