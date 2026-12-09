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
use reshiki::reaction_energy::{Batch, StartError, Step, StopReason, Totals};
pub(in crate::app::xtb) use reshiki::reaction_energy::{Input, scheme_reusable};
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
    barrier_refusal: Option<String>,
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
    barrier_refusal: Option<String>,
    preceding_ts: Vec<Weak<CalcResult>>,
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

fn added_hydrogen_note(species: &[Species]) -> Option<String> {
    use super::scheme::plan::addition_note;
    use reshiki::reactions::review::HYDROGEN;
    let hydrogen = species.iter().find(|species| species.atoms.is_empty())?;
    Some(addition_note(HYDROGEN, hydrogen.coefficient))
}

fn stop_text(reason: StopReason) -> &'static str {
    match reason {
        StopReason::ReactionChanged => "Reaction energy stopped: the reaction changed",
        StopReason::StaleResult => "Reaction energy stopped: a species result is stale",
        StopReason::SpeciesNotConverged => {
            "Reaction energy stopped: the species optimization did not converge"
        }
        StopReason::HydrogenNotConverged => {
            "Reaction energy stopped: the H₂ optimization did not converge"
        }
    }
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
        let summary = self.summaries.iter().rev().find(|summary| {
            summary.terms.arrow() == arrow
                && summary.terms.level() == level.effective()
                && summary.terms.is_current(doc)
        })?;
        summary
            .terms
            .species()
            .iter()
            .zip(summary.terms.inputs())
            .filter(|(species, _)| !species.product)
            .map(|(_, input)| {
                let atoms = doc.science.attachment(input.attachment()?)?.atoms.clone();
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
                    self.status = stop_text(reason).into();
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
        self.status = totals.line_with_species(self.appearance.energy_unit, batch.terms.species());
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
        let summaries = &mut self.tab.xtb.energy_state.summaries;
        summaries.retain(|s| s.terms.arrow() != arrow || s.terms.level() != level);
        summaries.push(Summary {
            terms: batch.terms,
            barrier_refusal: batch.barrier_refusal,
            preceding_ts,
        });
        self.xtb_follow_energy_batch_profile(arrow, &batch.unverified_searches);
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
            let reason = stop_text(reason);
            self.tab.xtb.energy_state.stop(reason);
            self.status = reason.into();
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
            let reason = stop_text(reason);
            self.tab.xtb.energy_state.stop(reason);
            self.status = reason.into();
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
            if summary.terms.arrow() != arrow
                || valid
                    .iter()
                    .any(|(kept, _)| kept.terms.level() == summary.terms.level())
                || newer_ts.is_some_and(|result| {
                    !summary
                        .preceding_ts
                        .iter()
                        .any(|previous| xtb::is(previous, result))
                })
            {
                continue;
            }
            if let Some(result) = summary.terms.result(doc) {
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
    ) -> (Option<EndpointResult>, Option<&'a str>, Vec<Level>) {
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
            .any(|summary| summary.terms.arrow() == arrow)
    }

    pub(in crate::app::xtb) fn xtb_energy_status(&self, arrow: u64) -> Option<String> {
        let (summary, result) = self
            .xtb_energy_candidates(&self.tab.doc, arrow, None)
            .into_iter()
            .next()?;
        Some(
            result
                .totals
                .line_with_species(self.appearance.energy_unit, summary.terms.species()),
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
