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
#[cfg(test)]
use reshiki::qcdata;
use reshiki::qcdata::{CalcResult, Frame};
pub(super) use reshiki::reaction_energy::EndpointResult;
#[cfg(not(target_arch = "wasm32"))]
use reshiki::reaction_energy::matches_minimum as matching;
use reshiki::reaction_energy::{self, Totals, hydrogen_launch, totals, valid_species};
pub(in crate::app::xtb) use reshiki::reaction_energy::{matching_thermo, scheme_reusable};
use reshiki::science::{self, Freshness};
pub(in crate::app::xtb) use reshiki::xtb_data::species::Species;
use std::sync::{Arc, Weak};

#[cfg(all(test, not(target_arch = "wasm32")))]
use reshiki::qcdata::KCAL_PER_HARTREE;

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
    fn from_view(view: science::ResultView<'_>) -> Self {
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

trait TotalsText {
    fn line(&self, unit: EnergyUnit) -> String;
    fn line_with_species(&self, unit: EnergyUnit, species: &[Species]) -> String;
}

impl TotalsText for Totals {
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

fn added_hydrogen_note(species: &[Species]) -> Option<String> {
    use super::scheme::plan::addition_note;
    use reshiki::reactions::review::HYDROGEN;
    let hydrogen = species.iter().find(|species| species.atoms.is_empty())?;
    Some(addition_note(HYDROGEN, hydrogen.coefficient))
}

fn reusable(doc: &Document, species: &Species, task: CalcTask, level: Level) -> Option<Input> {
    reaction_energy::reusable(doc, species, task, level).map(Input::from_view)
}

fn completed(doc: &Document, species: &Species, task: CalcTask, level: Level) -> Option<Input> {
    reaction_energy::newly_stored(doc, species, task, level).map(Input::from_view)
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
    EndpointResult::with_frames(
        totals,
        species.iter().zip(inputs.map(|input| input.frame(doc))),
    )
}

impl State {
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
        self.xtb_reaction_energy_begin_at_level(arrow, species, task, barrier_refusal, level, None)
    }

    pub(super) fn xtb_reaction_energy_begin_at_level(
        &mut self,
        arrow: u64,
        species: Vec<Species>,
        task: CalcTask,
        barrier_refusal: Option<String>,
        level: Level,
        unverified_search: Option<Arc<CalcResult>>,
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
                self.tab
                    .xtb
                    .energy_state
                    .summaries
                    .retain(|s| s.arrow != batch.arrow || s.level != batch.level);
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
                self.xtb_follow_energy_batch_profile(batch.arrow, &batch.unverified_searches);
                self.xtb_show_reaction_energy(batch.arrow, batch.level);
                return Task::none();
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
        for summary in self.tab.xtb.energy_state.summaries.iter().rev() {
            if summary.arrow != arrow
                || valid.iter().any(|(kept, _)| kept.level == summary.level)
                || newer_ts.is_some_and(|result| {
                    !summary
                        .preceding_ts
                        .iter()
                        .any(|previous| xtb::is(previous, result))
                })
                || snapshot(doc, arrow, &summary.species).as_ref() != Some(&summary.snapshot)
            {
                continue;
            }
            if let Some(result) = profile_data(
                doc,
                &summary.species,
                summary.inputs.iter(),
                summary.task,
                summary.level,
            ) {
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
