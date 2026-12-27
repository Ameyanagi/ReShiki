use super::{App, InspectorTab, Message};
use crate::canvas::Tool;
use iced::{
    Task,
    keyboard::{Key, Modifiers, key::Named},
};
use reshiki::{
    bonds::DoublePosition,
    document::{Document, Point},
    editing::{self, Arrange, Transform},
    hotkeys,
    scene::ring_contacts,
};

#[cfg(test)]
mod atom_target_tests;
#[cfg(test)]
mod delete_tests;
#[cfg(test)]
mod ring_tool_tests;

#[derive(Debug, Clone)]
pub enum Action {
    ReactionCopy,
    SelectRecent,
    SelectRing(u8),
    FixedLength,
    FixedAngles,
    Rulers,
    Crosshair,
    Nudge(f32, f32),
    DeleteKey,
    Join,
    MergeAtoms,
    CopyText(&'static str),
}

/// The shortcut of a menu or context row command, as `keys` shows it.
pub(super) fn label(message: &Message) -> Option<String> {
    binding(message).map(|(mods, key)| keys(mods, key))
}

const UNDO: (Modifiers, &str) = (Modifiers::COMMAND, "Z");

pub(super) fn undo_key() -> String {
    let (mods, key) = UNDO;
    keys(mods, key)
}

pub(super) use super::file_shortcuts::TabKey;

/// The keys of a document tab command, as `keys` shows them.
pub(super) fn tab_keys(tab: TabKey) -> String {
    let (mods, key) = super::file_shortcuts::tab_binding(tab);
    keys(mods, key)
}

/// The step-rotation keys for hints, as `keys` shows them: ⌥←/⌥→ 1° and
/// ⌥↑/⌥↓ 15° on macOS.
pub(super) fn rotation_keys() -> String {
    let alt = |key| keys(Modifiers::ALT, key);
    format!(
        "{}/{} 1° · {}/{} 15°",
        alt("Left"),
        alt("Right"),
        alt("Up"),
        alt("Down")
    )
}

/// A shortcut as menus, tooltips and Help show it: key symbols on macOS
/// (⇧R, ⌘G, ⌥⌘←, ↩, ⌫) and words elsewhere (Shift+R, Ctrl+G, Ctrl+Alt+Left,
/// Enter, Delete). An empty key gives the modifiers alone, as in "⌥ drag".
/// `Modifiers::COMMAND` is ⌘ on a Mac, also in a browser, and Ctrl elsewhere;
/// `platform::control_modifier` is ⌃.
pub(crate) fn keys(mods: Modifiers, key: &str) -> String {
    let mac = crate::platform::mac();
    let key = match key {
        "Enter" if mac => "↩",
        "Delete" if mac => "⌫",
        "Left" if mac => "←",
        "Right" if mac => "→",
        "Up" if mac => "↑",
        "Down" if mac => "↓",
        key => key,
    };
    if mac {
        [
            (mods.contains(crate::platform::control_modifier()), "⌃"),
            (mods.alt(), "⌥"),
            (mods.shift(), "⇧"),
            (mods.contains(Modifiers::COMMAND), "⌘"),
        ]
        .into_iter()
        .filter_map(|(held, symbol)| held.then_some(symbol))
        .chain([key])
        .collect()
    } else {
        [
            (mods.control(), "Ctrl"),
            (mods.alt(), "Alt"),
            (mods.shift(), "Shift"),
        ]
        .into_iter()
        .filter_map(|(held, name)| held.then_some(name))
        .chain((!key.is_empty()).then_some(key))
        .collect::<Vec<_>>()
        .join("+")
    }
}

/// `keys` as rich text spans, with the macOS key symbols in Lucida Grande:
/// the interface font lacks ⌥, ⌫ and ↩ and draws ⇧ as a hairline. A browser
/// has no Lucida Grande, so there they come from the bundled ReShiki Keys.
pub(super) fn spans(keys: &str) -> Vec<iced::widget::text::Span<'static>> {
    let mut spans = vec![];
    let mut rest = keys;
    while let Some(first) = rest.chars().next() {
        let symbols = symbol(first);
        let end = rest.find(|c| symbol(c) != symbols).unwrap_or(rest.len());
        let run = iced::widget::span(rest[..end].to_owned());
        spans.push(if symbols {
            run.font(iced::Font::with_name(if cfg!(target_arch = "wasm32") {
                "ReShiki Keys"
            } else {
                "Lucida Grande"
            }))
        } else {
            run
        });
        rest = &rest[end..];
    }
    spans
}

/// A macOS key symbol that `spans` draws in the shortcut font.
pub(super) fn symbol(c: char) -> bool {
    matches!(c, '⌘' | '⇧' | '⌥' | '⌃' | '⌫' | '↩')
}

