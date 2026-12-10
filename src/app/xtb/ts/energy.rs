//! Reaction energies are ordinary, sequential molecule calculations. Their
//! results remain attached to each molecule; only the queue and summary live
//! with the open document.
use crate::app::workspace::accessible_command;
use crate::app::xtb::tone::{Tone, line};
use crate::app::xtb::{self, CalcTask, EnergyUnit, Outcome, Request, state};
use crate::app::{App, Message};
use iced::widget::column;
use iced::{Element, Task};
use reshiki::document::Document;
use reshiki::qcdata::{self, CalcResult, Frame};
use reshiki::science::{self, Freshness};
use std::sync::{Arc, Weak};

use reshiki_xtb_jobs::conformers::KCAL_PER_HARTREE;
const TEMPERATURE_K: f64 = 298.15;

/// One connected molecule, with its reviewed electronic state. Coefficients
/// weight the final sum and never make a multi-molecule calculation input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::app::xtb) struct Species {
    pub atoms: Vec<u64>,
    pub coefficient: u32,
    pub product: bool,
    pub charge: i32,
    pub multiplicity: u32,
}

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
    method: qcdata::XtbMethod,
    mlip_model: Option<String>,
    snapshot: String,
    barrier_refusal: Option<String>,
    next: usize,
    reused: usize,
    inputs: Vec<Input>,
    active: Option<u64>,
    review: bool,
}

impl Batch {
    fn is_current(&self, doc: &Document) -> bool {
        snapshot(doc, self.arrow, &self.species).as_ref() == Some(&self.snapshot)
    }
}

struct Summary {
    arrow: u64,
    species: Vec<Species>,
    task: CalcTask,
    method: qcdata::XtbMethod,
    snapshot: String,
    barrier_refusal: Option<String>,
    reused: usize,
    inputs: Vec<Input>,
    preceding_ts: Vec<Weak<CalcResult>>,
}

/// The exact stored calculation used for one term, retained across later
/// calculations of the same species. Attachment IDs alone are not unique to
/// results, and a frame can have several calculations with different values.
struct Input {
    attachment: u64,
    result: Arc<CalcResult>,
    previous: Vec<Weak<CalcResult>>,
}

impl Input {
    fn from_view(view: &science::ResultView<'_>) -> Self {
        Self {
            attachment: view.stored.attachment,
            result: Arc::clone(&view.stored.result),
            previous: Vec::new(),
        }
    }

