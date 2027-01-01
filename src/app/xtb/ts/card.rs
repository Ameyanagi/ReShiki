//! Predict controls and results for a single selected reaction arrow.
use super::{Action as TsAction, Live, StepState, energy::EndpointResult, review, view};
use crate::app::workspace::{
    accessible_checkbox, accessible_command, horizontal_line, hover_hint, muted_text,
};
use crate::app::xtb::level::Use as LevelUse;
use crate::app::xtb::tone::{Tone, line, toned_text};
use crate::app::xtb::{self, Action as XtbAction, EnergyUnit, Failed, Outcome, state};
use crate::app::{App, Message};
use crate::canvas::{BondChangeKind, BondChangeMark};
use iced::widget::{
    Column, canvas, column, container, mouse_area, progress_bar, rich_text, row, span, text,
    tooltip,
};
use iced::{Element, Length, Point, Rectangle, Renderer, Task, Theme, mouse};
use reshiki::document::Document;
use reshiki::palette::{Color, Palette};
use reshiki::qcdata::{
    CalcResult, MappedAtom, TransitionStateMapping, TransitionStateRun, XtbMethod,
};
use reshiki::reaction_profile::search_energies;
use reshiki::reactions::Reaction;
use reshiki::reactions::ts_plan::{Side, TsPlan, TsPlanError};
pub(super) use reshiki::xtb_data::arrow::mapped_atom;
use reshiki::xtb_data::arrow::{self, ReactionLabel, same_hydrogen_sites};
use std::cell::Cell;
use std::sync::Arc;

type Scope = (u64, u64);
type StereoCacheEntry = ((Scope, u64), Option<&'static str>);
type BondHover = (u64, BondChangeKind, [u32; 2]);

pub(in crate::app::xtb) struct State {
    pub(super) reaction_energy: bool,
    pub(super) barrier: bool,
    pub(super) free_energy: bool,
    pub(in crate::app::xtb) status: Option<(u64, Status, String)>,
    /// The failed barrier while its endpoint batch uses the outcome slot.
    pub(in crate::app::xtb) fallback_failure: Option<Box<Failed>>,
    automatic_maps: Vec<(Scope, TsPlan)>,
    /// Maps run from the review sheet; a rerun with any of them skips it.
    /// Flagged when the run was energy only, which skips only energy reruns.
    reviewed_maps: Vec<(Scope, super::review::MapKey, bool)>,
    /// Hydrogen transfers pinned in the sheet for each reaction's last barrier run.
    hydrogen_pins: Vec<(Scope, Vec<super::review::HydrogenPin>)>,
    target_stereo: Cell<Option<StereoCacheEntry>>,
    hovered_bond: Option<BondHover>,
}

pub(in crate::app::xtb) enum Status {
    TransitionState,
    ReactionEnergy,
}

impl Default for State {
    fn default() -> Self {
        let card = reshiki::reactions::review::Card::default();
        Self {
            reaction_energy: card.reaction_energy,
            barrier: card.barrier,
            free_energy: card.free_energy,
            status: None,
            fallback_failure: None,
            automatic_maps: Vec::new(),
            reviewed_maps: Vec::new(),
            hydrogen_pins: Vec::new(),
            target_stereo: Cell::new(None),
            hovered_bond: None,
        }
    }
}

impl State {
    pub(super) fn accept_automatic_map(&mut self, scope: Scope, plan: &TsPlan) {
        self.automatic_maps
            .retain(|(at, _)| at.0 == scope.0 && *at != scope);
        self.automatic_maps.push((scope, plan.clone()));
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn automatic_map(&self, scope: Scope, plan: &TsPlan) -> bool {
        self.automatic_maps
            .iter()
            .any(|(at, mapped)| *at == scope && mapped == plan)
    }

    pub(super) fn keep_hydrogen_pins(
        &mut self,
        scope: Scope,
        pins: Vec<super::review::HydrogenPin>,
    ) {
        self.hydrogen_pins
            .retain(|(at, _)| at.0 == scope.0 && *at != scope);
        if !pins.is_empty() {
            self.hydrogen_pins.push((scope, pins));
        }
    }

    pub(super) fn hydrogen_pins(&self, scope: Scope) -> Vec<super::review::HydrogenPin> {
        self.hydrogen_pins
            .iter()
            .find(|(at, _)| *at == scope)
            .map(|(_, pins)| pins.clone())
            .unwrap_or_default()
    }

    /// Keeps the 64 most recently run maps of the open file.
    pub(super) fn accept_reviewed_map(
        &mut self,
        scope: Scope,
        key: super::review::MapKey,
        energy_only: bool,
    ) {
        self.reviewed_maps.retain(|(at, kept, energy)| {
            at.0 == scope.0 && (*at != scope || *kept != key || *energy != energy_only)
        });
        self.reviewed_maps.push((scope, key, energy_only));
        if self.reviewed_maps.len() > 64 {
            self.reviewed_maps.remove(0);
        }
    }

    pub(super) fn reviewed_map(
        &self,
        scope: Scope,
        key: &super::review::MapKey,
        energy_only: bool,
    ) -> bool {
        self.reviewed_maps
            .iter()
            .any(|(at, kept, energy)| *at == scope && kept == key && *energy == energy_only)
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    ReactionEnergy,
    Barrier,
    FreeEnergy,
    Result(Arc<CalcResult>),
    Refine,
    ShowPath,
    Export,
    Animate,
}

/// The significant imaginary mode used to inspect the saved saddle.
pub(in crate::app::xtb) fn imaginary_mode(result: &CalcResult) -> Option<(usize, f64)> {
    result
        .vibrations
        .as_ref()?
        .frequencies_cm1
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, frequency)| *frequency < -50.)
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

message_from!(Action, |action| Message::Xtb(XtbAction::Ts(
    TsAction::Card(action)
)));

use reshiki::xtb_data::species::drawn_name;
pub(in crate::app::xtb) use reshiki::xtb_data::species::molecule_name;

#[derive(Clone)]
pub(super) struct BondChanges(pub(super) TransitionStateMapping);

fn mapped_label_color(doc: &Document, reaction: &Reaction, atom: &MappedAtom, side: Side) -> Color {
    let (preferred, fallback) = match side {
        Side::Reactant => (&reaction.reactants, &reaction.products),
        Side::Product => (&reaction.products, &reaction.reactants),
    };
    preferred
        .iter()
        .chain(fallback)
        .flat_map(|participant| &participant.atoms)
        .filter_map(|&id| doc.atom(id))
        .find(|drawn| drawn.map_num == atom.number && drawn.element == atom.element)
        .map_or(Color::Ink, |drawn| drawn.display.mapping.style.color)
}

impl BondChanges {
    pub(super) fn from_plan(doc: &Document, plan: &TsPlan) -> Self {
        Self(arrow::mapping(doc, plan))
    }

    fn marks(
        &self,
        doc: &Document,
        reaction: &Reaction,
        hovered: Option<BondHover>,
    ) -> Vec<BondChangeMark> {
        let resolve = |mapped: &MappedAtom| {
            let mut matches = reaction
                .reactants
                .iter()
                .flat_map(|p| &p.atoms)
                .filter_map(|&id| doc.atom(id))
                .filter(|atom| atom.map_num == mapped.number && atom.element == mapped.element);
            let id = matches.next()?.id;
            matches.next().is_none().then_some(id)
        };
        [
            (BondChangeKind::Form, &self.0.formed),
            (BondChangeKind::Break, &self.0.broken),
        ]
        .into_iter()
        .flat_map(|(kind, bonds)| {
            bonds.iter().filter_map(move |[a, b]| {
                let atoms = [resolve(a)?, resolve(b)?];
                let joined = doc
                    .bond_between(atoms[0], atoms[1])
                    .is_some_and(|(_, bond)| bond.order != 0);
                (joined == (kind == BondChangeKind::Break)).then_some(BondChangeMark {
                    kind,
                    atoms,
                    highlighted: hovered == Some((reaction.arrow, kind, [a.number, b.number])),
                })
            })
        })
        .collect()
    }

    fn view(
        &self,
        doc: &Document,
        arrow: u64,
        reaction: Option<&Reaction>,
        current_only: bool,
    ) -> Element<'static, Message> {
        let palette = Palette::of(doc);
        let label = |atom: &MappedAtom, side| {
            let color = reaction.map_or(Color::Ink, |reaction| {
                mapped_label_color(doc, reaction, atom, side)
            });
            span(format!("{}{}", atom.element, atom.number))
                .color(crate::appearance::from_rgb(palette.rgb(color)))
        };
        let mut content = row![].spacing(3);
        if current_only {
            content = content.push(text("Current map ·").size(12));
        }
        for (heading, separator, bonds, side, kind) in [
            (
                "Bonds formed:",
                "–",
                &self.0.formed,
                Side::Product,
                Some(BondChangeKind::Form),
            ),
            (
                "· broken:",
                "–",
                &self.0.broken,
                Side::Reactant,
                Some(BondChangeKind::Break),
            ),
            (
                "· Hydrogen moves:",
                " → ",
                &self.0.hydrogen_moves,
                Side::Reactant,
                None,
            ),
        ] {
            if bonds.is_empty() && kind.is_none() {
                continue;
            }
            content = content.push(text(heading).size(12));
            if bonds.is_empty() {
                content = content.push(text("none").size(12));
            }
            for (index, [a, b]) in bonds.iter().enumerate() {
                let suffix = if index + 1 == bonds.len() { "" } else { "," };
                let pair = rich_text::<(), _, _, _>([
                    label(a, side),
                    span(separator),
                    label(b, side),
                    span(suffix),
                ])
                .size(12);
                let pair: Element<'_, Message> = if let Some(kind) = kind {
                    let hover = |entered| {
                        Message::ReactionBondHover(arrow, kind, [a.number, b.number], entered)
                    };
                    mouse_area(pair)
                        .on_enter(hover(true))
                        .on_exit(hover(false))
                        .into()
                } else {
                    pair.into()
                };
                content = content.push(pair);
            }
        }
        content.wrap().vertical_spacing(3).into()
    }
}

