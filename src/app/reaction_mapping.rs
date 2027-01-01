//! The reaction inspector edits chemical map numbers and reviews detached fits.
use super::inspector::Section;
use super::workspace::{
    accessible_checkbox, accessible_command, horizontal_line, hover_hint, muted_text,
};
use super::{App, InspectorTab, Message, Tool};
use iced::widget::{Column, column, row, text, tooltip};
use iced::{Alignment, Element, Length, Task};
use reshiki::reactions::{Previews, review::with_roles};
use reshiki::{
    document::{Document, Point},
    reaction_mapping::{self as mapping, Budget, Proposal},
};
use std::{borrow::Cow, sync::Arc};

const EDITOR_HINT: &str = "Auto-map keeps maps you set. Reagents are not mapped.";
const ALIGN_HINT: &str = "Moves complete product molecules";
const MOVE_HINT: &str = "Drag the map numbers on the canvas · Esc finishes";
const PROPOSAL_HINT: &str =
    "Graph matching suggests correspondence; it does not determine a reaction mechanism.";

struct WorkflowSnapshot {
    tool: Tool,
    selected: Vec<u64>,
    arrow: Option<u64>,
    step: Option<(u64, usize)>,
    section_open: bool,
    preview_arrow: Option<u64>,
    keyboard_enabled: bool,
    keyboard_target: reshiki::keyboard_drawing::Target,
    keyboard_marked: Option<u64>,
    keyboard_shown: bool,
    keyboard_pointed: bool,
    hovered_target: (Option<u64>, Option<(u64, u64)>),
}

#[derive(Default)]
pub(super) struct State {
    atom: Option<u64>,
    text: String,
    serial: u64,
    pub(super) pending: Option<(u64, u64)>,
    started: Option<WorkflowSnapshot>,
    pub(super) proposal: Option<Arc<Proposal>>,
    preview: Option<Preview>,
    inferred_arrow: Option<u64>,
    pub(super) review_pair: Option<(u64, u64)>,
    /// The catalytic cycle and step the proposal maps, on a copy of the
    /// step's parts; `None` maps an arrow's reaction in the drawing.
    pub(super) step: Option<(u64, usize)>,
    /// Color the cycle by origin once the step's reviewed maps are applied.
    pub(super) color_step: bool,
}

pub(super) struct Preview {
    key: (u64, u64),
    current: bool,
    document: Option<Document>,
    focus: Option<(Point, Point)>,
    // Hue previews and Cancel write these without recording history/revision.
    version: u32,
    theme: Option<Box<reshiki::theme_files::ThemeFile>>,
}

/// Either half of a drawn A → [TS]‡ → B maps the step's net reaction.
fn drawn_ts(doc: &Document, arrow: u64) -> bool {
    Previews::new(doc)
        .resolve(arrow)
        .is_ok_and(|step| step.transition_state.is_some())
}

/// Map on a copy with supplied roles: inferred ones, or a drawn TS step's
/// net reaction, which its authored half-step roles never describe.
fn projects(doc: &Document, arrow: u64) -> bool {
    mapping::reaction(doc, arrow).is_err() || drawn_ts(doc, arrow)
}

/// Edit the copy with supplied roles, under the arrow ID its reaction uses
/// there. A drawn TS step's result keeps the original document's authored
/// half-step roles, or their absence.
fn on_roles(
    before: &Document,
    arrow: u64,
    edit: impl FnOnce(&Document, u64) -> Result<Document, String>,
) -> Result<Document, String> {
    let step = Previews::new(before).resolve(arrow)?;
    let mut doc = edit(with_roles(before, arrow)?.as_ref(), step.reaction.arrow)?;
    if step.transition_state.is_some() {
        doc.reactions.clone_from(&before.reactions);
    }
    Ok(doc)
}

fn pair_label(doc: &Document, proposal: &Proposal, a: u64, b: u64) -> String {
    let atom = |id| {
        let element = doc.atom(id).map_or("?", |atom| atom.element.as_str());
        let number = proposal.number(id).unwrap_or_default();
        format!("{element}{number}")
    };
    let number = proposal.number(a).unwrap_or_default();
    format!("Map {number} · {} → {}", atom(a), atom(b))
}