/// Modifiers and key of the commands that have a shortcut in `key_message`,
/// or in `file_shortcuts` for the file commands.
fn binding(message: &Message) -> Option<(Modifiers, &'static str)> {
    let command = Modifiers::COMMAND;
    let shift = command | Modifiers::SHIFT;
    Some(match message {
        Message::New => super::file_shortcuts::tab_binding(TabKey::New),
        Message::Open => (command, "O"),
        Message::Save => (command, "S"),
        Message::SaveAs => (shift, "S"),
        Message::Printing(super::printing::Action::Start(reshiki::printing::Scope::Document)) => {
            (command, "P")
        }
        Message::Undo => UNDO,
        Message::Redo => (shift, "Z"),
        Message::Copy(cut) => (command, if *cut { "X" } else { "C" }),
        Message::Paste => (command, "V"),
        Message::CopyImage => (shift, "C"),
        Message::Settings(super::settings_page::Action::Open(None)) => (command, ","),
        Message::Commands(super::command_palette::Action::Open) => (command, "K"),
        Message::Optimization(super::optimization::Action::Begin) => (shift, "D"),
        Message::Xtb(super::xtb::Action::Entry(super::xtb::Entry::Rerun))
        | Message::Xtb(super::xtb::Action::Ts(super::xtb::ts::Action::Calculate(_))) => {
            (command, "R")
        }
        Message::Cleanup(super::cleanup::Action::Begin) => (shift, "K"),
        Message::Cleanup(super::cleanup::Action::Scheme) => (shift, "X"),
        Message::SelectAll => (command, "A"),
        Message::InvertSelection => (shift, "A"),
        Message::Group => (command, "G"),
        Message::Ungroup => (shift, "G"),
        Message::Shortcut(Action::Join) => (command, "J"),
        Message::Fit => (command, "/"),
        Message::BondDepth(front) => (command, if *front { "]" } else { "[" }),
        Message::Transform(Transform::FlipHorizontal) => (shift, "V"),
        Message::Transform(Transform::FlipVertical) => (shift, "H"),
        Message::Arrange(arrange) => (
            shift | Modifiers::ALT,
            match arrange {
                Arrange::AlignLeft => "L",
                Arrange::AlignHorizontal => "C",
                Arrange::AlignRight => "R",
                Arrange::AlignTop => "T",
                Arrange::AlignVertical => "M",
                Arrange::AlignBottom => "B",
                Arrange::DistributeHorizontal => "H",
                Arrange::DistributeVertical => "V",
            },
        ),
        Message::Delete => (Modifiers::empty(), "Delete"),
        Message::KeyboardDrawing(action) => {
            use super::keyboard_drawing::Action;
            (
                Modifiers::empty(),
                match action {
                    Action::Toggle => "F8",
                    // Keys of the keyboard drawing mode, through `keyboard_context_key`.
                    Action::Mark => "[",
                    Action::ClearMark => "Esc",
                    Action::Connect => "]",
                    Action::Coordinate => "}",
                    _ => return None,
                },
            )
        }
        Message::Shortcut(Action::SelectRing(size)) => (
            Modifiers::SHIFT,
            match size {
                3 => "3",
                4 => "4",
                5 => "5",
                6 => "6",
                7 => "7",
                8 => "8",
                _ => return None,
            },
        ),
        // Keys for the selected atom or ring, through `App::context_key`.
        Message::AtomText(super::atom_text::Action::Begin(None)) => (Modifiers::empty(), "Enter"),
        Message::ToggleSelectedRing => (Modifiers::SHIFT, "R"),
        _ => return None,
    })
}

