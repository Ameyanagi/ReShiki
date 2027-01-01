//! Calculate a selected reaction path. The map for each arrow is reviewed on
//! its own copy so a shared intermediate can have different maps in each step.
// The setup and result views share types with the optional native worker.
#![cfg_attr(
    not(all(feature = "xtb", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
use super::Action as TsAction;
use super::review::species::{CATALYST_NOTE, ELEMENTARY_STEPS_NOTE};
use crate::app::xtb::level::Level;
use crate::app::xtb::{self, Page};
use crate::app::{App, InspectorTab, Message};
use iced::Task;
use iced::keyboard::{Key, Modifiers};
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};

mod drawing;
pub(super) mod plan;
pub(super) mod profile;
pub(super) mod run;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
mod store;
mod view;

use plan::Plan;
use run::{StepOptions, TsInput};

static NEXT_REVIEW: AtomicU64 = AtomicU64::new(0);
const BARRIER_SKIPPED: &str = "Barrier skipped:";

/// Qualifying reaction arrows in `selected`, using the model's reaction-arrow predicate.
fn selected_reaction_arrows<'a>(
    doc: &'a reshiki::document::Document,
    selected: &'a [u64],
) -> impl Iterator<Item = u64> + Clone + 'a {
    doc.arrows
        .iter()
        .filter(move |arrow| {
            selected.contains(&arrow.id) && super::review::reaction_arrow(doc, arrow.id)
        })
        .map(|arrow| arrow.id)
}