pub(in crate::app::xtb) enum ArrowResult<'a> {
    Found(&'a Arc<CalcResult>),
    Ambiguous,
    Missing,
}

impl<'a> ArrowResult<'a> {
    pub(super) fn found(self) -> Option<&'a Arc<CalcResult>> {
        match self {
            Self::Found(result) => Some(result),
            _ => None,
        }
    }
}

/// A barrier from the separated species: ΔE‡ and ΔG‡ in kcal/mol.
type Separated = Option<(f64, Option<f64>)>;

/// What the reaction card's Results and Setup bodies both read.
struct Card<'a> {
    arrow: u64,
    label: ReactionLabel,
    answer: ReactionAnswer<'a>,
    barrier_refusal: Option<super::energy::BarrierRefusal>,
    search: Option<&'a TransitionStateRun>,
    failed: Option<&'a Failed>,
    refine_failed: Option<&'a Failed>,
    live: Option<&'a Live>,
    idle: bool,
    /// The barrier shown: none from a failed or refused search.
    barrier: Option<f64>,
    unreliable: bool,
}

pub(super) struct ReactionAnswer<'a> {
    pub(super) result: Option<&'a Arc<CalcResult>>,
    pub(super) stale: bool,
    pub(super) presentation: Option<view::Presentation>,
    pub(super) search_energies: Option<(f64, f64)>,
    pub(super) batch: Option<EndpointResult>,
    batch_refusal: Option<&'a super::energy::BarrierRefusal>,
    linked: Option<[&'a Arc<CalcResult>; 2]>,
    /// A 2→2 search's barrier from the separated species, for the result
    /// and for each of the linked pair, as the card shows them.
    pub(super) separated: Separated,
    pub(super) linked_separated: Option<[Separated; 2]>,
    /// The reaction energy from the same separated species as `separated`.
    separated_reaction: Option<f64>,
    /// Levels with energies the card can show instead, after the same checks.
    other_levels: Vec<crate::app::xtb::level::Level>,
    /// Whether this reaction has a 2→2 encounter-complex barrier.
    encounter: bool,
}

/// The card's energy diagram: the barrier it plots and the product, from
/// one zero. `barrier` is the one the card shows, from the encounter
/// complex for 2→2.
pub(super) fn diagram(
    answer: &ReactionAnswer<'_>,
    barrier: Option<f64>,
) -> (Option<f64>, Option<f64>) {
    let batch = answer.batch.as_ref().map(|batch| &batch.totals);
    let reaction = batch
        .map(|totals| totals.energy)
        .or(answer.search_energies.map(|(_, energy)| energy));
    // The two methods can optimize different endpoint geometries.
    // A 2→2 saddle is plotted from its separated species, as in the
    // headline and the placed profile: beside the product from those same
    // species, or, without them, with the path's product moved by the gap.
    match (answer.separated, barrier) {
        (Some((separated, _)), Some(complex)) => match answer.separated_reaction {
            Some(product) => (Some(separated), Some(product)),
            None if batch.is_none() => (
                Some(separated),
                reaction.map(|energy| energy + separated - complex),
            ),
            None => (None, reaction),
        },
        _ if batch.is_none() => (barrier, reaction),
        _ => (None, reaction),
    }
}

impl App {
    /// Resolve `arrow` to its canonical incoming arrow, fast-gated for ordinary drawings.
    pub(super) fn xtb_canonical_arrow(&self, doc: &Document, arrow: u64) -> u64 {
        review::canonical_arrow(doc, arrow)
    }

    pub(in crate::app) fn xtb_selected_reaction(&self) -> Option<u64> {
        let &[arrow] = self.tab.selected.as_slice() else {
            return None;
        };
        review::reaction_arrow(&self.tab.doc, arrow)
            .then(|| self.xtb_canonical_arrow(&self.tab.doc, arrow))
    }

    pub(in crate::app) fn xtb_reaction_bond_marks(&self) -> Vec<BondChangeMark> {
        let Some(arrow) = self.xtb_reaction_card_arrow() else {
            return vec![];
        };
        let doc = &self.tab.doc;
        let Ok(reaction) = reshiki::reactions::preview(doc, arrow) else {
            return vec![];
        };
        let search = match self.xtb_ts_arrow_result(doc, arrow) {
            ArrowResult::Found(result) => super::saved_search(result),
            _ => None,
        };
        let drawn = review::scheme_plan(doc, arrow)
            .ok()
            .map(|plan| BondChanges::from_plan(doc, &plan));
        self.xtb_card_bonds(arrow, search, drawn)
            .map_or_else(Vec::new, |(bonds, _)| {
                bonds.marks(doc, &reaction, self.tab.xtb.ts_card.hovered_bond)
            })
    }

    pub(in crate::app) fn xtb_keep_bond_hover(&mut self, visible: Option<u64>) {
        if let Some((arrow, ..)) = self.tab.xtb.ts_card.hovered_bond
            && visible != Some(arrow)
        {
            self.tab.xtb.ts_card.hovered_bond = None;
        }
    }

    pub(in crate::app) fn xtb_hover_bond(&mut self, bond: BondHover, entered: bool) {
        if entered && self.xtb_reaction_card_arrow() == Some(bond.0) {
            self.tab.xtb.ts_card.hovered_bond = Some(bond);
        } else if self.tab.xtb.ts_card.hovered_bond == Some(bond) {
            self.tab.xtb.ts_card.hovered_bond = None;
        }
    }

    pub(super) fn xtb_ts_failure(&self, arrow: u64) -> Option<&Failed> {
        let latest = match &self.tab.xtb.outcome {
            Some(Outcome::Failed(failed)) => Some(failed.as_ref()),
            _ => None,
        };
        let fallback = self.tab.xtb.ts_card.fallback_failure.as_deref();
        if latest.is_none() && fallback.is_none() {
            return None;
        }
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        latest
            .into_iter()
            .chain(fallback)
            .find(|failed| failed.ts().is_some_and(|ts| ts.arrow == arrow))
    }