/// Called only after focused widgets have had an opportunity to capture the key.
/// Character hotkeys use the modified character (including Caps Lock), except
/// Shift+digit ring selectors, which use the digit before Shift adds punctuation.
pub(super) fn key_message(key: &Key, modified: &Key, mods: Modifiers) -> Option<Message> {
    if super::help::is_shortcut(key, mods) {
        return Some(Message::ToggleHelp);
    }
    if super::command_palette::is_shortcut(key, mods) {
        return Some(Message::Commands(super::command_palette::Action::Open));
    }
    if mods.is_empty() && matches!(key, Key::Named(Named::F8)) {
        return Some(Message::KeyboardDrawing(
            super::keyboard_drawing::Action::Toggle,
        ));
    }
    if mods.command() {
        if mods.shift() && !mods.alt() && matches!(key, Key::Named(Named::ArrowRight)) {
            return Some(Message::Shortcut(Action::ReactionCopy));
        }
        // ⌘+ and ⌘= by the typed character: on a Japanese keyboard they are
        // Shift+; and Shift+-.
        if mods.shift()
            && !mods.alt()
            && matches!(modified, Key::Character(m) if m == "+" || m == "=")
        {
            return Some(Message::Zoom(1.25));
        }
        let Key::Character(c) = key else {
            return matches!(key, Key::Named(Named::Enter)).then_some(Message::InlineText(
                super::inline_text::Action::Finish(true),
            ));
        };
        let c = c.to_ascii_lowercase();
        if mods.alt() && mods.shift() {
            return Some(Message::Arrange(match c.as_str() {
                "l" => Arrange::AlignLeft,
                "c" => Arrange::AlignHorizontal,
                "r" => Arrange::AlignRight,
                "t" => Arrange::AlignTop,
                "m" => Arrange::AlignVertical,
                "b" => Arrange::AlignBottom,
                "h" => Arrange::DistributeHorizontal,
                "v" => Arrange::DistributeVertical,
                _ => return None,
            }));
        }
        if mods.alt() {
            return Some(match c.as_str() {
                "k" => Message::AromaticDisplay,
                "c" => Message::Shortcut(Action::CopyText("smiles")),
                "o" => Message::Shortcut(Action::CopyText("mol")),
                "p" => Message::Paste,
                "x" => Message::Shortcut(Action::Crosshair),
                _ => return None,
            });
        }
        if mods.shift() {
            return Some(match c.as_str() {
                "z" => Message::Redo,
                "a" => Message::InvertSelection,
                "g" => Message::Ungroup,
                "k" => Message::Cleanup(super::cleanup::Action::Begin),
                "x" => Message::Cleanup(super::cleanup::Action::Scheme),
                "h" => Message::Transform(Transform::FlipVertical),
                "v" => Message::Transform(Transform::FlipHorizontal),
                "d" => Message::Optimization(super::optimization::Action::Begin),
                "e" => Message::Inspector(InspectorTab::Export),
                "c" => Message::CopyImage,
                // ⌘+ is ⌘⇧= on US keyboards.
                "=" => Message::Zoom(1.25),
                _ => return None,
            });
        }
        return Some(match c.as_str() {
            "z" => Message::Undo,
            "y" if crate::platform::windows() => Message::Redo,
            "a" => Message::SelectAll,
            "g" => Message::Group,
            "c" => Message::Copy(false),
            "x" => Message::Copy(true),
            "v" => Message::Paste,
            "d" => Message::Shortcut(Action::CopyText("cdxml")),
            "r" if super::xtb::can_calculate() => {
                Message::Xtb(super::xtb::Action::Entry(super::xtb::Entry::Rerun))
            }
            "j" => Message::Shortcut(Action::Join),
            "i" => Message::Inspector(InspectorTab::Import),
            "l" => Message::Shortcut(Action::FixedLength),
            "e" => Message::Shortcut(Action::FixedAngles),
            "/" => Message::Fit,
            "=" | "+" => Message::Zoom(1.25),
            "-" => Message::Zoom(0.8),
            "," => Message::Settings(super::settings_page::Action::Open(None)),
            ";" => Message::Shortcut(Action::Rulers),
            "[" => Message::BondDepth(false),
            "]" => Message::BondDepth(true),
            _ => return None,
        });
    }
    if mods.control() || mods.logo() {
        return None;
    }
    if mods.alt() {
        return Some(match (key, mods.shift()) {
            (Key::Named(Named::ArrowUp), true) => Message::Transform(Transform::TiltX(-12.)),
            (Key::Named(Named::ArrowDown), true) => Message::Transform(Transform::TiltX(12.)),
            (Key::Named(Named::ArrowLeft), true) => Message::Transform(Transform::TiltY(12.)),
            (Key::Named(Named::ArrowRight), true) => Message::Transform(Transform::TiltY(-12.)),
            (Key::Named(Named::ArrowUp), false) => Message::Transform(Transform::Rotate(-15.)),
            (Key::Named(Named::ArrowDown), false) => Message::Transform(Transform::Rotate(15.)),
            (Key::Named(Named::ArrowLeft), false) => Message::Transform(Transform::Rotate(-1.)),
            (Key::Named(Named::ArrowRight), false) => Message::Transform(Transform::Rotate(1.)),
            (Key::Character(c), false)
                if crate::platform::windows() && c.eq_ignore_ascii_case("k") =>
            {
                Message::AromaticDisplay
            }
            _ => return None,
        });
    }
    // `:` has no drawing meaning, so it opens the command palette over any
    // target. Focused text fields capture it before this runs.
    // Some layouts type it with Shift and a digit, so check it first.
    if matches!(modified, Key::Character(c) if c == ":") {
        return Some(Message::Commands(super::command_palette::Action::Open));
    }
    if mods == Modifiers::SHIFT
        && let Key::Character(digit) = key
        && let [digit @ b'3'..=b'8'] = digit.as_bytes()
    {
        return Some(Message::Shortcut(Action::SelectRing(*digit - b'0')));
    }
    let step = if mods.shift() { 10. } else { 1. };
    Some(match modified {
        Key::Character(c) => Message::ContextKey(c.to_string()),
        Key::Named(Named::Space) if mods.is_empty() => Message::Shortcut(Action::SelectRecent),
        Key::Named(Named::Space) => Message::Tool(Tool::Select),
        Key::Named(Named::Delete | Named::Backspace) if mods.is_empty() => {
            Message::Shortcut(Action::DeleteKey)
        }
        Key::Named(Named::Delete | Named::Backspace) => Message::Delete,
        Key::Named(Named::Enter) => Message::ContextKey("Enter".into()),
        Key::Named(Named::Escape) => Message::Escape,
        Key::Named(Named::ArrowLeft) => Message::Shortcut(Action::Nudge(-step, 0.)),
        Key::Named(Named::ArrowRight) => Message::Shortcut(Action::Nudge(step, 0.)),
        Key::Named(Named::ArrowUp) => Message::Shortcut(Action::Nudge(0., -step)),
        Key::Named(Named::ArrowDown) => Message::Shortcut(Action::Nudge(0., step)),
        _ => return None,
    })
}