    fn matches(&self, result: &Arc<CalcResult>) -> bool {
        Arc::ptr_eq(&self.result, result)
            || self
                .previous
                .iter()
                .any(|previous| xtb::is(previous, result))
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Totals {
    pub method: qcdata::XtbMethod,
    pub energy: f64,
    pub gibbs: Option<f64>,
}

pub(super) struct EndpointResult<'a> {
    pub(super) totals: Totals,
    pub(super) frames: [Vec<&'a Frame>; 2],
}

impl Totals {
    fn line(&self, unit: EnergyUnit) -> String {
        format!(
            "Reaction energy · ΔE {} · {}",
            unit.format(self.energy),
            self.method.label()
        )
    }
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
    Some(
        serde_json::json!([
            reaction.reactants,
            reaction.products,
            atoms?,
            bonds,
            chemistry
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
                && s.atoms.first().is_some_and(|&atom| {
                    let molecule = reshiki::molecule_names::component(doc, atom);
                    molecule.len() == s.atoms.len()
                        && molecule.iter().all(|id| s.atoms.contains(id))
                })
        })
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

/// Keep the entire reaction on the selected gas-phase Hamiltonian, with
/// unconstrained optimized minima. Threads do not change result eligibility.
fn matching(
    result: &CalcResult,
    frame: &Frame,
    species: &Species,
    task: CalcTask,
    method: qcdata::XtbMethod,
    mlip_model: Option<&str>,
) -> bool {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return false;
    };
    optimized_at_method(result, frame, species, method, mlip_model)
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
fn optimized_at_method(
    result: &CalcResult,
    frame: &Frame,
    species: &Species,
    method: qcdata::XtbMethod,
    mlip_model: Option<&str>,
) -> bool {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return false;
    };
    let optimized = result.task == qcdata::Task::Optimize
        && result.status == qcdata::Status::Converged
        && result.energy_hartree.is_some_and(f64::is_finite);
    let mlip_matches = if method == qcdata::XtbMethod::Mlip {
        settings
            .mlip
            .as_ref()
            .is_some_and(|m| mlip_model.is_some_and(|id| m.model_id == id))
    } else {
        true
    };
    let settings_match = settings.method == method
        && mlip_matches
        && settings.conventions == qcdata::XtbConventions::Axtb
        && settings.solvent.is_none()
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
    method: qcdata::XtbMethod,
    mlip_model: Option<&str>,
) -> bool {
    view.freshness == Freshness::Current
        && view.attachment.atoms.iter().flatten().count() == species.atoms.len()
        && species
            .atoms
            .iter()
            .all(|id| view.attachment.atoms.contains(&Some(*id)))
        && matching(
            &view.stored.result,
            view.frame,
            species,
            task,
            method,
            mlip_model,
        )
}

#[cfg(test)]
fn reusable(
    doc: &Document,
    species: &Species,
    task: CalcTask,
    method: qcdata::XtbMethod,
) -> Option<Input> {
    reusable_with_mlip(doc, species, task, method, None)
}

fn reusable_with_mlip(
    doc: &Document,
    species: &Species,
    task: CalcTask,
    method: qcdata::XtbMethod,
    mlip_model: Option<&str>,
) -> Option<Input> {
    let &atom = species.atoms.first()?;
    science::results_for(doc, atom)
        .into_iter()
        .rev()
        .find(|view| eligible(view, species, task, method, mlip_model))
        .map(|view| Input::from_view(&view))
}

/// The scheme uses the same conservative eligibility rules as a single arrow.
/// A Tight optimization with frequencies is also a valid electronic-energy
/// input; asking for ΔE must not force a second optimization of that molecule.
#[cfg(test)]
pub(in crate::app::xtb) fn scheme_reusable(
    doc: &Document,
    atoms: &[u64],
    charge: i32,
    multiplicity: u32,
    method: qcdata::XtbMethod,
    frequencies: bool,
) -> Option<(Arc<Frame>, Arc<CalcResult>, science::Launch)> {
    scheme_reusable_with_mlip(doc, atoms, charge, multiplicity, method, None, frequencies)
}

#[cfg_attr(
    not(all(not(target_arch = "wasm32"), feature = "xtb")),
    allow(dead_code)
)]
pub(in crate::app::xtb) fn scheme_reusable_with_mlip(
    doc: &Document,
    atoms: &[u64],
    charge: i32,
    multiplicity: u32,
    method: qcdata::XtbMethod,
    mlip_model: Option<&str>,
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
            eligible(view, &species, CalcTask::OptFreq, method, mlip_model)
                && view.stored.result.vibrations.as_ref().is_some_and(|v| {
                    v.frequencies_cm1
                        .iter()
                        .all(|frequency| frequency.is_finite() && *frequency >= -20.)
                })
                || !frequencies && eligible(view, &species, CalcTask::Optimize, method, mlip_model)
                || !frequencies
                    && view.freshness == Freshness::Current
                    && view.attachment.atoms.iter().flatten().count() == species.atoms.len()
                    && species
                        .atoms
                        .iter()
                        .all(|id| view.attachment.atoms.contains(&Some(*id)))
                    && matches!(&view.stored.result.settings, qcdata::Settings::Xtb(settings)
                        if settings.convergence == Some(qcdata::Convergence::Tight))
                    && optimized_at_method(
                        &view.stored.result,
                        view.frame,
                        &species,
                        method,
                        mlip_model,
                    )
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
fn completed(
    doc: &Document,
    species: &Species,
    task: CalcTask,
    method: qcdata::XtbMethod,
    mlip_model: Option<&str>,
) -> Option<Input> {
    let index = doc.science.results.len().checked_sub(1)?;
    science::results_for(doc, *species.atoms.first()?)
        .into_iter()
        .find(|view| view.index == index && eligible(view, species, task, method, mlip_model))
        .map(|view| Input::from_view(&view))
}

fn totals<'a>(
    values: impl IntoIterator<Item = (&'a Species, &'a CalcResult)>,
    task: CalcTask,
    method: qcdata::XtbMethod,
) -> Option<Totals> {
    let mut energy = 0.;
    let mut gibbs = (task == CalcTask::OptFreq).then_some(0.);
    for (species, result) in values {
        if result.status != qcdata::Status::Converged
            || !matches!(&result.settings, qcdata::Settings::Xtb(settings) if settings.method == method)
        {
            return None;
        }
        let coefficient = f64::from(species.coefficient) * if species.product { 1. } else { -1. };
        let electronic = result.energy_hartree.filter(|e| e.is_finite())?;
        energy += coefficient * electronic;
        if let Some(total) = &mut gibbs {
            let correction = result.thermo.as_ref()?.gibbs_correction_hartree;
            *total += coefficient * (electronic + correction);
        }
    }
    let energy = energy * KCAL_PER_HARTREE;
    let gibbs = gibbs.map(|g| g * KCAL_PER_HARTREE);
    (energy.is_finite() && gibbs.is_none_or(f64::is_finite)).then_some(Totals {
        method,
        energy,
        gibbs,
    })
}

fn input_totals(
    doc: &Document,
    species: &[Species],
    inputs: &[Input],
    task: CalcTask,
    method: qcdata::XtbMethod,
) -> Option<Totals> {
    current_totals(doc, species, inputs.iter(), task, method)
}

fn current_totals<'a>(
    doc: &Document,
    species: &[Species],
    inputs: impl Iterator<Item = &'a Input> + Clone,
    task: CalcTask,
    method: qcdata::XtbMethod,
) -> Option<Totals> {
    let science = &doc.science;
    if inputs.clone().count() != species.len()
        || !inputs.clone().all(|input| {
            science.results.iter().any(|stored| {
                stored.attachment == input.attachment && input.matches(&stored.result)
            }) && science.frame(&input.result.frame).is_some()
                && science
                    .attachment(input.attachment)
                    .is_some_and(|attachment| attachment.freshness(doc) == Freshness::Current)
        })
    {
        return None;
    }
    totals(
        species
            .iter()
            .zip(inputs.map(|input| input.result.as_ref())),
        task,
        method,
    )
}

