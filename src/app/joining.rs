use super::{App, InspectorTab, Message};
use crate::canvas::layered::canvas;
use crate::canvas::pick::PICK_RADIUS_PX;
use crate::canvas::{TemplateAnchorPreview, Tool};
use iced::widget::{column, row, text};
use iced::{Element, Length, Task};
use reshiki::{
    document::{Document, Point},
    joining::{Coordination, JoinPlan, Prepared},
    templates::{Anchor, Connection},
};

#[derive(Debug, Clone)]
pub enum Action {
    Begin,
    BeginCoordination,
    Cancel,
    Anchor(Anchor),
    Mode(Connection),
}
pub struct State {
    pub prepared: Prepared,
    pub anchor: Anchor,
    pub mode: Connection,
    pub revision: u64,
    pub epoch: u64,
}
impl State {
    fn is_coordination(&self) -> bool {
        self.mode == Connection::Coordinate
    }
}

const CONNECT_DETAIL: &str = "Click a destination atom to add a single bond.";
const SHARE_ATOM_DETAIL: &str = "Click a matching atom to merge the two atoms.";
const FUSE_BOND_DETAIL: &str = "Click a matching bond to share its two atoms.";
const ATTACH_INTRO: &str = "Pick the attachment atom or bond in the preview.";
const COORDINATION_INTRO: &str =
    "Pick the donor (N, O, S or P) in the preview, then click a metal on the drawing.";
/// The full donor, chelate and stereo notes are in docs/fragment-joining.md.
const COORDINATION_HINT: &str = "Atoms stay in place · Esc cancels";
/// Dragging from the destination orients the fragment in every join mode.
const JOIN_HINT: &str = "Drag to orient · Shift/Ctrl snaps · Esc cancels";

/// What Join (⌘J) does, in the row and menu tooltip and in Help.
pub(super) const JOIN_COMMAND_HINT: &str =
    "Join two fragments, merge three or more atoms, or connect selected donors to a metal";

/// The wording shared by the inspector panel and the canvas bar.
struct JoinModeTexts {
    title: &'static str,
    intro: &'static str,
    /// What a click on the drawing does. Coordination says it in the intro.
    instruction: Option<&'static str>,
    footer: &'static str,
    bar_subtitle: &'static str,
}

fn join_mode_texts(mode: Connection) -> JoinModeTexts {
    let instruction = match mode {
        Connection::Connect | Connection::Auto => CONNECT_DETAIL,
        Connection::ShareAtom => SHARE_ATOM_DETAIL,
        Connection::FuseBond => FUSE_BOND_DETAIL,
        Connection::Coordinate => {
            return JoinModeTexts {
                title: "Coordinate in place",
                intro: COORDINATION_INTRO,
                instruction: None,
                footer: COORDINATION_HINT,
                bar_subtitle: "Pick a donor, then a metal",
            };
        }
    };
    JoinModeTexts {
        title: "Move & attach",
        intro: ATTACH_INTRO,
        instruction: Some(instruction),
        footer: JOIN_HINT,
        bar_subtitle: "Choose a destination · Drag to orient",
    }
}

/// The attachment point under the preview; coordination names its donor.
fn anchor_label(state: &State) -> String {
    match state.anchor {
        Anchor::Atom(id) if state.is_coordination() => {
            state.prepared.fragment.atom(id).map_or_else(
                || state.anchor.to_string(),
                |atom| format!("Donor: {} (atom {id})", atom.element),
            )
        }
        anchor => anchor.to_string(),
    }
}

impl App {
    /// Before committing style/text drafts: inspect only actual Join routes.
    /// Pure model guards remain authoritative for direct callers and previews.
    pub(super) fn generic_join_rejection(&self, message: &Message) -> bool {
        if self.tab.atom_text.is_some() {
            return false;
        }
        let mut message = message;
        while let Message::ContextMenu(super::context_menu::Action::Run(inner)) = message {
            message = inner;
        }
        if let Message::Canvas(crate::canvas::Edit::Template(point, _)) = message {
            return self.tab.joining.as_ref().is_some_and(|state| {
                state.revision == self.tab.revision
                    && state.epoch == self.tab.file_epoch
                    && state.prepared.generic_rejection(
                        *point,
                        self.tab.camera.world_len(PICK_RADIUS_PX),
                        state.anchor,
                        state.mode,
                    )
            });
        }
        let doc = &self.tab.doc;
        // A pending preparation is cancelled by these initiating commands;
        // cancel_join restores exactly these moving IDs as the selection.
        let selected = self
            .tab
            .joining
            .as_ref()
            .map_or(self.tab.selected.as_slice(), |state| {
                state.prepared.moving.as_slice()
            });
        if let Message::Join(Action::Begin | Action::BeginCoordination) = message {
            return !selected.is_empty()
                && selected
                    .iter()
                    .all(|id| doc.object_ids().any(|object| object == *id))
                && reshiki::joining::source_intersects_generic(doc, selected);
        }
        let Message::Shortcut(
            action @ (super::shortcuts::Action::Join | super::shortcuts::Action::MergeAtoms),
        ) = message
        else {
            return false;
        };
        if selected.iter().any(|id| doc.atom(*id).is_none())
            || selected
                .iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len()
                != selected.len()
        {
            return false;
        }
        let plan = if matches!(action, super::shortcuts::Action::MergeAtoms) {
            (selected.len() >= 3).then_some(JoinPlan::Merge)
        } else {
            reshiki::joining::join_plan(doc, selected)
        };
        plan.is_some_and(|plan| plan.generic_blocked(doc, selected))
    }

