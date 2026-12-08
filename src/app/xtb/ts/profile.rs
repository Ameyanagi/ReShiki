//! Place a reaction result on the drawing and keep its linked figure current.
use super::scheme::PathSource;
use super::{card::ReactionAnswer, energy::EndpointResult, irc, optimized_reactant_energy, view};
use crate::app::shortcuts::undo_key;
use crate::app::{App, Message};
use iced::{
    Element, Length,
    widget::{column, row, text},
};
use reshiki::document::{Document, Point};
use reshiki::graphics::{
    EnergyProfile, EnergyProfileGeometry, EnergyProfileModels, EnergyProfileSample,
    EnergyProfileState, EnergyProfileStateKind as Kind, EnergyProfileStep, EnergyUnit, Graphic,
    GraphicStyle,
};
use reshiki::qcdata::{CalcResult, IrcEndpoint, IrcPath, KCAL_PER_HARTREE};
use reshiki::reactions::review::scheme::arrow_has_resting_state;
use reshiki::reactions::{self, Reaction, Role};
use reshiki::scene;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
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

/// Hash the role chemistry and correspondence in drawing order. Atom
/// positions and first-seen stereo group labels survive paste renumbering.
pub(in crate::app) fn source_key(doc: &Document, reaction: &Reaction) -> String {
    reaction_key(doc, reaction, false)
}

fn reaction_key(doc: &Document, reaction: &Reaction, legacy_resting: bool) -> String {
    let mut mapped = [HashMap::<u32, Vec<usize>>::new(), HashMap::new()];
    let mut stereo_groups = HashMap::new();
    let roles = Role::ALL.map(|role| {
        let mut participants: Vec<_> = reaction
            .participants(role)
            .iter()
            .map(|participant| {
                let atoms: Vec<_> = doc
                    .atoms
                    .iter()
                    .enumerate()
                    .filter(|(_, atom)| participant.atoms.contains(&atom.id))
                    .collect();
                (atoms, participant.coefficient)
            })
            .collect();
        participants.sort_by_key(|(atoms, _)| atoms.first().map(|(i, _)| *i));
        let side = match role {
            Role::Reactant => Some(&mut mapped[0]),
            Role::Product => Some(&mut mapped[1]),
            Role::Agent => None,
        };
        if let Some(side) = side {
            for (i, (_, atom)) in participants.iter().flat_map(|(atoms, _)| atoms).enumerate() {
                if atom.map_num != 0 {
                    side.entry(atom.map_num).or_default().push(i);
                }
            }
        }
        participants
            .into_iter()
            .map(|(atoms, coefficient)| {
                let ids: Vec<_> = atoms.iter().map(|(_, atom)| atom.id).collect();
                let baseline =
                    reshiki::science::baseline_with_stereo_groups(doc, &ids, |mut group| {
                        let next = stereo_groups.len() as u32 + 1;
                        group.number = *stereo_groups.entry(group).or_insert(next);
                        group
                    });
                (coefficient, baseline)
            })
            .collect::<Vec<_>>()
    });
    let [reactants, mut products] = mapped;
    let mut pairs: Vec<_> = reactants
        .into_iter()
        .filter_map(|(map, atoms)| Some((atoms, products.remove(&map)?)))
        .collect();
    pairs.sort_unstable();
    let hydrogen = super::review::balanced_hydrogen(doc, reaction);
    let chemistry = if let Some(hydrogen) = hydrogen {
        serde_json::to_vec(&(roles, pairs, hydrogen))
    } else {
        serde_json::to_vec(&(roles, pairs))
    };
    let mut hash = Sha256::new();
    hash.update(chemistry.unwrap_or_default());
    if legacy_resting {
        let baselines: Vec<_> = reactions::resting_states(doc)
            .iter()
            .map(|atoms| reshiki::science::baseline(doc, atoms))
            .collect();
        if !baselines.is_empty() {
            hash.update(serde_json::to_vec(&baselines).unwrap_or_default());
        }
    }
    format!("{:x}", hash.finalize())
}

