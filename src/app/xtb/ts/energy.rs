//! Reaction energies are ordinary, sequential molecule calculations. Their
//! results remain attached to each molecule; only the queue and summary live
//! with the open document.
use crate::app::workspace::accessible_command;
use crate::app::xtb::level::Level;
use crate::app::xtb::tone::{Tone, line};
use crate::app::xtb::{self, CalcTask, EnergyUnit, Outcome, Request};
use crate::app::{App, Message};
use iced::widget::column;
use iced::{Element, Task};
use reshiki::document::Document;
use reshiki::qcdata::CalcResult;
pub(super) use reshiki::reaction_energy::EndpointResult;
pub(super) use reshiki::reaction_energy::saved_separated_barrier;
#[cfg(test)]
pub(in crate::app::xtb) use reshiki::reaction_energy::scheme_reusable;
use reshiki::reaction_energy::{Batch, StartError, Step, StopReason, Totals};
pub(in crate::app::xtb) use reshiki::reaction_energy::{Input, scheme_reusable_with_mlip};
use reshiki::reaction_energy::{saved_reactants, separated_barrier};
pub(in crate::app::xtb) use reshiki::reactions::review::sheet::BarrierRefusal;
use reshiki::science;
pub(in crate::app::xtb) use reshiki::xtb_data::species::Species;
use std::sync::{Arc, Weak};

#[derive(Default)]
pub(in crate::app::xtb) struct State {
    batch: Option<ActiveBatch>,
    summaries: Vec<Summary>,
    stopped: Option<(u64, String)>,
}

struct ActiveBatch {
    terms: Batch,
    barrier_refusal: Option<BarrierRefusal>,
    unverified_searches: Vec<Weak<CalcResult>>,
    active: Option<u64>,
    review: bool,
    /// What starts once every species has its energy: a 2→2 search.
    then: Option<Then>,
}

pub(in crate::app::xtb) type Then = Box<dyn FnOnce(&mut App) -> Task<Message>>;

/// A reactant's optimized frame, with the drawing atom of each frame atom.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(in crate::app::xtb) type ReactantFrame = (Arc<reshiki::qcdata::Frame>, Vec<Option<u64>>);

struct Summary {
    terms: Batch,
    barrier_refusal: Option<BarrierRefusal>,
    preceding_ts: Vec<Weak<CalcResult>>,
}

/// The reaction energy line; without `method` it leaves the method to a
/// line that already names it, keeping any solvent.
trait TotalsText {
    fn line(&self, unit: EnergyUnit, method: bool) -> String;
    fn line_with_species(&self, unit: EnergyUnit, species: &[Species], method: bool) -> String;
}

impl TotalsText for Totals {
    fn line(&self, unit: EnergyUnit, method: bool) -> String {
        let energy = unit.format(self.energy);
        let mut line = format!("Reaction energy · ΔE {energy} (separated species)");
        let level = if method {
            Some(self.level.label())
        } else {
            self.level.solvent().map(str::to_owned)
        };
        if let Some(level) = level {
            line.push_str(&format!(" · {level}"));
        }
        line
    }

    fn line_with_species(&self, unit: EnergyUnit, species: &[Species], method: bool) -> String {
        let mut line = self.line(unit, method);
        if let Some(note) = added_hydrogen_note(species) {
            line.push_str(&format!(" · {note}"));
        }
        line
    }
}