impl Preview {
    fn new(key: (u64, u64), proposal: &Proposal, doc: &Document) -> Self {
        let mut preview = Self::empty(key, doc, proposal.current(doc));
        preview.set_drawing(proposal.apply(doc, true).ok(), proposal.arrow);
        preview
    }

    /// One reaction side for pinning. Map numbers are drawn as chips, so the
    /// copy drops them and its cached drawing outlives every pin change.
    pub(super) fn for_pins(doc: &Document, atoms: &[u64]) -> Self {
        let mut document = reshiki::editing::selection(doc, atoms);
        document.atom_labels.maps = false;
        for atom in &mut document.atoms {
            atom.display.mapping.show = Some(false);
            atom.map_num = 0;
            atom.map_origin = Default::default();
        }
        let mut preview = Self::empty((0, 0), &document, true);
        preview.focus = reshiki::scene::selection_bounds(&document, &document.all_ids());
        preview.document = Some(document);
        preview
    }

    #[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn document(&self) -> Option<&Document> {
        self.document.as_ref()
    }

    pub(super) fn pin_picker<'a>(
        &'a self,
        marks: &'a [crate::canvas::BondChangeMark],
        chips: &'a [crate::canvas::MapChip],
        hydrogens: &'a [crate::canvas::HydrogenChip],
        rings: &'a [(u64, bool)],
        on_pick: Option<crate::canvas::Picks>,
        height: u32,
    ) -> Option<Element<'a, Message>> {
        Some(
            crate::canvas::layered::canvas(crate::canvas::PinPicker {
                document: self.document.as_ref()?,
                focus: self.focus,
                marks,
                chips,
                hydrogens,
                rings,
                on_pick,
            })
            .width(Length::Fill)
            .height(height)
            .into(),
        )
    }

    fn empty(key: (u64, u64), doc: &Document, current: bool) -> Self {
        Self {
            key,
            current,
            document: None,
            focus: None,
            version: doc.version,
            theme: doc.custom_theme.clone(),
        }
    }

    fn set_drawing(&mut self, document: Option<Document>, arrow: u64) {
        self.document = document.map(|mut document| {
            document.atom_labels.maps = true;
            for atom in &mut document.atoms {
                atom.display.mapping.show = Some(true);
            }
            document
        });
        // The thumbnail frames the reaction under review, all its parts and
        // its arrow's labels, so it shows large; neighbours are clipped.
        self.focus = self.document.as_ref().and_then(|document| {
            let reaction = reshiki::reactions::preview(document, arrow).ok()?;
            reshiki::scene::selection_bounds(document, &reaction.ids())
        });
    }

    pub(super) fn thumbnail(&self, height: u32) -> Option<Element<'_, Message>> {
        Some(
            crate::canvas::layered::canvas(crate::canvas::TemplateThumbnail(
                self.document.as_ref()?,
                self.focus,
            ))
            .width(Length::Fill)
            .height(height)
            .into(),
        )
    }
}