    fn xtb_card_bonds(
        &self,
        arrow: u64,
        search: Option<&TransitionStateRun>,
        drawn: Option<BondChanges>,
    ) -> Option<(BondChanges, bool)> {
        let drawn = drawn?;
        let request = self
            .tab
            .xtb
            .run
            .as_ref()
            .and_then(|run| run.ts.as_ref())
            .map(|live| &live.request)
            .filter(|request| request.arrow == arrow)
            .or_else(|| self.xtb_ts_failure(arrow).and_then(Failed::ts));
        let previous = request
            .map(|request| &request.bonds.0)
            .or_else(|| search.map(|search| &search.mapping));
        if let Some(mapping) = previous
            && drawn.0.formed == mapping.formed
            && drawn.0.broken == mapping.broken
            && same_hydrogen_sites(&drawn.0, mapping)
        {
            return Some((BondChanges(mapping.clone()), false));
        }
        Some((drawn, true))
    }

    /// The reaction card actually shown in the front drawing's Predict tab.
    pub(in crate::app) fn xtb_reaction_card_arrow(&self) -> Option<u64> {
        (self.tabs.temporary_depth == 0
            && self.inspector_open
            && self.inspector_tab == crate::app::InspectorTab::Predict
            && self.xtb.page == xtb::Page::Xtb
            && !self.tube_bend_active()
            && self.tab.equipment_authoring.is_none())
        .then(|| self.xtb_selected_reaction())
        .flatten()
    }