fn profile_data<'a, 'b>(
    doc: &'a Document,
    species: &[Species],
    inputs: impl Iterator<Item = &'b Input> + Clone,
    task: CalcTask,
    method: qcdata::XtbMethod,
) -> Option<EndpointResult<'a>> {
    let totals = current_totals(doc, species, inputs.clone(), task, method)?;
    let mut frames = [vec![], vec![]];
    for (species, input) in species.iter().zip(inputs) {
        frames
            .get_mut(usize::from(species.product))?
            .push(doc.science.frame(&input.result.frame)?.as_ref());
    }
    Some(EndpointResult { totals, frames })
}

impl State {
    pub(in crate::app::xtb) fn placement_arrow(&self, doc: &Document, serial: u64) -> Option<u64> {
        let batch = self.batch.as_ref().filter(|b| b.active == Some(serial))?;
        batch.is_current(doc).then_some(batch.arrow)
    }

    /// The last stored result can finish the batch along with cached terms.
    /// Build the picture before committing so Undo restores the previous one.
    fn finishing_result<'a>(
        &self,
        doc: &'a Document,
        arrow: u64,
        serial: u64,
    ) -> Option<EndpointResult<'a>> {
        let batch = self
            .batch
            .as_ref()
            .filter(|b| b.arrow == arrow && b.active == Some(serial) && b.is_current(doc))?;
        let (current, remaining) = batch.species.get(batch.next..)?.split_first()?;
        let mut tail = vec![completed(
            doc,
            current,
            batch.task,
            batch.method,
            batch.mlip_model.as_deref(),
        )?];
        for species in remaining {
            tail.push(reusable_with_mlip(
                doc,
                species,
                batch.task,
                batch.method,
                batch.mlip_model.as_deref(),
            )?);
        }
        profile_data(
            doc,
            &batch.species,
            batch.inputs.iter().chain(&tail),
            batch.task,
            batch.method,
        )
    }

    /// Follow light or pinned copies while keeping Undo's original identity.
    pub(in crate::app::xtb) fn follow_result(
        &mut self,
        old: &science::Stored,
        new: &science::Stored,
    ) {
        for summary in &mut self.summaries {
            if summary
                .preceding_ts
                .iter()
                .any(|previous| xtb::is(previous, &old.result))
            {
                summary
                    .preceding_ts
                    .retain(|previous| previous.strong_count() > 0);
                summary.preceding_ts.push(Arc::downgrade(&new.result));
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
            if input.attachment == old.attachment && input.matches(&old.result) {
                input
                    .previous
                    .retain(|previous| previous.strong_count() > 0);
                input.previous.push(Arc::downgrade(&input.result));
                input.result = Arc::clone(&new.result);
            }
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
        let method = self.xtb.settings.barrier_method;
        let mlip_model = (method == qcdata::XtbMethod::Mlip)
            .then(|| {
                self.appearance
                    .mlip
                    .active_model(None)
                    .map(|m| m.id.clone())
            })
            .flatten();
        if method == qcdata::XtbMethod::Mlip && mlip_model.is_none() {
            self.status =
                "Install an ML Potential checkpoint in Settings → Calculations first.".into();
            self.error = true;
            return Task::none();
        }
        self.tab.xtb.energy_state.stopped = None;
        self.tab.xtb.energy_state.batch = Some(Batch {
            arrow,
            species,
            task,
            method,
            mlip_model,
            snapshot,
            barrier_refusal,
            next: 0,
            reused: 0,
            inputs: Vec::new(),
            active: None,
            review: false,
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
                let Some(totals) = input_totals(
                    &self.tab.doc,
                    &batch.species,
                    &batch.inputs,
                    batch.task,
                    batch.method,
                ) else {
                    self.status = "Reaction energy stopped: a species result is stale".into();
                    self.tab.xtb.energy_state.stopped = Some((batch.arrow, self.status.clone()));
                    self.error = false;
                    return Task::none();
                };
                self.status = totals.line(self.appearance.energy_unit);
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
                self.tab
                    .xtb
                    .energy_state
                    .summaries
                    .retain(|s| s.arrow != batch.arrow);
                self.tab.xtb.energy_state.summaries.push(Summary {
                    arrow: batch.arrow,
                    species: batch.species,
                    task: batch.task,
                    method: batch.method,
                    snapshot: batch.snapshot,
                    barrier_refusal: batch.barrier_refusal,
                    reused: batch.reused,
                    inputs: batch.inputs,
                    preceding_ts,
                });
                self.xtb_follow_energy_batch_profile(batch.arrow);
                return Task::none();
            };
            if let Some(input) = reusable_with_mlip(
                &self.tab.doc,
                &species,
                batch.task,
                batch.method,
                batch.mlip_model.as_deref(),
            ) {
                batch.inputs.push(input);
                batch.next += 1;
                batch.reused += 1;
                self.tab.xtb.energy_state.batch = Some(batch);
                continue;
            }
            let config = state::Config {
                task: batch.task,
                method: batch.method,
                charge: species.charge,
                unpaired: species.multiplicity - 1,
                solvent: None,
                xtb68: false,
                accuracy: None,
                temperature_k: None,
                max_iterations: None,
                threads: self.xtb.settings.threads(),
                tight: false,
                fixed: vec![],
                mlip_model: batch.mlip_model.clone(),
                mlip_electronic: None,
            };
            let arrow = batch.arrow;
            self.tab.xtb.energy_state.batch = Some(batch);
            let task = self.xtb_begin(Request {
                atoms: species.atoms,
                config,
                spin_typed: true,
                keep_full: false,
                start: None,
                search: None,
                ts: None,
                reaction: Some(arrow),
            });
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
                batch.species.get(batch.next).and_then(|species| {
                    completed(
                        &self.tab.doc,
                        species,
                        batch.task,
                        batch.method,
                        batch.mlip_model.as_deref(),
                    )
                })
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

    pub(super) fn xtb_energy_result(
        &self,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
    ) -> (Option<Totals>, Option<&str>) {
        let (result, refusal) = self.xtb_endpoint_result(&self.tab.doc, arrow, newer_ts, None);
        (result.map(|result| result.totals), refusal)
    }

    pub(super) fn xtb_endpoint_result<'a>(
        &'a self,
        doc: &'a Document,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
        finishing_serial: Option<u64>,
    ) -> (Option<EndpointResult<'a>>, Option<&'a str>) {
        let state = &self.tab.xtb.energy_state;
        let summary = state.summaries.iter().find(|summary| {
            summary.arrow == arrow
                && newer_ts.is_none_or(|result| {
                    summary
                        .preceding_ts
                        .iter()
                        .any(|previous| xtb::is(previous, result))
                })
                && snapshot(doc, arrow, &summary.species).as_ref() == Some(&summary.snapshot)
        });
        let result = if let Some(serial) = finishing_serial {
            state.finishing_result(doc, arrow, serial)
        } else {
            summary.and_then(|summary| {
                profile_data(
                    doc,
                    &summary.species,
                    summary.inputs.iter(),
                    summary.task,
                    summary.method,
                )
            })
        };
        let refusal = match state.batch.as_ref().filter(|batch| batch.arrow == arrow) {
            Some(batch) => batch.barrier_refusal.as_deref(),
            None => summary.and_then(|summary| summary.barrier_refusal.as_deref()),
        };
        (result, refusal)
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
        self.xtb_energy_result(arrow, None)
            .0
            .map(|totals| totals.line(self.appearance.energy_unit))
    }

    pub(super) fn xtb_energy_feedback(
        &self,
        arrow: u64,
        showing_batch: bool,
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
        let summary = state.summaries.iter().find(|s| s.arrow == arrow);
        if stopped.is_none() && summary.is_none() {
            return None;
        }
        let mut body = column![].spacing(4);
        if let Some((_, reason)) = stopped {
            body = body.push(line(reason, Tone::Warning));
        }
        if let Some(summary) = summary {
            if !showing_batch && self.xtb_energy_result(arrow, None).0.is_none() {
                body = body.push(line(
                    "The reaction or a species result changed; calculate again for current energies.",
                    Tone::Warning,
                ));
            } else if showing_batch && summary.reused > 0 {
                body = body.push(line(
                    format!(
                        "Reused {} current species result{}",
                        summary.reused,
                        if summary.reused == 1 { "" } else { "s" }
                    ),
                    Tone::Muted,
                ));
            }
        }
        Some(body.into())
    }
}

#[cfg(test)]
mod tests;