/// Selected qualifying reaction arrows as canonical steps. Either or both
/// arrows of a drawn A → [TS]‡ → B name the step by its incoming arrow;
/// non-reaction overlays are ignored.
fn logical_arrows(doc: &reshiki::document::Document, selected: &[u64]) -> Vec<u64> {
    let selected_arrows = selected_reaction_arrows(doc, selected);
    if !super::review::has_transition_state_bracket(doc) {
        return selected_arrows.collect();
    }
    let previews = reshiki::reactions::Previews::new(doc);
    let mut arrows = Vec::new();
    for arrow in selected_arrows {
        let id = previews
            .resolve(arrow)
            .map_or(arrow, |step| step.reaction.arrow);
        if !arrows.contains(&id) {
            arrows.push(id);
        }
    }
    arrows
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Quantity {
    Energy,
    Barrier,
    FreeEnergy,
    FreeBarrier,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum PathSource {
    Single,
    Scheme,
}

impl PathSource {
    fn state(self, xtb: &xtb::State) -> Option<&State> {
        match self {
            Self::Single => xtb.single_path.as_ref(),
            Self::Scheme => xtb.scheme.as_ref(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Open,
    Close,
    Toggle(usize, Quantity),
    Run,
    Cancel,
    Retry(usize),
    Next(u64),
    Place(PathSource),
    SetZero(PathSource, usize),
    PlaceDiscovered(PathSource),
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    Event(Box<run::Event>),
}

message_from!(Action, |action| Message::Xtb(xtb::Action::Ts(
    TsAction::Scheme(action)
)));

pub(in crate::app) fn open_message() -> Message {
    Action::Open.into()
}

pub(in crate::app) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    crate::app::widgets::standard_modal_key(
        key,
        modifiers,
        Action::Close.into(),
        Some(Action::Run.into()),
    )
}

struct MapReviews {
    id: u64,
    pending: VecDeque<usize>,
    active: Option<usize>,
    inputs: Vec<Result<Option<TsInput>, String>>,
    retry: Option<usize>,
    skipped: std::collections::BTreeMap<usize, String>,
}

pub(in crate::app::xtb) struct CycleSetupError {
    cycle: u64,
    epoch: u64,
    revision: u64,
    reason: String,
}

pub(in crate::app::xtb) struct State {
    plan: Plan,
    endpoint_warning: bool,
    name_requests: Vec<(String, Vec<u64>)>,
    refresh_names: bool,
    options: Vec<StepOptions>,
    /// The level of the run shown; the sheet runs at the drawing's.
    level: Level,
    /// The exact MLIP model and weights digest pinned for this scheme run so
    /// retries never mix energies from a newly starred default model.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    mlip: Option<reshiki_xtb_worker::protocol::MlipOpen>,
    sheet: bool,
    original: Option<Vec<StepOptions>>,
    reviews: Option<MapReviews>,
    work: run::State,
    epoch: u64,
    revision: u64,
    checked: Cell<Option<(u64, bool)>>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pending_save: Option<bool>,
}

impl State {
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn owns_orbitals(&self, cache: &reshiki::qcdata::walsh::OrbitalCache) -> bool {
        self.work.report.steps.iter().flatten().any(|step| {
            step.ts
                .iter()
                .chain(
                    step.discovered
                        .iter()
                        .flat_map(|p| p.segments.iter().map(|s| &s.ts)),
                )
                .any(|r| super::irc::saved(r).is_some_and(|p| p.orbitals.shares(cache)))
        })
    }

    fn busy(&self) -> bool {
        self.reviews.is_some() || self.work.running()
    }

    #[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn reviewed_step(&self, index: usize) -> Option<(StepOptions, Vec<String>)> {
        let options = *self.options.get(index)?;
        let mut notes = self.plan.steps.get(index)?.notes.clone();
        if let Some(note) = self.reviews.as_ref().and_then(|r| r.skipped.get(&index)) {
            notes.push(note.clone());
            return Some((options.without_barrier(), notes));
        }
        Some((options, notes))
    }

    fn completion_summary(&self) -> String {
        let done = self
            .work
            .steps
            .iter()
            .filter(|s| **s == run::StepStatus::Done)
            .count();
        let failed = self
            .work
            .steps
            .iter()
            .filter(|s| matches!(s, run::StepStatus::Failed(_)))
            .count();
        let skipped: Vec<_> = self
            .plan
            .steps
            .iter()
            .filter_map(plan::skipped_barrier)
            .collect();
        let name = if self.plan.cycle.is_some() {
            "Cycle"
        } else {
            "Scheme"
        };
        let mut summary = self.work.error.clone().unwrap_or_else(|| {
            if failed == 0 {
                format!("{name} complete")
            } else {
                format!("{name} finished · {done} calculated · {failed} failed")
            }
        });
        if !skipped.is_empty() {
            let requested = self
                .options
                .iter()
                .filter(|options| options.transition_state())
                .count();
            let verified = self
                .work
                .report
                .steps
                .iter()
                .flatten()
                .filter(|value| {
                    value.discovered.as_ref().map_or_else(
                        || value.barrier.is_some() || value.free_barrier.is_some(),
                        |path| !path.segments.is_empty() && path.gaps.is_empty(),
                    )
                })
                .count();
            summary.push_str(&format!(
                " · {verified} of {requested} barriers · {} skipped",
                skipped.len()
            ));
            if let Some(first) = skipped.first()
                && skipped.iter().all(|reason| reason == first)
            {
                summary.push_str(&format!(" ({first})"));
            }
        } else if self.work.error.is_none() && failed == 0 {
            summary.push_str(&format!(" · {done} steps calculated"));
        }
        summary
    }

    fn discard_choices(&mut self) {
        if let Some(options) = self.original.take() {
            self.options = options;
        }
    }
}

impl App {
    pub(in crate::app::xtb) fn xtb_restore_single_path(
        &mut self,
        result: &std::sync::Arc<reshiki::qcdata::CalcResult>,
    ) {
        if self.xtb_single_path_for(result) {
            return;
        }
        if let Some(session) = self.tab.xtb.ts_sessions.get(result)
            && let Some(state) = self.xtb_single_path_state(&self.tab.doc, result, session)
        {
            self.tab.xtb.single_path = Some(state);
        }
    }

    pub(in crate::app::xtb) fn xtb_single_path_state(
        &self,
        doc: &reshiki::document::Document,
        result: &std::sync::Arc<reshiki::qcdata::CalcResult>,
        session: &super::Session,
    ) -> Option<State> {
        let path = session.discovered_path.as_deref()?;
        let arrow = session.arrow;
        let (plan, value, free) =
            reshiki::reaction_profile::path::from_search(doc, arrow, result, path, |atoms| {
                self.xtb_existing_molecule_name_in(doc, atoms)
                    .map(str::to_owned)
            })?;
        let level = value.level;
        let mut work = run::State::default();
        work.report.steps.push(Some(value));
        work.steps.push(run::StepStatus::Done);
        Some(State {
            options: vec![StepOptions {
                free_energy: free,
                free_barrier: free,
                ..Default::default()
            }],
            plan,
            endpoint_warning: false,
            name_requests: vec![],
            refresh_names: false,
            level,
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            mlip: None,
            sheet: false,
            original: None,
            reviews: None,
            work,
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            checked: Cell::default(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            pending_save: None,
        })
    }

    pub(in crate::app) fn xtb_single_path_for(&self, result: &reshiki::qcdata::CalcResult) -> bool {
        let Some(state) = &self.tab.xtb.single_path else {
            return false;
        };
        state
            .work
            .step(0)
            .and_then(|step| step.ts.as_deref())
            .is_some_and(|ts| {
                std::ptr::eq(ts, result)
                    || ts.transition_state_id().is_some_and(|id| {
                        Some(id) == result.transition_state_id()
                            && super::saved_search(result).and_then(|s| s.arrow)
                                == state.plan.arrows.first().copied()
                    })
            })
            && self.xtb_path_current(PathSource::Single)
    }

    pub(in crate::app) fn xtb_scheme_current(&self) -> bool {
        self.xtb_path_current(PathSource::Scheme)
    }

    pub(super) fn xtb_referenced_arrow_profile(&self, arrow: u64) -> bool {
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        self.tab
            .xtb
            .scheme
            .as_ref()
            .is_some_and(|state| state.plan.arrows == [arrow])
    }

    fn xtb_path_current(&self, source: PathSource) -> bool {
        let Some(state) = source.state(&self.tab.xtb) else {
            return false;
        };
        if state.epoch != self.tab.file_epoch {
            return false;
        }
        if state.revision == self.tab.revision {
            return true;
        }
        if let Some((revision, current)) = state.checked.get()
            && revision == self.tab.revision
        {
            return current;
        }
        let current = if let Some(id) = state.plan.cycle {
            self.xtb_cycle_drawing(id)
                .is_some_and(|drawing| state.plan.current_cycle(&drawing))
        } else {
            state.plan.current(&self.tab.doc)
        };
        state.checked.set(Some((self.tab.revision, current)));
        current
    }

    pub(in crate::app) fn xtb_scheme_selection(&self) -> bool {
        self.selected_cycle().is_some()
            || selected_reaction_arrows(&self.tab.doc, &self.tab.selected)
                .take(2)
                .count()
                == 2
    }

    pub(in crate::app) fn xtb_scheme_selected(&self) -> bool {
        self.tab
            .xtb
            .scheme
            .as_ref()
            .is_some_and(|state| state.plan.steps.len() >= 2)
            && self.xtb_scheme_result_selected()
    }

    pub(in crate::app::xtb) fn xtb_scheme_result_selected(&self) -> bool {
        let Some(state) = &self.tab.xtb.scheme else {
            return false;
        };
        if state.epoch != self.tab.file_epoch {
            return false;
        }
        let selected_source = || {
            if let Some(cycle) = state.plan.cycle {
                self.selected_cycle().is_some_and(|(id, _)| id == cycle)
            } else if !super::review::has_transition_state_bracket(&self.tab.doc) {
                let mut selected_arrows =
                    selected_reaction_arrows(&self.tab.doc, &self.tab.selected);
                selected_arrows.clone().count() == state.plan.arrows.len()
                    && selected_arrows.all(|id| state.plan.arrows.contains(&id))
            } else {
                let arrows = logical_arrows(&self.tab.doc, &self.tab.selected);
                arrows.len() == state.plan.arrows.len()
                    && arrows.iter().all(|id| state.plan.arrows.contains(id))
            }
        };
        state.busy()
            || state.sheet
            || selected_source()
            || self.selected_energy_profile().is_some_and(|graphic| {
                graphic.energy_profile.as_deref().is_some_and(|profile| {
                    state.plan.can_follow(profile)
                        && self
                            .xtb_placed_profile_reactions(graphic.id, profile)
                            .is_some_and(|steps| state.plan.follows_steps(&steps))
                })
            })
    }

    pub(in crate::app) fn xtb_can_open_scheme(&self) -> bool {
        xtb::available()
            && !self.xtb_running()
            && !self.ts_review_open()
            && !self.tab.xtb.energy_state.in_progress()
            && !self.tab.busy
            && self.tab.optimization.is_none()
            && self.tab.model_job.is_none()
            && !self.tab.drawing_edit_active()
    }

    pub(in crate::app) fn xtb_scheme_open_action(&self) -> Option<Message> {
        self.xtb_can_open_scheme().then(open_message)
    }

    pub(in crate::app::xtb) fn xtb_cycle_setup_error(&self) -> Option<&str> {
        let notice = self.tab.xtb.cycle_setup_error.as_ref()?;
        (notice.epoch == self.tab.file_epoch
            && notice.revision == self.tab.revision
            && self
                .selected_cycle()
                .is_some_and(|(id, _)| id == notice.cycle))
        .then_some(notice.reason.as_str())
    }

    pub(in crate::app) fn scheme_sheet_visible(&self) -> bool {
        self.tab
            .xtb
            .scheme
            .as_ref()
            .is_some_and(|state| state.sheet)
    }

    pub(in crate::app::xtb) fn xtb_scheme_running(&self) -> bool {
        self.tab.xtb.scheme.as_ref().is_some_and(State::busy)
    }

    /// Scheme labels share the card's local naming queue without adding
    /// captions or a drawing revision. Built-in balancing species already
    /// have names and never request one.
    pub(in crate::app) fn xtb_scheme_name_request(&self) -> Option<(String, Vec<u64>)> {
        let state = self.tab.xtb.scheme.as_ref()?;
        if self.ts_review_visible()
            || !self.xtb_scheme_current()
            || !(state.sheet
                || self.xtb_scheme_palette_visible()
                || (self.tabs.temporary_depth == 0
                    && self.inspector_open
                    && self.inspector_tab == InspectorTab::Predict
                    && self.xtb.page == Page::Xtb
                    && !self.tube_bend_active()
                    && self.tab.equipment_authoring.is_none()
                    && self.xtb_scheme_selected()))
        {
            return None;
        }
        state
            .name_requests
            .iter()
            .find(|(smiles, _)| {
                !self.tab.naming.caption_names.contains_key(smiles)
                    && !self.tab.naming.caption_failed.contains_key(smiles)
            })
            .cloned()
    }

    pub(in crate::app) fn xtb_schedule_scheme_name_refresh(&mut self) {
        if let Some(state) = &mut self.tab.xtb.scheme {
            state.refresh_names = true;
        }
    }

    pub(in crate::app) fn xtb_refresh_scheme_names(&mut self) {
        let Some(state) = self
            .tab
            .xtb
            .scheme
            .as_ref()
            .filter(|state| state.refresh_names)
        else {
            return;
        };
        if !self.xtb_scheme_current() {
            return;
        }
        let labels = |plan: &Plan| {
            plan.levels().map(|levels| {
                levels
                    .into_iter()
                    .map(|level| {
                        super::profile::state(
                            reshiki::graphics::EnergyProfileStateKind::Reactant,
                            level.label(),
                            0.,
                        )
                        .label
                    })
                    .collect::<Vec<_>>()
            })
        };
        let previous = labels(&state.plan);
        let names: std::collections::BTreeMap<_, _> = state
            .plan
            .species
            .iter()
            .flat_map(|species| &species.instances)
            .filter_map(|atoms| {
                Some((
                    atoms.clone(),
                    self.xtb_existing_molecule_name(atoms)?.to_owned(),
                ))
            })
            .collect();
        if let Some(state) = self.tab.xtb.scheme.as_mut() {
            state
                .plan
                .resolve_names(&self.tab.doc, |atoms| names.get(atoms).cloned());
            state.refresh_names = false;
            state.work.reference_summary.get_mut().take();
        }
        let Some(state) = self.tab.xtb.scheme.as_ref() else {
            return;
        };
        let (Some(previous), Some(labels)) = (previous, labels(&state.plan)) else {
            return;
        };
        if previous == labels {
            return;
        }
        if let Some(choice) = self
            .tab
            .xtb
            .scheme
            .as_mut()
            .and_then(|state| state.work.reference_state.as_mut())
        {
            choice.rename(&previous, &labels);
        }
        let Some(state) = self.tab.xtb.scheme.as_ref() else {
            return;
        };
        let linked: Vec<_> = self
            .tab
            .doc
            .graphics
            .iter()
            .enumerate()
            .filter_map(|(index, graphic)| {
                let figure = graphic.energy_profile.as_deref()?;
                if !state.plan.can_follow(figure) {
                    return None;
                }
                let reactions = self.xtb_placed_profile_reactions(graphic.id, figure)?;
                if !state.plan.follows_steps(&reactions) {
                    return None;
                }
                let minima = figure
                    .steps
                    .first()
                    .map(|step| step.from)
                    .into_iter()
                    .chain(
                        figure
                            .steps
                            .iter()
                            .zip(reactions.iter())
                            .enumerate()
                            .filter_map(|(leg, (step, reaction))| {
                                reactions
                                    .get(leg + 1)
                                    .is_none_or(|next| next.arrow != reaction.arrow)
                                    .then_some(step.to)
                            }),
                    )
                    .collect::<Vec<_>>();
                Some((index, minima))
            })
            .collect();
        // Like automatic property captions, a late presentation name belongs
        // to the existing figure's edit. Keep its geometry, energies and style.
        let mut changed = false;
        for (index, minima) in linked {
            let Some(figure) = self
                .tab
                .doc
                .graphics
                .get_mut(index)
                .and_then(|graphic| graphic.energy_profile.as_deref_mut())
            else {
                continue;
            };
            for ((index, old), new) in minima.into_iter().zip(&previous).zip(&labels) {
                if let Some(state) = figure.states.get_mut(index)
                    && state.label == *old
                    && old != new
                {
                    state.label = new.clone();
                    changed = true;
                }
            }
            figure.sync_reference_label();
        }
        if changed {
            self.tab.label_generation = self.tab.label_generation.wrapping_add(1);
        }
    }

    fn xtb_open_scheme(&mut self) -> Task<Message> {
        self.xtb_open_scheme_for(None)
    }

    pub(super) fn xtb_calculate_referenced_reaction(
        &mut self,
        arrow: u64,
    ) -> Option<Task<Message>> {
        if !reshiki::xtb_data::arrow::arrow_has_resting_state(&self.tab.doc, arrow) {
            return None;
        }
        if !self.xtb_can_calculate_reaction(arrow) || self.scheme_sheet_visible() {
            return Some(Task::none());
        }
        let task = self.xtb_open_scheme_for(Some(arrow));
        if self.scheme_sheet_visible() {
            let choices = &self.tab.xtb.ts_card;
            if let Some(options) = self
                .tab
                .xtb
                .scheme
                .as_mut()
                .and_then(|state| state.options.first_mut())
            {
                *options = StepOptions {
                    reaction_energy: choices.reaction_energy,
                    barrier: choices.barrier,
                    free_energy: choices.free_energy,
                    free_barrier: choices.barrier && choices.free_energy,
                };
            }
            if self
                .tab
                .xtb
                .scheme
                .as_ref()
                .is_some_and(|state| state.endpoint_warning)
            {
                return Some(task);
            }
            return Some(Task::batch([task, self.xtb_prepare_scheme(None)]));
        }
        Some(task)
    }

    fn xtb_open_scheme_for(&mut self, requested: Option<u64>) -> Task<Message> {
        if self.scheme_sheet_visible() || !self.xtb_can_open_scheme() {
            return Task::none();
        }
        if self.naming_can_edit() {
            self.xtb_refresh_scheme_names();
        }
        let cycle = if requested.is_none() {
            self.selected_cycle().map(|(id, _)| id)
        } else {
            None
        };
        let selected = self.tab.xtb.scheme.as_ref().filter(|state| {
            requested.map_or_else(
                || {
                    cycle.map_or_else(
                        || self.xtb_scheme_selected(),
                        |id| state.plan.cycle == Some(id),
                    )
                },
                |arrow| state.plan.cycle.is_none() && state.plan.arrows == [arrow],
            )
        });
        let has_scheme_arrows = requested.is_none()
            && cycle.is_none()
            && selected_reaction_arrows(&self.tab.doc, &self.tab.selected)
                .take(2)
                .count()
                == 2;
        let logical = has_scheme_arrows.then(|| logical_arrows(&self.tab.doc, &self.tab.selected));
        // Both arrows of a drawn A → [TS]‡ → B are one step: review it with
        // the single-arrow atom map, like either arrow alone.
        if selected.is_none()
            && let Some([arrow]) = logical.as_deref()
        {
            return self.xtb_review_show(super::review::Mode::TransitionState, Some(*arrow));
        }
        let current = selected.is_some() && self.xtb_scheme_current();
        let cycle = cycle.or_else(|| selected.and_then(|state| state.plan.cycle));
        let selection_arrows = logical.as_deref().unwrap_or(&self.tab.selected);
        let warning_arrows = if let Some(arrow) = requested.as_ref() {
            std::slice::from_ref(arrow)
        } else if let Some(state) = selected
            && (current || state.plan.arrows.len() == 1 || self.selected_energy_profile().is_some())
        {
            &state.plan.arrows
        } else {
            selection_arrows
        };
        let endpoint_warning = plan::has_endpoint_warning(&self.tab.doc, warning_arrows, cycle);
        let plan = match (selected, requested, cycle) {
            // Retained rows refer to this plan's species indices, including after
            // reordering arrows in the drawing. Keep those indices on reopening.
            (Some(state), _, _) if current => Ok(state.plan.clone()),
            (_, Some(arrow), _) => Plan::single(&self.tab.doc, arrow),
            (_, _, Some(cycle)) => Plan::cycle(&self.tab.doc, cycle),
            (Some(state), _, _) if let [arrow] = state.plan.arrows.as_slice() => {
                Plan::single(&self.tab.doc, *arrow)
            }
            (Some(state), _, _) if self.selected_energy_profile().is_some() => {
                Plan::read(&self.tab.doc, &state.plan.arrows)
            }
            _ => Plan::read(&self.tab.doc, selection_arrows),
        };
        let mut plan = match plan {
            Ok(plan) => plan,
            Err(reason) if endpoint_warning => {
                return self.xtb_warn_before_endpoint_error("Review scheme", reason, cycle);
            }
            Err(reason) => return self.xtb_scheme_setup_failed(cycle, reason),
        };
        if cycle.is_some() {
            self.tab.xtb.cycle_setup_error = None;
        }
        plan.resolve_names(&self.tab.doc, |atoms| {
            self.xtb_existing_molecule_name(atoms).map(str::to_owned)
        });
        let name_requests = plan
            .species
            .iter()
            .flat_map(|species| &species.instances)
            .filter_map(|atoms| self.xtb_species_name_request(atoms))
            .collect();
        let level = self.xtb_level();
        let state = &mut self.tab.xtb.scheme;
        if let Some(existing) = state.as_mut().filter(|_| current) {
            existing.original = Some(existing.options.clone());
            existing.plan = plan;
            existing.endpoint_warning = endpoint_warning;
            existing.name_requests = name_requests;
            existing.refresh_names = false;
            existing.sheet = true;
            existing.revision = self.tab.revision;
            existing.checked.set(None);
        } else {
            let options = vec![StepOptions::default(); plan.steps.len()];
            *state = Some(State {
                original: Some(options.clone()),
                options,
                plan,
                endpoint_warning,
                name_requests,
                refresh_names: false,
                level,
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                mlip: None,
                sheet: true,
                reviews: None,
                work: run::State::default(),
                epoch: self.tab.file_epoch,
                revision: self.tab.revision,
                checked: Cell::default(),
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                pending_save: None,
            });
        }
        self.xtb.page = Page::Xtb;
        self.error = false;
        self.show_inspector_tab(InspectorTab::Predict)
            .unwrap_or_else(Task::none)
    }

    pub(super) fn xtb_scheme_setup_failed(
        &mut self,
        cycle: Option<u64>,
        reason: String,
    ) -> Task<Message> {
        self.status = reason;
        self.error = true;
        let Some(cycle) = cycle else {
            return Task::none();
        };
        self.tab.xtb.cycle_setup_error = Some(CycleSetupError {
            cycle,
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            reason: self.status.clone(),
        });
        let width = self.inspector_docked_width();
        let viewport = self.viewport;
        self.xtb.page = Page::Xtb;
        let _ = self.show_inspector_tab(InspectorTab::Predict);
        self.preserve_inspector_page_position(width, viewport);
        iced::widget::operation::snap_to(
            "inspector-content",
            iced::widget::operation::RelativeOffset::START,
        )
    }

    pub(in crate::app::xtb) fn xtb_scheme_action(&mut self, action: Action) -> Task<Message> {
        if matches!(action, Action::Open) {
            return self.xtb_open_scheme();
        }
        if matches!(action, Action::Run | Action::Retry(_)) {
            return self.xtb_prepare_scheme(match action {
                Action::Retry(i) => Some(i),
                _ => None,
            });
        }
        match action {
            Action::Place(source) => {
                self.xtb_place_path_profile(source);
                return Task::none();
            }
            Action::SetZero(source, index) => {
                self.xtb_set_path_zero(source, index);
                return Task::none();
            }
            Action::PlaceDiscovered(source) => {
                self.xtb_place_discovered_scheme(source);
                return Task::none();
            }
            _ => {}
        }
        let Some(state) = self.tab.xtb.scheme.as_mut() else {
            return Task::none();
        };
        match action {
            Action::Close if state.sheet => {
                state.sheet = false;
                state.discard_choices();
                return crate::app::focus_drawing();
            }
            Action::Toggle(index, quantity) if state.sheet => {
                if let Some(options) = state.options.get_mut(index) {
                    let flag = match quantity {
                        Quantity::Energy => &mut options.reaction_energy,
                        Quantity::Barrier => &mut options.barrier,
                        Quantity::FreeEnergy => &mut options.free_energy,
                        Quantity::FreeBarrier => &mut options.free_barrier,
                    };
                    *flag = !*flag;
                }
            }

            Action::Cancel if state.busy() => {
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                let calculating = state.work.running();
                if state.reviews.take().is_some() {
                    self.tab.xtb.ts_review = None;
                    state.discard_choices();
                }
                state.work.stop();
                self.status = "Scheme calculation canceled · finished results kept".into();
                self.error = false;
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                if calculating && self.xtb_scheme_current() {
                    self.xtb_store_scheme(false);
                }
                return crate::app::focus_drawing();
            }
            Action::Next(id)
                if state
                    .reviews
                    .as_ref()
                    .is_some_and(|r| r.id == id && r.active.is_none()) =>
            {
                return self.xtb_scheme_next();
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Action::Event(event) => {
                if !state.work.accepts(&event) {
                    return Task::none();
                }
                let draining = !state.work.running();
                if state.epoch != self.tab.file_epoch
                    || (state.revision != self.tab.revision && !state.plan.current(&self.tab.doc))
                {
                    state.work.cancel();
                    if !draining {
                        self.status = plan::changed_message(&state.plan).into();
                    }
                    return Task::none();
                }
                state.revision = self.tab.revision;
                let paths = event.orbital_paths();
                let finished = event.finished();
                if state.work.accept(*event) && finished {
                    if !draining {
                        self.status = state.completion_summary();
                    }
                    self.xtb_store_scheme(true);
                }
                if let Some((arrow, paths)) = paths {
                    return self.xtb_queue_orbitals(paths, Some(arrow));
                }
                return Task::none();
            }
            _ => {}
        }
        Task::none()
    }

    fn xtb_prepare_scheme(&mut self, retry: Option<usize>) -> Task<Message> {
        if !self.xtb_can_open_scheme() {
            return Task::none();
        }
        // The keyboard reaches Run even when the sheet greys it.
        let method = self.xtb_level().method;
        if let Some(reason) = crate::app::xtb::level::Use::Scheme
            .refusal(method)
            .filter(|_| retry.is_none())
        {
            self.status = format!("{}: {reason}", method.label());
            self.error = false;
            return Task::none();
        }
        let Some(state) = self.tab.xtb.scheme.as_mut() else {
            return Task::none();
        };
        if !state.options.iter().any(|step| step.any()) || retry.is_none() && !state.sheet {
            return Task::none();
        }
        if retry.is_none()
            && method == reshiki::qcdata::XtbMethod::Mlip
            && self.appearance.mlip.active_model(None).is_none()
        {
            self.status = "Install an ML model in Settings → Calculations first.".into();
            self.error = true;
            return Task::none();
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if retry.is_some()
            && state.level.method == reshiki::qcdata::XtbMethod::Mlip
            && !state
                .mlip
                .as_ref()
                .is_some_and(|m| std::path::Path::new(&m.weights_path).exists())
        {
            self.status = "Scheme ML weights are missing. Reinstall or rerun.".into();
            self.error = true;
            return Task::none();
        }
        if let Some(index) = retry
            && !matches!(
                state.work.steps.get(index),
                Some(run::StepStatus::Failed(_) | run::StepStatus::Cancelled)
            )
        {
            return Task::none();
        }
        if state.epoch != self.tab.file_epoch || !state.plan.current(&self.tab.doc) {
            self.status = plan::changed_message(&state.plan).into();
            self.error = true;
            state.sheet = false;
            return Task::none();
        }
        if retry.is_some() {
            // A replacement conformer leaves the scheme's chemistry snapshot current.
            plan::refresh_calculations(&mut state.plan, &self.tab.doc);
        }
        state.sheet = false;
        state.revision = self.tab.revision;
        state.reviews = Some(MapReviews {
            id: NEXT_REVIEW.fetch_add(1, Ordering::Relaxed),
            skipped: Default::default(),
            pending: state
                .options
                .iter()
                .enumerate()
                .filter(|(index, option)| {
                    retry.is_none_or(|i| i == *index) && option.transition_state()
                })
                .map(|(index, _)| index)
                .collect(),
            active: None,
            inputs: vec![Ok(None); state.options.len()],
            retry,
        });
        self.xtb_scheme_next()
    }

    fn xtb_scheme_next(&mut self) -> Task<Message> {
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let level = self.xtb_level();
        let Some(state) = self.tab.xtb.scheme.as_mut() else {
            return Task::none();
        };
        let Some(reviews) = &mut state.reviews else {
            return Task::none();
        };
        if state.epoch != self.tab.file_epoch || state.revision != self.tab.revision {
            state.reviews = None;
            self.status = "The drawing changed. Review the scheme again.".into();
            return Task::none();
        }
        if let Some(index) = reviews.pending.pop_front() {
            reviews.active = Some(index);
            let Some((step, options)) = state.plan.steps.get(index).zip(state.options.get(index))
            else {
                return self.xtb_scheme_action(Action::Cancel);
            };
            let arrow = step.arrow;
            let free = options.free_barrier;
            let detached_map = plan::has_added_copies(step);
            return match plan::review_document(&state.plan, index, &self.tab.doc) {
                Ok(doc) => self.xtb_review_scheme_step(index, doc, arrow, free, detached_map),
                Err(reason) => self.xtb_scheme_reviewed(index, Err(reason)),
            };
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(reviews) = state.reviews.take() {
            state.original = None;
            let mut effective = state.options.clone();
            for (index, (step, options)) in
                state.plan.steps.iter_mut().zip(&mut effective).enumerate()
            {
                if reviews.retry.is_none_or(|retry| retry == index) {
                    step.notes.retain(|note| !note.starts_with(BARRIER_SKIPPED));
                    if let Some(note) = reviews.skipped.get(&index) {
                        step.notes.push(note.clone());
                        *options = options.without_barrier();
                    }
                    if options.transition_state() {
                        self.tab.xtb.walsh.rerun(step.arrow);
                    }
                }
            }
            // A retried step keeps its run's level and MLIP weights identity, so
            // it never mixes energies with a newly starred default model.
            let mlip = if reviews.retry.is_none() {
                state.level = level;
                let mut open = (state.level.method == reshiki::qcdata::XtbMethod::Mlip)
                    .then(|| {
                        self.appearance.mlip.to_worker_open(
                            None,
                            reshiki::calculation_result::MlipElectronicOverride::FollowPreference,
                        )
                    })
                    .flatten();
                if let Some(open) = &mut open
                    && open.weights_sha256.is_none()
                {
                    open.weights_sha256 = reshiki_mlip::file_sha256(&open.weights_path).ok();
                }
                state.mlip = open.clone();
                open
            } else {
                state.mlip.clone()
            };
            if state.level.method == reshiki::qcdata::XtbMethod::Mlip {
                let Some(open) = &mlip else {
                    self.status = if reviews.retry.is_some() {
                        "Scheme ML model unavailable. Start a new scheme run."
                    } else {
                        "Install an ML model in Settings → Calculations first."
                    }
                    .into();
                    self.error = true;
                    return Task::none();
                };
                if !std::path::Path::new(&open.weights_path).exists() {
                    self.status = "Scheme ML weights are missing. Reinstall or rerun.".into();
                    self.error = true;
                    return Task::none();
                }
            }
            let mlip_identity = mlip.as_ref().map(run::MlipIdentity::from_open);
            state.work.seed(
                &self.tab.doc,
                &state.plan,
                state.level,
                mlip_identity.as_ref(),
                &effective,
            );
            let events = state.work.start(
                (&state.plan, &self.tab.doc),
                &effective,
                state.level,
                reviews.inputs,
                self.xtb.settings.threads(),
                reviews.retry,
                mlip,
            );
            let palette = &mut self.tab.xtb.palette;
            palette.open = true;
            palette.collapsed = false;
            palette.view = xtb::results::View::Path;
            self.status = if state.plan.cycle.is_some() {
                "Calculating catalytic cycle…"
            } else {
                "Calculating reaction scheme…"
            }
            .into();
            self.xtb_reveal_results_dock();
            self.error = false;
            return Task::run(events, |event| Action::Event(Box::new(event)).into());
        }
        state.reviews = None;
        Task::none()
    }

    pub(super) fn xtb_scheme_reviewed(
        &mut self,
        index: usize,
        input: Result<TsInput, String>,
    ) -> Task<Message> {
        match input {
            Ok(input) => self.xtb_scheme_finish_review(index, Ok(Some(input))),
            Err(reason) => {
                let added_hydrogen = self.tab.xtb.scheme.as_ref().is_some_and(|state| {
                    state.plan.steps.get(index).is_some_and(|step| {
                        step.reactants.iter().chain(&step.products).any(|term| {
                            state.plan.species.get(term.species).is_some_and(|species| {
                                species.atoms.is_empty() && species.formula == "H2"
                            })
                        })
                    })
                });
                let detail = if reason == super::review::NO_CHANGE_NOTE
                    || reason == reshiki::reactions::ts_plan::TsPlanError::NoChange.to_string()
                {
                    "no bond change"
                } else if added_hydrogen
                    && !matches!(
                        reason.as_str(),
                        CATALYST_NOTE | ELEMENTARY_STEPS_NOTE | super::review::SHAPE_NOTE
                    )
                {
                    "the map could not include the added H₂"
                } else {
                    reason.strip_prefix("Barrier ").unwrap_or(&reason)
                };
                let note = format!("{BARRIER_SKIPPED} {detail}");
                self.xtb_scheme_skip_barrier_with_note(index, Some(note))
            }
        }
    }

    pub(super) fn xtb_scheme_skip_barrier(&mut self, index: usize) -> Task<Message> {
        self.xtb_scheme_skip_barrier_with_note(index, None)
    }

    fn xtb_scheme_skip_barrier_with_note(
        &mut self,
        index: usize,
        note: Option<String>,
    ) -> Task<Message> {
        let Some(state) = self.tab.xtb.scheme.as_mut() else {
            return Task::none();
        };
        let Some(reviews) = state.reviews.as_mut().filter(|r| r.active == Some(index)) else {
            return Task::none();
        };
        reviews.skipped.insert(
            index,
            note.unwrap_or_else(|| format!("{BARRIER_SKIPPED} skipped during map review")),
        );
        self.xtb_scheme_finish_review(index, Ok(None))
    }

    fn xtb_scheme_finish_review(
        &mut self,
        index: usize,
        input: Result<Option<TsInput>, String>,
    ) -> Task<Message> {
        let Some(reviews) = self
            .tab
            .xtb
            .scheme
            .as_mut()
            .and_then(|s| s.reviews.as_mut())
        else {
            return Task::none();
        };
        if reviews.active != Some(index) {
            return Task::none();
        }
        reviews.active = None;
        let Some(entry) = reviews.inputs.get_mut(index) else {
            return self.xtb_scheme_action(Action::Cancel);
        };
        *entry = input;
        Task::done(Action::Next(reviews.id).into())
    }
}

#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
mod naming_tests;
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
mod tests;