    fn xtb_reaction_species_name<'a>(&'a self, atoms: &[u64]) -> Option<&'a str> {
        drawn_name(&self.tab.doc, atoms).or_else(|| self.xtb_existing_molecule_name(atoms))
    }

    pub(in crate::app::xtb::ts) fn xtb_species_name_request(
        &self,
        atoms: &[u64],
    ) -> Option<(String, Vec<u64>)> {
        if self.xtb_reaction_species_name(atoms).is_some() {
            return None;
        }
        let smiles = reshiki::naming::selected_identity(&self.tab.doc, atoms)
            .ok()?
            .smiles;
        let state = &self.tab.naming;
        (!state.caption_failed.contains_key(&smiles) && !state.caption_names.contains_key(&smiles))
            .then(|| (smiles, atoms.to_vec()))
    }

    /// Share Properties' naming queue; only the visible card asks for names.
    pub(in crate::app) fn xtb_reaction_name_request(&self) -> Option<(String, Vec<u64>)> {
        if self.ts_review_visible() {
            return None;
        }
        let arrow = self.xtb_reaction_card_arrow()?;
        let reaction = reshiki::reactions::preview(&self.tab.doc, arrow).ok()?;
        reaction
            .reactants
            .iter()
            .chain(&reaction.products)
            .flat_map(|participant| {
                reshiki::reactions::molecules(&self.tab.doc, &participant.atoms)
            })
            .filter(|atoms| {
                reshiki::reactions::legacy_species_caption(&self.tab.doc, &reaction, atoms)
                    .is_none()
            })
            .find_map(|atoms| self.xtb_species_name_request(&atoms))
    }

    pub(in crate::app::xtb) fn xtb_reaction_label(&self, arrow: u64) -> ReactionLabel {
        let reaction = reshiki::reactions::preview(&self.tab.doc, arrow).ok();
        self.xtb_label_for_reaction(reaction.as_ref())
    }

    fn xtb_label_for_reaction(&self, reaction: Option<&Reaction>) -> ReactionLabel {
        arrow::reaction_label(&self.tab.doc, reaction, |atoms| {
            self.xtb_existing_molecule_name(atoms).map(str::to_owned)
        })
    }

    pub(super) fn xtb_target_stereo_note(
        &self,
        reaction: &Reaction,
        shape: (usize, usize),
    ) -> Option<&'static str> {
        if !matches!(shape, (1 | 2, 1 | 2)) {
            return None;
        }
        let key = ((self.tab.file_epoch, reaction.arrow), self.tab.revision);
        let cache = &self.tab.xtb.ts_card.target_stereo;
        if let Some((at, note)) = cache.get()
            && at == key
        {
            return note;
        }
        let note = reshiki::reactions::review::species::target_stereo_note(
            &self.tab.doc,
            reaction,
            shape,
            |doc, atoms| {
                reshiki::naming::selected_identity(doc, atoms)
                    .ok()
                    .map(|id| id.smiles)
            },
        );
        cache.set(Some((key, note)));
        note
    }

    /// Follow this arrow's TS result even when another calculation is shown.
    pub(in crate::app::xtb) fn xtb_ts_card_result(&self, arrow: u64) -> ArrowResult<'_> {
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        self.xtb_ts_arrow_result(&self.tab.doc, arrow)
    }

    pub(super) fn xtb_ts_arrow_result<'a>(&self, doc: &'a Document, arrow: u64) -> ArrowResult<'a> {
        let previews = reshiki::reactions::Previews::new(doc);
        let mut ambiguous = false;
        for stored in doc.science.results.iter().rev() {
            let result = &stored.result;
            if !super::is_ts(result) {
                continue;
            }
            let Some(link) = doc.science.attachment(stored.attachment) else {
                continue;
            };
            let session = || self.tab.xtb.ts_sessions.get(result).map(|s| Some(s.arrow));
            if let Some(source) = super::saved_search(result)
                .map(|search| search.arrow)
                .or_else(session)
            {
                // An older search may name the outgoing arrow of a drawn TS.
                if source.is_some_and(|id| previews.same_step(id, arrow))
                    && super::bound_arrow(doc, arrow, &link.atoms).is_some()
                {
                    return ArrowResult::Found(result);
                }
                continue;
            }
            let mut candidates = super::matching_plans(doc, &link.atoms).map(|(arrow, _)| arrow);
            let first = candidates.next();
            let second = candidates.next();
            if first == Some(arrow) && second.is_none() {
                return ArrowResult::Found(result);
            }
            ambiguous |=
                first == Some(arrow) || second == Some(arrow) || candidates.any(|id| id == arrow);
        }
        if ambiguous {
            ArrowResult::Ambiguous
        } else {
            ArrowResult::Missing
        }
    }

    /// The retained source remains the card's answer after an unsuccessful refine.
    pub(in crate::app::xtb) fn xtb_ts_card_display_result(&self, arrow: u64) -> ArrowResult<'_> {
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        self.xtb_ts_answer(&self.tab.doc, arrow).0
    }

    pub(super) fn xtb_ts_answer<'a>(
        &self,
        doc: &'a Document,
        arrow: u64,
    ) -> (ArrowResult<'a>, Option<[&'a Arc<CalcResult>; 2]>) {
        let latest = self.xtb_ts_arrow_result(doc, arrow);
        let ArrowResult::Found(result) = latest else {
            return (latest, None);
        };
        let (answer, linked) = reshiki::xtb_data::ts::card_answer(doc, arrow, result);
        (ArrowResult::Found(answer), linked)
    }

    pub(super) fn xtb_resolve_reaction<'a>(
        &'a self,
        doc: &'a Document,
        arrow: u64,
        finishing_serial: Option<u64>,
    ) -> ReactionAnswer<'a> {
        let arrow = self.xtb_canonical_arrow(doc, arrow);
        self.xtb_resolve_reaction_canonical(doc, arrow, finishing_serial)
    }

    pub(super) fn xtb_resolve_reaction_canonical<'a>(
        &'a self,
        doc: &'a Document,
        arrow: u64,
        finishing_serial: Option<u64>,
    ) -> ReactionAnswer<'a> {
        let (answer, linked) = self.xtb_ts_answer(doc, arrow);
        let result = answer.found();
        let stale = result.is_some_and(|result| self.xtb_ts_result_stale_in(doc, result));
        let presentation =
            result.map(|result| view::presentation(result, self.xtb_ts_refinement_session(result)));
        let search_energies =
            result.and_then(|result| search_energies(result, presentation.as_ref()?.refined_kcal));
        let (batch, batch_refusal, other_levels) =
            self.xtb_endpoint_result(doc, arrow, result, finishing_serial);
        let batch = batch.or_else(|| {
            if stale || finishing_serial.is_some() {
                return None;
            }
            super::energy::EndpointResult::from_search(doc, result?)
        });
        // A stale search reads only the reference saved with it, beside the
        // stale warning: species run since may be another reaction's, such
        // as iodides after bromides were relabelled.
        let has_saved_reactants =
            |result: &Arc<CalcResult>| reshiki::reaction_energy::saved_reactants(result).is_some();
        let encounter = result.is_some_and(has_saved_reactants)
            || linked.is_some_and(|pair| pair.iter().copied().any(has_saved_reactants))
            || ((result.is_some() || linked.is_some()) && review::two_to_two(doc, arrow));
        let separated_of = |result: &Arc<CalcResult>| {
            if !encounter {
                None
            } else if self.xtb_ts_result_stale_in(doc, result) {
                super::energy::saved_separated_barrier(result)
            } else {
                self.xtb_separated_barrier(doc, arrow, result)
            }
        };
        let separated = result.and_then(separated_of);
        let reference = result.filter(|_| encounter).and_then(|result| {
            if stale {
                super::energy::EndpointResult::saved_separated(doc, result)
            } else {
                self.xtb_separated_reference(doc, arrow, result)
            }
        });
        let separated_reaction = reference.as_ref().map(|reference| reference.totals.energy);
        // At the saddle's own level, the reaction energy comes from the
        // species its barrier does, not from another electronic state run
        // since; species at another level stay as shown, labelled by level.
        // A stale saddle's species are no longer the drawing's, as after Br
        // is relabelled I, so they never stand in for those run since.
        let saddle_level = |shown: &super::energy::EndpointResult| {
            result.is_some_and(|result| {
                matches!(&result.settings, reshiki::qcdata::Settings::Xtb(settings)
                    if shown.totals.level.matches(settings))
            })
        };
        let batch = match (batch, reference) {
            (Some(shown), Some(reference)) if !stale && saddle_level(&shown) => Some(reference),
            (batch, _) => batch,
        };
        let linked_separated = linked.map(|pair| pair.map(separated_of));
        ReactionAnswer {
            result,
            stale,
            presentation,
            search_energies,
            batch,
            batch_refusal,
            linked,
            separated,
            linked_separated,
            separated_reaction,
            other_levels,
            encounter,
        }
    }

    /// A 2→2 reaction's energies from the separated species, as its card
    /// shows them.
    pub(in crate::app::xtb) fn xtb_separated_reaction(
        &self,
        arrow: u64,
    ) -> Option<reshiki::reaction_energy::Totals> {
        let doc = &self.tab.doc;
        let arrow = self.xtb_canonical_arrow(doc, arrow);
        review::two_to_two(doc, arrow)
            .then(|| self.xtb_resolve_reaction_canonical(doc, arrow, None).batch)
            .flatten()
            .map(|batch| batch.totals)
    }

    /// Open the saved saddle's imaginary mode without applying its geometry.
    pub(in crate::app::xtb) fn xtb_ts_animate(&mut self, result: Arc<CalcResult>) -> Task<Message> {
        if self.xtb_running() || self.tab.busy || !super::is_ts(&result) {
            return Task::none();
        }
        let Some((mode, _)) = imaginary_mode(&result) else {
            return Task::none();
        };
        let was_visible = self.xtb_vibrations_visible();
        self.xtb_show_result(&result);
        self.xtb_end_preview();
        self.tab.xtb.palette.view = crate::app::xtb::results::View::Vibrations;
        self.tab.xtb.palette.collapsed = false;
        let shown = if self.xtb.dock.inspector {
            self.xtb.page = crate::app::xtb::Page::Xtb;
            self.show_inspector_tab(crate::app::InspectorTab::Predict)
                .unwrap_or_else(Task::none)
        } else {
            Task::none()
        };
        self.xtb_vibrations_play_mode(mode);
        Task::batch([shown, self.xtb_vibrations_opened(was_visible)])
    }

    pub(in crate::app::xtb) fn xtb_ts_card_action(&mut self, action: Action) -> Task<Message> {
        let arrow = match &action {
            Action::Result(result) => super::saved_search(result)
                .and_then(|run| run.arrow)
                .map(|id| self.xtb_canonical_arrow(&self.tab.doc, id)),
            _ => self.xtb_selected_reaction(),
        };
        let Some(arrow) = arrow else {
            return Task::none();
        };
        match action {
            Action::ReactionEnergy => {
                self.tab.xtb.ts_card.reaction_energy = !self.tab.xtb.ts_card.reaction_energy;
            }
            Action::Barrier => self.tab.xtb.ts_card.barrier = !self.tab.xtb.ts_card.barrier,
            Action::FreeEnergy => {
                self.tab.xtb.ts_card.free_energy = !self.tab.xtb.ts_card.free_energy;
            }

            Action::Refine => {
                let ArrowResult::Found(result) = self.xtb_ts_answer(&self.tab.doc, arrow).0 else {
                    return Task::none();
                };
                return self.xtb_ts_action(TsAction::RefineGxtb(arrow, Arc::clone(result)));
            }
            Action::Result(result) => {
                let valid = !self.xtb_running()
                    && self.xtb_shown().is_some_and(|shown| {
                        self.xtb_ts_linked_pair(&shown.stored.result)
                            .is_some_and(|pair| {
                                pair.iter().any(|saved| Arc::ptr_eq(saved, &result))
                            })
                    });
                if valid {
                    self.xtb_open_saved_path(&result);
                    let status =
                        view::presentation(&result, None).status_line(self.appearance.energy_unit);
                    self.tab.xtb.ts_card.status =
                        Some((arrow, Status::TransitionState, status.clone()));
                    self.status = status;
                    self.error = false;
                }
            }
            Action::Export => return self.xtb_ts_export_arrow(arrow),
            Action::ShowPath => {
                if !self.xtb_show_reaction_path(arrow) {
                    return self.xtb_palette(super::super::palette::Action::Show);
                }
            }
            Action::Animate => {
                let ArrowResult::Found(result) = self.xtb_ts_answer(&self.tab.doc, arrow).0 else {
                    return Task::none();
                };
                return self.xtb_ts_animate(Arc::clone(result));
            }
        }
        Task::none()
    }

    pub(super) fn xtb_show_reaction_path(&mut self, arrow: u64) -> bool {
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        if self.xtb_show_live_path(arrow) {
            return true;
        }
        // The arrow's search or scan, whichever the palette opens it on. Opening it
        // is an explicit action on that path: its headline takes the status line.
        let Some(result) = self.xtb_arrow_result(arrow) else {
            return false;
        };
        self.xtb_open_saved_path(&result);
        self.xtb_path_headline(true);
        true
    }

    /// A search shown through the card's choice within its refinement pair: the
    /// g-xTB result unless it is unreliable.
    pub(in crate::app::xtb) fn xtb_ts_preferred(
        &self,
        result: &Arc<CalcResult>,
    ) -> Arc<CalcResult> {
        match self.xtb_ts_linked_pair(result) {
            Some([parent, refined]) if !view::presentation(refined, None).reliable() => {
                Arc::clone(parent)
            }
            Some([_, refined]) => Arc::clone(refined),
            None => Arc::clone(result),
        }
    }

    pub(super) fn xtb_open_saved_path(&mut self, result: &Arc<CalcResult>) {
        self.xtb_show_result(result);
        self.tab.xtb.palette.view = xtb::results::View::Path;
        self.tab.xtb.palette.collapsed = false;
        self.xtb_vibrations_sync();
    }

    #[cfg(test)]
    pub(in crate::app::xtb) fn xtb_reaction_card(&self, arrow: u64) -> Element<'_, Message> {
        self.xtb_reaction_parts(arrow).0
    }

    pub(in crate::app::xtb) fn xtb_reaction_parts(
        &self,
        arrow: u64,
    ) -> (Element<'_, Message>, Option<Element<'_, Message>>) {
        let doc = &self.tab.doc;
        let preview = reshiki::reactions::preview(doc, arrow).ok();
        let arrow = preview.as_ref().map_or(arrow, |reaction| reaction.arrow);
        let plan = review::scheme_plan(doc, arrow);
        let answer = self.xtb_resolve_reaction_canonical(doc, arrow, None);
        let barrier_refusal = self
            .tab
            .xtb
            .ts_card
            .barrier
            .then(|| {
                answer.batch_refusal.cloned().or_else(|| {
                    review::barrier_refusal(&plan)
                        .filter(|_| !matches!(plan, Err(TsPlanError::Mismatch(_))))
                })
            })
            .flatten();
        let failed = self.xtb_ts_failure(arrow);
        let refine_failed = failed.filter(|failed| {
            failed
                .ts()
                .is_some_and(|request| request.refined_from().is_some())
        });
        let failed = failed.filter(|_| refine_failed.is_none());
        let presentation = answer.presentation.as_ref();
        let card = Card {
            arrow,
            label: self.xtb_label_for_reaction(preview.as_ref()),
            search: answer.result.and_then(|result| super::saved_search(result)),
            barrier: presentation
                .and_then(|view| view.refined_kcal)
                .filter(|_| failed.is_none() && barrier_refusal.is_none()),
            unreliable: failed.is_some() || presentation.is_some_and(|view| !view.reliable()),
            answer,
            barrier_refusal,
            failed,
            refine_failed,
            live: self
                .xtb_live_ts()
                .filter(|live| live.request.arrow == arrow),
            idle: self.xtb_reaction_idle(),
        };
        let matched = plan.is_ok()
            || (card.answer.result.zip(card.search)).is_some_and(|(result, search)| {
                search.mapping.automatic && !self.xtb_ts_search_stale(result)
            });
        let mut content =
            column![self.xtb_reaction_header(arrow, &card.label, matched, card.idle)].spacing(8);
        let dock_controls = self.xtb_live_path_controls_visible();
        if let Some(live) = card.live.filter(|_| !dock_controls) {
            content = content
                .push(
                    row![
                        container(line(live.line(), Tone::Muted)).width(Length::Fill),
                        accessible_command(
                            "xtb-ts-cancel",
                            "Cancel transition-state search",
                            "Cancel"
                        )
                        .on_press(Message::Xtb(XtbAction::Cancel)),
                    ]
                    .spacing(8)
                    .align_y(iced::Alignment::Center),
                )
                .push(
                    accessible_command(
                        "xtb-ts-show-live-path",
                        "Show the running reaction's live path",
                        "Show live path",
                    )
                    .padding([1, 4])
                    .style(iced::widget::button::text)
                    .on_press(Action::ShowPath.into()),
                );
        }
        // Edit setup leaves the outcome to Results, which show it.
        if !(self.xtb.dock.inspector && self.xtb_results_to_show()) {
            content = self.xtb_reaction_results_body(content, &card);
        }
        let supports_barrier = self.xtb_reaction_supports_barrier(arrow);
        let barrier =
            supports_barrier && self.tab.xtb.ts_card.barrier && card.barrier_refusal.is_none();
        let content = self.xtb_reaction_setup_body(
            content,
            &card,
            &plan,
            preview.as_ref(),
            supports_barrier,
            barrier,
        );
        (
            crate::app::inspector::card(container(content).padding(10).width(Length::Fill)),
            xtb::available().then(|| self.xtb_reaction_run_footer(arrow, barrier)),
        )
    }

    /// The outcome: energies, why a search failed, the diagram and its
    /// verification.
    fn xtb_reaction_results_body<'a>(
        &'a self,
        mut content: Column<'a, Message>,
        card: &Card<'a>,
    ) -> Column<'a, Message> {
        let unit = self.appearance.energy_unit;
        let &Card {
            arrow,
            ref label,
            ref answer,
            ref barrier_refusal,
            search,
            failed,
            refine_failed,
            live,
            idle,
            barrier,
            unreliable,
        } = card;
        let ReactionAnswer {
            result,
            stale,
            ref presentation,
            search_energies,
            ref batch,
            linked,
            separated,
            linked_separated,
            encounter,
            ..
        } = *answer;
        let batch = batch.as_ref().map(|batch| &batch.totals);
        let endpoint_energy = search_energies.map(|(_, energy)| energy);
        let reaction = batch.map(|totals| totals.energy).or(endpoint_energy);
        let reaction_gibbs = batch.map_or_else(
            || {
                endpoint_energy
                    .and_then(|_| result.and_then(|result| view::reaction_gibbs_kcal(result)))
            },
            |totals| totals.gibbs,
        );
        let barrier_gibbs =
            barrier.and_then(|_| result.and_then(|result| view::barrier_gibbs_kcal(result)));
        // With those energies, the barrier from the separated species leads
        // and the one from the complex becomes a note.
        let separated = separated.filter(|_| barrier.is_some());
        let reference = if batch.is_some() {
            label.has_multiple_species().then_some("separated species")
        } else {
            result.and_then(|result| self.xtb_ts_reference(result, Some(arrow)))
        };
        let method = result.map(|result| view::method_name(result));
        let batch_level = batch.map(|totals| totals.level.label());
        let reaction_method = batch_level.as_deref().or(method);
        let previous = live.is_some() && (barrier.is_some() || reaction.is_some());
        if previous {
            content = content.push(line("Previous run", Tone::Muted));
        }
        let faint = move |theme: &iced::Theme| iced::widget::container::Style {
            text_color: previous.then(|| crate::appearance::muted(theme)),
            ..Default::default()
        };
        let reaction_number = energy_number(
            unit,
            reaction_method,
            "Reaction ΔE",
            reaction,
            reference,
            "ΔG",
            reaction_gibbs,
        );
        if let Some((pair, separated)) = linked
            .zip(linked_separated)
            .filter(|_| barrier_refusal.is_none())
        {
            content = content
                .push(container(linked_barriers(pair, separated, encounter, unit)).style(faint))
                .push(container(reaction_number).style(faint));
        } else if barrier.is_none() && reaction.is_none() && barrier_refusal.is_none() {
            // No result yet: no empty placeholders.
        } else if unreliable && barrier_refusal.is_none() {
            content = content.push(container(reaction_number).style(faint));
        } else {
            let barrier_number = if let Some(refusal) = barrier_refusal {
                line(refusal.to_string(), Tone::Muted)
            } else if let Some((energy, gibbs)) = separated {
                let complex = state::energy(unit, barrier.unwrap_or_default());
                let complex = barrier_gibbs.map_or_else(
                    || format!("ΔE‡ {complex}"),
                    |g| format!("ΔE‡ {complex} · ΔG‡ {}", state::energy(unit, g)),
                );
                column![
                    energy_number(
                        unit,
                        method,
                        "Barrier ΔE‡",
                        Some(energy),
                        Some("separated species"),
                        "ΔG‡",
                        gibbs,
                    ),
                    line(
                        format!("From the encounter complex: {complex}"),
                        Tone::Muted
                    ),
                ]
                .spacing(1)
                .into()
            } else {
                energy_number(
                    unit,
                    method,
                    if barrier.is_some() && batch.is_some() && !encounter {
                        "Previous barrier ΔE‡"
                    } else {
                        "Barrier ΔE‡"
                    },
                    barrier,
                    encounter.then_some("from the encounter complex"),
                    "ΔG‡",
                    barrier_gibbs,
                )
            };
            content = content.push(
                row![
                    container(barrier_number)
                        .style(faint)
                        .width(Length::FillPortion(1)),
                    container(reaction_number)
                        .style(faint)
                        .width(Length::FillPortion(1)),
                ]
                .spacing(12),
            );
        }
        let referenced_path =
            self.xtb_referenced_arrow_profile(arrow) && self.xtb_scheme_profile_available();
        if referenced_path {
            content = content.push(
                accessible_command(
                    "xtb-referenced-reaction-path",
                    "Show the reaction path",
                    "Show path",
                )
                .style(crate::appearance::secondary)
                .on_press(Message::Xtb(XtbAction::Palette(
                    super::super::palette::Action::Show,
                ))),
            );
        }
        if referenced_path || reaction.is_some() {
            content = content.push(
                crate::app::widgets::place_button(
                    "xtb-ts-place-energy-profile",
                    "Place energy profile",
                    "Place energy profile",
                )
                .on_press_maybe(
                    (idle && (referenced_path || batch.is_some() || !stale)).then_some(
                        Message::Xtb(XtbAction::Ts(TsAction::PlaceEnergyProfile(Some(arrow)))),
                    ),
                ),
            );
        }
        if let Some(failed) = refine_failed {
            let (reason, detail) = failed.explain(self.xtb_can_retry(failed));
            content = content
                .push(line(
                    "g-xTB refinement failed; the GFN2-xTB result is kept.",
                    Tone::Warning,
                ))
                .push(line(
                    if detail.is_empty() { reason } else { detail },
                    Tone::Muted,
                ));
        }
        if let Some(failed) = failed {
            content = content.push(self.xtb_reaction_failure(failed, result, arrow, idle));
        } else if let Some(summary) = presentation.as_ref().and_then(|p| p.path_summary.as_ref()) {
            content = content.push(line(summary.clone(), Tone::Muted));
        } else if let Some(view) = presentation
            && let Some(reason) = &view.reason
        {
            content = content
                .push(line("No reliable transition state found.", Tone::Warning))
                .push(
                    (barrier_refusal.as_ref().map(|r| r.reason()) != Some(reason.as_str()))
                        .then(|| line(reason.clone(), Tone::Muted)),
                )
                .push(xtb::available().then(|| {
                    failure_actions(
                        self,
                        view.recovery,
                        arrow,
                        idle && (view.recovery != view::Recovery::ShowWhere || !stale),
                        result.is_some_and(|result| view::has_reached_endpoint(result)),
                    )
                }));
            if let Some(highest) = view.highest_path_kcal {
                content = content.push(line(
                    format!(
                        "{} highest point on the path: about {} above the reactants.",
                        state::unbroken(&view.method),
                        state::energy(unit, highest)
                    ),
                    Tone::Muted,
                ));
            }
            // An early-stopped IRC descent still connects; the Path tab notes it.
        }
        if failed.is_none()
            && let Some((_, warning)) = search.and_then(|search| {
                search
                    .diagnostics
                    .iter()
                    .find(|(name, _)| name == super::SCF_RETRY_WARNING)
            })
        {
            content = content.push(line(warning.clone(), Tone::Warning));
        }
        if barrier.is_some() || reaction.is_some() {
            let (plotted, product) = diagram(answer, barrier);
            content = content.push(
                canvas(EnergyDiagram {
                    unit,
                    barrier: plotted,
                    product,
                    previous,
                })
                .width(Length::Fill)
                .height(82),
            );
        }
        if let Some(verification) = presentation
            .as_ref()
            .filter(|_| barrier.is_some() && linked.is_none())
        {
            let copy = format!("{} {}", verification.method, verification.verification);
            content = content.push(
                iced::widget::responsive(move |size| {
                    let preferred = 11.;
                    let width = crate::app::workspace::text_width(&copy, preferred).max(1.);
                    toned_text(copy.clone(), Tone::Good)
                        .size(preferred * (size.width.max(1.) / width).min(1.))
                        .wrapping(text::Wrapping::None)
                        .into()
                })
                .height(Length::Shrink),
            );
        }
        content
    }

    /// The shown result's actions and notes, the drawn bond changes, then
    /// what to calculate and at which level.
    fn xtb_reaction_setup_body<'a>(
        &'a self,
        mut content: Column<'a, Message>,
        card: &Card<'a>,
        plan: &Result<TsPlan, TsPlanError>,
        preview: Option<&Reaction>,
        supports_barrier: bool,
        barrier: bool,
    ) -> Column<'a, Message> {
        let doc = &self.tab.doc;
        let (arrow, search, idle) = (card.arrow, card.search, card.idle);
        let ReactionAnswer {
            result,
            stale,
            ref batch,
            ref other_levels,
            ..
        } = card.answer;
        if let Some(result) = result {
            let mut actions = row![].spacing(5);
            if !card.unreliable {
                actions = actions
                    .push(
                        accessible_command(
                            "xtb-ts-card-path",
                            "Show the reaction path",
                            "Show path",
                        )
                        .style(crate::appearance::secondary)
                        .on_press(Action::ShowPath.into()),
                    )
                    .push(
                        accessible_command(
                            "xtb-ts-card-animate",
                            "Animate the transition state's imaginary mode",
                            "Animate TS",
                        )
                        .style(crate::appearance::secondary)
                        .on_press_maybe(
                            (idle && imaginary_mode(result).is_some())
                                .then(|| Action::Animate.into()),
                        ),
                    );
            }
            content = content.push(
                actions
                    .push(
                        accessible_command(
                            "xtb-ts-export-input",
                            "Export TS input",
                            "Export TS input…",
                        )
                        .style(crate::appearance::outline)
                        .on_press(Action::Export.into()),
                    )
                    .wrap()
                    .vertical_spacing(5),
            );
            if xtb::available()
                && view::is_gfn2(result)
                && search.is_some()
                && (card.answer.presentation)
                    .as_ref()
                    .is_some_and(|view| view.reliable())
            {
                content = content.push(
                    accessible_command(
                        "xtb-ts-refine-gxtb",
                        "Refine with g-xTB",
                        "Refine with g-xTB",
                    )
                    .style(crate::appearance::secondary)
                    .on_press_maybe((idle && !stale).then(|| Action::Refine.into())),
                );
            }
        } else if self.xtb_scan_for(arrow).is_some() {
            // A scan-only arrow opens its Path tab from the card, as a search does.
            content = content.push(
                accessible_command("xtb-ts-card-path", "Show the reaction path", "Show path")
                    .style(crate::appearance::secondary)
                    .on_press(Action::ShowPath.into()),
            );
        }

        if card.barrier.is_some()
            && search.is_some_and(|search| search.free_energy)
            && let Some(reason) = result.and_then(|result| view::barrier_gibbs_unavailable(result))
        {
            content = content.push(line(reason, Tone::Warning));
        }
        if batch.is_none()
            && let Some(reason) = result.and_then(|result| view::reaction_gibbs_unavailable(result))
        {
            content = content.push(line(reason, Tone::Warning));
        }
        if let Some(result) = result.filter(|_| stale) {
            let title = self.xtb_saved_reaction_title(result, Some(arrow));
            let reason = if super::not_verified(result) {
                "Reaction freshness not verified"
            } else {
                "The reaction changed after this search"
            };
            content = content.push(line(format!("{reason} · {title}"), Tone::Warning));
        }
        let drawn = plan
            .as_ref()
            .ok()
            .map(|plan| BondChanges::from_plan(doc, plan));
        if let Some((bonds, current)) = self.xtb_card_bonds(arrow, search, drawn) {
            content = content.push(bonds.view(doc, arrow, preview, current && result.is_some()));
        }
        if let Some(reason) = xtb::unavailable() {
            return content.push(line(reason, Tone::Muted));
        }

        let dock_controls = self.xtb_live_path_controls_visible();
        content = content.push(self.xtb_reaction_progress(arrow, card.live, dock_controls));
        if supports_barrier && let Some(reaction) = preview {
            let note = self.xtb_target_stereo_note(reaction, card.label.shape());
            content = content.push(note.map(|note| line(note, Tone::Muted)));
        }
        content
            .push(preview.and_then(|reaction| self.xtb_scheme_ignored(reaction)))
            .push(self.xtb_energy_feedback(arrow, batch.is_some(), other_levels.clone()))
            .push(horizontal_line())
            .push(self.xtb_reaction_setup(idle, card.live.is_some(), supports_barrier, barrier))
    }

    /// The reaction's name, medium and atom map.
    fn xtb_reaction_header(
        &self,
        arrow: u64,
        label: &ReactionLabel,
        matched: bool,
        idle: bool,
    ) -> Element<'_, Message> {
        let medium = xtb::level::solvent_name(self.xtb_level().solvent());
        let subtitle = if matched {
            format!("{medium} · atoms matched ✓")
        } else {
            medium
        };
        let mut subtitle = row![line(subtitle, Tone::Muted)]
            .spacing(4)
            .align_y(iced::Alignment::Center);
        if xtb::available() {
            subtitle = subtitle.push(
                accessible_command("xtb-ts-review", "Review the reaction's atom map", "review")
                    .padding([1, 4])
                    .style(iced::widget::button::text)
                    .on_press_maybe(
                        idle.then_some(Message::Xtb(XtbAction::Ts(TsAction::ReviewMap(arrow)))),
                    ),
            );
        }
        let title = hover_hint(
            text(label.title()).size(14),
            label.formula(),
            tooltip::Position::Top,
        );
        column![title, subtitle].spacing(3).into()
    }

    /// Why the search found no transition state, with its recovery.
    fn xtb_reaction_failure(
        &self,
        failed: &Failed,
        result: Option<&Arc<CalcResult>>,
        arrow: u64,
        idle: bool,
    ) -> Element<'_, Message> {
        let unit = self.appearance.energy_unit;
        let mut content = column![].spacing(8);
        let (reason, detail) = failed.explain(self.xtb_can_retry(failed));
        content = content
            .push(line("No reliable transition state found.", Tone::Warning))
            .push(line(
                if detail.is_empty() { reason } else { detail },
                Tone::Muted,
            ))
            .push(
                xtb::available()
                    .then(|| failure_actions(self, view::Recovery::FinerPath, arrow, idle, false)),
            );
        if let Some(result) = result {
            content = content.push(line(xtb::results::previous_result(result), Tone::Muted));
        }
        if let Some(search) = &failed.ts_search {
            if let Some(warning) = &search.scf_warning {
                content = content.push(line(warning.clone(), Tone::Warning));
            }
            if !search.band.is_empty() {
                content = content
                    .push(line("Last evaluated NEB band", Tone::Muted))
                    .push(view::failed_band(&search.band, unit));
            }
        }
        content.into()
    }

    fn xtb_reaction_idle(&self) -> bool {
        self.tab.xtb.run.is_none()
            && !self.tab.xtb.energy_state.in_progress()
            && !self.tab.busy
            && !self.ts_review_open()
    }

    /// A failed or unreliable barrier search of `arrow`, for Results to lead
    /// with: why, unless the palette's failure card says it, and the way on.
    /// A stored candidate's shows over its separated-species reaction energy.
    pub(in crate::app::xtb) fn xtb_reaction_recovery(
        &self,
        arrow: u64,
    ) -> Option<Element<'_, Message>> {
        if !xtb::available() {
            return None;
        }
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        let idle = self.xtb_reaction_idle();
        let palette = &self.tab.xtb.palette;
        let energy_shown = palette.view == xtb::results::View::Reaction
            && palette
                .reaction_energy
                .is_some_and(|(shown, _)| shown == arrow);
        let failed = self
            .xtb_ts_failure(arrow)
            .filter(|failed| (failed.ts()).is_some_and(|request| request.refined_from().is_none()));
        let (reason, actions) = if let Some(failed) = failed {
            let (reason, detail) = failed.explain(self.xtb_can_retry(failed));
            let actions = failure_actions(self, view::Recovery::FinerPath, arrow, idle, false);
            (if detail.is_empty() { reason } else { detail }, actions)
        } else {
            // Only the search's own verdict: none of the card's energies.
            let result =
                (self.xtb_ts_answer(&self.tab.doc, arrow).0.found()).filter(|_| energy_shown)?;
            let view::Presentation {
                reason, recovery, ..
            } = view::presentation(result, self.xtb_ts_refinement_session(result));
            let stale = self.xtb_ts_result_stale_in(&self.tab.doc, result);
            let actions = failure_actions(
                self,
                recovery,
                arrow,
                idle && (recovery != view::Recovery::ShowWhere || !stale),
                view::has_reached_endpoint(result),
            );
            (reason?, actions)
        };
        let explained = !energy_shown && self.xtb_palette_failure(Some(arrow)).is_some();
        Some(
            column![]
                .push((!explained).then(|| {
                    column![
                        line("No reliable transition state found.", Tone::Warning),
                        line(reason, Tone::Muted),
                    ]
                    .spacing(2)
                }))
                .push(actions)
                .spacing(5)
                .into(),
        )
    }

    /// A running search's steps, atom matching, or a review to answer.
    fn xtb_reaction_progress(
        &self,
        arrow: u64,
        live: Option<&Live>,
        dock_controls: bool,
    ) -> Option<Element<'_, Message>> {
        if let Some(live) = live {
            let small = live.small_reaction() && live.request.method == XtbMethod::Gfn2Xtb;
            return Some(
                column![
                    stepper(live),
                    progress_bar(0.0..=1.0, live.fraction().unwrap_or(0.)).girth(3)
                ]
                .push((small && !dock_controls).then(|| line("usually 4–10 s", Tone::Muted)))
                .spacing(8)
                .into(),
            );
        }
        if self.xtb_automatic_mapping_pending(arrow) {
            return Some(
                column![
                    line("Matching atoms…", Tone::Muted),
                    accessible_command("xtb-ts-mapping-cancel", "Cancel atom matching", "Cancel")
                        .on_press(Message::Xtb(XtbAction::Ts(TsAction::ReviewSheet(
                            review::Action::Cancel,
                        )))),
                ]
                .spacing(8)
                .into(),
            );
        }
        match &self.tab.xtb.outcome {
            Some(outcome @ Outcome::Review(pending))
                if pending
                    .ts
                    .as_ref()
                    .is_some_and(|session| session.arrow == arrow) =>
            {
                Some(xtb::view::outcome_view(self, outcome))
            }
            _ => None,
        }
    }

    /// What to calculate and at which level: the reaction's Setup.
    fn xtb_reaction_setup(
        &self,
        idle: bool,
        running: bool,
        supports_barrier: bool,
        barrier: bool,
    ) -> Element<'_, Message> {
        let state = &self.tab.xtb.ts_card;
        let level = self.xtb_level();
        let tick = |id, label, checked, action: Action| {
            accessible_checkbox(id, label, checked, idle.then(|| Message::from(action)))
        };
        let hint = |text| container(line(text, Tone::Muted)).padding([0, 19]);
        column![tick(
            "xtb-ts-reaction-energy",
            "Reaction energy ΔE",
            state.reaction_energy,
            Action::ReactionEnergy,
        )]
        .push(supports_barrier.then(|| {
            column![tick(
                "xtb-ts-barrier",
                "Barrier ΔE‡ (transition state)",
                state.barrier,
                Action::Barrier
            )]
            .push(
                (!running && level.method == XtbMethod::Gfn2Xtb)
                    .then(|| hint("about 5–10 s for small molecules")),
            )
            .spacing(1)
        }))
        .push(
            (level.method == XtbMethod::Mlip && self.appearance.mlip.active_model(None).is_none())
                .then(|| xtb::level::mlip_missing_notice("xtb-ts-open-mlip-settings")),
        )
        .push(
            column![
                tick(
                    "xtb-ts-free-energy",
                    if barrier {
                        "Free energies ΔG, ΔG‡ at 298 K"
                    } else {
                        "Free energy ΔG at 298 K"
                    },
                    state.free_energy,
                    Action::FreeEnergy
                ),
                hint("adds frequencies at both ends"),
            ]
            .spacing(1),
        )
        .push(xtb::level::block(
            level,
            if barrier {
                LevelUse::Barrier
            } else {
                LevelUse::Energy
            },
            idle,
            Some(self.mlip_level_summary()),
        ))
        .spacing(8)
        .into()
    }

    /// The reaction Setup's pinned Run, with why it cannot run.
    fn xtb_reaction_run_footer(&self, arrow: u64, barrier: bool) -> Element<'_, Message> {
        let choices = &self.tab.xtb.ts_card;
        let level = self.xtb_level();
        let task = if barrier {
            LevelUse::Barrier
        } else {
            LevelUse::Energy
        };
        let blocked = if let Some(reason) = task.refusal(level.method) {
            Some(format!("{}: {reason}", level.method.label()))
        } else if level.method == XtbMethod::Mlip
            && self.appearance.mlip.active_model(None).is_none()
        {
            Some("Set up an ML potential first".into())
        } else if !(choices.reaction_energy || choices.free_energy || barrier) {
            Some("Choose what to calculate".into())
        } else {
            None
        };
        let energy = if choices.reaction_energy {
            Some("ΔE")
        } else {
            choices.free_energy.then_some("ΔG")
        };
        let label = match (energy, barrier) {
            (Some(energy), true) => format!("Run · {energy} + barrier"),
            (Some(energy), false) => format!("Run · {energy}"),
            (None, true) => "Run · Barrier".into(),
            (None, false) => "Run".into(),
        };
        xtb::view::run_footer(
            "xtb-ts-calculate",
            level.button("Run reaction calculation"),
            label,
            self.xtb_can_calculate_reaction(arrow)
                .then_some(Message::Xtb(XtbAction::Ts(TsAction::Calculate(arrow)))),
            blocked,
        )
    }
}