#[cfg(test)]
pub(in crate::app) fn source_current(doc: &Document, profile: &EnergyProfile) -> bool {
    source_reactions(doc, profile).is_some()
}

/// Resolve every authored step before treating a linked figure as current.
/// Version 43 figures may carry only a chemistry key for a later step.
pub(in crate::app) fn source_reactions(
    doc: &Document,
    profile: &EnergyProfile,
) -> Option<Vec<Reaction>> {
    let cycle = linked_cycle(doc, profile);
    resolved_sources(doc, profile, cycle.as_ref())
}

fn linked_cycle(doc: &Document, profile: &EnergyProfile) -> Option<Document> {
    if profile.cycle_steps.is_empty() {
        return None;
    }
    reshiki::cycles::steps::calculation_reactions(doc, profile.source?)
        .ok()
        .map(|(drawing, _)| drawing)
}

#[derive(Default)]
pub(in crate::app::xtb) struct SourceCache {
    stamp: Option<(u64, u64)>,
    cycles: BTreeMap<u64, Option<Arc<Document>>>,
    figures: BTreeMap<u64, CachedSources>,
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
            source_reaction_prefix_from(doc, profile, cycle.as_deref()).into();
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
        let current = matches_sources(doc, profile, cycle.as_deref(), &prefix);
        if let Some(cached) = self.figures.get_mut(&id) {
            cached.current = Some(current);
        }
        current.then_some(prefix)
    }
}

fn resolved_sources(
    doc: &Document,
    profile: &EnergyProfile,
    cycle: Option<&Document>,
) -> Option<Vec<Reaction>> {
    let reactions = source_reaction_prefix_from(doc, profile, cycle);
    matches_sources(doc, profile, cycle, &reactions).then_some(reactions)
}

fn matches_sources(
    doc: &Document,
    profile: &EnergyProfile,
    cycle: Option<&Document>,
    reactions: &[Reaction],
) -> bool {
    if reactions.is_empty() || reactions.len() != profile.steps.len() {
        return false;
    }
    let drawing = cycle.unwrap_or(doc);
    let cycle_id = cycle.and(profile.source);
    super::scheme::plan::Plan::resting_fingerprint(drawing, reactions, cycle_id)
        == profile.resting_source_key
}

/// A stale later step may still leave earlier, independently verified scheme
/// highlights available. Refreshes require the complete sequence above.
#[cfg(any(test, not(target_arch = "wasm32")))]
pub(in crate::app) fn source_reaction_prefix(
    doc: &Document,
    profile: &EnergyProfile,
) -> Vec<Reaction> {
    let cycle = linked_cycle(doc, profile);
    source_reaction_prefix_from(doc, profile, cycle.as_ref())
}