    /// Shared by the context row, its overflow menu and the selection menu.
    pub(super) fn selected_join_commands(&self) -> [super::workspace::RowCommand; 2] {
        use super::{shortcuts, workspace::RowCommand};
        let doc = &self.tab.doc;
        let selected: std::collections::HashSet<_> = self.tab.selected.iter().copied().collect();
        let atoms = selected.len() >= 2
            && doc
                .atoms
                .iter()
                .filter(|a| {
                    selected.contains(&a.id) && a.centroid.is_empty() && a.attachment.is_none()
                })
                .count()
                == self.tab.selected.len()
            && !doc
                .abbreviations
                .iter()
                .any(|group| group.members.iter().any(|id| selected.contains(id)));
        let active = self.tab.joining.is_none();
        [
            RowCommand {
                label: "Join",
                menu: "Join selected atoms or bonds",
                message: Message::Shortcut(shortcuts::Action::Join),
                enabled: active && atoms && self.tab.selected.len() >= 2,
            },
            RowCommand {
                label: "Merge atoms",
                menu: "Merge selected atoms",
                message: Message::Shortcut(shortcuts::Action::MergeAtoms),
                enabled: active && atoms && self.tab.selected.len() >= 3,
            },
        ]
    }

    /// Move & attach and Coordinate in place, shared by the context row, its
    /// overflow menu and the selection menu.
    pub(super) fn selected_attach_commands(&self) -> [super::workspace::RowCommand; 2] {
        use super::workspace::RowCommand;
        let atoms = self.selection_has_atoms();
        [
            RowCommand {
                label: "Move & attach…",
                menu: "Move & attach…",
                message: Message::Join(Action::Begin),
                enabled: atoms,
            },
            RowCommand {
                label: "Coordinate in place…",
                menu: "Coordinate in place…",
                message: Message::Join(Action::BeginCoordination),
                enabled: atoms,
            },
        ]
    }

    /// Use only selected chemical labels, falling back to the atom position when
    /// its label is hidden. Other objects and selection handles do not contribute.
    pub(super) fn merge_selected_atoms(&self) -> Result<(Document, Vec<u64>), String> {
        if reshiki::generic::touches(&self.tab.doc, &self.tab.selected) {
            return Err(reshiki::generic::JOIN_NOTICE.into());
        }
        let center = self.selected_atom_label_center(
            &self.tab.selected,
            "Select at least three distinct atoms to merge.",
        )?;
        reshiki::joining::merge_atoms_at(&self.tab.doc, &self.tab.selected, center)
    }

    /// Merge two atoms in the same fragment in place. When one atom is a
    /// degree-1 terminal stub and the other has degree >= 2, keep the anchored
    /// vertex in place so rings and junctions stay undistorted; otherwise place
    /// the merged atom at the selected labels' bounds center.
    pub(super) fn merge_selected_pair(
        &self,
        source: u64,
        target: u64,
    ) -> Result<(Document, Vec<u64>), String> {
        let pair = [source, target];
        if reshiki::generic::touches(&self.tab.doc, &pair) {
            return Err(reshiki::generic::JOIN_NOTICE.into());
        }
        let degree = |id| {
            self.tab
                .doc
                .bonds
                .iter()
                .filter(|b| b.a == id || b.b == id)
                .count()
        };
        let deg_source = degree(source);
        let deg_target = degree(target);
        if (deg_source == 1 && deg_target >= 2) || (deg_target == 1 && deg_source >= 2) {
            return reshiki::joining::merge_atom_pair(&self.tab.doc, source, target);
        }
        let center =
            self.selected_atom_label_center(&pair, "Select two distinct atoms to join.")?;
        reshiki::joining::merge_atom_pair_at(&self.tab.doc, source, target, center)
    }