fn stepper(live: &Live) -> Element<'static, Message> {
    column(
        live.steps(iced::time::Instant::now())
            .map(|(label, state)| {
                let (marker, label, elapsed) = match state {
                    StepState::Done(elapsed) => (toned_text("✓", Tone::Good), text(label), elapsed),
                    StepState::Current(elapsed) => (
                        text("●"),
                        text(format!(
                            "{} · {}",
                            live.request.level().label(),
                            live.line()
                        ))
                        .font(iced::Font {
                            weight: iced::font::Weight::Bold,
                            ..iced::Font::DEFAULT
                        }),
                        Some(elapsed),
                    ),
                    StepState::Todo => (
                        toned_text("○", Tone::Muted),
                        toned_text(label, Tone::Muted),
                        None,
                    ),
                    StepState::Skipped => (
                        toned_text("–", Tone::Muted),
                        toned_text(format!("{label} · skipped"), Tone::Muted),
                        None,
                    ),
                };
                row![
                    marker.size(12).width(16),
                    label.size(12).width(Length::Fill),
                    elapsed.map(|duration| line(
                        format!("{:.1} s", duration.as_secs_f64()),
                        Tone::Muted
                    )),
                ]
                .spacing(4)
                .align_y(iced::Alignment::Center)
                .into()
            }),
    )
    .spacing(4)
    .into()
}

