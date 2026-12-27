//! The command palette: Command+K or `:` opens a fuzzy search, and Enter
//! runs the selected one. Its Keys filter searches the shortcut registry. Each command runs through
//! the path its button, menu or key already uses, so an edit is one undo step.
use super::{
    App, Message, Pending,
    help::{Placement, chord, modal, row_button, search},
    shortcuts,
    workspace::{control, muted_text},
};
use crate::canvas::Edit;
use iced::keyboard::{Key, Modifiers, key::Named};
use iced::widget::text::{Span, Wrapping};
use iced::widget::{Space, column, container, rich_text, row, scrollable, text};
use iced::{Alignment, Element, Font, Length, Task};
use reshiki::{
    atom_text::Mode, document::Point, keyboard_drawing::Target as Hotspot, scene::ring_contacts,
};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{HashMap, HashSet},
};

pub(super) mod catalog;
mod focus;
use catalog::{Category, Command, Need, Ring, Run};

pub(super) const SEARCH: &str = "command-palette-search";
const RESULTS: &str = "command-palette-results";
const RECENT: usize = 8;
/// The visible filters group the catalog without changing command identities.
pub(super) const FILTERS: [Option<Category>; 6] = [
    None,
    Some(Category::Insert),
    Some(Category::Edit),
    Some(Category::View),
    Some(Category::File),
    Some(Category::Keys),
];
/// Rows that fit the list, for Page Up and Page Down.
const PAGE: isize = 10;
const ROW_HEIGHT: f32 = 28.;
const ROW_SPACING: f32 = 2.;
const HEADING_HEIGHT: f32 = 20.;
/// What an empty palette offers before any command has run: getting a
/// structure in, checking it and getting it out.
pub(super) const START_HERE: [&str; 8] = [
    "Import structure or name",
    "Benzene",
    "Open…",
    "Clean up",
    "Molecular formula and properties",
    "Predict NMR",
    "Export panel",
    "Help & shortcuts",
];
/// A whole word of a command's name scores 60; weaker best matches also
/// offer to insert the query as a chemical name or SMILES.
const STRONG: u32 = 60;
const HIDDEN_COMMAND: &str = if crate::branding::LITE {
    "ReShiki Lite does not offer this command for this drawing."
} else {
    "This command is hidden in 2D drawing mode. Search for “Show all tools” to enable it."
};

#[derive(Debug, Clone)]
pub enum Action {
    Open,
    Close,
    Query(String),
    /// Move the selection by this many rows, stopping at either end.
    Move(isize),
    Scrolled(scrollable::Viewport),
    /// Show one category's results, or all, as its chip does.
    Filter(Option<Category>),
    /// Step through the filter chips, wrapping, as Tab and Shift+Tab do.
    Cycle(isize),
    /// Move between search and the currently enabled actions; Shift reverses.
    FocusActions(bool),
    /// Return to an already open command search without resetting its query.
    FocusSearch,
    /// Run this row of the current items, as a click does.
    Run(usize),
    /// Run the selected row, as Enter does.
    Submit,
}

#[derive(Debug, Default)]
pub(super) struct State {
    pub(super) open: bool,
    studio: bool,
    pub(super) query: String,
    /// The catalog, then rows made from this query.
    items: Vec<Command>,
    catalog: usize,
    hidden_names: Vec<String>,
    hidden_query: bool,
    /// Ranked indexes into `items`, in every category.
    hits: Vec<usize>,
    /// The hits in the filtered category.
    results: Vec<usize>,
    /// The category chip; None shows all.
    pub(super) filter: Option<Category>,
    /// The selected position in `results`.
    selected: usize,
    scroll_offset: f32,
    viewport_height: f32,
    /// Names of recently run commands, newest first.
    recent: Vec<String>,
    /// How many leading hits are the Start here group.
    start_here: usize,
}

impl State {
    pub(super) fn reveals_section(&self, action: &Action) -> bool {
        if !self.open {
            return false;
        }
        let command = match action {
            Action::Run(index) => self.items.get(*index),
            Action::Submit => self.current(),
            _ => None,
        };
        command.is_some_and(|command| match &command.run {
            Run::MolecularProperties => true,
            Run::Send(messages) => messages.iter().any(|message| {
                matches!(
                    message,
                    Message::Canvas(Edit::BeginTransform(_))
                        | Message::Mapping(super::reaction_mapping::Action::Open)
                )
            }),
            _ => false,
        })
    }

    pub(super) fn current(&self) -> Option<&Command> {
        self.results
            .get(self.selected)
            .and_then(|i| self.items.get(*i))
    }
    /// The command that a Run or Submit runs.
    pub(super) fn to_run(&self, action: &Action) -> Option<&Command> {
        match action {
            Action::Run(index) => self.items.get(*index),
            Action::Submit => self.current(),
            _ => None,
        }
    }
    #[cfg(test)]
    pub(super) fn ranked(&self) -> Vec<&Command> {
        self.results
            .iter()
            .filter_map(|i| self.items.get(*i))
            .collect()
    }
    /// The commands built on opening, without this query's extra rows.
    pub(super) fn catalog(&self) -> &[Command] {
        self.items.get(..self.catalog).unwrap_or_default()
    }
    fn query(&self) -> &str {
        self.query.trim().trim_start_matches(':').trim()
    }
    /// The rows under the Start here heading; a category chip hides the
    /// headings.
    fn start_here(&self) -> usize {
        if self.filter.is_none() {
            self.start_here
        } else {
            0
        }
    }
    /// Where a row starts in the list, below the headings before it. The
    /// first row under a heading counts from the heading, to reveal both.
    fn row_top(&self, position: usize) -> f32 {
        let start = self.start_here();
        let headings = match start {
            0 => 0,
            _ => usize::from(position > 0) + usize::from(position > start),
        };
        position as f32 * (ROW_HEIGHT + ROW_SPACING)
            + headings as f32 * (HEADING_HEIGHT + ROW_SPACING)
    }
    /// Counts for the four command groups; the Keys count comes from the registry.
    fn categories(&self) -> Vec<(Category, usize)> {
        Category::ALL
            .into_iter()
            .filter(|category| {
                matches!(
                    category,
                    Category::Insert | Category::Edit | Category::View | Category::File
                )
            })
            .map(|category| {
                let count = self
                    .hits
                    .iter()
                    .filter(|i| self.in_category(**i, category))
                    .count();
                (category, count)
            })
            .collect()
    }
    fn in_category(&self, index: usize, category: Category) -> bool {
        self.items.get(index).is_some_and(|command| match category {
            Category::Insert => matches!(command.category, Category::Insert | Category::Tool),
            Category::Edit => matches!(
                command.category,
                Category::Edit | Category::Atom | Category::Bond | Category::Analyze
            ),
            _ => command.category == category,
        })
    }
    /// Show one category's hits, or all of them when it has none.
    fn set_filter(&mut self, filter: Option<Category>) {
        self.filter = filter.filter(|f| {
            FILTERS.contains(&Some(*f)) || self.hits.iter().any(|i| self.in_category(*i, *f))
        });
        self.results = (self.hits.iter().copied())
            .filter(|i| self.filter.is_none_or(|f| self.in_category(*i, f)))
            .collect();
        self.selected = 0;
        self.scroll_offset = 0.;
    }
}