    fn selected_atom_label_center(&self, ids: &[u64], empty: &str) -> Result<Point, String> {
        let drawn = self.tab.doc.abbreviation_render_copy();
        let mut bounds: Option<(Point, Point)> = None;
        for id in ids {
            let atom = self
                .tab
                .doc
                .atom(*id)
                .ok_or("Select only atoms to merge.")?;
            let (lo, hi) = reshiki::scene::atom_label_ink_bounds(atom, &drawn)
                .unwrap_or((atom.position, atom.position));
            bounds = Some(bounds.map_or((lo, hi), |(a, b)| {
                (
                    Point::new(a.x.min(lo.x), a.y.min(lo.y)),
                    Point::new(b.x.max(hi.x), b.y.max(hi.y)),
                )
            }));
        }
        let (lo, hi) = bounds.ok_or(empty)?;
        Ok(Point::new(
            ((f64::from(lo.x) + f64::from(hi.x)) / 2.) as f32,
            ((f64::from(lo.y) + f64::from(hi.y)) / 2.) as f32,
        ))
    }

    pub(super) fn cancel_join(&mut self) {
        if let Some(state) = self.tab.joining.take() {
            self.tab.selected = state
                .prepared
                .moving
                .into_iter()
                .filter(|id| self.tab.doc.all_ids().contains(id))
                .collect();
            self.tool = Tool::Select;
            self.tab.hover = None;
        }
    }
    pub(super) fn join_action(&mut self, action: Action) -> Task<Message> {
        match action {
            begin @ (Action::Begin | Action::BeginCoordination) => {
                // Reject before committing an inline draft or cancelling an
                // existing preparation, either of which can change editor state.
                if reshiki::joining::source_intersects_generic(&self.tab.doc, &self.tab.selected) {
                    self.status = reshiki::generic::JOIN_NOTICE.into();
                    self.error = true;
                    return Task::none();
                }
                if !self.finish_inline(true) {
                    return Task::none();
                }
                self.cancel_join();
                let mode = if matches!(begin, Action::BeginCoordination) {
                    Connection::Coordinate
                } else {
                    Connection::Connect
                };
                match Prepared::with_mode(&self.tab.doc, &self.tab.selected, mode) {
                    Ok(mut prepared) => {
                        prepared.dative_arrows = self.appearance.dative_arrows;
                        let selected_donor = (mode == Connection::Coordinate)
                            .then(|| {
                                self.tab.selected.iter().copied().find(|id| {
                                    prepared
                                        .fragment
                                        .atom(*id)
                                        .is_some_and(reshiki::joining::coordination_donor)
                                })
                            })
                            .flatten();
                        let anchor = selected_donor
                            .or_else(|| {
                                self.tab
                                    .hover
                                    .filter(|(_, epoch)| *epoch == self.tab.file_epoch)
                                    .and_then(|(p, _)| {
                                        prepared
                                            .fragment
                                            .nearest(p, self.tab.camera.world_len(PICK_RADIUS_PX))
                                    })
                            })
                            .map(Anchor::Atom)
                            .unwrap_or_else(|| prepared.default_anchor(mode));
                        self.tab.selected = prepared.moving.clone();
                        self.tab.joining = Some(State {
                            prepared,
                            anchor,
                            mode,
                            revision: self.tab.revision,
                            epoch: self.tab.file_epoch,
                        });
                        self.tool = Tool::Template;
                        self.palette = None;
                        self.inspector_open = true;
                        self.inspector_tab = InspectorTab::Properties;
                        self.tab.fit_to_view = false;
                        let status = if mode == Connection::Coordinate {
                            "Pick a donor, then click a metal"
                        } else {
                            "Pick an attachment point, then click a destination"
                        };
                        self.status = status.into();
                        self.error = false;
                    }
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                    }
                }
            }
            Action::Cancel => {
                self.cancel_join();
                self.error = false;
                self.status = "Move & attach canceled".into();
            }
            Action::Anchor(anchor) => {
                if let Some(state) = &mut self.tab.joining
                    && anchor.valid(&state.prepared.fragment)
                {
                    state.anchor = anchor;
                    if matches!(anchor, Anchor::Bond(..)) {
                        if state.mode == Connection::Coordinate {
                            self.status = "Coordination requires a donor atom, not a bond.".into();
                            self.error = true;
                            state.anchor = state.prepared.default_anchor(state.mode);
                            return Task::none();
                        }
                        state.mode = Connection::FuseBond;
                    } else if state.mode == Connection::FuseBond {
                        state.mode = Connection::Connect;
                    }
                }
            }
            Action::Mode(mode) => {
                if let Some(state) = &mut self.tab.joining {
                    if (state.mode == Connection::Coordinate) != (mode == Connection::Coordinate) {
                        match Prepared::with_mode(
                            &state.prepared.original,
                            &state.prepared.moving,
                            mode,
                        ) {
                            Ok(mut prepared) => {
                                prepared.dative_arrows = state.prepared.dative_arrows;
                                state.prepared = prepared;
                            }
                            Err(error) => {
                                self.status = error;
                                self.error = true;
                                return Task::none();
                            }
                        }
                    }
                    state.mode = mode;
                    if (mode == Connection::FuseBond) != matches!(state.anchor, Anchor::Bond(..)) {
                        state.anchor = state.prepared.default_anchor(mode);
                    }
                }
            }
        }
        Task::none()
    }
    pub(super) fn join_panel(&self) -> Element<'_, Message> {
        use super::workspace::{accessible_command, muted_text};
        let Some(state) = &self.tab.joining else {
            return text("Select a fragment to attach").into();
        };
        let texts = join_mode_texts(state.mode);
        let preview: Element<'_, Anchor> = canvas(TemplateAnchorPreview {
            document: &state.prepared.fragment,
            anchor: state.anchor,
            locants: None,
        })
        .width(Length::Fill)
        .height(200)
        .into();
        // The pick list is the one mode control, Coordinate in place included.
        let mut panel = column![
            text(texts.title).size(18),
            text(texts.intro).size(12).style(muted_text),
            crate::appearance::pick_list(
                [
                    Connection::Connect,
                    Connection::ShareAtom,
                    Connection::FuseBond,
                    Connection::Coordinate
                ],
                Some(state.mode),
                |mode| Message::Join(Action::Mode(mode))
            )
            .text_size(12)
            .width(Length::Fill),
            preview.map(|anchor| Message::Join(Action::Anchor(anchor))),
            text(anchor_label(state)).size(11).style(muted_text),
        ]
        .spacing(12);
        if let Some(instruction) = texts.instruction {
            panel = panel.push(text(instruction).size(12));
        }
        panel
            .push(text(texts.footer).size(11).style(muted_text))
            .push(
                accessible_command("coordination.cancel", "Cancel attachment", "Cancel")
                    .on_press(Message::Join(Action::Cancel)),
            )
            .into()
    }
    /// The canvas bar's content while a preparation is open; the context bar
    /// draws its frame.
    pub(super) fn join_bar(&self) -> Element<'_, Message> {
        use super::workspace::{CONTEXT_GAP, accessible_command, muted_text};
        let coordination = self
            .tab
            .joining
            .as_ref()
            .is_some_and(State::is_coordination);
        let texts = join_mode_texts(if coordination {
            Connection::Coordinate
        } else {
            Connection::Connect
        });
        row![
            text(texts.title).size(12),
            text(texts.bar_subtitle).size(11).style(muted_text),
            accessible_command("coordination.cancel-bar", "Cancel attachment", "Cancel")
                .on_press(Message::Join(Action::Cancel)),
        ]
        .spacing(CONTEXT_GAP)
        .align_y(iced::Alignment::Center)
        .into()
    }
}

/// The canvas status for a coordination placement that changed the drawing.
pub(super) const CONTACT_ADDED: &str = "Donor → metal contact added in place";

pub(super) fn coordination_status(outcome: &Coordination, marked: bool) -> &'static str {
    match (outcome, marked) {
        (Coordination::Added(_), false) => CONTACT_ADDED,
        (Coordination::AlreadyPresent, false) => "This donor is already coordinated to that metal",
        (Coordination::Added(_), true) => "Marked donor → metal contact added",
        (Coordination::AlreadyPresent, true) => {
            "This marked donor is already coordinated to that metal"
        }
    }
}

pub(super) fn cancels_draft(message: &Message) -> bool {
    (super::inline_text::commits_draft(message) && !matches!(message, Message::Canvas(_)))
        || matches!(
            message,
            Message::TemplateNavigate(_)
                | Message::Undo
                | Message::Redo
                | Message::TextStyle(_)
                | Message::ApplyFontSize
                | Message::ApplyTextColor
                | Message::TextAlign(_)
                | Message::TextSpacing(_)
                | Message::ApplyTextWidth
                | Message::CaptionAction(_)
        )
}

#[cfg(test)]
mod generic_tests;
#[cfg(test)]
mod tests;