/// Each method keeps its own barrier and checks; a candidate never borrows the
/// source's successful frequency or connectivity check.
/// `separated`: each result's 2→2 barrier from the separated species,
/// ΔE‡ and ΔG‡, shown in place of the one from the encounter complex. With
/// `encounter`, a 2→2 pair, each barrier names its reference.
pub(super) fn linked_barriers(
    pair: [&Arc<CalcResult>; 2],
    separated: [Separated; 2],
    encounter: bool,
    unit: EnergyUnit,
) -> Element<'static, Message> {
    row(pair.into_iter().zip(separated).map(|(result, separated)| {
        let presentation = view::presentation(result, None);
        let separated = separated.filter(|_| presentation.reliable());
        let (energy, reference, gibbs) = separated.map_or_else(
            || {
                (
                    presentation.refined_kcal,
                    encounter.then_some("from the encounter complex"),
                    view::barrier_gibbs_kcal(result),
                )
            },
            |(energy, gibbs)| (Some(energy), Some("separated species"), gibbs),
        );
        let mut details = column![
            energy_number(
                unit,
                Some(&presentation.method),
                "Barrier ΔE‡",
                energy,
                reference,
                "ΔG‡",
                gibbs
            ),
            line(
                format!("{} {}", presentation.method, presentation.verification),
                if presentation.reliable() {
                    Tone::Good
                } else {
                    Tone::Muted
                },
            ),
        ]
        .spacing(3);
        if let Some(reason) = presentation.reason {
            details = details.push(line(
                format!("g-xTB refinement failed: {reason}"),
                Tone::Warning,
            ));
        }
        container(details).width(Length::FillPortion(1)).into()
    }))
    .spacing(12)
    .into()
}