impl State {
    fn set_proposal(&mut self, proposal: Option<Arc<Proposal>>) {
        self.proposal = proposal;
        self.preview = None;
        self.review_pair = None;
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn clear_pending(&mut self) {
        self.pending = None;
        self.started = None;
    }

    #[cfg(test)]
    pub(super) fn proposal(&self) -> Option<&Proposal> {
        self.proposal.as_deref()
    }
}
#[derive(Debug, Clone)]
pub enum Action {
    Open,
    Text(String),
    Apply,
    Clear,
    Pair,
    Show(bool),
    Position,
    ResetPositions,
    Auto,
    Ready(u64, u64, Result<Arc<Proposal>, String>),
    ApplyProposal,
    Dismiss,
    ReviewPair(usize),
    Align,
}
pub(super) async fn calculate(source: Document, arrow: u64) -> Result<Arc<Proposal>, String> {
    reshiki::task::spawn_blocking(move || mapping::propose(&source, arrow, Budget::default()))
        .await
        .map_err(|e| format!("Atom mapping failed: {e}"))?
        .map(Arc::new)
}
impl App {
    pub(super) fn sync_mapping_preview(&mut self) {
        if self.tab.mapping.review_pair.is_some_and(|(a, b)| {
            self.tab.selected.len() != 2
                || !self.tab.selected.contains(&a)
                || !self.tab.selected.contains(&b)
        }) {
            self.tab.mapping.review_pair = None;
        }
        let Some(proposal) = &self.tab.mapping.proposal else {
            self.tab.mapping.preview = None;
            self.tab.mapping.review_pair = None;
            return;
        };
        let key = (self.tab.revision, self.tab.label_generation);
        if let Some(preview) = &self.tab.mapping.preview
            && preview.key == key
            && preview.version == self.tab.doc.version
            && preview.theme == self.tab.doc.custom_theme
        {
            #[cfg(test)]
            if let Some(source) = self.mapping_source() {
                let fresh = Preview::new(key, proposal, &source);
                debug_assert_eq!(preview.current, fresh.current);
                debug_assert_eq!(preview.document, fresh.document);
            }
            return;
        }
        let preview = match self.mapping_source() {
            Some(source) => Preview::new(key, proposal, &source),
            // The cycle or its step is gone.
            None => Preview {
                key,
                current: false,
                document: None,
                focus: None,
                version: self.tab.doc.version,
                theme: self.tab.doc.custom_theme.clone(),
            },
        };
        if !preview.current {
            self.tab.mapping.review_pair = None;
        }
        self.tab.mapping.preview = Some(preview);
    }

    /// The drawing the proposal maps: a cycle step's copy, or the drawing.
    fn mapping_source(&self) -> Option<Cow<'_, Document>> {
        match self.tab.mapping.step {
            Some((id, _)) => reshiki::cycles::steps::reactions(&self.tab.doc, id)
                .ok()
                .map(|(copy, _)| Cow::Owned(copy)),
            None => match self.tab.mapping.inferred_arrow {
                Some(arrow) => with_roles(&self.tab.doc, arrow).ok(),
                None => Some(Cow::Borrowed(&self.tab.doc)),
            },
        }
    }

    /// Whether commands on `arrow` map a copy with supplied roles.
    fn projected(&self, arrow: u64) -> bool {
        self.tab.mapping.inferred_arrow == Some(arrow) || drawn_ts(&self.tab.doc, arrow)
    }

