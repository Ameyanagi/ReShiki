//! Place a reaction result on the drawing and keep its linked figure current.
use super::scheme::PathSource;
use super::{card::ReactionAnswer, irc};
use crate::app::shortcuts::undo_key;
use crate::app::{App, Message};
use iced::{
    Element, Length,
    widget::{column, row, text},
};
use reshiki::document::{Document, Point};
use reshiki::graphics::{
    EnergyProfile, EnergyProfileGeometry, EnergyProfileModels, EnergyProfileSample, EnergyUnit,
    Graphic, GraphicStyle,
};
use reshiki::qcdata::{CalcResult, KCAL_PER_HARTREE};
#[cfg(any(test, not(target_arch = "wasm32")))]
pub(in crate::app) use reshiki::reaction_profile::source_reaction_prefix;
pub(in crate::app) use reshiki::reaction_profile::source_reactions;
use reshiki::reaction_profile::{self, irc_trace, iter_irc_points};
pub(in crate::app) use reshiki::reaction_profile::{IrcSample, source_key, state};
use reshiki::reactions::{self, Reaction};
use reshiki::scene;
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Edit {
    Models(EnergyProfileModels),
    Unlink,
    SetZero(usize),
}

pub(in crate::app) fn edit_message(id: u64, edit: Edit) -> Message {
    Message::Xtb(super::super::Action::Ts(super::Action::EditEnergyProfile(
        id, edit,
    )))
}

pub(in crate::app) fn zero_controls(
    figure: &EnergyProfile,
    prefix: &str,
    action: impl Fn(usize) -> Message,
) -> Element<'static, Message> {
    let label = figure
        .reference
        .as_ref()
        .map_or("First reactants", |r| r.label.as_str());
    let mut controls = column![text(format!("Energy zero · {label}")).size(11)].spacing(4);
    for (index, state) in figure.states.iter().enumerate() {
        let selected = figure.reference.as_ref().and_then(|r| r.state) == Some(index);
        controls = controls.push(
            row![
                text(state.label.clone()).size(11).width(Length::Fill),
                crate::app::workspace::accessible_command(
                    format!("{prefix}-zero-{index}"),
                    format!("Set {} as energy zero", state.label),
                    "Set as zero",
                )
                .padding([2, 6])
                .on_press_maybe((!selected).then(|| action(index))),
            ]
            .spacing(4),
        );
    }
    controls.into()
}

#[cfg(test)]
pub(in crate::app) fn source_current(doc: &Document, profile: &EnergyProfile) -> bool {
    source_reactions(doc, profile).is_some()
}

#[derive(Default)]
pub(in crate::app::xtb) struct SourceCache {
    stamp: Option<(u64, u64)>,
    cycles: BTreeMap<u64, Option<Arc<Document>>>,
    figures: BTreeMap<u64, CachedSources>,
    smooth: Option<SmoothPlayback>,
}

// Live search results can change without editing the drawing. Keep only
// weak identities so a closed search can release its trajectory.
struct SmoothPlayback {
    graphic: u64,
    live: Vec<Weak<CalcResult>>,
    available: bool,
}

struct CachedSources {
    prefix: Arc<[Reaction]>,
    current: Option<bool>,
}

impl SourceCache {
    fn at(&mut self, stamp: (u64, u64)) {
        if self.stamp != Some(stamp) {
            *self = Self {
                stamp: Some(stamp),
                ..Self::default()
            };
        }
    }

    fn cycle(&mut self, doc: &Document, id: u64) -> Option<Arc<Document>> {
        self.cycles
            .entry(id)
            .or_insert_with(|| {
                reshiki::cycles::steps::calculation_reactions(doc, id)
                    .ok()
                    .map(|(drawing, _)| Arc::new(drawing))
            })
            .clone()
    }

    fn figure_cycle(&mut self, doc: &Document, profile: &EnergyProfile) -> Option<Arc<Document>> {
        if profile.cycle_steps.is_empty() {
            return None;
        }
        self.cycle(doc, profile.source?)
    }