fn energy_number(
    unit: EnergyUnit,
    method: Option<&str>,
    label: &str,
    energy: Option<f64>,
    reference: Option<&'static str>,
    gibbs_label: &'static str,
    gibbs: Option<f64>,
) -> Element<'static, Message> {
    let with_method = |label: &str| {
        method.map_or_else(
            || label.to_owned(),
            |method| format!("{} {label}", state::unbroken(method)),
        )
    };
    let mut number = row![
        text(energy.map_or_else(|| "—".into(), |value| unit.number(value)))
            .size(22)
            .font(iced::Font {
                weight: iced::font::Weight::Semibold,
                ..iced::Font::DEFAULT
            }),
    ]
    .spacing(4)
    .align_y(iced::Alignment::Center);
    if energy.is_some() {
        number = number.push(text(state::unit(unit.label())).size(10).style(muted_text));
    }
    column![
        line(with_method(label), Tone::Muted),
        number,
        reference
            .filter(|_| energy.is_some())
            .map(|reference| line(reference, Tone::Muted)),
        gibbs.map(|value| line(
            format!(
                "{} {}",
                with_method(gibbs_label),
                state::energy(unit, value)
            ),
            Tone::Muted
        )),
    ]
    .spacing(1)
    .into()
}

struct EnergyDiagram {
    unit: EnergyUnit,
    barrier: Option<f64>,
    product: Option<f64>,
    previous: bool,
}