fn source_reaction_prefix_from(
    doc: &Document,
    profile: &EnergyProfile,
    cycle: Option<&Document>,
) -> Vec<Reaction> {
    if profile.steps.is_empty() {
        return vec![];
    }
    let matches = |drawing: &Document, reaction: &Reaction, key: &str| {
        source_key(drawing, reaction) == key
            || (profile.resting_source_key.is_none()
                && reaction_key(drawing, reaction, true) == key)
    };
    if !profile.cycle_steps.is_empty() {
        let Some(drawing) = cycle else {
            return vec![];
        };
        if profile.cycle_steps.last().copied() != drawing.reactions.len().checked_sub(1) {
            return vec![];
        }
        return profile
            .steps
            .iter()
            .zip(&profile.cycle_steps)
            .enumerate()
            .map_while(|(index, (step, &source_step))| {
                let reaction = drawing.reactions.get(source_step)?;
                let key = if index == 0 {
                    &profile.source_key
                } else {
                    step.source_key.as_ref()?
                };
                matches(drawing, reaction, key).then(|| reaction.clone())
            })
            .collect();
    }
    // Before format 44, inferred roles used reactions::preview even for a
    // scheme. Its end-side inference can include a molecule above the shaft
    // as a reactant/product where the newer scheme preview calls it an agent.
    // Resolve against the roles that produced the saved key so playback also
    // highlights the saved participants until a rerun replaces the figure.
    let legacy = profile.steps.iter().all(|step| step.source.is_none());
    let preview = |id, key: &str| {
        let same = |reaction: &Reaction| matches(doc, reaction, key);
        if profile.steps.len() > 1
            || profile.reference.is_some()
            || profile.resting_source_key.is_some()
            || arrow_has_resting_state(doc, id)
        {
            let current = super::scheme::plan::preview(doc, id).ok().filter(same);
            if current.is_some() || !legacy {
                return current;
            }
        }
        reactions::preview(doc, id).ok().filter(same)
    };
    let Some(first) = profile
        .source
        .and_then(|id| preview(id, &profile.source_key))
    else {
        return vec![];
    };
    let first_arrow = first.arrow;
    let mut reactions = vec![first];
    let mut visited = BTreeSet::from([first_arrow]);
    for step in profile.steps.iter().skip(1) {
        let Some(key) = step.source_key.as_deref() else {
            break;
        };
        if let Some(id) = step.source {
            let Some(reaction) = preview(id, key) else {
                break;
            };
            if !visited.insert(id) && reactions.last().is_some_and(|last| last.arrow != id) {
                break;
            }
            reactions.push(reaction);
            continue;
        }
        // Older figures have no arrow ID. Resolve only an unambiguous match.
        let candidates: Vec<_> = doc
            .arrows
            .iter()
            .filter(|arrow| !visited.contains(&arrow.id))
            .filter_map(|arrow| preview(arrow.id, key))
            .collect();
        let side = |reaction: &Reaction, role| {
            reaction
                .participants(role)
                .iter()
                .flat_map(|part| part.atoms.iter().copied())
                .collect::<BTreeSet<_>>()
        };
        let Some(current) = reactions.last() else {
            break;
        };
        let products = side(current, Role::Product);
        let connected: Vec<_> = candidates
            .iter()
            .filter(|candidate| !side(candidate, Role::Reactant).is_disjoint(&products))
            .collect();
        let next = match (connected.as_slice(), candidates.as_slice()) {
            ([reaction], _) => (*reaction).clone(),
            ([], [reaction]) => reaction.clone(),
            _ => break,
        };
        visited.insert(next.arrow);
        reactions.push(next);
    }
    reactions
}

fn profile(doc: &Document, id: u64) -> Option<&EnergyProfile> {
    doc.graphics
        .iter()
        .find(|g| g.id == id)?
        .energy_profile
        .as_deref()
}

/// Keep the authored frame and appearance on the same graphic during a rerun.
fn refresh(doc: &mut Document, fresh: EnergyProfile) -> bool {
    let mut reset = false;
    for placed in doc
        .graphics
        .iter_mut()
        .filter_map(|g| g.energy_profile.as_deref_mut())
    {
        if placed.linked
            && placed.steps.len() == 1
            && placed.source == fresh.source
            && placed.source_key == fresh.source_key
        {
            reset |= placed.relink(fresh.clone());
        }
    }
    reset
}