    fn prefix(&mut self, doc: &Document, id: u64, profile: &EnergyProfile) -> Arc<[Reaction]> {
        if let Some(cached) = self.figures.get(&id) {
            return cached.prefix.clone();
        }
        let cycle = self.figure_cycle(doc, profile);
        let prefix: Arc<[Reaction]> =
            reaction_profile::source_reaction_prefix_from(doc, profile, cycle.as_deref()).into();
        self.figures.insert(
            id,
            CachedSources {
                prefix: prefix.clone(),
                current: None,
            },
        );
        prefix
    }

    fn current(
        &mut self,
        doc: &Document,
        id: u64,
        profile: &EnergyProfile,
    ) -> Option<Arc<[Reaction]>> {
        let prefix = self.prefix(doc, id, profile);
        if let Some(current) = self.figures.get(&id).and_then(|cached| cached.current) {
            return current.then_some(prefix);
        }
        let cycle = self.figure_cycle(doc, profile);
        let current = reaction_profile::matches_sources(doc, profile, cycle.as_deref(), &prefix);
        if let Some(cached) = self.figures.get_mut(&id) {
            cached.current = Some(current);
        }
        current.then_some(prefix)
    }
}

fn profile(doc: &Document, id: u64) -> Option<&EnergyProfile> {
    doc.graphics
        .iter()
        .find(|g| g.id == id)?
        .energy_profile
        .as_deref()
}

impl crate::app::DocumentTab {
    /// The same linked figures are listed in Settings and edited on request.
    pub(in crate::app) fn profiles_for_energy_unit(&self, unit: EnergyUnit) -> Vec<u64> {
        let mut cache = self.xtb.profile_sources.borrow_mut();
        cache.at((self.file_epoch, self.revision));
        self.doc
            .graphics
            .iter()
            .filter_map(|graphic| {
                let profile = graphic.energy_profile.as_deref()?;
                (profile.linked
                    && profile.unit != unit
                    && cache.current(&self.doc, graphic.id, profile).is_some())
                .then_some(graphic.id)
            })
            .collect()
    }
}

impl App {
    pub(in crate::app::xtb) fn note_profile_zero_reset(&mut self) {
        if !self.status.is_empty() {
            self.status.push_str(" · ");
        }
        self.status
            .push_str("The plotted states changed. The profile uses its default zero.");
    }

    pub(super) fn xtb_cycle_drawing(&self, id: u64) -> Option<Arc<Document>> {
        let mut cache = self.tab.xtb.profile_sources.borrow_mut();
        cache.at((self.tab.file_epoch, self.tab.revision));
        cache.cycle(&self.tab.doc, id)
    }

    pub(in crate::app) fn xtb_placed_profile_reactions(
        &self,
        id: u64,
        figure: &EnergyProfile,
    ) -> Option<Arc<[Reaction]>> {
        let mut cache = self.tab.xtb.profile_sources.borrow_mut();
        cache.at((self.tab.file_epoch, self.tab.revision));
        cache.current(&self.tab.doc, id, figure)
    }

    pub(in crate::app) fn xtb_placed_profile_prefix(
        &self,
        id: u64,
        figure: &EnergyProfile,
    ) -> Arc<[Reaction]> {
        let mut cache = self.tab.xtb.profile_sources.borrow_mut();
        cache.at((self.tab.file_epoch, self.tab.revision));
        cache.prefix(&self.tab.doc, id, figure)
    }

    pub(super) fn xtb_profile_reactions(&self, figure: &EnergyProfile) -> Option<Arc<[Reaction]>> {
        if let Some(graphic) = self.tab.doc.graphics.iter().find(|graphic| {
            graphic
                .energy_profile
                .as_deref()
                .is_some_and(|profile| std::ptr::eq(profile, figure))
        }) {
            self.xtb_placed_profile_reactions(graphic.id, figure)
        } else {
            source_reactions(&self.tab.doc, figure).map(Arc::from)
        }
    }