impl canvas::Program<Message> for EnergyDiagram {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let levels = [
            ("R", Some(0.), 0.15),
            ("TS‡", self.barrier, 0.5),
            ("P", self.product, 0.85),
        ];
        let (low, high) = levels
            .iter()
            .filter_map(|(_, energy, _)| *energy)
            .fold((0_f64, 0_f64), |(low, high), value| {
                (low.min(value), high.max(value))
            });
        let point = |value: f64, fraction| {
            let fraction_y = if low == high {
                0.5
            } else {
                ((high - value) / (high - low)) as f32
            };
            Point::new(
                bounds.width * fraction,
                19. + fraction_y * (bounds.height - 28.),
            )
        };
        let mut previous: Option<Point> = None;
        let half_bar = 17.;
        for (label, energy, fraction) in levels {
            let Some(energy) = energy else { continue };
            let here = point(energy, fraction);
            if let Some(last) = previous {
                frame.stroke(
                    &canvas::Path::line(
                        Point::new(last.x + half_bar, last.y),
                        Point::new(here.x - half_bar, here.y),
                    ),
                    canvas::Stroke {
                        line_dash: canvas::LineDash {
                            segments: &[3., 3.],
                            offset: 0,
                        },
                        ..canvas::Stroke::default().with_color(crate::appearance::muted(theme))
                    },
                );
            }
            let color = if self.previous {
                crate::appearance::muted(theme)
            } else if label == "TS‡" {
                theme.palette().primary
            } else {
                theme.palette().text
            };
            frame.stroke(
                &canvas::Path::line(
                    Point::new(here.x - half_bar, here.y),
                    Point::new(here.x + half_bar, here.y),
                ),
                canvas::Stroke::default().with_width(2.5).with_color(color),
            );
            frame.fill_text(canvas::Text {
                content: format!("{label} {}", self.unit.number(energy)),
                position: Point::new(here.x, here.y - 5.),
                color,
                size: 10.5.into(),
                align_x: iced::alignment::Horizontal::Center.into(),
                align_y: iced::alignment::Vertical::Bottom,
                ..Default::default()
            });
            previous = Some(here);
        }
        vec![frame.into_geometry()]
    }
}

fn failure_actions(
    app: &App,
    recovery: view::Recovery,
    arrow: u64,
    idle: bool,
    has_endpoint: bool,
) -> Element<'static, Message> {
    let recovery = recovery.button(
        app,
        "xtb-ts-rerun",
        Some(arrow),
        idle,
        has_endpoint,
        TsAction::ShowWhere(arrow),
    );
    column![
        recovery
            .is_none()
            .then(|| line(view::finer_path_limit_note(), Tone::Muted)),
        row![
            recovery,
            accessible_command(
                "xtb-ts-card-path",
                "Show what was found",
                "Show what was found"
            )
            .style(crate::appearance::secondary)
            .on_press(Action::ShowPath.into()),
        ]
        .spacing(5)
        .wrap()
        .vertical_spacing(5)
    ]
    .spacing(5)
    .into()
}

#[cfg(test)]
pub(in crate::app::xtb::ts) mod tests;