fn added_hydrogen_note(species: &[Species]) -> Option<String> {
    use super::scheme::plan::addition_note;
    use reshiki::reactions::review::HYDROGEN;
    let hydrogen = species.iter().find(|species| species.atoms.is_empty())?;
    Some(addition_note(HYDROGEN, hydrogen.coefficient))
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
        batch.terms.is_current(doc).then_some(batch.terms.arrow())
    }

    /// The last stored result can finish the batch along with cached terms.
    /// Build the picture before committing so Undo restores the previous one.
    fn finishing_result(&self, doc: &Document, arrow: u64, serial: u64) -> Option<EndpointResult> {
        let batch = self
            .batch
            .as_ref()
            .filter(|b| b.terms.arrow() == arrow && b.active == Some(serial))?;
        batch.terms.finishing_result(doc)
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
        for terms in self
            .batch
            .iter_mut()
            .map(|batch| &mut batch.terms)
            .chain(self.summaries.iter_mut().map(|summary| &mut summary.terms))
        {
            terms.follow_result(old, new);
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
        if self.summaries.is_empty() {
            return None;
        }
        let arrow = super::review::canonical_arrow(doc, arrow);
        let summary = self.summaries.iter().rev().find(|summary| {
            summary.terms.arrow() == arrow
                && summary.terms.level() == level.effective()
                && summary.terms.is_current(doc)
        })?;
        summary.terms.reactant_frames(doc)
    }

    /// The search a summary's energies were calculated for.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(in crate::app::xtb) fn link_search(
        &mut self,
        arrow: u64,
        level: Level,
        search: &Arc<CalcResult>,
    ) {
        if let Some(summary) = self.summaries.iter_mut().rev().find(|summary| {
            summary.terms.arrow() == arrow && summary.terms.level() == level.effective()
        }) {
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
        self.stopped = Some((batch.terms.arrow(), reason.into()));
        true
    }

    pub(in crate::app::xtb) fn progress(&self) -> Option<String> {
        let batch = self.batch.as_ref()?;
        Some(if batch.review {
            format!(
                "Reaction energy · review species {} of {}",
                batch.terms.inputs().len() + 1,
                batch.terms.species().len()
            )
        } else {
            format!(
                "Reaction energy · species {} of {}",
                batch.terms.inputs().len() + 1,
                batch.terms.species().len()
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
        barrier_refusal: Option<BarrierRefusal>,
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
        barrier_refusal: Option<BarrierRefusal>,
        level: Level,
        (unverified_search, then): (Option<Arc<CalcResult>>, Option<Then>),
    ) -> Task<Message> {
        if !xtb::available() || !self.xtb_can_start() {
            return Task::none();
        }
        let terms = match Batch::new(&self.tab.doc, arrow, species, task, level) {
            Ok(terms) => terms,
            Err(StartError::InvalidTerms) => {
                self.status = "Review the reaction species before calculating its energy".into();
                self.error = false;
                return Task::none();
            }
            Err(StartError::MissingReaction) => return Task::none(),
        };
        let mlip = (level.method == reshiki::qcdata::XtbMethod::Mlip)
            .then(|| {
                let model = self.appearance.mlip.active_model(None)?;
                #[cfg(not(target_arch = "wasm32"))]
                let sha = model
                    .sha256
                    .clone()
                    .or_else(|| reshiki_mlip::file_sha256(&model.path).ok())?;
                #[cfg(target_arch = "wasm32")]
                let sha = model.sha256.clone()?;
                Some(reshiki::reaction_energy::MlipIdentity {
                    model_id: model.id.clone(),
                    weights_sha256: Some(sha),
                })
            })
            .flatten();
        if level.method == reshiki::qcdata::XtbMethod::Mlip && mlip.is_none() {
            self.status = "Install an ML model in Settings → Calculations first.".into();
            self.error = true;
            return Task::none();
        }
        let terms = terms.with_mlip_identity(mlip);
        self.tab.xtb.energy_state.stopped = None;
        self.tab.xtb.energy_state.batch = Some(ActiveBatch {
            terms,
            barrier_refusal,
            unverified_searches: unverified_search.iter().map(Arc::downgrade).collect(),
            active: None,
            review: false,
            then,
        });
        self.xtb_reaction_energy_next()
    }

    fn xtb_reaction_energy_next(&mut self) -> Task<Message> {
        let Some(mut batch) = self.tab.xtb.energy_state.batch.take() else {
            return Task::none();
        };
        let arrow = batch.terms.arrow();
        let (atoms, config, launch) = loop {
            match batch.terms.step(&self.tab.doc, self.xtb.settings.threads()) {
                Ok(Step::Reused) => {}
                Ok(Step::Run {
                    atoms,
                    config,
                    launch,
                }) => break (atoms, config, launch),
                Ok(Step::Complete(result)) => {
                    // A 2→2 search starts once its species have energies.
                    let then = batch.then.take();
                    self.xtb_finish_reaction_energy_batch(batch, result.totals);
                    return then.map_or_else(Task::none, |then| then(self));
                }
                Err(reason) => {
                    self.status = reason.to_string();
                    self.tab.xtb.energy_state.stopped = Some((arrow, self.status.clone()));
                    self.error = false;
                    return Task::none();
                }
            }
        };
        self.tab.xtb.energy_state.batch = Some(batch);
        let task = self.xtb_begin_from(
            Request {
                atoms,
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
        task
    }

    fn xtb_finish_reaction_energy_batch(&mut self, batch: ActiveBatch, totals: Totals) {
        let arrow = batch.terms.arrow();
        let level = batch.terms.level();
        let species = batch.terms.species();
        self.status = totals.line_with_species(self.appearance.energy_unit, species, true);
        if self.xtb_selected_reaction() == Some(arrow) {
            self.tab.xtb.ts_card.status = Some((
                arrow,
                super::card::Status::ReactionEnergy,
                self.status.clone(),
            ));
        }
        let preceding_ts = match self.xtb_ts_card_display_result(arrow) {
            super::card::ArrowResult::Found(result) => vec![Arc::downgrade(result)],
            _ => Vec::new(),
        };
        self.error = false;
        // Species in another electronic state or without free energies are
        // another reference, which a 2→2 saddle may still need.
        let states = |species: &[Species]| {
            species
                .iter()
                .map(|species| (species.charge, species.multiplicity))
                .collect::<Vec<_>>()
        };
        let replaced = states(batch.terms.species());
        // The last species calculated with atoms stored a result; the added
        // H₂ is never reused and stores none.
        let hydrogen = (batch.terms.species().iter())
            .filter(|s| s.atoms.is_empty())
            .count();
        let continuing = batch.terms.reused() + hydrogen < batch.terms.species().len();
        let summaries = &mut self.tab.xtb.energy_state.summaries;
        summaries.retain(|s| {
            s.terms.arrow() != arrow
                || s.terms.level() != level
                || s.terms.task() != batch.terms.task()
                || states(s.terms.species()) != replaced
        });
        summaries.push(Summary {
            terms: batch.terms,
            barrier_refusal: batch.barrier_refusal,
            preceding_ts,
        });
        self.xtb_follow_energy_batch_profile(arrow, &batch.unverified_searches, continuing);
        self.xtb_show_reaction_energy(arrow, level);
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::app::xtb) fn xtb_complete_added_hydrogen(
        &mut self,
        pending: super::super::Pending,
    ) -> Task<Message> {
        let Some(batch) = &mut self.tab.xtb.energy_state.batch else {
            return Task::none();
        };
        if let Err(reason) = batch.terms.accept_hydrogen(
            &self.tab.doc,
            pending.result,
            pending.frames.into_iter().next(),
        ) {
            let reason = reason.to_string();
            self.tab.xtb.energy_state.stop(&reason);
            self.status = reason;
            return Task::none();
        }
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
        let accepted = match self.tab.xtb.outcome {
            Some(Outcome::Done { .. }) => batch.terms.accept_stored(&self.tab.doc),
            _ if !batch.terms.is_current(&self.tab.doc) => Err(StopReason::ReactionChanged),
            Some(Outcome::Review(_)) => {
                batch.review = true;
                self.status = format!("Reaction energy paused · {}", self.status);
                return Task::none();
            }
            _ => Err(StopReason::SpeciesNotConverged),
        };
        if let Err(reason) = accepted {
            let reason = reason.to_string();
            self.tab.xtb.energy_state.stop(&reason);
            self.status = reason;
            self.error = false;
            return Task::none();
        }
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
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        let (result, refusal, _) = self.xtb_endpoint_result(&self.tab.doc, arrow, newer_ts, None);
        (
            result.map(|result| result.totals),
            refusal.map(BarrierRefusal::reason),
        )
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
            if valid
                .iter()
                .all(|(kept, _)| kept.terms.level() != summary.terms.level())
            {
                valid.push((summary, result));
            }
        }
        let level = self.xtb_level().effective();
        if let Some(index) = valid
            .iter()
            .position(|(summary, _)| summary.terms.level() == level)
        {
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
                summary.terms.arrow() == arrow
                    && newer_ts.is_none_or(|result| {
                        summary
                            .preceding_ts
                            .iter()
                            .any(|previous| xtb::is(previous, result))
                    })
            })
            .filter_map(|summary| Some((summary, summary.terms.result(doc)?)))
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
        if self.tab.xtb.energy_state.summaries.is_empty() {
            return None;
        }
        let arrow = self.xtb_canonical_arrow(doc, arrow);
        reshiki::reaction_energy::separated_batch(doc, search, self.xtb_species_batches(doc, arrow))
    }

    /// This session's species energies for `arrow`, newest first, with the
    /// species each batch ran.
    pub(super) fn xtb_species_batches<'a>(
        &'a self,
        doc: &Document,
        arrow: u64,
    ) -> impl Iterator<Item = (&'a [reshiki::xtb_data::species::Species], EndpointResult)> {
        self.xtb_energy_summaries(doc, arrow, None)
            .into_iter()
            .map(|(summary, result)| (summary.terms.species(), result))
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
        if self.tab.xtb.energy_state.summaries.is_empty() {
            return (None, Vec::new());
        }
        let arrow = self.xtb_canonical_arrow(doc, arrow);
        let mut candidates = self.xtb_energy_candidates(doc, arrow, newer_ts).into_iter();
        let shown = candidates.next().map(|(_, result)| result);
        (
            shown,
            candidates
                .map(|(summary, _)| summary.terms.level())
                .collect(),
        )
    }

    pub(super) fn xtb_endpoint_result<'a>(
        &'a self,
        doc: &'a Document,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
        finishing_serial: Option<u64>,
    ) -> (
        Option<EndpointResult>,
        Option<&'a BarrierRefusal>,
        Vec<Level>,
    ) {
        let state = &self.tab.xtb.energy_state;
        let mut candidates = self.xtb_energy_candidates(doc, arrow, newer_ts).into_iter();
        let shown = candidates.next();
        let others = candidates
            .map(|(summary, _)| summary.terms.level())
            .collect();
        let summary = shown.as_ref().map(|(summary, _)| *summary);
        let result = if let Some(serial) = finishing_serial {
            state.finishing_result(doc, arrow, serial)
        } else {
            shown.map(|(_, result)| result)
        };
        // Like a summary, a running batch speaks only for unchanged chemistry.
        let refusal = match state
            .batch
            .as_ref()
            .filter(|batch| batch.terms.arrow() == arrow && batch.terms.is_current(doc))
        {
            Some(batch) => batch.barrier_refusal.as_ref(),
            None => summary.and_then(|summary| summary.barrier_refusal.as_ref()),
        };
        (result, refusal, others)
    }

    pub(in crate::app::xtb) fn xtb_energy_status(&self, arrow: u64) -> Option<String> {
        self.xtb_energy_status_beside(arrow, None)
    }

    pub(in crate::app::xtb) fn xtb_energy_status_beside(
        &self,
        arrow: u64,
        shown_method: Option<&str>,
    ) -> Option<String> {
        if self.tab.xtb.energy_state.summaries.is_empty() {
            return None;
        }
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        let (summary, result) = self
            .xtb_energy_candidates(&self.tab.doc, arrow, None)
            .into_iter()
            .next()?;
        let include_method = shown_method != Some(summary.terms.level().method.label());
        Some(result.totals.line_with_species(
            self.appearance.energy_unit,
            summary.terms.species(),
            include_method,
        ))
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
                input.attachment() == Some(stored.attachment) && input.matches(&stored.result)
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
            .find(|(summary, _)| summary.terms.level() == level)?;
        Some((
            summary.terms.species(),
            summary.terms.inputs(),
            result.totals,
        ))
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
                    .any(|(summary, _)| summary.terms.level() == *level)
            })
            .or_else(|| candidates.first().map(|(summary, _)| summary.terms.level()))
    }

    fn xtb_dock_energy_candidates(
        &self,
        arrow: u64,
        newer_ts: Option<&Arc<CalcResult>>,
    ) -> Vec<(&Summary, EndpointResult)> {
        if self.tab.xtb.energy_state.summaries.is_empty() {
            return Vec::new();
        }
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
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
        if state.batch.is_none() && state.stopped.is_none() && state.summaries.is_empty() {
            return None;
        }
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        if let Some(batch) = state
            .batch
            .as_ref()
            .filter(|batch| batch.terms.arrow() == arrow)
        {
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
        let any = state
            .summaries
            .iter()
            .any(|summary| summary.terms.arrow() == arrow);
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
                Some((summary, _)) if showing_batch && summary.terms.reused() > 0 => {
                    body = body.push(line(
                        format!(
                            "Reused {} current species result{}",
                            summary.terms.reused(),
                            if summary.terms.reused() == 1 { "" } else { "s" }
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