    /// Whether placing a profile for `arrow` draws a transition-state barrier
    /// rather than separated-species endpoints alone.
    pub(in crate::app::xtb) fn xtb_arrow_places_path_profile(&self, arrow: u64) -> bool {
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        let answer = self.xtb_resolve_reaction_canonical(&self.tab.doc, arrow, None);
        let profile_answer = reaction_profile::Answer {
            search: answer.result.map(Arc::as_ref),
            stale: answer.stale,
            refined_kcal: answer
                .presentation
                .as_ref()
                .and_then(|view| view.refined_kcal),
            batch: answer.batch.as_ref(),
        };
        if reaction_profile::arrow_has_barrier(&self.tab.doc, arrow, &profile_answer) {
            return true;
        }
        answer.batch.is_none()
            && self
                .xtb_ts_arrow_result(&self.tab.doc, arrow)
                .found()
                .is_some_and(|result| {
                    self.xtb_single_path_for(result)
                        || self
                            .tab
                            .xtb
                            .ts_sessions
                            .get(result)
                            .is_some_and(|session| session.discovered_path.is_some())
                })
    }

    pub(super) fn xtb_place_energy_profile(&mut self, arrow: Option<u64>) {
        if self.tab.busy || self.tab.drawing_edit_active() {
            return;
        }
        let arrow = arrow.map(|id| self.xtb_canonical_arrow(&self.tab.doc, id));
        if self.xtb_scheme_result_selected()
            && self.xtb_scheme_profile_available()
            && arrow.is_none_or(|arrow| self.xtb_referenced_arrow_profile(arrow))
        {
            self.xtb_place_path_profile(PathSource::Scheme);
            return;
        }
        let selected_path = self
            .selected_energy_profile()
            .filter(|g| {
                arrow.is_none()
                    && g.energy_profile
                        .as_deref()
                        .is_some_and(|p| p.steps.len() > 1)
            })
            .map(|g| g.id);
        let arrow = arrow
            .or_else(|| {
                self.selected_reaction_arrow()
                    .map(|arrow| self.xtb_canonical_arrow(&self.tab.doc, arrow.id))
            })
            .or_else(|| match self.tab.selected.as_slice() {
                [id] => profile(&self.tab.doc, *id)
                    .filter(|p| p.linked)?
                    .source
                    .map(|id| self.xtb_canonical_arrow(&self.tab.doc, id)),
                [] => self
                    .xtb_shown()?
                    .arrow
                    .map(|id| self.xtb_canonical_arrow(&self.tab.doc, id)),
                _ => None,
            })
            .or_else(|| self.xtb_review_target());
        if let Some(arrow) = arrow
            && let Some(result) = self
                .xtb_ts_arrow_result(&self.tab.doc, arrow)
                .found()
                .cloned()
        {
            self.xtb_restore_single_path(&result);
            if self.xtb_single_path_for(&result) {
                if let Some(id) = selected_path {
                    self.xtb_select_single_path_profile(id);
                    return;
                }
                // The arrow card can show newer endpoint energies after a failed rerun.
                if self
                    .xtb_resolve_reaction_canonical(&self.tab.doc, arrow, None)
                    .batch
                    .is_none()
                {
                    self.xtb_place_path_profile(PathSource::Single);
                    return;
                }
            }
        }
        if let Some(id) = selected_path {
            self.select_energy_profile(id);
            return;
        }
        let doc = &self.tab.doc;
        let Some(reaction) = arrow.and_then(|id| reactions::preview(doc, id).ok()) else {
            self.status = "Select a reaction arrow with a calculated energy".into();
            self.error = false;
            return;
        };
        let key = source_key(doc, &reaction);
        if let Some(id) = doc.graphics.iter().find_map(|g| {
            let profile = g.energy_profile.as_deref()?;
            (profile.linked
                && profile.steps.len() == 1
                && profile.source == arrow
                && profile.source_key == key)
                .then_some(g.id)
        }) {
            self.select_energy_profile(id);
            return;
        }
        let answer = self.xtb_resolve_reaction_canonical(doc, reaction.arrow, None);
        let fresh = self.xtb_resolved_profile(doc, &reaction, answer);
        let Some(fresh) = fresh else {
            self.status = "Calculate a reaction energy first".into();
            self.error = false;
            return;
        };
        let (w, h) = fresh.natural_size(&doc.drawing_style);
        let size = Point::new(w, h);
        let Some(origin) = profile_origin(doc, &reaction, size) else {
            return;
        };
        let id = doc.next_id();
        let style = GraphicStyle {
            width_pt: doc.drawing_style.line_width_pt,
            ..Default::default()
        };
        let before = self.tab.doc.clone();
        self.tab
            .doc
            .graphics
            .push(Graphic::energy_profile(id, origin, size, fresh, style));
        self.error = false;
        self.changed(before);
        if !self.error {
            self.xtb_finish_energy_profile_placement(id);
        }
    }