impl App {
    pub(super) fn shortcut_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::ReactionCopy if self.refuse_model_view_geometry() => return Task::none(),
            Action::ReactionCopy => self.reaction_copy_shortcut(),
            Action::SelectRecent => self.select_recent_shortcut(),
            Action::SelectRing(size) => {
                if (3..=8).contains(&size) {
                    return self
                        .update(Message::Palette(super::palettes::Action::Ring(size, false)));
                }
            }
            Action::FixedLength => {
                return self.update(Message::FixedLength(!self.tab.bond_drawing.fixed_length));
            }
            Action::FixedAngles => {
                return self.update(Message::FixedAngles(!self.tab.bond_drawing.fixed_angles));
            }
            Action::Rulers => {
                return self.update(Message::View(super::view_settings::Action::Rulers(
                    !self.guides.rulers,
                )));
            }
            Action::Crosshair => {
                return self.update(Message::View(super::view_settings::Action::Crosshair(
                    !self.guides.crosshair,
                )));
            }
            Action::Nudge(x, y) if self.selected_model_view().is_some() => {
                if let Some(atom) = self.selected_model_view() {
                    self.model_edit(crate::canvas::Edit::MoveModelView(
                        atom,
                        reshiki::document::Point::new(x, y),
                    ));
                }
            }
            // ↑ and ↓ choose orbitals right after one was chosen in the xTB
            // Orbitals tab, until the drawing changes or something is selected.
            Action::Nudge(x, y) if x == 0. && self.xtb_orbital_keys() => {
                return self.xtb_action(super::xtb::Action::Orbitals(
                    super::xtb::orbitals::Action::Step(if y < 0. { 1 } else { -1 }),
                ));
            }
            Action::Nudge(x, y) if self.connecting().is_some() => {
                return self.equipment_action(super::equipment::Action::Step(if x + y < 0. {
                    -1
                } else {
                    1
                }));
            }
            Action::Nudge(x, y) => {
                self.sync_keyboard_drawing();
                if self.tool.selects()
                    && self.tab.keyboard_drawing.active()
                    && let Some(direction) = reshiki::keyboard_drawing::Direction::from_delta(x, y)
                {
                    return self.keyboard_drawing_action(
                        super::keyboard_drawing::Action::Navigate(
                            direction,
                            x.abs().max(y.abs()) > 1.,
                        ),
                    );
                }
                let before = self.tab.doc.clone();
                let ids = if self.tool == Tool::EditPoints {
                    self.tab.selected.clone()
                } else {
                    reshiki::attachments::movement_selection(&self.tab.doc, &self.tab.selected)
                };
                self.tab.doc.translate(&ids, x, y);
                self.changed(before);
            }
            Action::DeleteKey => {
                use reshiki::keyboard_drawing::Target;

                if self.delete_selected_model_view() {
                    return Task::none();
                }
                if let Some((a, b)) = self.selected_bond() {
                    self.delete_bond(a, b);
                    return Task::none();
                }
                self.sync_keyboard_drawing();
                // The automatic starting point is hidden until the user targets
                // it. Neither resetting an atom to carbon nor deleting may use it.
                let hotspot = (self.tool.selects()
                    && self.tab.keyboard_drawing.active()
                    && self.tab.keyboard_drawing.shown())
                .then(|| self.tab.keyboard_drawing.target());
                let from_hotspot = matches!(hotspot, Some(Target::Atom(_) | Target::Bond(..)));
                let (target, bond) = match hotspot {
                    Some(Target::Atom(id)) => (Some(id), None),
                    Some(Target::Bond(a, b)) => (None, Some((a, b))),
                    _ => {
                        // A pointer hit on a model cannot reach its source drawing.
                        let covered_by_model = self.tab.hover.is_some_and(|(point, epoch)| {
                            epoch == self.tab.file_epoch
                                && crate::canvas::selected_model_at(
                                    &self.tab.doc,
                                    point,
                                    10. / self.tab.camera.zoom,
                                )
                                .is_some()
                        });
                        if covered_by_model {
                            (None, None)
                        } else {
                            self.hovered_target()
                        }
                    }
                };
                let doc = &self.tab.doc;
                // A crystal site keeps its charge as carbon, like the `c` key.
                let on_crystal_site = target.is_some_and(|id| {
                    doc.models
                        .iter()
                        .any(|m| m.cell.is_some() && m.contains(id))
                });
                if let Some(id) = target
                    && let Some(atom) = doc.atom(id)
                    && atom.centroid.is_empty()
                    && doc.abbreviation_containing(id).is_none()
                    && (atom.element != "C"
                        || atom.isotope != 0
                        || (!on_crystal_site && atom.charge != 0))
                    && let Some(result) =
                        hotkeys::atom_edit(doc, id, "c", self.tab.bond_drawing.length)
                {
                    let position = atom.position;
                    let charge = if on_crystal_site { atom.charge } else { 0 };
                    let status = if charge == 0 {
                        "Changed to carbon".into()
                    } else {
                        super::canvas_edit::click::charge_kept_status("C", charge)
                    };
                    let result = result.map(|(mut doc, _)| {
                        if let Some(atom) = doc.atom_mut(id) {
                            atom.charge = charge;
                            atom.isotope = 0;
                            atom.display.carbons = None;
                            atom.display.hydrogens = None;
                        }
                        (doc, vec![id])
                    });
                    if self.commit_hotkey(result, &status) {
                        self.tab.labels_dirty = true;
                        if !from_hotspot {
                            self.tab.hover = Some((position, self.tab.file_epoch));
                        }
                    }
                } else if self.tab.selected.is_empty() {
                    if let Some(id) = target {
                        let before = self.tab.doc.clone();
                        self.tab.doc.delete(&[id]);
                        self.changed(before);
                    } else if let Some((a, b)) = bond {
                        self.delete_bond(a, b);
                    }
                } else {
                    self.delete_selection();
                }
            }
            Action::Join => {
                if self.refuse_model_view_geometry() {
                    return Task::none();
                }
                let (result, status) = match self.join_shortcut() {
                    Ok((doc, selected, status)) => (Ok((doc, selected)), status),
                    Err(error) => (Err(error), String::new()),
                };
                self.commit_hotkey(result, &status);
            }
            Action::MergeAtoms => {
                if self.refuse_model_view_geometry() {
                    return Task::none();
                }
                let result = self.merge_selected_atoms();
                self.commit_hotkey(result, "Merged selected atoms");
            }
            Action::CopyText(format) => {
                if self.tab.selected.is_empty() {
                    self.status = "Select a structure to copy".into();
                    return Task::none();
                }
                if format == "smiles" {
                    return self.copy_chemical_text();
                }
                if let Some(format) = reshiki::clipboard::CopyFormat::ALL
                    .into_iter()
                    .find(|candidate| candidate.code() == format)
                {
                    return self.copy_as(format);
                }
                self.status = "Unsupported copy format".into();
                self.error = true;
            }
        }
        Task::none()
    }

    /// The joined drawing, its selection and the status caption.
    pub(super) fn join_shortcut(&self) -> Result<(Document, Vec<u64>, String), String> {
        use reshiki::{
            joining::{self, JoinPlan, Prepared},
            templates::{Anchor, Connection},
        };
        const JOINED: &str = "Joined selected atoms or bonds";
        let doc = &self.tab.doc;
        let plan = joining::join_plan(doc, &self.tab.selected);
        // Coordination checks each contact's own endpoints; atoms it ignores
        // or skips must not block the others.
        if !matches!(plan, Some(JoinPlan::Coordinate(_))) {
            if reshiki::generic::touches(doc, &self.tab.selected) {
                return Err(reshiki::generic::JOIN_NOTICE.into());
            }
            joining::shown_in_3d(doc, &self.tab.selected)?;
        }
        match plan {
            Some(JoinPlan::Coordinate(plan)) => {
                let mut selected: Vec<_> = plan.pairs.iter().map(|&(donor, _)| donor).collect();
                for &(_, metal) in &plan.pairs {
                    if !selected.contains(&metal) {
                        selected.push(metal);
                    }
                }
                match joining::coordinate_many(doc, &plan) {
                    Ok(outcome) if outcome.added.is_empty() => Ok((
                        outcome.document,
                        selected,
                        "All selected contacts already exist".into(),
                    )),
                    Ok(mut outcome) => {
                        if self.appearance.dative_arrows {
                            joining::show_new_contacts_as_arrows(doc, &mut outcome.document);
                        }
                        let mut status =
                            format!("Coordinated {}", contacts_text(doc, &outcome.added));
                        if !outcome.skipped.is_empty() {
                            status += &format!(" · skipped {}", skipped_text(doc, &outcome.skipped));
                        }
                        Ok((outcome.document, selected, status))
                    }
                    // An explicit pair keeps its specific reason.
                    Err(error) if self.tab.selected.len() == 2 => Err(error.message),
                    Err(error) if error.skipped.is_empty() => Err("Select a donor (N, O, S or P) and a metal to coordinate; Join does not merge metals".into()),
                    Err(error) => Err(format!(
                        "No contact added: {}",
                        skipped_text(doc, &error.skipped)
                    )),
                }
            }
            Some(JoinPlan::ShareAtom { source, target }) => {
                if let (Some(a), Some(b)) = (doc.atom(source), doc.atom(target)) {
                    if a.element != b.element || a.charge != b.charge {
                        return Err(format!(
                            "Join shares only atoms of the same element and charge; {} and {} differ",
                            ion_name(a),
                            ion_name(b)
                        ));
                    }
                    // Metals skip the template check below; never drop their metadata.
                    if !reshiki::templates::compatible(a, b) {
                        return Err("Join cannot share atoms with an isotope, radical, mark, atom map, stereo or fixed hydrogens".into());
                    }
                }
                let prepared = Prepared::new(&self.tab.doc, &[source])?;
                let point = prepared
                    .base
                    .atom(target)
                    .ok_or("Select attachment atoms from two separate fragments")?
                    .position;
                prepared
                    .place(point, None, 1., Anchor::Atom(source), Connection::ShareAtom)
                    .map(|(doc, selected)| (doc, selected, JOINED.into()))
            }
            Some(JoinPlan::FuseBond { source, target }) => {
                let prepared = Prepared::new(&self.tab.doc, &[source.0, source.1])?;
                let a = prepared
                    .base
                    .atom(target.0)
                    .ok_or("Choose bonds from separate fragments")?
                    .position;
                let b = prepared
                    .base
                    .atom(target.1)
                    .ok_or("Choose bonds from separate fragments")?
                    .position;
                prepared
                    .place(
                        Point::new((a.x + b.x) / 2., (a.y + b.y) / 2.),
                        None,
                        1.,
                        Anchor::Bond(source.0, source.1),
                        Connection::FuseBond,
                    )
                    .map(|(doc, selected)| (doc, selected, JOINED.into()))
            }
            Some(JoinPlan::MergePair { source, target }) => self
                .merge_selected_pair(source, target)
                .map(|(doc, selected)| (doc, selected, JOINED.into())),
            Some(JoinPlan::Merge) => self
                .merge_selected_atoms()
                .map(|(doc, selected)| (doc, selected, JOINED.into())),
            None => {
                const SELECTION_NOTICE: &str = "Select two atoms, two bonds from separate fragments, or at least three atoms to merge";
                Err(SELECTION_NOTICE.into())
            }
        }
    }

    pub(super) fn commit_hotkey(
        &mut self,
        result: Result<(Document, Vec<u64>), String>,
        status: &str,
    ) -> bool {
        match result {
            Ok((doc, selected)) => {
                let before = std::mem::replace(&mut self.tab.doc, doc);
                let previous_selection = std::mem::replace(&mut self.tab.selected, selected);
                self.error = false;
                self.changed(before);
                if self.error {
                    self.tab.selected = previous_selection;
                    return false;
                }
                // A key left by the hotkey's new selection is cleared here.
                self.tab
                    .key_object
                    .refresh(&self.tab.doc, &self.tab.selected);
                // Keep the transaction's data-loss notice above a shortcut's
                // ordinary success caption, such as “Double bond”.
                if self.status != super::CELL_REMOVED_NOTICE {
                    self.status = status.into();
                }
                self.sync_typography();
                self.sync_bonds();
                true
            }
            Err(error) => {
                self.status = error;
                self.error = true;
                false
            }
        }
    }

    /// The atom, or else the bond, under the pointer.
    pub(super) fn hovered_target(&self) -> (Option<u64>, Option<(u64, u64)>) {
        let point = self
            .tab
            .hover
            .filter(|(_, epoch)| *epoch == self.tab.file_epoch)
            .map(|(p, _)| p);
        let hovered_atom = point.and_then(|p| {
            let radius = 10. / self.tab.camera.zoom;
            // The visible label owns its hydrogens, isotope and charge even
            // when their glyphs extend beyond the atom's center hit radius.
            // Do not pad the label here: nearby bonds must remain targetable.
            reshiki::scene::atom_label_hit(&self.tab.doc, p, 0.)
                .or_else(|| self.tab.doc.nearest(p, radius))
        });
        let hovered_bond = if hovered_atom.is_none() {
            point
                .and_then(|p| editing::nearest_bond(&self.tab.doc, p, 7. / self.tab.camera.zoom))
                .and_then(|i| self.tab.doc.bonds.get(i))
                .map(|b| (b.a, b.b))
        } else {
            None
        };
        (hovered_atom, hovered_bond)
    }

    pub(super) fn context_key(&mut self, key: &str) -> Task<Message> {
        if self.selected_model_view().is_some() {
            return match key {
                "/" | "?" | "=" | "Enter" => {
                    self.update(Message::Inspector(super::InspectorTab::Properties))
                }
                "g" => Task::none(),
                _ => {
                    self.status = "Select the 2D drawing to edit its structure".into();
                    self.error = false;
                    Task::none()
                }
            };
        }
        self.sync_keyboard_drawing();
        let (hovered_atom, hovered_bond) = self.hovered_target();
        // Connect a selected equipment piece by its joints.
        if self.connecting().is_some() && key == "Enter" {
            return self.equipment_action(super::equipment::Action::Seat);
        }
        let hotspot = self.tool.selects()
            && self.tab.keyboard_drawing.active()
            && !matches!(
                self.tab.keyboard_drawing.target(),
                reshiki::keyboard_drawing::Target::Blank(_)
            );
        if key == "j"
            && hovered_atom.is_none()
            && hovered_bond.is_none()
            && !hotspot
            && self.pieces_selected()
        {
            return self.equipment_action(super::equipment::Action::Connect);
        }
        if self.tool.selects() && self.tab.keyboard_drawing.active() {
            return self.keyboard_context_key(key);
        }
        let atom = hovered_atom.or_else(|| {
            if hovered_bond.is_none() {
                match self.tab.selected.as_slice() {
                    [id] if self.tab.doc.atom(*id).is_some() => Some(*id),
                    _ => None,
                }
            } else {
                None
            }
        });
        let bond = hovered_bond.or_else(|| {
            if atom.is_none() {
                match self.tab.selected.as_slice() {
                    [a, b]
                        if self
                            .tab
                            .doc
                            .bonds
                            .iter()
                            .any(|e| (e.a == *a && e.b == *b) || (e.a == *b && e.b == *a)) =>
                    {
                        Some((*a, *b))
                    }
                    _ => None,
                }
            } else {
                None
            }
        });
        self.context_key_resolved(
            key,
            atom,
            bond,
            false,
            hovered_atom.is_some() || hovered_bond.is_some(),
        )
    }

    /// The keyboard mode supplies its hotspot directly, without synthesizing
    /// hover events or relying on the selection created by the previous edit.
    pub(super) fn context_key_at(
        &mut self,
        key: &str,
        target: reshiki::keyboard_drawing::Target,
    ) -> Task<Message> {
        let (atom, bond) = match target {
            reshiki::keyboard_drawing::Target::Atom(id) => (Some(id), None),
            reshiki::keyboard_drawing::Target::Bond(a, b) => (None, Some((a, b))),
            reshiki::keyboard_drawing::Target::Blank(_) => (None, None),
        };
        self.context_key_resolved(key, atom, bond, true, false)
    }

    pub(super) fn context_key_resolved(
        &mut self,
        key: &str,
        atom: Option<u64>,
        bond: Option<(u64, u64)>,
        explicit: bool,
        pointed: bool,
    ) -> Task<Message> {
        // Hover attachment wins even when placement automatically selected the
        // previous ring. Only an unpointed selection gives `a` a display action.
        if key == "a" && !explicit && !pointed && self.aromatic_display_selection() {
            return self.update(Message::AromaticDisplay);
        }
        // A key on a Cp ring's line picks the line. Its two end atoms, already
        // selected as atoms, stay an ordinary selection.
        let ring_line = bond
            .filter(|&(a, b)| {
                let atoms = matches!(*self.tab.selected.as_slice(),
                    [x, y] if (x, y) == (a, b) || (x, y) == (b, a));
                (pointed || !atoms || self.selected_bond().is_some())
                    && ring_contacts(&self.tab.doc, a, b).is_some()
            })
            .map(|bond| (bond, self.tab.file_epoch));
        if key == "g" {
            if let Some(id) = atom {
                self.edit(crate::canvas::Edit::Select(vec![id]));
            } else if let Some((a, b)) = bond {
                self.edit(crate::canvas::Edit::Select(vec![a, b]));
                self.tab.selected_bond = ring_line;
            }
            return Task::none();
        }
        // `?` over a target opens its properties; anywhere else it opens Help.
        if key == "?" && atom.is_none() && bond.is_none() {
            return self.update(Message::ToggleHelp);
        }
        if ["/", "?", "=", "Enter"].contains(&key) {
            if key == "Enter"
                && !explicit
                && self
                    .tab
                    .selected
                    .iter()
                    .filter(|id| self.tab.doc.atom(**id).is_some())
                    .count()
                    > 1
            {
                return self.update(Message::AtomText(if self.atom_text_target().is_some() {
                    super::atom_text::Action::Begin(None)
                } else {
                    super::atom_text::Action::ContractSelection
                }));
            }
            if let Some(id) = atom {
                self.edit(crate::canvas::Edit::Select(vec![id]));
                if ["=", "Enter"].contains(&key) {
                    return self
                        .update(Message::AtomText(super::atom_text::Action::Begin(Some(id))));
                }
            } else if let Some((a, b)) = bond {
                self.edit(crate::canvas::Edit::Select(vec![a, b]));
                self.tab.selected_bond = ring_line;
            }
            return self.update(Message::Inspector(InspectorTab::Properties));
        }
        if let Some((a, b)) = bond {
            if let Some(preset) = hotkeys::bond_preset(key) {
                if self
                    .tab
                    .doc
                    .abbreviations
                    .iter()
                    .any(|g| g.members.contains(&a) || g.members.contains(&b))
                {
                    self.status = "Expand the abbreviation before changing its bonds".into();
                    self.error = true;
                    return Task::none();
                }
                if self.style_ring_line(a, b, preset) {
                    self.tab.selected_bond = ring_line;
                    return Task::none();
                }
                self.tab.selected = vec![a, b];
                self.tab
                    .key_object
                    .refresh(&self.tab.doc, &self.tab.selected);
                // Repeated 2 cycles placement while keeping chemical order intact.
                if key == "2"
                    && let Some(current) = self.tab.doc.bonds.iter().find(|e| {
                        ((e.a == a && e.b == b) || (e.a == b && e.b == a))
                            && reshiki::bonds::BondPreset::of(e)
                                == Some(reshiki::bonds::BondPreset::Double)
                    })
                {
                    return self.update(Message::BondPosition(
                        reshiki::scene::effective_double_position(&self.tab.doc, current).cycled(),
                    ));
                }
                let result =
                    hotkeys::bond_edit(&self.tab.doc, a, b, preset).map(|doc| (doc, vec![a, b]));
                self.commit_hotkey(result, &format!("{preset} bond"));
                return Task::none();
            }
            let message = match key {
                "l" => Some(Message::BondPosition(DoublePosition::Left)),
                "c" => Some(Message::BondPosition(DoublePosition::Center)),
                "r" => Some(Message::BondPosition(DoublePosition::Right)),
                "f" => Some(Message::BondDepth(true)),
                _ => None,
            };
            if let Some(message) = message {
                self.tab.selected = vec![a, b];
                if ring_line.is_some() {
                    self.tab.selected_bond = ring_line;
                }
                self.tab
                    .key_object
                    .refresh(&self.tab.doc, &self.tab.selected);
                return self.update(message);
            }
        }
        let start = atom
            .filter(|_| explicit)
            .and_then(|id| self.tab.keyboard_drawing.chain_start(id));
        if let Some(id) = atom
            && let Some(result) =
                hotkeys::atom_edit_from(&self.tab.doc, id, key, self.tab.bond_drawing.length, start)
        {
            let focus = result.as_ref().ok().map(|(_, focus)| *focus);
            let result = result.map(|(doc, focus)| (doc, vec![focus]));
            let closed = start.is_some() && focus == start;
            let status = if closed {
                "Ring closed"
            } else {
                "Atom shortcut applied"
            };
            if self.commit_hotkey(result, status) {
                if hotkeys::atom_label(key)
                    .is_some_and(|(_, mode)| mode == reshiki::atom_text::Mode::Auto)
                    && self
                        .tab
                        .doc
                        .models
                        .iter()
                        .any(|m| m.cell.is_some() && m.contains(id))
                    && let Some(atom) = self.tab.doc.atom(id)
                    && atom.charge != 0
                {
                    self.status =
                        super::canvas_edit::click::charge_kept_status(&atom.element, atom.charge);
                }
                self.tab.labels_dirty = true;
                if explicit {
                    if let Some(focus) = focus {
                        self.tab.keyboard_drawing.set_target(
                            reshiki::keyboard_drawing::Target::Atom(focus),
                            &self.tab.doc,
                        );
                        let next_start = if matches!(key, "0" | "1") && !closed {
                            Some(start.unwrap_or(id))
                        } else if matches!(key, "+" | "-" | "d")
                            || hotkeys::atom_label(key)
                                .is_some_and(|(_, mode)| mode == reshiki::atom_text::Mode::Auto)
                        {
                            start
                        } else {
                            None
                        };
                        self.tab.keyboard_drawing.set_chain_start(next_start);
                    }
                } else {
                    // Continue ordinary hover growth until the pointer moves again.
                    self.tab.hover = self
                        .tab
                        .selected
                        .first()
                        .and_then(|id| self.tab.doc.atom(*id))
                        .map(|a| (a.position, self.tab.file_epoch));
                }
            }
            return Task::none();
        }
        if (atom.is_some() || bond.is_some())
            && let Some(result) =
                hotkeys::ring_edit(&self.tab.doc, atom, bond, key, self.tab.bond_drawing.length)
        {
            self.commit_hotkey(result, "Ring attached");
            return Task::none();
        }
        self.empty_context_key(key)
    }

    /// Keys without a contextual chemistry action keep their ordinary drawing
    /// tool behavior, including Text, chain and graphic shortcuts.
    pub(super) fn empty_context_key(&mut self, key: &str) -> Task<Message> {
        if key == "?" {
            return self.update(Message::ToggleHelp);
        }
        if ["/", "=", "Enter"].contains(&key) {
            return self.update(Message::Inspector(InspectorTab::Properties));
        }
        // No contextual action: select a drawing tool. Preserve useful nonconflicting aliases.
        let tool = match key {
            " " | "v" => Some(Tool::Select),
            "l" => Some(Tool::Lasso),
            "x" | "b" | "1" => Some(Tool::Bond(1)),
            "2" => Some(Tool::Bond(2)),
            "3" => Some(Tool::Bond(3)),
            "4" => Some(Tool::StyledBond(reshiki::bonds::BondPreset::Quadruple)),
            "X" => Some(Tool::Chain(reshiki::chains::ChainMode::Straight)),
            "r" => Some(Tool::Ring),
            "R" => return self.update(Message::ToggleAromaticRing),
            "j" => {
                self.ring_size = 6;
                self.aromatic_ring = true;
                Some(Tool::RingPreset(reshiki::rings::Preset::Benzene))
            }
            "J" => Some(Tool::RingPreset(reshiki::rings::Preset::Cyclopentadiene)),
            "a" | "e" => Some(Tool::Arrow),
            "t" => Some(Tool::Text),
            "T" => Some(Tool::Graphic(reshiki::graphics::GraphicKind::Brackets)),
            "E" => Some(Tool::Graphic(reshiki::graphics::GraphicKind::Symbol(
                reshiki::scientific::SymbolKind::CirclePlus,
            ))),
            "G" => Some(Tool::Graphic(reshiki::graphics::GraphicKind::Orbital(
                reshiki::scientific::OrbitalKind::P,
            ))),
            _ => None,
        };
        if let Some(tool) = tool {
            return self.update(Message::Tool(tool));
        }
        if let Some((label, reshiki::atom_text::Mode::Auto)) = hotkeys::atom_label(key) {
            return self.update(Message::Element(label.into()));
        }
        Task::none()
    }

    pub(super) fn aromatic_display_selection(&self) -> bool {
        reshiki::rings::selected_cycle(&self.tab.doc, &self.tab.selected).is_some()
            && self.tab.doc.bonds.iter().any(|bond| {
                self.tab.selected.contains(&bond.a)
                    && self.tab.selected.contains(&bond.b)
                    && matches!(bond.order, 2 | 4)
            })
    }
}