/// Global palette shortcuts; `:` remains a character shortcut outside text fields.
pub(super) fn is_shortcut(key: &Key, modifiers: Modifiers) -> bool {
    matches!(key, Key::Character(c)
        if (modifiers == Modifiers::COMMAND && c.eq_ignore_ascii_case("k"))
            || (modifiers == Modifiers::COMMAND | Modifiers::SHIFT
                && c.eq_ignore_ascii_case("p")))
}

pub(super) fn shortcut_keys() -> String {
    shortcuts::keys(Modifiers::COMMAND, "K")
}

/// Keys the palette takes before its search field: closing, filtering and
/// moving.
pub(super) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    if super::help::is_shortcut(key, modifiers) {
        return Some(Message::ToggleHelp);
    }
    if is_shortcut(key, modifiers) {
        return Some(Message::Commands(Action::FocusSearch));
    }
    if matches!(key, Key::Named(Named::Escape)) {
        return Some(Message::Commands(Action::Close));
    }
    if matches!(key, Key::Named(Named::F6))
        && (modifiers.is_empty() || modifiers == Modifiers::SHIFT)
    {
        return Some(Message::Commands(Action::FocusActions(modifiers.shift())));
    }
    if matches!(key, Key::Named(Named::Tab))
        && !(modifiers.control() || modifiers.alt() || modifiers.logo())
    {
        let step = if modifiers.shift() { -1 } else { 1 };
        return Some(Message::Commands(Action::Cycle(step)));
    }
    if !modifiers.is_empty() {
        return None;
    }
    let step = match key {
        Key::Named(Named::ArrowUp) => -1,
        Key::Named(Named::ArrowDown) => 1,
        Key::Named(Named::PageUp) => -PAGE,
        Key::Named(Named::PageDown) => PAGE,
        Key::Named(Named::Home) => isize::MIN,
        Key::Named(Named::End) => isize::MAX,
        _ => return None,
    };
    Some(Message::Commands(Action::Move(step)))
}

/// What a command acts on: the selection, else the keyboard hotspot or the
/// atom or bond under the pointer.
#[derive(Debug, Default)]
struct Target {
    atoms: Vec<u64>,
    bonds: Vec<(u64, u64)>,
    pointed: bool,
}