    pub(in crate::app::xtb) fn xtb_finish_energy_profile_placement(&mut self, id: u64) {
        self.xtb_end_preview();
        self.select_placed_figure(vec![id]);
        self.status = format!("Placed the energy profile · {} removes it", undo_key());
    }

    pub(in crate::app::xtb) fn select_energy_profile(&mut self, id: u64) {
        self.xtb_end_preview();
        self.set_selection(vec![id]);
        if let Some((lo, hi)) = scene::selection_bounds(&self.tab.doc, &[id]) {
            self.pan_to_show(lo, hi);
        }
    }

    pub(super) fn xtb_edit_energy_profile(&mut self, id: u64, edit: Edit) {
        if profile(&self.tab.doc, id).is_none() {
            return;
        }
        let before = self.tab.doc.clone();
        let doc = &mut self.tab.doc;
        let Some(graphic) = doc.graphics.iter_mut().find(|g| g.id == id) else {
            return;
        };
        let Some(profile) = graphic.energy_profile.as_deref_mut() else {
            return;
        };
        match edit {
            Edit::Models(models) => {
                let (w, h) = profile.natural_size(&doc.drawing_style);
                profile.models = models;
                let (new_w, new_h) = profile.natural_size(&doc.drawing_style);
                graphic.axis_x = Point::new(
                    graphic.axis_x.x * (new_w / w),
                    graphic.axis_x.y * (new_w / w),
                );
                graphic.axis_y = Point::new(
                    graphic.axis_y.x * (new_h / h),
                    graphic.axis_y.y * (new_h / h),
                );
            }
            Edit::Unlink => profile.unlink(),
            Edit::SetZero(index) => {
                if !profile.set_zero(index) {
                    return;
                }
            }
        }
        self.error = false;
        self.changed(before);
    }

    pub(in crate::app) fn update_energy_profile_units(&mut self, unit: EnergyUnit) {
        self.each_tab(|app| {
            let ids = app.tab.profiles_for_energy_unit(unit);
            if ids.is_empty() {
                return;
            }
            let before = app.tab.doc.clone();
            for g in &mut app.tab.doc.graphics {
                if ids.contains(&g.id)
                    && let Some(profile) = &mut g.energy_profile
                {
                    profile.unit = unit;
                }
            }
            app.changed(before);
        });
    }

    fn xtb_resolved_profile(
        &self,
        doc: &Document,
        reaction: &Reaction,
        answer: ReactionAnswer<'_>,
    ) -> Option<EnergyProfile> {
        reaction_profile::arrow_profile(
            doc,
            reaction,
            reaction_profile::Answer {
                search: answer.result.map(Arc::as_ref),
                stale: answer.stale,
                refined_kcal: answer
                    .presentation
                    .as_ref()
                    .and_then(|view| view.refined_kcal),
                batch: answer.batch.as_ref(),
            },
            self.xtb_species_batches(doc, reaction.arrow),
            || self.xtb_reaction_label(reaction.arrow).endpoint_names(),
            self.appearance.energy_unit,
        )
    }