// An independent diagram elsewhere on the page must not block a selected ring's display edit.
// Keep validation for the complete selected molecule, and preserve the rest of the document.
pub(super) async fn aromatic_selection(
    engine: reshiki::engine::LocalEngine,
    mut request: reshiki::engine::Request,
) -> Result<reshiki::engine::Response, String> {
    use reshiki::engine::ChemistryEngine;
    let Some(original) = request.document.as_mut() else {
        return engine.execute(request).await;
    };
    original.validate()?;
    let selected = request.selected_ids.as_deref().unwrap_or_default();
    let atoms: Vec<_> = original.atoms.iter().map(|a| a.id).collect();
    let scope: Vec<_> = reshiki::editing::groups(original, &atoms)
        .into_iter()
        .filter(|g| g.iter().any(|id| selected.contains(id)))
        .flatten()
        .collect();
    if scope.is_empty() || scope.len() == atoms.len() {
        return engine.execute(request).await;
    }
    let fragment = reshiki::editing::selection(original, &scope);
    let mut original = std::mem::replace(original, fragment);
    let mut response = engine.execute(request).await?;
    let edited = response
        .document
        .ok_or("The ring edit returned no drawing")?;
    for atom in &mut original.atoms {
        if let Some(new) = edited.atom(atom.id) {
            *atom = new.clone();
        }
    }
    for bond in &mut original.bonds {
        if let Some(new) = edited
            .bonds
            .iter()
            .find(|b| (b.a == bond.a && b.b == bond.b) || (b.a == bond.b && b.b == bond.a))
        {
            *bond = new.clone();
        }
    }
    original.validate()?;
    response.document = Some(original);
    response.analysis = None; // A fragment's formula is not the whole drawing's formula.
    Ok(response)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod compatibility_tests;

#[cfg(test)]
mod coordination_tests;

#[cfg(test)]
mod integration_tests;

/// "Co", "Co3+", "N−".
fn ion_name(atom: &reshiki::document::Atom) -> String {
    let sign = if atom.charge > 0 { "+" } else { "−" };
    match atom.charge.unsigned_abs() {
        0 => atom.element.clone(),
        1 => format!("{}{sign}", atom.element),
        n => format!("{}{n}{sign}", atom.element),
    }
}

fn atom_name(doc: &Document, id: u64) -> String {
    doc.atom(id).map_or_else(
        || format!("#{id}"),
        |atom| format!("{} #{id}", atom.element),
    )
}

/// "N #2, N #5 → Co #1 and N #13 → Ni #14"; more than three donors of one
/// metal are counted. `added` is ordered by metal.
fn contacts_text(doc: &Document, added: &[(u64, u64)]) -> String {
    let mut groups: Vec<(u64, Vec<u64>)> = vec![];
    for &(donor, metal) in added {
        match groups.last_mut() {
            Some((last, donors)) if *last == metal => donors.push(donor),
            _ => groups.push((metal, vec![donor])),
        }
    }
    groups
        .iter()
        .map(|(metal, donors)| {
            let who = if donors.len() > 3 {
                format!("{} donors", donors.len())
            } else {
                donors
                    .iter()
                    .map(|id| atom_name(doc, *id))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            format!("{who} → {}", atom_name(doc, *metal))
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

/// "N #9 (too far from Co #1), O #4 (the donor has no supported lone pair …)".
fn skipped_text(doc: &Document, skipped: &[(u64, u64, reshiki::joining::Skip)]) -> String {
    skipped
        .iter()
        .map(|(donor, metal, why)| {
            let why = match why {
                reshiki::joining::Skip::TooFar => {
                    format!("too far from {}", atom_name(doc, *metal))
                }
                // The first clause of the contact's own refusal, lowercased.
                reshiki::joining::Skip::Rejected(message) => {
                    let clause = message.split([';', '.']).next().unwrap_or(message).trim();
                    let mut chars = clause.chars();
                    chars.next().map_or_else(String::new, |first| {
                        first.to_lowercase().chain(chars).collect()
                    })
                }
            };
            format!("{} ({why})", atom_name(doc, *donor))
        })
        .collect::<Vec<_>>()
        .join(", ")
}