#[cfg(test)]
thread_local! {
    static TARGET_QUERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Target {
    fn atom(&self) -> Option<u64> {
        match (self.atoms.as_slice(), self.bonds.is_empty()) {
            ([id], true) => Some(*id),
            _ => None,
        }
    }
    fn bond(&self) -> Option<(u64, u64)> {
        match (self.bonds.as_slice(), self.atoms.len()) {
            ([bond], 2) => Some(*bond),
            _ => None,
        }
    }
    fn ids(&self) -> Vec<u64> {
        self.atoms.clone()
    }
}

impl App {
    fn keyboard_target(&self) -> bool {
        self.tool.selects() && self.tab.keyboard_drawing.active()
    }

    fn command_target(&self) -> Target {
        #[cfg(test)]
        TARGET_QUERIES.with(|count| count.set(count.get() + 1));

        if self.active_is_studio3d() || self.selected_model_view().is_some() {
            return Target::default();
        }
        let doc = &self.tab.doc;
        let selected = &self.tab.selected;
        if !selected.is_empty() {
            // Sets answer membership only. Keep the selection's atom order and
            // duplicates, and the document's bond order, as the original query did.
            let atoms: HashSet<_> = doc.atoms.iter().map(|atom| atom.id).collect();
            let ids: HashSet<_> = selected.iter().copied().collect();
            return Target {
                atoms: selected
                    .iter()
                    .copied()
                    .filter(|id| atoms.contains(id))
                    .collect(),
                bonds: doc
                    .bonds
                    .iter()
                    .filter(|bond| ids.contains(&bond.a) && ids.contains(&bond.b))
                    .map(|bond| (bond.a, bond.b))
                    .collect(),
                pointed: false,
            };
        }
        let pointed = if self.keyboard_target() {
            match self.tab.keyboard_drawing.target() {
                Hotspot::Atom(id) => (Some(id), None),
                Hotspot::Bond(a, b) => (None, Some((a, b))),
                Hotspot::Blank(_) => (None, None),
            }
        } else {
            self.hovered_target()
        };
        match pointed {
            (Some(id), _) => Target {
                atoms: vec![id],
                pointed: true,
                ..Target::default()
            },
            (_, Some((a, b))) => Target {
                atoms: vec![a, b],
                bonds: vec![(a, b)],
                pointed: true,
            },
            _ => Target::default(),
        }
    }

    fn command_target_hint(&self, target: &Target) -> String {
        if self.active_is_studio3d() {
            return "3D Studio commands".into();
        }
        if self.selected_model_view().is_some() {
            return "Acts on the selected 3D view".into();
        }
        if !self.tab.selected.is_empty() {
            let count = self.tab.selected.len();
            return format!(
                "Acts on {count} selected object{}",
                if count == 1 { "" } else { "s" }
            );
        }
        if let Some((a, b)) = target.bond() {
            return format!("Acts on bond {a}–{b} (pointed)");
        }
        if let Some(atom) = target.atom().and_then(|id| self.tab.doc.atom(id)) {
            return format!("Acts on {} #{} (pointed)", atom.element, atom.id);
        }
        "Choose a command to run".into()
    }

    /// Why a command cannot run now; the palette shows it greyed with this.
    pub(super) fn command_unavailable(&self, command: &Command) -> Option<&'static str> {
        if self.commands.studio != self.active_is_studio3d() {
            return Some("The active workspace changed. Reopen search.");
        }
        if self.selected_model_view().is_some()
            && command.need == Need::Selection
            && !matches!(&command.run, Run::Send(messages) if messages.iter().all(|message| matches!(message,
                Message::Delete
                    | Message::Models3d(_)
                    | Message::Optimization(_)
                    | Message::Transform(reshiki::editing::Transform::Rotate(_) | reshiki::editing::Transform::TiltX(_) | reshiki::editing::Transform::TiltY(_))
            )))
        {
            return Some("Select the 2D drawing to use this command");
        }
        self.need_unavailable(command.need, &self.command_target())
    }

    /// Whether this message runs a palette command, from the palette or
    /// from Help, that cannot run now. The update gates refuse it before
    /// they commit or cancel a live editing draft.
    pub(super) fn runs_unavailable_command(&self, message: &Message) -> bool {
        let command = match message {
            Message::Commands(Action::Run(index)) if self.commands.open => {
                self.commands.items.get(*index)
            }
            Message::Commands(Action::Submit) if self.commands.open => self.commands.current(),
            Message::Help(super::help::Action::Run(index)) if self.help_open => {
                self.help.command(*index)
            }
            _ => None,
        };
        command.is_some_and(|c| self.command_unavailable(c).is_some())
    }

    // Commands with the same requirement share a check for this target only.
    // Running a command still checks the live selection again.
    fn cached_unavailable(
        &self,
        need: Need,
        target: &Target,
        cache: &mut HashMap<Need, Option<&'static str>>,
    ) -> Option<&'static str> {
        *cache
            .entry(need)
            .or_insert_with(|| self.need_unavailable(need, target))
    }

    fn need_unavailable(&self, need: Need, target: &Target) -> Option<&'static str> {
        let selection_unavailable = || {
            self.tab
                .selected
                .is_empty()
                .then_some("Select something first")
        };
        if self.selected_model_view().is_some()
            && matches!(
                need,
                Need::IonicBond
                    | Need::ChargedRing
                    | Need::RingFill
                    | Need::Purpose
                    | Need::MakeCycle
                    | Need::DefineEquipment
            )
        {
            return Some("Select the 2D drawing to use this command");
        }
        match need {
            Need::Nothing => None,
            Need::Blocked(reason) => Some(reason),
            Need::Selection => selection_unavailable(),
            Need::StudioSource if !self.can_open_model_in_studio() => {
                Some("Finish the current edit or calculation first")
            }
            Need::StudioSource => self
                .selected_model()
                .is_none()
                .then_some("Select one molecule or model first"),
            Need::LastingLayout => {
                (self.alignment_count() < 2).then_some("Select at least two objects")
            }
            Need::Layout => self
                .selected_layout()
                .is_none()
                .then_some("Select a lasting layout"),
            Need::ObjectOrder => (!super::object_toolbar::Command::Layer(true).enabled(self, 0))
                .then_some("Select graphics or bonds"),
            Need::Callout => self
                .callout_target()
                .is_none()
                .then_some("Select a callout target"),
            Need::DefineEquipment => {
                if self.tab.busy || !self.updates.idle() {
                    Some("Wait for the current task to finish")
                } else if self.tab.drawing_edit_active() {
                    Some("Finish the current edit first")
                } else {
                    let selected = self.tab.doc.expand_groups(&self.tab.selected);
                    self.tab
                        .doc
                        .graphics
                        .iter()
                        .filter(|g| {
                            selected.contains(&g.id)
                                && reshiki::graphics::GraphicKind::DRAWABLE.contains(&g.kind)
                        })
                        .find_map(reshiki::equipment::authoring::stroke_problem)
                        .or_else(|| {
                            (!self.can_define_equipment())
                                .then_some("Select plain vector shapes for a piece")
                        })
                }
            }
            Need::Equipment => (!self.pieces_selected()).then_some("Select equipment first"),
            Need::EquipmentInDrawing => {
                (!self.has_equipment()).then_some("Add equipment to the drawing first")
            }
            Need::CopyEquipmentPartsList => {
                if self.clipboard_working() {
                    Some("A clipboard operation is already in progress")
                } else {
                    (!self.has_equipment()).then_some("Add equipment to the drawing first")
                }
            }
            Need::EquipmentClips => (self.tab.selected.len() < 2
                || reshiki::equipment::solve::unclipped(&self.tab.doc, &self.tab.selected) == 0)
                .then_some("Select equipment with unclipped joints"),
            Need::MakeCycle => (self.selected_cycle().is_some()
                || self.cycle_part_selected()
                || self.alignment_count() < 2)
                .then_some("Select at least two objects outside a cycle"),
            Need::CyclePart => (self.selected_cycle().is_some() || !self.cycle_part_selected())
                .then_some("Select a part of a cycle"),
            Need::Cycle => self
                .selected_cycle()
                .is_none()
                .then_some("Select a catalytic cycle"),
            Need::CycleStep => self
                .cycle_step()
                .is_none()
                .then_some("Select a cycle with steps"),
            Need::Panel => self
                .selected_panels()
                .next()
                .is_none()
                .then_some("Select a panel"),
            Need::GraphicFill => (!self.graphic_panel_visible() || !self.graphic_fill_controls())
                .then_some("Select a closed shape"),
            Need::RingFill => (self.tab.doc.ring_fills.is_empty()
                || !self.selected_ring_fills().iter().any(Option::is_some))
            .then_some("Select a filled ring"),
            Need::Purpose => (!self
                .tab
                .selected
                .iter()
                .any(|id| reshiki::purpose::of(&self.tab.doc, *id).is_some()))
            .then_some("Select a molecule or arrow"),
            Need::EnergyProfile => self
                .selected_energy_profile()
                .is_none()
                .then_some("Select an energy profile"),
            Need::ReactionPreview => (!self.reaction_arrow().is_some_and(|id| {
                self.tab.doc.arrows.iter().any(|a| {
                    a.id == id
                        && a.purpose.is_chemistry()
                        && reshiki::arrows::Preset::from_kind(&a.kind)
                            .reaction_role_refusal()
                            .is_none()
                })
            }))
            .then_some("Select one reaction arrow"),
            Need::XtbScheme if !self.xtb_scheme_selection() => {
                Some("Select two or more consecutive reaction arrows")
            }
            Need::XtbScheme => (!self.xtb_can_open_scheme())
                .then_some("Wait for the current calculation to finish"),
            Need::XtbReaction => super::xtb::unavailable()
                .or_else(|| {
                    (self.tab.busy || self.xtb_running())
                        .then_some("Wait for the current task to finish")
                })
                .or_else(|| {
                    self.xtb_review_target()
                        .is_none()
                        .then_some("Select one reaction arrow or use a drawing with one reaction")
                }),
            Need::ReactionReady => (!self.reaction_arrow().is_some_and(|arrow| {
                self.tab
                    .doc
                    .reactions
                    .iter()
                    .any(|r| r.arrow == arrow && r.ready())
            }))
            .then_some("Select one arrow with assigned reaction roles"),
            Need::ReactionColors => self
                .reaction_colors()
                .is_none()
                .then_some("Color a reaction by origin first"),
            Need::Arrow => (!self.arrow_panel_visible()).then_some("Select an arrow"),
            Need::ArrowBody => (!self.arrow_panel_visible() || !self.arrow_body_controls())
                .then_some("Select an arrow with body styles"),
            Need::MakeArc => (!self.can_make_arc()).then_some("Select a free arrow without a bend"),
            Need::TextBoxes => (!self.selected_text_boxes()).then_some("Select a text box first"),
            Need::Resizable if self.selected_model_view().is_some() => {
                Some("Drag a corner of the 3D view to resize it")
            }
            Need::Flippable if self.selected_model_view().is_some() => {
                Some("Select the 2D drawing to flip it")
            }
            Need::Resizable => selection_unavailable().or_else(|| {
                let ids = self
                    .tab
                    .doc
                    .expand_abbreviation_selection(&self.tab.selected);
                (ids.iter()
                    .any(|id| reshiki::models3d::hides(&self.tab.doc, *id)))
                .then_some(super::numeric_transforms::RESIZE_SHOWN_IN_3D)
            }),
            Need::Flippable => selection_unavailable().or_else(|| {
                reshiki::models3d::refusal(&self.tab.doc, &self.tab.selected, "flip")
                    .map(|_| "Switch to 2D to flip the drawing")
            }),
            Need::Molecule => self
                .tab
                .doc
                .atoms
                .is_empty()
                .then_some("Draw a molecule first"),
            Need::Bond => target
                .bonds
                .is_empty()
                .then_some("Select or point at a bond first"),
            Need::IonicBond => reshiki::ionic::eligible_bonds(&self.tab.doc, &self.tab.selected)
                .is_empty()
                .then_some("Select an eligible metal–heteroatom single bond first"),
            Need::ChargedRing => {
                reshiki::aromatic::charge_circle(&self.tab.doc, &self.tab.selected)
                    .is_none()
                    .then_some("Select one charged, non-fused ring with an aromatic circle")
            }
            Need::Atom => target
                .atoms
                .is_empty()
                .then_some("Select or point at an atom first"),
            Need::OneAtom => target
                .atom()
                .is_none()
                .then_some("Select or point at one atom first"),
            Need::NmrReport => (!self.nmr_has_report()).then_some("Predict NMR first"),
        }
    }

    pub(super) fn commands_action(&mut self, action: Action) -> Task<Message> {
        // Filter switching also works from Keys, whose state preserves registry
        // indexes and the existing contextual command gates.
        match action {
            Action::FocusSearch => {
                return if self.commands.open {
                    iced::widget::operation::focus(SEARCH)
                } else {
                    Task::none()
                };
            }
            Action::FocusActions(backwards) => {
                return if self.commands.open || self.help_open {
                    focus::cycle(backwards)
                } else {
                    Task::none()
                };
            }
            Action::Filter(filter) => return self.palette_filter(filter),
            Action::Cycle(step) => {
                let active = if self.help_open {
                    Some(Category::Keys)
                } else {
                    self.commands.filter
                };
                let at = FILTERS
                    .iter()
                    .position(|filter| *filter == active)
                    .unwrap_or(0) as isize;
                let next = (at + step).rem_euclid(FILTERS.len() as isize) as usize;
                return self.palette_filter(FILTERS.get(next).copied().flatten());
            }
            Action::Open => {
                self.help_open = false;
                self.palette = None;
                self.context_menu = None;
                let (items, hidden_names) = catalog::for_palette(self);
                let studio = self.active_is_studio3d();
                let state = &mut self.commands;
                state.open = true;
                state.studio = studio;
                state.query.clear();
                state.filter = None;
                state.viewport_height = 0.;
                state.catalog = items.len();
                state.items = items;
                state.hidden_names = hidden_names;
                self.rank_commands();
                return iced::widget::operation::focus(SEARCH);
            }
            Action::Close => {
                self.commands.open = false;
                self.help_open = false;
            }
            _ if !self.commands.open => {}
            Action::Query(query) => {
                self.commands.query = query;
                self.rank_commands();
                return scroll_to_top();
            }
            Action::Move(step) => {
                let state = &mut self.commands;
                let last = state.results.len().saturating_sub(1);
                state.selected = state.selected.saturating_add_signed(step).min(last);
                if state.viewport_height == 0. {
                    return Task::none();
                }
                let offset = row_scroll_offset(state);
                if offset == state.scroll_offset {
                    return Task::none();
                }
                state.scroll_offset = offset;
                return iced::widget::operation::scroll_to(
                    RESULTS,
                    iced::widget::operation::AbsoluteOffset { x: 0., y: offset },
                );
            }
            Action::Scrolled(viewport) => {
                self.commands.scroll_offset = viewport.absolute_offset().y;
                self.commands.viewport_height = viewport.bounds().height;
            }
            Action::Run(index) => {
                let state = &mut self.commands;
                if let Some(position) = state.results.iter().position(|i| *i == index) {
                    // The clicked row shows why it cannot run.
                    state.selected = position;
                }
                if let Some(command) = self.commands.items.get(index).cloned() {
                    let task = self.run_command(command);
                    // A clicked row takes focus; while the palette stays open
                    // because the command cannot run, typing stays in the search.
                    return if self.commands.open {
                        Task::batch([task, iced::widget::operation::focus(SEARCH)])
                    } else {
                        task
                    };
                }
            }
            Action::Submit => {
                if let Some(command) = self.commands.current().cloned() {
                    return self.run_command(command);
                }
            }
        }
        Task::none()
    }

    /// Rank the catalog for the query, favoring commands for the target.
    pub(super) fn rank_commands(&mut self) {
        let typed = self.commands.query().to_owned();
        let extra = catalog::parameterised(self, &typed);
        let hidden_tilt = !self.show_tilt() && extra.as_ref().is_some_and(Command::is_tilt);
        let state = &mut self.commands;
        state.hidden_query = hidden_tilt
            || state.hidden_names.iter().any(|name| {
                let mut words = typed.trim_end_matches(['.', '…']).split_whitespace();
                name.trim_end_matches('…').split_whitespace().all(|word| {
                    words
                        .next()
                        .is_some_and(|typed| word.eq_ignore_ascii_case(typed))
                }) && words.next().is_none()
            });
        if state.hidden_query {
            // No selected row for Enter, including after a filter change.
            state.items.truncate(state.catalog);
            state.start_here = 0;
            state.hits.clear();
            state.set_filter(state.filter);
            return;
        }
        let target = self.command_target();
        let boost = |category: Category| match category {
            Category::Bond if !target.bonds.is_empty() => 30,
            Category::Atom if target.atom().is_some() => 30,
            Category::Insert if target.atom().is_some() => 20,
            Category::Insert | Category::Tool if target.atoms.is_empty() => 10,
            _ => 0,
        };
        let prefer_selection = !typed.is_empty() && !self.tab.selected.is_empty();
        let use_outcome_titles = super::xtb::can_calculate()
            && prefer_selection
            && !reshiki::editing::ELEMENTS.contains(&typed.as_str());
        let normalized = search::normalize_spelling(&typed);
        let normalized = (normalized != typed).then_some(normalized.as_str());
        let mut availability = HashMap::new();
        let mut is_blocked = |need| {
            self.cached_unavailable(need, &target, &mut availability)
                .is_some()
        };
        // A blocked scale or flip keeps its explanation first, followed by the
        // explicit display switch. Only one whole model can use that switch.
        let display_recovery = extra
            .as_ref()
            .or_else(|| {
                self.commands.catalog().iter().find(|command| {
                    command.need == Need::Flippable
                        && !typed.is_empty()
                        && (search::in_name_or_keys(*command, &typed)
                            || normalized
                                .is_some_and(|query| search::in_name_or_keys(*command, query)))
                })
            })
            .filter(|command| {
                matches!(command.need, Need::Resizable | Need::Flippable)
                    && is_blocked(command.need)
                    && self.selected_model().is_some()
            })
            .map(|command| command.name.clone());
        let blocked: Vec<bool> = (self.commands.catalog().iter())
            .map(|c| is_blocked(c.need))
            .collect();
        let state = &self.commands;
        let catalog = state.catalog();
        // (score, index, tier): an exact alias or recent command, then name or
        // key matches, then the rest. With no recent commands yet, Start here
        // takes their place.
        let lead: Vec<&str> = match state.recent.as_slice() {
            [] if state.studio => vec![
                "Import structure…",
                "Build",
                "Measure",
                "Compute",
                "Save structure",
            ],
            [] => START_HERE.to_vec(),
            recent => recent.iter().map(String::as_str).collect(),
        };
        let mut scored: Vec<(u32, usize, u8)> = if typed.is_empty() {
            catalog
                .iter()
                .zip(&blocked)
                .enumerate()
                .map(|(i, (command, blocked))| {
                    let recent = lead.iter().position(|name| *name == command.name);
                    match recent {
                        Some(age) => {
                            let score = if *blocked { 500 } else { 1000 };
                            (score - age as u32, i, 2)
                        }
                        None => (boost(command.category), i, 0),
                    }
                })
                .collect()
        } else {
            let score_query = |command: &Command, query: &str| {
                if command.aliases.contains(&query) {
                    return Some((2, 10_000));
                }
                if catalog::github_word(command, query) {
                    return Some((2, 9_000));
                }
                // A drawing or repository known on GitHub whose name
                // has a word starting with the query comes first; for one
                // or two letters, after every command instead.
                if catalog::github_place(&command.name) {
                    if query.chars().count() <= 2 {
                        return search::score(command, query).map(|_| (0, 0));
                    }
                    let lower = query.to_lowercase();
                    let word = (command.name.rsplit(": ").next().unwrap_or_default())
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|word| word.to_lowercase().starts_with(&lower));
                    if word {
                        return Some((2, 8_500));
                    }
                }
                let keyword = query.chars().count() >= 2
                    && !query.eq_ignore_ascii_case("template")
                    && match &command.run {
                        Run::Template(index, _) => {
                            self.templates.library.get(*index).is_some_and(|template| {
                                template
                                    .keywords
                                    .iter()
                                    .any(|keyword| keyword.eq_ignore_ascii_case(query))
                            })
                        }
                        _ => false,
                    };
                // An outcome title lets a selection's calculation compete with
                // tools whose labels overlap its subject or abbreviation.
                let alternate = use_outcome_titles
                    .then_some(command.search_title)
                    .flatten()
                    .map(|title| {
                        let mut alternate = command.clone();
                        alternate.name = title.into();
                        alternate
                    });
                let score = if keyword {
                    let mut exact = command.clone();
                    exact.name = query.into();
                    search::score(&exact, query)
                } else {
                    search::score(command, query)
                }
                .max(alternate.as_ref().and_then(|c| search::score(c, query)))?;
                let tier = (keyword
                    || search::in_name_or_keys(command, query)
                    || alternate
                        .as_ref()
                        .is_some_and(|c| search::in_name_or_keys(c, query)))
                    as u8;
                Some((tier, score + boost(command.category)))
            };
            catalog
                .iter()
                .enumerate()
                .filter_map(|(i, command)| {
                    let (tier, score) = score_query(command, &typed)
                        .max(normalized.and_then(|query| score_query(command, query)))?;
                    Some((score, i, tier))
                })
                .collect()
        };
        // Catalog order puts direct actions before templates and examples, so
        // a repeated built-in title keeps the direct action. Saved templates
        // always stay: they may hold a different structure under the same
        // name, and their rows name the collection.
        let mut names = std::collections::HashSet::new();
        scored.retain(|(_, i, _)| {
            catalog.get(*i).is_some_and(|c| {
                matches!(&c.run, Run::Template(_, id) if !id.starts_with("builtin:"))
                    || names.insert(c.name.clone())
            })
        });
        // An exact alias ranks first even when it cannot run, to say why.
        // Recent commands stay above the rest, with available ones first.
        scored.sort_by_key(|&(score, i, tier)| {
            let late = tier < 2 && blocked.get(i).copied().unwrap_or(false);
            let command = catalog.get(i);
            let is = |name: &str| command.is_some_and(|c| c.name.eq_ignore_ascii_case(name));
            // The command named exactly, then the matches that act on the
            // selection.
            let named = is(&typed) || normalized.is_some_and(is);
            let selection = prefer_selection
                && tier == 1
                && !late
                && command.is_some_and(|c| !matches!(c.need, Need::Nothing | Need::Blocked(_)));
            // An exact typed name wins a tie with an exact normalized name.
            let exact = normalized.is_some() && is(&typed);
            (
                Reverse(tier),
                late,
                !named,
                !selection,
                Reverse(score),
                !exact,
                i,
            )
        });
        let best = scored.iter().map(|(score, ..)| *score).max().unwrap_or(0);
        // Offer insertion after the leading rows that can run.
        let mut split = scored
            .iter()
            .take_while(|(_, i, tier)| *tier == 2 || !blocked.get(*i).copied().unwrap_or(false))
            .count();
        let start_here = if typed.is_empty() && state.recent.is_empty() {
            scored.iter().filter(|(.., tier)| *tier == 2).count()
        } else {
            0
        };
        // A command word with a value is what was meant, not a name.
        let named = extra.is_none();
        let mut rows = vec![];
        if let Some(command) = extra {
            rows.push((true, command));
        }
        if !state.studio && !typed.is_empty() && best < STRONG && named {
            if reshiki::chemistry::smiles::parse(&typed).is_ok() {
                rows.push((
                    false,
                    Command::new(
                        format!("Insert SMILES {typed}"),
                        Category::Insert,
                        "Insert the structure this SMILES describes",
                        "",
                        Run::Smiles(typed.clone()),
                    ),
                ));
            }
            rows.push((
                false,
                Command::new(
                    format!("Insert structure named “{typed}”"),
                    Category::Insert,
                    "Convert the chemical name to a structure and insert it",
                    "",
                    Run::Name(typed),
                ),
            ));
        }
        // Explicit value rows stay first, including their refusal reason.
        let rows: Vec<_> = rows
            .into_iter()
            .map(|(first, c)| (first, is_blocked(c.need), c))
            .collect();
        let state = &mut self.commands;
        state.items.truncate(state.catalog);
        state.start_here = start_here;
        state.hits = scored.into_iter().map(|(_, i, _)| i).collect();
        for (first, blocked, command) in rows {
            if !names.insert(command.name.clone()) {
                continue;
            }
            let index = state.items.len();
            state.items.push(command);
            let at = match (first, blocked) {
                (true, _) => 0,
                (false, true) => state.hits.len(),
                _ => split,
            };
            split += usize::from(!blocked);
            state.hits.insert(at, index);
        }
        if let Some(blocked) = display_recovery
            && let Some(recovery) = state
                .catalog()
                .iter()
                .position(|command| command.name == "Show as 2D drawing")
        {
            state.hits.retain(|index| *index != recovery);
            if let Some(at) = state.hits.iter().position(|index| {
                state
                    .items
                    .get(*index)
                    .is_some_and(|command| command.name == blocked)
            }) {
                let index = state.hits.remove(at);
                state.hits.insert(0, index);
                state.hits.insert(1, recovery);
            }
        }
        let filter = state.filter;
        state.set_filter(filter);
    }

    pub(super) fn run_command(&mut self, command: Command) -> Task<Message> {
        if let Some(reason) = self.command_unavailable(&command) {
            if matches!(&command.run, Run::Send(messages) if matches!(messages.as_slice(),
                [Message::Xtb(super::xtb::Action::Entry(_))]))
            {
                self.xtb_show_selection_hint();
            } else {
                self.status = reason.into();
                self.error = true;
            }
            return Task::none();
        }
        let state = &mut self.commands;
        state.open = false;
        // Help runs commands before the palette has built its catalog; only
        // a query's own rows stay out of the recent list.
        let named = |list: &[Command]| list.iter().any(|c| c.name == command.name);
        let extra = state.items.get(state.catalog..).unwrap_or_default();
        if named(state.catalog()) || !named(extra) {
            state.recent.retain(|name| *name != command.name);
            state.recent.insert(0, command.name.clone());
            state.recent.truncate(RECENT);
        }
        // A pending Move & attach would take over template placement.
        if !matches!(command.run, Run::Send(_) | Run::MolecularProperties)
            && self.tab.joining.is_some()
        {
            self.cancel_join();
        }
        let target = self.command_target();
        let explicit = self.keyboard_target();
        match command.run {
            Run::Send(messages) => {
                if command.need == Need::Molecule {
                    self.select_molecule(&target);
                }
                let mut tasks = vec![];
                for message in messages {
                    tasks.push(self.update(message));
                }
                Task::batch(tasks)
            }
            Run::MolecularProperties => self.show_molecular_properties(),
            Run::Bond(preset) => {
                if target.bonds.is_empty() {
                    return self.update(Message::Tool(super::palettes::bond_tool(preset)));
                }
                self.select_target(&target);
                self.update(Message::ApplyBondPreset(preset))
            }
            Run::OnBonds(message) | Run::OnAtoms(message) => {
                self.select_target(&target);
                self.update(message)
            }
            Run::AtomKey(key) => match target.atom() {
                Some(id) => self.context_key_resolved(key, Some(id), None, explicit, false),
                None => Task::none(),
            },
            Run::Element(symbol) => match target.atom() {
                Some(id) => {
                    self.label_atom(id, symbol, Mode::Auto);
                    Task::none()
                }
                None => self.update(Message::Element(symbol.into())),
            },
            Run::Group(label) => {
                match target.atom() {
                    Some(id) => self.label_atom(id, &label, Mode::Group),
                    None => {
                        // A lone group at the center: one carbon, labeled as the
                        // group hotkey labels an atom, committed as one step.
                        let mut doc = self.tab.doc.clone();
                        let id = doc.add_atom("C", self.tab.camera.center);
                        let result = reshiki::hotkeys::label_edit(&doc, id, &label, Mode::Group)
                            .map(|(doc, id)| (doc, vec![id]));
                        if self.commit_hotkey(result, &format!("{label} added")) {
                            self.tab.labels_dirty = true;
                        }
                    }
                }
                Task::none()
            }
            Run::Ring(ring) => self.insert_ring(ring, &target, explicit),
            Run::Template(index, id) => {
                // The library may have changed since the palette opened.
                let Some(index) = self.template_index(index, &id) else {
                    self.status = "That template is no longer in the library".into();
                    self.error = true;
                    return Task::none();
                };
                let anchor = self.insert_point(&target);
                self.insert_template(index);
                self.edit(Edit::Template(anchor, None));
                self.tool = crate::canvas::Tool::Select;
                self.templates.active = false;
                Task::none()
            }
            Run::SetCharge(charge) => {
                let Some(atom) = target.atom().and_then(|id| self.tab.doc.atom(id)) else {
                    return Task::none();
                };
                let delta = charge - atom.charge;
                self.tab.selected = vec![atom.id];
                self.update(Message::Charge(delta))
            }
            Run::Name(name) => {
                self.imports.kind = super::import::InputKind::Name;
                let _ = self.update(Message::Naming(super::naming::Action::Name(name)));
                self.update(Message::Naming(super::naming::Action::InsertName))
            }
            Run::Smiles(smiles) => {
                self.imports.kind = super::import::InputKind::Structure;
                self.imports.set_text(&smiles);
                self.update(Message::InsertInput)
            }
            Run::SaveAs(name) if self.active_is_studio3d() => {
                self.save_studio3d_document(true, Some(name))
            }
            Run::SaveAs(name) => self.save_drawing_named(name),
            Run::OpenNamed(name) => self.open_drawing_named(name),
            Run::SaveAndClose => {
                if self.dirty() {
                    // The save dialog's Save answer: close once the save succeeds.
                    self.pending = Some(Pending::CloseTab(self.tab.id));
                    return self.update(Message::Save);
                }
                self.update(Message::Tabs(super::tabs::Action::Close(None)))
            }
            Run::DiscardAndClose => {
                if self.file_io.saving {
                    // Closing keeps its own barrier for a save in progress.
                    return self.update(Message::Tabs(super::tabs::Action::Close(None)));
                }
                if self.dirty() {
                    // The save dialog's Don't Save answer.
                    self.pending = Some(Pending::CloseTab(self.tab.id));
                    return self.update(Message::Discard);
                }
                self.update(Message::Tabs(super::tabs::Action::Close(None)))
            }
            Run::CloseWindow => iced::window::latest().then(|window| match window {
                Some(id) => Task::done(Message::Close(id)),
                None => Task::none(),
            }),
        }
    }

    /// The template with this identity, preferably still at `index`.
    fn template_index(&self, index: usize, id: &str) -> Option<usize> {
        let library = &self.templates.library;
        if library.get(index).is_some_and(|t| t.id == id) {
            return Some(index);
        }
        library.iter().position(|t| t.id == id && !id.is_empty())
    }

    /// Analysis acts on the selection, or on the whole pointed molecule.
    fn select_molecule(&mut self, target: &Target) {
        if !target.pointed {
            return;
        }
        let atoms: Vec<_> = self.tab.doc.atoms.iter().map(|a| a.id).collect();
        if let Some(molecule) = reshiki::editing::groups(&self.tab.doc, &atoms)
            .into_iter()
            .find(|group| target.atoms.iter().any(|id| group.contains(id)))
        {
            self.tab.selected = molecule;
        }
    }

    /// A pointed target becomes the selection, as contextual keys select it.
    fn select_target(&mut self, target: &Target) {
        if target.pointed {
            self.tab.selected = target.ids();
            // A Cp ring's line stays picked, so Delete keeps its end atoms.
            self.tab.selected_bond = target
                .bond()
                .filter(|&(a, b)| ring_contacts(&self.tab.doc, a, b).is_some())
                .map(|bond| (bond, self.tab.file_epoch));
        }
    }

    fn label_atom(&mut self, id: u64, label: &str, mode: Mode) {
        let result = reshiki::hotkeys::label_edit(&self.tab.doc, id, label, mode)
            .map(|(doc, id)| (doc, vec![id]));
        if self.commit_hotkey(result, &format!("{label} applied")) {
            self.tab.labels_dirty = true;
        }
    }

    /// Where an insertion goes: the target atom, the target bond's middle, or
    /// the center of the view.
    fn insert_point(&self, target: &Target) -> Point {
        let position = |id| self.tab.doc.atom(id).map(|a| a.position);
        if let Some(point) = target.atom().and_then(position) {
            return point;
        }
        if let Some((a, b)) = target.bond()
            && let (Some(a), Some(b)) = (position(a), position(b))
        {
            return Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.);
        }
        self.tab.camera.center
    }

    /// Attach with the ring hotkey where there is one, as pressing it over
    /// the target does; otherwise place as the ring tool does at that point.
    fn insert_ring(&mut self, ring: Ring, target: &Target, explicit: bool) -> Task<Message> {
        let (atom_key, bond_key) = ring.keys();
        if let (Some(id), Some(key)) = (target.atom(), atom_key) {
            return self.context_key_resolved(key, Some(id), None, explicit, false);
        }
        if let (Some(bond), Some(key)) = (target.bond(), bond_key) {
            return self.context_key_resolved(key, None, Some(bond), explicit, false);
        }
        let anchor = self.insert_point(target);
        let before = self.tab.doc.clone();
        match ring {
            Ring::Size(size, aromatic) => self.place_ring(anchor, None, size, aromatic, before),
            Ring::Preset(preset) => {
                self.place_ring_preset(preset, anchor, None, false, false, before)
            }
        }
        Task::none()
    }

    fn palette_filter(&mut self, filter: Option<Category>) -> Task<Message> {
        if !(self.commands.open || self.help_open) {
            return Task::none();
        }
        let query = if self.help_open {
            self.help.query.clone()
        } else {
            self.commands.query.clone()
        };
        if filter == Some(Category::Keys) {
            if !self.help_open {
                let _ = self.toggle_help();
            }
            let task = self.help_action(super::help::Action::Query(query));
            return Task::batch([task, iced::widget::operation::focus(super::help::SEARCH)]);
        }
        if self.help_open {
            let _ = self.commands_action(Action::Open);
            self.commands.query = query;
            self.rank_commands();
        }
        self.commands.set_filter(filter);
        Task::batch([scroll_to_top(), iced::widget::operation::focus(SEARCH)])
    }

    /// One dialog shell for Commands and Keys; only its result source changes.
    pub(super) fn palette_surface<'a>(
        &'a self,
        base: Element<'a, Message>,
        search: Element<'a, Message>,
        list: Element<'a, Message>,
        detail: Element<'a, Message>,
        keys: usize,
    ) -> Element<'a, Message> {
        let counts = self.commands.categories();
        let active = if self.help_open {
            Some(Category::Keys)
        } else {
            self.commands.filter
        };
        let mut chips = row![].spacing(6);
        for filter in FILTERS {
            let label = filter.map_or("All", Category::label);
            let count = match filter {
                None => self.commands.hits.len(),
                Some(Category::Keys) => keys,
                Some(category) => counts
                    .iter()
                    .find(|(c, _)| *c == category)
                    .map_or(0, |(_, n)| *n),
            };
            chips = chips.push(
                reshiki::accessibility::button(
                    format!("command-palette-filter-{}", label.to_lowercase()),
                    format!("{label}, {count} results"),
                    text(label).size(12),
                )
                .padding([3, 8])
                .style(control(active == filter))
                .checked(active == filter)
                .on_press(Message::Commands(Action::Filter(filter)))
                .tab_stop(false),
            );
        }
        let list = if self.help_open {
            scrollable(list)
                .id(super::help::RESULTS)
                .width(Length::Fill)
                .height(Length::Fill)
        } else {
            scrollable(list)
                .id(RESULTS)
                .on_scroll(|viewport| Message::Commands(Action::Scrolled(viewport)))
                .width(Length::Fill)
                .height(Length::Fill)
        };
        let content = column![
            row![
                text("Commands & keys").size(22),
                Space::new().width(Length::Fill),
                reshiki::accessibility::button(
                    "command-palette-close",
                    "Close Commands and keys",
                    text("×").size(25).center()
                )
                .width(32)
                .height(32)
                .padding(0)
                .on_press(Message::Commands(Action::Close))
                .style(control(false)),
            ]
            .align_y(Alignment::Center),
            search,
            chips,
            (self.help_open && !self.active_is_studio3d()).then(|| text(
                "Single letters work when Keyboard drawing (F8) is off."
            )
            .size(12)
            .style(muted_text)),
            list,
            container(detail)
                .id("command-palette-detail")
                .width(Length::Fill),
            row![
                text("↑↓ Move · ↵ Run · Tab Filter · F6 Actions · Esc")
                    .size(12)
                    .style(muted_text)
                    .width(Length::Fill),
                reshiki::accessibility::button(
                    "help-about",
                    "About ReShiki",
                    text("About").size(12)
                )
                .on_press(Message::Updates(super::updates::Action::Show(true)))
                .style(control(false)),
                (!self.active_is_studio3d()).then(|| reshiki::accessibility::button(
                    "help-examples",
                    "Open shortcut examples",
                    text("Examples").size(12)
                )
                .on_press(Message::OpenShortcutExamples)
                .style(control(false))),
            ]
            .extend(
                super::shortcut_examples::ScanExample::ALL
                    .into_iter()
                    .filter(|_| !self.active_is_studio3d() && super::xtb::available())
                    .map(|example| {
                        reshiki::accessibility::button(
                            example.id(),
                            format!("Open the {} orbital-symmetry example", example.name()),
                            text(example.label()).size(12),
                        )
                        .on_press(Message::OpenScanExample(example))
                        .style(control(false))
                        .into()
                    })
            )
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .height(Length::Fill);
        modal(
            base,
            content.into(),
            760.,
            600.,
            Placement::Center,
            Message::Commands(Action::Close),
        )
    }

    fn command_result_title<'a>(&self, command: &'a Command) -> Cow<'a, str> {
        if let Run::Send(messages) = &command.run {
            match messages.as_slice() {
                [Message::Undo] => return self.history_command_name(false),
                [Message::Redo] => return self.history_command_name(true),
                _ => {}
            }
        }
        Cow::Borrowed(&command.name)
    }

    pub(super) fn with_commands<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        if self.help_open {
            return self.with_keys(base);
        }
        if !self.commands.open {
            return super::help::no_modal(base);
        }
        let state = &self.commands;
        let target = self.command_target();
        let mut availability = HashMap::new();
        let mut unavailable = |need| self.cached_unavailable(need, &target, &mut availability);
        let current = state.current();
        let name = match current {
            Some(command) => format!(
                "Run a command; {} result{}; selected {}, {}{}",
                state.results.len(),
                if state.results.len() == 1 { "" } else { "s" },
                self.command_result_title(command),
                command.category.label(),
                unavailable(command.need)
                    .map(|reason| format!(", unavailable: {reason}"))
                    .unwrap_or_default()
            ),
            None if state.hidden_query => HIDDEN_COMMAND.into(),
            None => "Run a command; no results".into(),
        };
        let search = reshiki::accessibility::text_input(
            SEARCH,
            format!("{name}; {}", self.command_target_hint(&target)),
            if state.studio {
                "Search 3D Studio commands"
            } else {
                "Commands, structures, names"
            },
            &state.query,
        )
        .style(crate::appearance::input_style)
        .on_input(|query| Message::Commands(Action::Query(query)))
        .on_submit(Message::Commands(Action::Submit))
        .size(14)
        .padding(8);
        let query = state.query();
        let mut list = column![].spacing(ROW_SPACING);
        let start_here = state.start_here();
        for (position, &index) in state.results.iter().enumerate() {
            let Some(command) = state.items.get(index) else {
                continue;
            };
            if start_here > 0 && (position == 0 || position == start_here) {
                list = list.push(
                    container(
                        text(if position == 0 {
                            "Start here"
                        } else {
                            "More commands"
                        })
                        .size(11)
                        .style(muted_text),
                    )
                    .padding([0, 8])
                    .align_bottom(HEADING_HEIGHT),
                );
            }
            // A stable identity, so a queued assistive press never lands on
            // a different command after the results change: the catalog
            // index, or a hash of the title of a row the query created
            // (bounded, since native ids are limited to 256 bytes).
            let id = if index < state.catalog {
                format!("command-palette-row-{index}")
            } else {
                use std::hash::{Hash, Hasher};
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                command.name.hash(&mut hasher);
                format!("command-palette-row-query-{:016x}", hasher.finish())
            };
            list = list.push(result_row(
                id,
                command,
                &self.command_result_title(command),
                query,
                position == state.selected,
                unavailable(command.need),
                Message::Commands(Action::Run(index)),
            ));
        }
        if state.results.is_empty() {
            list = list.push(
                text(if state.hidden_query {
                    HIDDEN_COMMAND
                } else if state.studio {
                    "No command matches. Try measure, fit or save."
                } else {
                    "No command matches. Try benzene, wedge, nmr or save."
                })
                .size(12)
                .style(muted_text),
            );
        }
        let entry = current.and_then(|command| {
            super::help::workspace_entries(self.commands.studio)
                .iter()
                .find(|entry| entry.name.eq_ignore_ascii_case(&command.name))
        });
        let detail = current
            .map(|command| {
                super::help::selected_detail(
                    entry,
                    &self.command_result_title(command),
                    &command.detail,
                    unavailable(command.need),
                    None,
                )
            })
            .unwrap_or_else(|| Space::new().into());
        let keys = search::rank(
            super::help::workspace_entries(state.studio),
            &state.query,
            self.help_contextual(),
        )
        .len();
        self.palette_surface(base, search.into(), list.into(), detail, keys)
    }
}