    pub(in crate::app::xtb) fn xtb_refresh_reaction_profile(
        &self,
        doc: &mut Document,
        arrow: u64,
        finishing_serial: Option<u64>,
    ) -> bool {
        let arrow = self.xtb_canonical_arrow(doc, arrow);
        let Some(reaction) = reaction_profile::linked_reaction(doc, arrow) else {
            return false;
        };
        let answer = self.xtb_resolve_reaction_canonical(doc, arrow, finishing_serial);
        let new_answer = reaction_profile::is_new_arrow_answer(
            doc,
            answer.result,
            finishing_serial.is_some(),
            answer.batch.as_ref(),
        );
        if new_answer && let Some(fresh) = self.xtb_resolved_profile(doc, &reaction, answer) {
            return reaction_profile::refresh_arrow(doc, fresh);
        }
        false
    }

    /// After a species batch on `arrow`: its energies saved with the searches
    /// it answers and the placed profile refreshed, joining the last
    /// species' Undo step when `continuing`.
    pub(super) fn xtb_follow_energy_batch_profile(
        &mut self,
        arrow: u64,
        unverified_searches: &[Weak<CalcResult>],
        continuing: bool,
    ) {
        let doc = &self.tab.doc;
        let answer = self.xtb_resolve_reaction(doc, arrow, None);
        let Some(batch) = &answer.batch else {
            return;
        };
        let mut next = doc.clone();
        let mut save_error = batch
            .record_for_searches(&mut next.science, unverified_searches)
            .err();
        // A current 2→2 search whose reference these species now are saves
        // them, so a reopened drawing gives the card the same barrier as the
        // profile.
        for (search, batch) in reshiki::reaction_energy::separated_updates(
            doc,
            arrow,
            |result| self.xtb_ts_result_stale_in(doc, result),
            |result| self.xtb_separated_batch(doc, arrow, result),
        ) {
            if let Err(reason) = batch.record_separated(&mut next.science, search) {
                save_error.get_or_insert(reason);
            }
        }
        // Through the resolver, so a placed 2→2 profile keeps its saddle
        // when these species are not its reference.
        let reset = reaction_profile::linked_reaction(doc, arrow).is_some_and(|reaction| {
            self.xtb_resolved_profile(doc, &reaction, answer)
                .is_some_and(|fresh| reaction_profile::refresh_arrow(&mut next, fresh))
        });
        if next != *doc {
            let status = self.status.clone();
            self.xtb_follow_results(&next);
            let before = std::mem::replace(&mut self.tab.doc, next);
            self.changed_continuing(before, continuing);
            if !self.error {
                self.status = status;
                if reset {
                    self.note_profile_zero_reset();
                }
            }
        }
        if let Some(reason) = save_error {
            self.status = format!("Could not save the reaction energy with the drawing. {reason}");
            self.error = true;
        }
    }
}

#[derive(Clone)]
pub(in crate::app) struct ProfileIrc {
    result: Arc<CalcResult>,
    pub samples: Vec<IrcSample>,
}

impl ProfileIrc {
    pub(in crate::app) fn geometry(&self, index: usize) -> Option<EnergyProfileGeometry> {
        let frame = irc::saved(&self.result)?.frame(index)?;
        let bonds = super::thumbnails::bonds(&frame)?;
        Some(EnergyProfileGeometry {
            frame,
            bonds,
            forming: vec![],
            breaking: vec![],
        })
    }
}