    /// The one selected atom that atom-map commands edit. Shared with the
    /// selection menu.
    pub(super) fn mapping_atom(&self) -> Option<u64> {
        let ids: Vec<_> = self
            .tab
            .selected
            .iter()
            .copied()
            .filter(|id| self.tab.doc.atom(*id).is_some())
            .collect();
        if let [id] = ids.as_slice() {
            Some(*id)
        } else {
            None
        }
    }
    pub(super) fn mapping_action(&mut self, action: Action) -> Task<Message> {
        // Color by origin waits only for the review it started.
        if !matches!(
            action,
            Action::Auto | Action::Ready(..) | Action::ReviewPair(_) | Action::ApplyProposal
        ) {
            self.tab.reactions.color_after_maps = None;
            self.tab.mapping.color_step = false;
        }
        match action {
            Action::Ready(epoch, serial, result) => {
                return self.mapping_ready(epoch, serial, result);
            }
            Action::Open => return self.open_mapping(),
            Action::Text(value) => {
                self.tab.mapping.atom = self.mapping_atom();
                self.tab.mapping.text = value;
            }
            Action::Auto => return self.start_auto_map(),
            Action::Dismiss => {
                self.tab.mapping.set_proposal(None);
                self.status = "Atom-map proposal discarded".into();
                self.error = false;
                return super::focus_drawing();
            }
            Action::ReviewPair(index) => self.review_pair(index),
            Action::Position => self.position_labels(),
            Action::Apply => {
                let target = self
                    .mapping_atom()
                    .ok_or_else(|| "Select one atom to edit its map".to_string())
                    .and_then(|id| {
                        if self.tab.mapping.atom != Some(id) {
                            return Err("Enter the atom map for this atom first".into());
                        }
                        let number = self
                            .tab
                            .mapping
                            .text
                            .trim()
                            .parse::<u32>()
                            .map_err(|_| mapping::map_range_error())?;
                        Ok((id, number))
                    });
                self.commit_mapping(|before| {
                    let (id, number) = target?;
                    mapping::set_map(before, id, number)
                });
            }
            Action::Clear => {
                let atom = self.mapping_atom().ok_or("Select one atom to edit its map");
                self.commit_mapping(|before| mapping::set_map(before, atom?, 0));
            }
            Action::Pair => {
                let arrow = self.reaction_arrow();
                let selected = self.tab.selected.clone();
                let projected = arrow.is_some_and(|id| self.projected(id));
                self.commit_mapping(|before| {
                    let arrow = arrow.ok_or("Assign reactants and products first")?;
                    if projected {
                        on_roles(before, arrow, |source, id| {
                            mapping::pair(source, id, &selected)
                        })
                    } else {
                        mapping::pair(before, arrow, &selected)
                    }
                });
            }
            Action::Align => {
                let arrow = self.reaction_arrow();
                let projected = arrow.is_some_and(|id| self.projected(id));
                self.commit_mapping(|before| {
                    let arrow = arrow.ok_or("Assign reactants and products first")?;
                    if projected {
                        on_roles(before, arrow, mapping::align)
                    } else {
                        mapping::align(before, arrow)
                    }
                });
            }
            Action::ApplyProposal => {
                let proposal = self.tab.mapping.proposal.clone();
                let step = self.tab.mapping.step;
                let inferred = self.tab.mapping.inferred_arrow;
                let color_step = std::mem::take(&mut self.tab.mapping.color_step);
                // Color by origin asked for these maps: maps and colors are
                // one Undo step.
                let current = self.reaction_arrow();
                let color = self.tab.reactions.color_after_maps.take().filter(|arrow| {
                    // Only the arrow still under review.
                    Some(*arrow) == current && {
                        // Only a review of that arrow's own reaction.
                        let ids: std::collections::HashSet<_> = self
                            .tab
                            .doc
                            .reactions
                            .iter()
                            .find(|r| r.arrow == *arrow)
                            .map(|r| r.ids().into_iter().collect())
                            .unwrap_or_default();
                        proposal
                            .as_ref()
                            .is_some_and(|p| p.pairs.iter().any(|(a, _)| ids.contains(a)))
                    }
                });
                let mut colored = None;
                self.commit_mapping(|before| {
                    let proposal = proposal.as_ref().ok_or("Run Auto-map first")?;
                    let mut doc = match step {
                        // A cycle step's maps go back onto the same atoms.
                        Some((id, s)) => {
                            let (copy, _) = reshiki::cycles::steps::reactions(before, id)?;
                            let mut doc = before.clone();
                            reshiki::cycles::steps::copy_maps(
                                &mut doc,
                                &proposal.apply(&copy, true)?,
                            );
                            if color_step {
                                let mut hidden = super::reactions::maps_hidden(&doc);
                                let ok = reshiki::cycles::steps::color(&mut hidden, id, s).is_ok();
                                if ok {
                                    doc = hidden;
                                }
                                colored = Some(ok);
                            }
                            doc
                        }
                        None => match inferred {
                            Some(arrow) => {
                                on_roles(before, arrow, |source, _| proposal.apply(source, true))?
                            }
                            None => proposal.apply(before, true)?,
                        },
                    };
                    // A colored figure reads without map numbers; Show maps
                    // brings them back.
                    if let Some(arrow) = color.filter(|_| step.is_none()) {
                        let mut hidden = super::reactions::maps_hidden(&doc);
                        let ok = reshiki::reaction_colors::paint(&mut hidden, arrow).is_ok();
                        if ok {
                            doc = hidden;
                        }
                        colored = Some(ok);
                    }
                    Ok(doc)
                });
                if !self.error {
                    match colored {
                        Some(true) => self.status = super::reactions::COLORED.into(),
                        Some(false) => self.status = "No matching atoms to color".into(),
                        None => {}
                    }
                    return super::focus_drawing();
                }
            }
            Action::Show(show) => {
                self.commit_mapping(|before| Ok(mapping::set_maps_visible(before, show)));
            }
            Action::ResetPositions => {
                self.commit_mapping(|before| Ok(mapping::reset_label_offsets(before)));
            }
        }
        Task::none()
    }
    fn mapping_ready_workflow_active(
        &self,
        tab: InspectorTab,
        started: Option<&WorkflowSnapshot>,
    ) -> bool {
        if self.tabs.temporary_depth != 0
            || self.active_is_studio3d()
            || !self.inspector_open
            || self.inspector_tab != tab
            || self.canvas_pointer.held()
            || self.modal_dialog_open()
            || self.tab.drawing_edit_active()
            || self.tab.cycle_inputs.proposal.is_some()
            || self.style_menu.is_some()
            || self.context_menu.is_some()
            || matches!(self.tool, Tool::MsScissors | Tool::EditPoints)
        {
            return false;
        }
        let Some(started) = started else {
            return true;
        };
        if self.tool != started.tool
            || self.tab.selected != started.selected
            || self.reaction_preview().map(|r| r.arrow) != started.preview_arrow
            || self.tab.keyboard_drawing.enabled() != started.keyboard_enabled
            || self.tab.keyboard_drawing.target() != started.keyboard_target
            || self.tab.keyboard_drawing.marked() != started.keyboard_marked
            || self.tab.keyboard_drawing.shown() != started.keyboard_shown
            || self.tab.keyboard_drawing.pointed() != started.keyboard_pointed
            || self.hovered_target() != started.hovered_target
        {
            return false;
        }
        if started
            .arrow
            .is_some_and(|arrow| self.reaction_arrow() != Some(arrow))
        {
            return false;
        }
        if started
            .step
            .is_some_and(|step| self.cycle_step() != Some(step))
        {
            return false;
        }
        !(started.section_open && self.tab.inspector_ui.expanded(Section::AtomMaps) == Some(false))
    }