fn linked_reaction(doc: &Document, arrow: u64) -> Option<Reaction> {
    let linked = doc
        .graphics
        .iter()
        .filter_map(|g| g.energy_profile.as_deref())
        .any(|profile| profile.linked && profile.steps.len() == 1 && profile.source == Some(arrow));
    linked
        .then(|| reactions::preview(doc, arrow).ok())
        .flatten()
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

    pub(super) fn xtb_place_energy_profile(&mut self, arrow: Option<u64>) {
        if self.tab.busy || self.tab.drawing_edit_active() {
            return;
        }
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
            .or_else(|| self.selected_reaction_arrow().map(|arrow| arrow.id))
            .or_else(|| match self.tab.selected.as_slice() {
                [id] => profile(&self.tab.doc, *id).filter(|p| p.linked)?.source,
                [] => self.xtb_shown()?.arrow,
                _ => None,
            })
            .or_else(|| self.xtb_review_target());
        if let Some(arrow) = arrow
            && let Some(result) = self.xtb_ts_card_result(arrow).found().cloned()
        {
            self.xtb_restore_single_path(&result);
            if self.xtb_single_path_for(&result) {
                if let Some(id) = selected_path {
                    self.xtb_select_single_path_profile(id);
                    return;
                }
                // The arrow card can show newer endpoint energies after a failed rerun.
                if self
                    .xtb_resolve_reaction(&self.tab.doc, arrow, None)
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
        let answer = self.xtb_resolve_reaction(doc, reaction.arrow, None);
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
            let doc = &app.tab.doc;
            let ids: Vec<_> = doc
                .graphics
                .iter()
                .filter_map(|g| {
                    let p = g.energy_profile.as_deref()?;
                    (p.linked
                        && p.unit != unit
                        && app.xtb_placed_profile_reactions(g.id, p).is_some())
                    .then_some(g.id)
                })
                .collect();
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

    fn xtb_saved_energy_profile(
        &self,
        doc: &Document,
        reaction: &Reaction,
        result: &CalcResult,
        presentation: view::Presentation,
        energy: f64,
    ) -> Option<EnergyProfile> {
        let [reactant, product] = self.xtb_reaction_label(reaction.arrow).endpoint_names();
        let mut states = vec![state(Kind::Reactant, reactant, 0.)];
        let mut samples = vec![];
        let mut method = presentation.method;
        let barrier = presentation.refined_kcal.filter(|e| e.is_finite());
        // A 2→2 search's saved separated reactants are its zero, as on the
        // card: the path's energies move by the gap to the complex, and the
        // path itself, traced from the complex, is left out.
        let separated = barrier.zip(
            self.xtb_separated_barrier(doc, reaction.arrow, result)
                .map(|(separated, _)| separated),
        );
        let shift = separated.map_or(0., |(complex, separated)| separated - complex);
        if let Some(barrier) = barrier {
            states.push(state(Kind::TransitionState, "TS‡".into(), barrier + shift));
            if separated.is_none()
                && let Some(reference) = optimized_reactant_energy(result)
                && let Some(path) = irc::saved(result)
            {
                samples = irc_samples(path, reference, barrier, energy);
            }
        }
        if separated.is_some() {
            method.push_str(" · from the separated species");
        }
        states.push(state(Kind::Product, product, energy + shift));
        let mut profile = self.make_energy_profile(doc, reaction, method, states, samples);
        profile.encounter_barrier_kcal = separated.map(|(complex, _)| complex);
        if let Some((models, rotation)) = super::thumbnails::profile_geometry(doc, result) {
            profile.rotation = rotation;
            let [r, ts, p] = models;
            let [reactant, middle @ .., product] = profile.states.as_mut_slice() else {
                return None;
            };
            reactant.geometry = Some(r);
            if let [transition] = middle {
                transition.geometry = Some(ts);
            }
            product.geometry = Some(p);
        }
        Some(profile)
    }

    /// `saddle`: a 2→2 search with its barriers from the separated species
    /// and from the encounter complex (kcal/mol); the first is plotted, at
    /// the saddle's geometry.
    fn xtb_endpoint_energy_profile(
        &self,
        doc: &Document,
        reaction: &Reaction,
        EndpointResult { totals, frames }: EndpointResult,
        saddle: Option<(&CalcResult, f64, f64)>,
    ) -> EnergyProfile {
        let [reactant, product] = self.xtb_reaction_label(reaction.arrow).endpoint_names();
        let mut states = vec![
            state(Kind::Reactant, reactant, 0.),
            state(Kind::Product, product, totals.energy),
        ];
        for (state, frames) in states.iter_mut().zip(frames) {
            let frames: Vec<_> = frames.iter().map(Arc::as_ref).collect();
            state.geometry = super::thumbnails::profile_side(&frames);
        }
        let mut method = totals.level.label();
        if let Some((result, separated, _)) = saddle {
            let mut ts = state(Kind::TransitionState, "TS‡".into(), separated);
            ts.geometry =
                super::thumbnails::profile_geometry(doc, result).map(|([_, ts, _], _)| ts);
            states.insert(1, ts);
            method.push_str(" · from the separated species");
        }
        let mut profile = self.make_energy_profile(doc, reaction, method, states, vec![]);
        profile.encounter_barrier_kcal = saddle.map(|(_, _, complex)| complex);
        profile
    }

    fn make_energy_profile(
        &self,
        doc: &Document,
        reaction: &Reaction,
        method: String,
        states: Vec<EnergyProfileState>,
        irc: Vec<EnergyProfileSample>,
    ) -> EnergyProfile {
        let to = states.len() - 1;
        let step = EnergyProfileStep {
            unresolved: false,
            from: 0,
            to,
            transition: (to == 2).then_some(1),
            source: None,
            source_key: None,
            irc,
        };
        let mut profile = EnergyProfile::new(
            reaction.arrow,
            source_key(doc, reaction),
            method,
            states,
            vec![step],
        );
        profile.unit = self.appearance.energy_unit;
        profile
    }

    fn xtb_resolved_profile(
        &self,
        doc: &Document,
        reaction: &Reaction,
        answer: ReactionAnswer<'_>,
    ) -> Option<EnergyProfile> {
        let saddle = answer
            .result
            .filter(|_| !answer.stale)
            .zip(
                answer
                    .presentation
                    .as_ref()
                    .and_then(|view| view.refined_kcal),
            )
            .filter(|_| super::review::two_to_two(doc, reaction.arrow));
        // A 2→2 saddle is measured from its separated species, and its
        // product comes from those same species: the newest batch that is
        // that reference, else those saved with it, else the saddle's own
        // energies, so the saddle and the product share one zero.
        let batch = match saddle {
            Some((result, _)) => self.xtb_separated_reference(doc, reaction.arrow, result),
            None => answer.batch,
        };
        if let Some(batch) = batch {
            let saddle = saddle.and_then(|(result, complex)| {
                Some((
                    result.as_ref(),
                    self.xtb_separated_barrier(doc, reaction.arrow, result)?.0,
                    complex,
                ))
            });
            return Some(self.xtb_endpoint_energy_profile(doc, reaction, batch, saddle));
        }
        let result = answer.result.filter(|_| !answer.stale)?;
        self.xtb_saved_energy_profile(
            doc,
            reaction,
            result,
            answer.presentation?,
            answer.endpoint_energy?,
        )
    }

    pub(in crate::app::xtb) fn xtb_refresh_reaction_profile(
        &self,
        doc: &mut Document,
        arrow: u64,
        finishing_serial: Option<u64>,
    ) -> bool {
        let Some(reaction) = linked_reaction(doc, arrow) else {
            return false;
        };
        let answer = self.xtb_resolve_reaction(doc, arrow, finishing_serial);
        // An unsuccessful search or refinement can leave the card on an older result.
        let new_answer = if finishing_serial.is_some() {
            answer.batch.is_some()
        } else {
            answer
                .result
                .zip(doc.science.results.last())
                .is_some_and(|(shown, stored)| Arc::ptr_eq(shown, &stored.result))
        };
        if new_answer && let Some(fresh) = self.xtb_resolved_profile(doc, &reaction, answer) {
            return refresh(doc, fresh);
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
        let mut save_error = unverified_searches
            .iter()
            .find_map(|search| {
                doc.science
                    .results
                    .iter()
                    .find(|stored| super::super::is(search, &stored.result))
            })
            .and_then(|stored| {
                next.science
                    .record_independent_endpoints(
                        &stored.result,
                        batch.totals.energy,
                        batch.totals.gibbs,
                        batch.frames.clone(),
                    )
                    .err()
            });
        // A current 2→2 search whose reference these species now are saves
        // them, so a reopened drawing gives the card the same barrier as the
        // profile.
        for (search, batch) in doc
            .science
            .results
            .iter()
            .filter(|stored| {
                super::saved_search(&stored.result).and_then(|search| search.arrow) == Some(arrow)
                    && super::review::two_to_two(doc, arrow)
                    && !self.xtb_ts_result_stale_in(doc, &stored.result)
            })
            .filter_map(|stored| {
                let saved = super::saved_search(&stored.result)?;
                let batch = self.xtb_separated_batch(doc, arrow, &stored.result)?;
                // Every species feeds the saved ΔE, a product alone too.
                let energies = saved
                    .independent_endpoints
                    .as_ref()
                    .map(|saved| (saved.energy_kcal, saved.gibbs_kcal));
                let fresh = (
                    batch.totals.energy,
                    batch.totals.gibbs.filter(|_| saved.free_energy),
                );
                (saved.separated_reactants_hartree != batch.totals.reactants
                    || energies != Some(fresh))
                .then_some((&stored.result, batch))
            })
        {
            if let Err(reason) = super::energy::save_separated(&mut next.science, search, batch) {
                save_error.get_or_insert(reason);
            }
        }
        // Through the resolver, so a placed 2→2 profile keeps its saddle
        // when these species are not its reference.
        let reset = linked_reaction(doc, arrow).is_some_and(|reaction| {
            self.xtb_resolved_profile(doc, &reaction, answer)
                .is_some_and(|fresh| refresh(&mut next, fresh))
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

pub(in crate::app::xtb) fn state(
    kind: Kind,
    label: String,
    energy_kcal: f64,
) -> EnergyProfileState {
    let mut label = label.replace(char::is_control, " ");
    if label.len() > 256 {
        label.truncate(label.floor_char_boundary(253));
        label.push('…');
    }
    EnergyProfileState {
        kind,
        label,
        energy_kcal,
        geometry: None,
    }
}

#[derive(Clone)]
pub(in crate::app) struct ProfileIrc {
    result: Arc<CalcResult>,
    pub samples: Vec<IrcSample>,
}

#[derive(Clone, Copy)]
pub(in crate::app) struct IrcSample {
    pub point: EnergyProfileSample,
    pub coordinate: f64,
    pub frame: usize,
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
    pub(in crate::app) fn energy_profile_paths(
        &self,
        profile: &EnergyProfile,
    ) -> Vec<Option<ProfileIrc>> {
        let doc = &self.tab.doc;
        // A scheme can have several saddles and additional spectator models.
        // Match its full geometry and trace below, step by step.
        let resolved = profile
            .source
            .filter(|_| profile.steps.len() == 1 && self.xtb_profile_reactions(profile).is_some())
            .and_then(|arrow| self.xtb_resolve_reaction(doc, arrow, None).result);
        let transient = self.xtb_scheme_profile_results(profile);
        profile
            .steps
            .iter()
            .map(|step| {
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
            .collect()
    }
}

pub(in crate::app::xtb) fn irc_samples(
    path: &IrcPath,
    reference: f64,
    barrier: f64,
    product: f64,
) -> Vec<EnergyProfileSample> {
    irc_trace(path, reference, barrier).map_or_else(Vec::new, |trace| {
        iter_irc_points(
            &trace,
            [
                EnergyProfileSample {
                    x: 0.,
                    energy_kcal: 0.,
                },
                EnergyProfileSample {
                    x: 1.,
                    energy_kcal: product,
                },
            ],
        )
        .collect()
    })
}

fn iter_irc_points(
    trace: &[IrcSample],
    [from, to]: [EnergyProfileSample; 2],
) -> impl Iterator<Item = EnergyProfileSample> {
    std::iter::once(from)
        .chain(trace.iter().map(|p| p.point))
        .chain(std::iter::once(to))
}

fn irc_trace(path: &IrcPath, reference: f64, barrier: f64) -> Option<Vec<IrcSample>> {
    use IrcEndpoint::{Product, Reactant};
    let reversed = match path.reached {
        [Reactant, Product] => false,
        [Product, Reactant] => true,
        _ => return None,
    };
    let arc = &path.arc_lengths_sqrt_amu_bohr;
    let energies = &path.trajectory.energies_hartree;
    let &[lo, .., hi] = arc.as_slice() else {
        return None;
    };
    if arc.len() != energies.len()
        || !(1..arc.len() - 1).contains(&path.ts_index)
        || !(lo < 0. && hi > 0.)
    {
        return None;
    }
    let mut samples: Vec<_> = arc
        .iter()
        .zip(energies)
        .enumerate()
        .filter(|&(index, (&s, _))| index == path.ts_index || s != 0.)
        .map(|(index, (&s, &energy))| {
            // Leave room to connect the traced ends to the optimized states.
            let x = if index < path.ts_index {
                0.5 - 0.46 * s / lo
            } else {
                0.5 + 0.46 * s / hi
            };
            let energy_kcal = if index == path.ts_index {
                barrier
            } else {
                (energy - reference) * KCAL_PER_HARTREE
            };
            IrcSample {
                point: EnergyProfileSample {
                    x: if reversed { 1. - x } else { x },
                    energy_kcal,
                },
                coordinate: if reversed { -s } else { s },
                frame: index,
            }
        })
        .collect();
    if reversed {
        samples.reverse();
    }
    samples.dedup_by(|a, b| a.point.x == b.point.x);
    Some(samples)
}

fn profile_origin(doc: &Document, reaction: &Reaction, size: Point) -> Option<Point> {
    profile_origin_for_ids(doc, &reaction.ids(), size)
}

pub(in crate::app::xtb) fn profile_origin_for_ids(
    doc: &Document,
    ids: &[u64],
    size: Point,
) -> Option<Point> {
    let scheme = reshiki::molecule_names::include_annotations(doc, ids);
    let other: Vec<_> = doc.object_ids().filter(|id| !scheme.contains(id)).collect();
    let gap = doc.drawing_style.bond_length_world;
    let mut selections = vec![scheme];
    selections.extend(reshiki::editing::groups(doc, &other));
    let bounds = scene::selections_bounds(doc, &selections);
    let [Some((lo, hi)), rest @ ..] = bounds.as_slice() else {
        return None;
    };
    let x = lo.x + (hi.x - lo.x - size.x) * 0.5;
    let mut obstacles: Vec<_> = rest
        .iter()
        .flatten()
        .copied()
        .chain(reshiki::models3d::zero_order_obstacles(doc))
        .filter(|(lo, hi)| lo.x < x + size.x + gap && hi.x > x - gap)
        .collect();
    obstacles.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    let mut y = hi.y + gap;
    for (lo, hi) in obstacles {
        if lo.y < y + size.y + gap && hi.y + gap > y {
            y = hi.y + gap;
        }
    }
    Some(Point::new(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn figure(steps: usize, energy: f64) -> EnergyProfile {
        let mut states = vec![state(Kind::Reactant, "R".into(), 0.)];
        let mut path = Vec::new();
        for index in 0..steps {
            states.push(state(
                Kind::TransitionState,
                format!("TS{}‡", index + 1),
                20.,
            ));
            states.push(state(
                if index + 1 == steps {
                    Kind::Product
                } else {
                    Kind::Intermediate
                },
                "P".into(),
                energy,
            ));
            path.push(EnergyProfileStep {
                unresolved: false,
                from: index * 2,
                to: index * 2 + 2,
                transition: Some(index * 2 + 1),
                source: None,
                source_key: (index > 0).then(|| "b".repeat(64)),
                irc: vec![],
            });
        }
        EnergyProfile::new(7, "a".repeat(64), "GFN2-xTB".into(), states, path)
    }

    #[test]
    fn single_arrow_refresh_cannot_replace_a_scheme_with_the_same_first_arrow() {
        let mut doc = Document::default();
        for (index, profile) in [figure(1, -3.), figure(2, -8.)].into_iter().enumerate() {
            doc.graphics.push(Graphic::energy_profile(
                index as u64 + 1,
                Point::new(0., 0.),
                Point::new(100., 100.),
                profile,
                Default::default(),
            ));
        }
        let scheme = doc.graphics[1].clone();
        refresh(&mut doc, figure(1, -5.));
        assert_eq!(
            doc.graphics[0]
                .energy_profile
                .as_deref()
                .unwrap()
                .states
                .last()
                .unwrap()
                .energy_kcal,
            -5.
        );
        assert_eq!(doc.graphics[1], scheme);
    }
}