impl App {
    pub(in crate::app) fn energy_profile_has_path(&self, id: u64, profile: &EnergyProfile) -> bool {
        if profile.steps.iter().all(|step| step.irc.is_empty()) {
            return false;
        }
        let live = self.xtb_scheme_profile_results(profile);
        let cache = &self.tab.xtb.profile_sources;
        {
            let mut cache = cache.borrow_mut();
            cache.at((self.tab.file_epoch, self.tab.revision));
            if let Some(previous) = &cache.smooth
                && previous.graphic == id
                && previous.live.len() == live.len()
                && previous
                    .live
                    .iter()
                    .zip(&live)
                    .all(|(old, current)| super::super::is(old, current))
            {
                return previous.available;
            }
        }
        // Resolving a source may itself use the profile cache.
        let available = self
            .profile_paths(profile, &live)
            .any(|path| path.is_some());
        cache.borrow_mut().smooth = Some(SmoothPlayback {
            graphic: id,
            live: live.iter().map(Arc::downgrade).collect(),
            available,
        });
        available
    }

    pub(in crate::app) fn energy_profile_paths(
        &self,
        profile: &EnergyProfile,
    ) -> Vec<Option<ProfileIrc>> {
        self.profile_paths(profile, &self.xtb_scheme_profile_results(profile))
            .collect()
    }

    fn profile_paths<'a>(
        &'a self,
        profile: &'a EnergyProfile,
        transient: &'a [Arc<CalcResult>],
    ) -> impl Iterator<Item = Option<ProfileIrc>> + 'a {
        let doc = &self.tab.doc;
        // A scheme can have several saddles and additional spectator models.
        // Match its full geometry and trace below, step by step.
        let resolved = profile
            .source
            .filter(|_| profile.steps.len() == 1 && self.xtb_profile_reactions(profile).is_some())
            .and_then(|arrow| self.xtb_ts_card_display_result(arrow).found());
        profile.steps.iter().map(move |step| {
            if step.irc.is_empty() {
                return None;
            }
            let from = profile.states.get(step.from)?.energy_kcal;
            let to = profile.states.get(step.to)?.energy_kcal;
            let ts = profile.states.get(step.transition?)?;
            let bind = |result: &Arc<CalcResult>| {
                let path = irc::saved(result).filter(|p| p.has_frames())?;
                // A scheme barrier can use an isolated-species reference
                // rather than the search's endpoint complex. The plotted
                // saddle energy uniquely defines the common reference.
                let reference = result.energy_hartree? - ts.energy_kcal / KCAL_PER_HARTREE;
                let mut samples = irc_trace(path, reference, ts.energy_kcal)?;
                let endpoints = [
                    EnergyProfileSample {
                        x: 0.,
                        energy_kcal: from,
                    },
                    EnergyProfileSample {
                        x: 1.,
                        energy_kcal: to,
                    },
                ];
                let expected = iter_irc_points(&samples, endpoints);
                // Full saves round positions before reconstructing arc lengths.
                let agrees = step.irc.iter().zip(expected).all(|(a, b)| {
                    (a.x - b.x).abs() < 1e-4 && (a.energy_kcal - b.energy_kcal).abs() < 1e-6
                });
                if step.irc.len() != samples.len() + 2 || !agrees {
                    return None;
                }
                for (sample, &point) in samples.iter_mut().zip(step.irc.iter().skip(1)) {
                    sample.point = point;
                }
                Some(ProfileIrc {
                    result: Arc::clone(result),
                    samples,
                })
            };
            resolved.and_then(bind).or_else(|| {
                // A multistep figure can refer to more than one saved calculation.
                // Require its saddle geometry as well as its trace to match.
                let saddle = ts.geometry.as_ref()?.frame.hash();
                transient
                    .iter()
                    .rev()
                    .chain(
                        doc.science
                            .results
                            .iter()
                            .rev()
                            .map(|stored| &stored.result),
                    )
                    .find_map(|result| (result.frame == saddle).then(|| bind(result)).flatten())
            })
        })
    }
}

fn profile_origin(doc: &Document, reaction: &Reaction, size: Point) -> Option<Point> {
    crate::app::selection_edits::figure_below(doc, &reaction.ids(), size)
}