/// Move only far enough to reveal the highlighted row in full.
fn row_scroll_offset(state: &State) -> f32 {
    let (offset, viewport) = (state.scroll_offset, state.viewport_height);
    let top = state.row_top(state.selected);
    let bottom = state.row_top(state.selected + 1) - ROW_SPACING;
    if top < offset {
        top
    } else if bottom > offset + viewport {
        bottom - viewport
    } else {
        offset
    }
}

fn scroll_to_top() -> Task<Message> {
    iced::widget::operation::snap_to(RESULTS, iced::widget::operation::RelativeOffset::START)
}

/// One compact row: the name with the query's matches in bold, its category,
/// and its key hint at the right. A row that cannot run now is muted.
fn result_row(
    id: String,
    command: &Command,
    title: &str,
    query: &str,
    selected: bool,
    unavailable: Option<&str>,
    on_press: Message,
) -> Element<'static, Message> {
    let enabled = unavailable.is_none();
    let name = rich_text(name_spans(title, query))
        .size(13)
        .wrapping(Wrapping::None);
    let keys = command.hint();
    let body = container(
        row![
            container(
                row![
                    if enabled {
                        name
                    } else {
                        name.style(muted_text)
                    },
                    text(command.category.label())
                        .size(11)
                        .style(muted_text)
                        .wrapping(Wrapping::None),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .clip(true),
            if keys.is_empty() {
                Space::new().into()
            } else {
                chord(&keys, 11)
            },
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([0, 8])
    .height(ROW_HEIGHT)
    .align_y(Alignment::Center);
    let mut label = title.to_owned();
    if let Some(reason) = unavailable {
        label.push_str(&format!(
            ", {}, unavailable: {reason}",
            command.category.label()
        ));
    }
    row_button(id, label, body, selected, on_press)
        .enabled(enabled)
        .into()
}

/// `name` split into runs, the characters the query matches in bold.
fn name_spans(name: &str, query: &str) -> Vec<Span<'static>> {
    let bold = Font {
        weight: iced::font::Weight::Bold,
        ..Font::with_name(reshiki::style::ui_font_family())
    };
    let mut spans = vec![];
    let mut run = String::new();
    let mut emphasised = false;
    for (c, matched) in name.chars().zip(matched(name, query)) {
        if matched != emphasised && !run.is_empty() {
            // cosmic-text shapes an ASCII word in the font of its first
            // letter; a word joiner sends the word through the per-letter path.
            if !c.is_whitespace() && !run.ends_with(char::is_whitespace) {
                run.push('\u{2060}');
            }
            let text = std::mem::take(&mut run);
            spans.push(iced::widget::span(text).font_maybe(emphasised.then_some(bold)));
        }
        emphasised = matched;
        run.push(c);
    }
    if !run.is_empty() {
        spans.push(iced::widget::span(run).font_maybe(emphasised.then_some(bold)));
    }
    spans
}

/// Which characters of `name` each query word matches, ignoring case: at a
/// word start, else anywhere, else its letters in order.
fn matched(name: &str, query: &str) -> Vec<bool> {
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let name: Vec<char> = name.chars().map(fold).collect();
    let mut marks = vec![false; name.len()];
    for word in query.split_whitespace() {
        let word: Vec<char> = word.chars().map(fold).collect();
        let at = |i: usize| name.get(i..).is_some_and(|rest| rest.starts_with(&word));
        let start = |i: usize| i == 0 || name.get(i - 1).is_some_and(|c| !c.is_alphanumeric());
        let found = (0..name.len())
            .find(|&i| start(i) && at(i))
            .or_else(|| (0..name.len()).find(|&i| word.len() > 1 && at(i)));
        let picks: Vec<usize> = match found {
            Some(i) => (i..i + word.len()).collect(),
            // Letters in order within one word, as search matches them.
            None if word.len() > 2 => (0..name.len())
                .filter(|&i| start(i))
                .find_map(|first| {
                    let mut letters = word.iter().peekable();
                    let picks: Vec<usize> = (name.iter().enumerate().skip(first))
                        .take_while(|(_, c)| c.is_alphanumeric())
                        .filter(|(_, c)| letters.next_if_eq(c).is_some())
                        .map(|(i, _)| i)
                        .collect();
                    (picks.len() == word.len()).then_some(picks)
                })
                .unwrap_or_default(),
            None => vec![],
        };
        for i in picks {
            if let Some(mark) = marks.get_mut(i) {
                *mark = true;
            }
        }
    }
    marks
}

#[cfg(test)]
mod tests;