    fn mapping_ready(
        &mut self,
        epoch: u64,
        serial: u64,
        result: Result<Arc<Proposal>, String>,
    ) -> Task<Message> {
        if self.tab.mapping.pending != Some((epoch, serial)) {
            return Task::none();
        }
        self.tab.mapping.pending = None;
        let started = self.tab.mapping.started.take();
        if epoch != self.tab.file_epoch {
            return Task::none();
        }
        match result {
            Ok(proposal) if self.mapping_source().is_some_and(|s| proposal.current(&s)) => {
                self.status = if proposal.complete {
                    "Atom-map proposal ready to review"
                } else {
                    "Search budget reached · Review the proposal or add anchors"
                }
                .into();
                self.error = false;
                self.tab.mapping.set_proposal(Some(proposal));
                // A cycle step's review is in Properties.
                let tab = if self.tab.mapping.step.is_some() {
                    InspectorTab::Properties
                } else {
                    InspectorTab::Reactions
                };
                let user_collapsed = started.as_ref().is_some_and(|s| s.section_open)
                    && self.tab.inspector_ui.expanded(Section::AtomMaps) == Some(false);
                let stay = self.mapping_ready_workflow_active(tab, started.as_ref());
                if self.tab.mapping.step.is_none() && !user_collapsed {
                    self.tab
                        .inspector_ui
                        .update(super::inspector::Action::Section(Section::AtomMaps, true));
                }
                if stay {
                    // Apply and Discard follow the heading, summary and
                    // preview: with Apply at the bottom of the view, all of
                    // them show. Focus Apply only when the user has not moved
                    // focus to another control or overlay while mapping ran.
                    return iced::advanced::widget::operate(
                        reshiki::accessibility::FocusControl::focus_bottom_unless_moved(
                            "mapping.apply",
                            "mapping.auto",
                        ),
                    )
                    .discard();
                }
            }
            Ok(_) => {
                self.tab.reactions.color_after_maps = None;
                self.tab.mapping.color_step = false;
                self.status = "The drawing changed; run Auto-map again".into();
            }
            Err(error) => {
                self.tab.reactions.color_after_maps = None;
                self.tab.mapping.color_step = false;
                self.status = error;
                self.error = true;
            }
        }
        Task::none()
    }
    fn open_mapping(&mut self) -> Task<Message> {
        self.inspector_open = true;
        self.inspector_tab = InspectorTab::Reactions;
        self.tool = Tool::Select;
        self.tab.mapping.atom = self.mapping_atom();
        self.tab.mapping.text = self
            .mapping_atom()
            .and_then(|id| self.tab.doc.atom(id))
            .map(|a| a.map_num.to_string())
            .unwrap_or_default();
        // The Atom maps section ends the page, after the role list: open it
        // and scroll to it, then reveal its field, which an open review can
        // push above the end of the page.
        self.tab
            .inspector_ui
            .update(super::inspector::Action::Section(Section::AtomMaps, true));
        iced::widget::operation::snap_to(
            "inspector-content",
            iced::widget::operation::RelativeOffset::END,
        )
        .chain(
            iced::advanced::widget::operate(reshiki::accessibility::FocusControl::reveal(
                "mapping.atom",
            ))
            .discard(),
        )
    }
    pub(super) fn open_reaction_map(
        &mut self,
        arrow: u64,
        proposal: Option<Arc<Proposal>>,
    ) -> Task<Message> {
        let _ = self.reaction_action(super::reactions::Action::Choose(arrow));
        self.tab.reactions.color_after_maps = None;
        self.tab.mapping.clear_pending();
        self.tab.mapping.step = None;
        self.tab.mapping.color_step = false;
        self.tab.mapping.inferred_arrow = projects(&self.tab.doc, arrow).then_some(arrow);
        self.tab.mapping.set_proposal(proposal);
        self.open_mapping()
    }

    fn start_auto_map(&mut self) -> Task<Message> {
        if self.tab.mapping.pending.is_some() || self.tab.busy {
            return Task::none();
        }
        let Some(arrow) = self.reaction_arrow() else {
            self.status = "Assign reactants and products first".into();
            self.error = true;
            return Task::none();
        };
        self.tab.mapping.inferred_arrow = self.projected(arrow).then_some(arrow);
        let doc = &self.tab.doc;
        let source = match self.tab.mapping.inferred_arrow {
            Some(_) => Previews::new(doc)
                .resolve(arrow)
                .and_then(|step| Ok((with_roles(doc, arrow)?.into_owned(), step.reaction.arrow))),
            None => Ok((doc.clone(), arrow)),
        };
        match source {
            Ok((source, arrow)) => self.run_auto_map(source, arrow, None, false),
            Err(error) => {
                self.status = error.into();
                self.error = true;
                Task::none()
            }
        }
    }
    /// Propose atom maps for step `s` of cycle `id`; with `color`, applying
    /// them colors the cycle by origin.
    pub(super) fn start_step_auto_map(&mut self, id: u64, s: usize, color: bool) -> Task<Message> {
        if self.tab.mapping.pending.is_some() || self.tab.busy {
            return Task::none();
        }
        // The whole cycle's copy, so new numbers stay clear of other steps
        // and applying checks every step the maps touch.
        let source = reshiki::cycles::steps::step(&self.tab.doc, id, s)
            .and_then(|_| reshiki::cycles::steps::reactions(&self.tab.doc, id));
        match source {
            Ok((copy, arrows)) => match arrows.get(s) {
                Some(arrow) => {
                    let arrow = *arrow;
                    self.run_auto_map(copy, arrow, Some((id, s)), color)
                }
                None => Task::none(),
            },
            Err(error) => {
                self.status = error;
                self.error = true;
                Task::none()
            }
        }
    }
    fn run_auto_map(
        &mut self,
        source: Document,
        arrow: u64,
        step: Option<(u64, usize)>,
        color: bool,
    ) -> Task<Message> {
        self.tab.mapping.serial = self.tab.mapping.serial.wrapping_add(1);
        let serial = self.tab.mapping.serial;
        let epoch = self.tab.file_epoch;
        self.sync_keyboard_drawing();
        self.tab.mapping.pending = Some((epoch, serial));
        self.tab.mapping.started = Some(WorkflowSnapshot {
            tool: self.tool,
            selected: self.tab.selected.clone(),
            arrow: step.is_none().then(|| self.reaction_arrow()).flatten(),
            step,
            section_open: step.is_none()
                && self
                    .tab
                    .inspector_ui
                    .expanded(Section::AtomMaps)
                    .unwrap_or(true),
            preview_arrow: self.reaction_preview().map(|r| r.arrow),
            keyboard_enabled: self.tab.keyboard_drawing.enabled(),
            keyboard_target: self.tab.keyboard_drawing.target(),
            keyboard_marked: self.tab.keyboard_drawing.marked(),
            keyboard_shown: self.tab.keyboard_drawing.shown(),
            keyboard_pointed: self.tab.keyboard_drawing.pointed(),
            hovered_target: self.hovered_target(),
        });
        self.tab.mapping.set_proposal(None);
        self.tab.mapping.step = step;
        self.tab.mapping.color_step = color;
        self.status = "Finding atom correspondence…".into();
        self.error = false;
        Task::perform(calculate(source, arrow), move |result| {
            Message::Mapping(Action::Ready(epoch, serial, result))
        })
    }
    fn review_pair(&mut self, index: usize) {
        if let Some((a, b)) = self
            .tab
            .mapping
            .proposal
            .as_ref()
            .filter(|p| self.mapping_source().is_some_and(|s| p.current(&s)))
            .and_then(|p| p.pairs.get(index))
        {
            self.tab.selected = vec![*a, *b];
            self.tab.mapping.review_pair = Some((*a, *b));
            self.tool = Tool::Select;
        }
    }
    fn position_labels(&mut self) {
        self.tab.selected = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| a.map_num != 0)
            .map(|a| a.id)
            .collect();
        self.tool = Tool::EditPoints;
        self.status = "Drag atom-map handles · Esc finishes".into();
    }
    fn commit_mapping(&mut self, edit: impl FnOnce(&Document) -> Result<Document, String>) {
        let before = self.tab.doc.clone();
        match edit(&before) {
            Ok(candidate) => {
                self.tab.doc = candidate;
                self.changed(before);
                self.tab.mapping.set_proposal(None);
                self.tab.mapping.inferred_arrow = self
                    .tab
                    .mapping
                    .inferred_arrow
                    .filter(|arrow| projects(&self.tab.doc, *arrow));
                self.status = "Atom mapping updated".into();
                self.error = false;
            }
            Err(error) => {
                self.status = error;
                self.error = true;
            }
        }
    }
    /// The Atom maps section, after the role list it depends on.
    pub(super) fn mapping_section(&self) -> Element<'_, Message> {
        let ready = self.reaction_arrow().is_some_and(|arrow| {
            mapping::reaction(&self.tab.doc, arrow).is_ok_and(|r| r.ready())
                || (self.projected(arrow)
                    && reshiki::reactions::preview(&self.tab.doc, arrow).is_ok_and(|r| r.ready()))
        });
        let mapped = self.tab.doc.atoms.iter().filter(|a| a.map_num != 0).count();
        let summary = match mapped {
            _ if !ready => "Assign reactants and products first".to_owned(),
            0 => "No atoms mapped".to_owned(),
            1 => "1 atom mapped".to_owned(),
            n => format!("{n} atoms mapped"),
        };
        let mut body = self.map_editor(ready);
        // A cycle step's proposal is reviewed in Properties.
        if let Some(proposal) = &self.tab.mapping.proposal
            && self.tab.mapping.step.is_none()
        {
            body = self.proposal_review(body, proposal);
        }
        self.inspector_section(Section::AtomMaps, "Atom maps", summary, true, body)
    }
    fn map_editor(&self, ready: bool) -> Column<'_, Message> {
        let atom = self.mapping_atom().and_then(|id| self.tab.doc.atom(id));
        let value = if atom.is_some_and(|a| self.tab.mapping.atom == Some(a.id)) {
            self.tab.mapping.text.clone()
        } else {
            atom.map(|a| a.map_num.to_string()).unwrap_or_default()
        };
        let shown = self.tab.doc.atom_labels.maps;
        let pair = ready
            && self
                .tab
                .selected
                .iter()
                .filter(|id| self.tab.doc.atom(**id).is_some())
                .count()
                == 2;
        let auto = if self.tab.mapping.pending.is_some() {
            "Mapping…"
        } else {
            "Auto-map"
        };
        column![
            accessible_checkbox(
                "mapping.show",
                "Show maps",
                shown,
                Some(Message::Mapping(Action::Show(!shown)))
            ),
            row![
                text("Atom map").size(12),
                reshiki::accessibility::text_input(
                    "mapping.atom",
                    "Atom map",
                    "Select one atom",
                    &value
                )
                .style(crate::appearance::input_style)
                .on_input(|value| Message::Mapping(Action::Text(value)))
                .on_submit(Message::Mapping(Action::Apply))
                .size(12)
                .padding(5)
                .width(Length::Fill),
                // Narrower padding leaves the field room for its placeholder.
                accessible_command("mapping.set", "Set atom map", "Set")
                    .padding([7, 6])
                    .on_press_maybe(atom.map(|_| Message::Mapping(Action::Apply))),
                accessible_command("mapping.clear", "Clear atom map", "Clear")
                    .padding([7, 6])
                    .on_press_maybe(
                        atom.filter(|a| a.map_num != 0)
                            .map(|_| Message::Mapping(Action::Clear))
                    ),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
            row![
                accessible_command("mapping.auto", auto, auto).on_press_maybe(
                    (ready && self.tab.mapping.pending.is_none() && !self.tab.busy)
                        .then_some(Message::Mapping(Action::Auto))
                ),
                accessible_command("mapping.pair", "Pair selected atoms", "Pair selected atoms")
                    .on_press_maybe(pair.then_some(Message::Mapping(Action::Pair))),
            ]
            .spacing(4),
            hover_hint(
                accessible_command(
                    "mapping.align",
                    "Align mapped structures",
                    "Align mapped structures"
                )
                .on_press_maybe(ready.then_some(Message::Mapping(Action::Align))),
                ALIGN_HINT,
                tooltip::Position::Top,
            ),
            row![
                hover_hint(
                    accessible_command("mapping.labels.move", "Move labels", "Move labels")
                        .on_press(Message::Mapping(Action::Position)),
                    MOVE_HINT,
                    tooltip::Position::Top,
                ),
                accessible_command(
                    "mapping.labels.reset",
                    "Reset label positions",
                    "Reset label positions"
                )
                .on_press(Message::Mapping(Action::ResetPositions)),
            ]
            .spacing(4),
            text(EDITOR_HINT).size(11).style(muted_text),
        ]
        .spacing(6)
    }
    pub(super) fn proposal_review<'a>(
        &'a self,
        mut body: Column<'a, Message>,
        proposal: &Proposal,
    ) -> Column<'a, Message> {
        // A test may install a proposal without updating; no preview means stale.
        let current = self.tab.mapping.preview.as_ref().is_some_and(|p| p.current);
        let certainty = if !proposal.complete {
            "Budget reached · optimality and uniqueness unknown"
        } else if proposal.multiple_best {
            "Several mappings tie"
        } else {
            "One best mapping under the graph score"
        };
        body = body
            .push(horizontal_line())
            .push(text("Review atom maps").size(13))
            .push(text(certainty).size(11).style(muted_text))
            .push(
                text(format!(
                    "{} pairs · {} reactant / {} product atoms unmatched",
                    proposal.pairs.len(),
                    proposal.unmatched_reactants,
                    proposal.unmatched_products,
                ))
                .size(11),
            );
        if let Some(thumbnail) = self
            .tab
            .mapping
            .preview
            .as_ref()
            .and_then(|preview| preview.thumbnail(120))
        {
            body = body.push(thumbnail);
        }
        if !current {
            body = body.push(text("Drawing changed · Run Auto-map again").size(11));
        }
        body = body.push(
            row![
                hover_hint(
                    reshiki::accessibility::button(
                        "mapping.apply",
                        "Apply maps",
                        text("Apply maps").size(12)
                    )
                    .padding([6, 14])
                    .style(crate::appearance::primary)
                    .on_press_maybe(current.then_some(Message::Mapping(Action::ApplyProposal))),
                    PROPOSAL_HINT,
                    tooltip::Position::Top,
                ),
                accessible_command("mapping.discard", "Discard", "Discard")
                    .on_press(Message::Mapping(Action::Dismiss)),
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
        let source = self.mapping_source();
        for (index, (a, b)) in proposal.pairs.iter().enumerate() {
            let label = pair_label(source.as_deref().unwrap_or(&self.tab.doc), proposal, *a, *b);
            body = body.push(
                accessible_command(format!("mapping.review.{index}"), label.clone(), label)
                    .on_press_maybe(current.then_some(Message::Mapping(Action::ReviewPair(index)))),
            );
        }
        body
    }
}

#[cfg(test)]
mod tests;
