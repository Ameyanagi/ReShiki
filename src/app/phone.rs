//! The browser editor on a phone: the drawing across the whole width, with
//! the common tools under the thumb instead of the palette and side panel.
//! Every control sends the message its desktop counterpart sends.
use super::{
    App, Message,
    document_tab::TabId,
    icons::{Glyph, Icon},
    inspector::{deferred_generic_properties, molecular_weight},
    palettes,
    workspace::{control, error_text, muted_text, panel, tool_name},
};
use crate::canvas::Tool;
use iced::widget::{Space, canvas, column, container, row, text};
use iced::{Alignment, Element, Length, Task};
use reshiki::{accessibility::button, bonds::BondPreset, models3d::crystal, rings};
use std::collections::HashSet;

mod swipe;

/// Windows with a shorter side than this get the phone layout.
const SHORT_SIDE: f32 = 600.;
/// From this width on, as on a phone held sideways, options sit beside the tools.
const ONE_ROW: f32 = 600.;
/// Under this height, as on its side or with the keyboard open, dialogs give
/// up their margins.
const SHORT: f32 = 360.;
/// The height of every bar and the least width of most targets.
const TARGET: f32 = 48.;
const BAR: f32 = TARGET + 4.;
/// Paper left around a fitted drawing, in total for both sides.
pub(super) const FIT_MARGIN: f32 = 40.;

static ELEMENTS: [&str; 7] = ["C", "N", "O", "F", "S", "Cl", "Br"];
static MORE_ELEMENTS: [&str; 20] = [
    "H", "B", "Si", "P", "Se", "I", "Li", "Na", "K", "Mg", "Ca", "Al", "Ti", "Fe", "Co", "Ni",
    "Cu", "Zn", "Pd", "Pt",
];

pub(super) struct State {
    device: bool,
    pub(super) sheet: Option<Sheet>,
    /// The tab, file epoch and revision the sheet was opened on.
    drawing: Option<(TabId, u64, u64)>,
    /// What the Properties sheet shows, calculated when it opens.
    properties: Option<Properties>,
}

struct Properties {
    scope: &'static str,
    /// The formula, weight and exact mass as shown, or why there are none.
    values: Result<[String; 3], String>,
    note: Option<&'static str>,
}

impl State {
    pub(super) fn new(device: bool) -> Self {
        Self {
            device,
            sheet: None,
            drawing: None,
            properties: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    Menu,
    Elements,
    Properties,
}

#[derive(Debug, Clone)]
pub enum Action {
    Show(Option<Sheet>),
    /// Close the sheet and run the command chosen in it.
    Choose(Box<Message>),
}

pub(super) fn modal_key(
    key: &iced::keyboard::Key,
    modifiers: iced::keyboard::Modifiers,
) -> Option<Message> {
    super::widgets::standard_modal_key(key, modifiers, Message::Phone(Action::Show(None)), None)
}

impl App {
    pub(super) fn phone_layout(&self) -> bool {
        self.phone.device
            && !self.read_only
            && self.window_size.width.min(self.window_size.height) < SHORT_SIDE
    }

    pub(super) fn phone_short(&self) -> bool {
        self.phone_layout() && self.window_size.height < SHORT
    }

    /// Around and inside a dialog.
    pub(super) fn dialog_padding(&self) -> f32 {
        if self.phone_short() { 8. } else { 24. }
    }

    /// After each message: the phone has no side panel for a command to open,
    /// and a sheet goes when another drawing, such as one the page opens,
    /// replaces the one it was opened on.
    pub(super) fn phone_settle(&mut self) {
        if self.phone_layout() {
            self.inspector_open = false;
        }
        // A message for a tab behind brings that tab forward only while it runs.
        if self.phone.sheet.is_none() || self.tabs.temporary_depth != 0 {
            return;
        }
        let now = self.phone_drawing();
        if self.phone.drawing == Some(now) {
            return;
        }
        if self.phone.drawing.map(|(tab, epoch, _)| (tab, epoch)) != Some((now.0, now.1)) {
            self.phone.sheet = None;
        } else if self.phone.sheet == Some(Sheet::Properties) {
            self.phone.properties = Some(self.phone_properties());
        }
        self.phone.drawing = Some(now);
    }

    fn phone_drawing(&self) -> (TabId, u64, u64) {
        (self.tab.id, self.tab.file_epoch, self.tab.revision)
    }

    pub(super) fn phone_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Show(sheet) => {
                // The sheet makes the drawing inert, so the canvas would miss
                // the lift of a finger still on it.
                if sheet.is_some() {
                    self.cancel_canvas_gesture();
                }
                self.phone.sheet = sheet;
                self.phone.drawing = Some(self.phone_drawing());
                if sheet == Some(Sheet::Properties) {
                    let properties = self.phone_properties();
                    // The status line is also what a screen reader announces.
                    self.status = match &properties.values {
                        Ok([formula, weight, _]) => {
                            format!("{} · {formula} · {weight} g/mol", properties.scope)
                        }
                        Err(reason) => reason.clone(),
                    };
                    if let Some(note) = properties.note {
                        self.status = format!("{} · {note}", self.status);
                    }
                    self.error = properties.values.is_err();
                    self.phone.properties = Some(properties);
                }
                self.accessibility_refresh()
            }
            Action::Choose(message) => {
                self.phone.sheet = None;
                // In this same turn: a browser opens a file chooser only while
                // it still handles the tap.
                self.update(*message)
            }
        }
    }

    pub(super) fn phone_workspace(&self) -> Element<'_, Message> {
        let paper = if self.active_is_studio3d() {
            container(text("Open this 3D drawing on a computer to edit it.").style(muted_text))
                .center(Length::Fill)
                .padding(24)
                .into()
        } else {
            self.drawing_paper()
        };
        let paper = iced::widget::Stack::with_children([paper]).extend(self.file_feedback_view());
        // The paper keeps its place in the tree, and so its gesture state, when
        // the phone turns.
        let base = column![
            column![self.phone_header()].push(self.recovery_notice()),
            paper,
        ]
        .push((!self.active_is_studio3d()).then(|| self.phone_controls()))
        .height(Length::Fill)
        .into();
        let content = match self.phone.sheet {
            None => return super::help::no_modal(base),
            Some(Sheet::Menu) => self.phone_menu(),
            Some(Sheet::Elements) => self.phone_elements(),
            Some(Sheet::Properties) => self.phone_properties_sheet(),
        };
        let padding = self.dialog_padding();
        super::help::modal_padded(
            base,
            content,
            440.,
            self.window_size.height - 2. * padding,
            super::help::Placement::Top,
            padding,
            Message::Phone(Action::Show(None)),
        )
    }

    fn phone_header(&self) -> Element<'_, Message> {
        let history = |redo: bool| {
            !self.active_is_studio3d()
                && self.text_history_available(redo).unwrap_or_else(|| {
                    if redo {
                        self.tab.history.can_redo()
                    } else {
                        self.tab.history.can_undo()
                    }
                })
        };
        let title = if self.shown_edited(&self.tab) {
            format!("{} •", self.tab.label())
        } else {
            self.tab.label()
        };
        let line = |content: String, size: f32| {
            text(content)
                .size(size)
                .wrapping(iced::widget::text::Wrapping::None)
        };
        let status =
            line(self.status.clone(), 11.).style(if self.error { error_text } else { muted_text });
        container(
            row![
                icon_target(
                    "phone-menu",
                    "Menu",
                    Icon::More,
                    Some(Message::Phone(Action::Show(Some(Sheet::Menu)))),
                ),
                container(column![line(title, 14.), status])
                    .width(Length::Fill)
                    .clip(true),
                icon_target(
                    "phone-undo",
                    "Undo",
                    Icon::Undo,
                    history(false).then_some(Message::Undo),
                ),
                icon_target(
                    "phone-redo",
                    "Redo",
                    Icon::Redo,
                    history(true).then_some(Message::Redo),
                ),
            ]
            .align_y(Alignment::Center),
        )
        .height(TARGET)
        .style(panel)
        .into()
    }

    fn phone_controls(&self) -> Element<'_, Message> {
        let tools = |width: Length| {
            let tool = |id, name, icon, message, active| {
                button(
                    id,
                    name,
                    column![
                        canvas(Glyph(icon, true)).width(24).height(24),
                        text(name).size(11)
                    ]
                    .align_x(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .height(TARGET)
                .padding([4, 0])
                .checked(active)
                .style(control(active))
                .on_press(message)
            };
            row![
                tool(
                    "phone-select",
                    "Select",
                    Icon::Tool(Tool::Select),
                    Message::Tool(Tool::Select),
                    self.tool == Tool::Select,
                ),
                tool(
                    "phone-bond",
                    "Bond",
                    Icon::Tool(Tool::Bond(1)),
                    Message::Tool(Tool::Bond(1)),
                    self.tool.bond_preset().is_some(),
                ),
                tool(
                    "phone-atom",
                    "Atom",
                    Icon::Tool(Tool::Atom),
                    Message::Tool(Tool::Atom),
                    self.tool == Tool::Atom,
                ),
                tool(
                    "phone-ring",
                    "Ring",
                    Icon::Ring(6, false),
                    Message::Tool(Tool::RingPreset(rings::Preset::Benzene)),
                    matches!(self.tool, Tool::Ring | Tool::RingPreset(_)),
                ),
                tool(
                    "phone-erase",
                    "Erase",
                    Icon::Tool(Tool::Erase),
                    Message::Tool(Tool::Erase),
                    self.tool == Tool::Erase,
                ),
            ]
            .width(width)
        };
        let content: Element<'_, Message> = if self.window_size.width >= ONE_ROW {
            row![tools(Length::Fixed(5. * TARGET)), self.phone_options()]
                .height(BAR)
                .align_y(Alignment::Center)
                .into()
        } else {
            column![self.phone_options(), tools(Length::Fill).height(BAR)].into()
        };
        container(content).style(panel).into()
    }

    /// What the tool in hand draws, or what the selection can become. It keeps
    /// its height when empty, so choosing a tool never moves the drawing.
    fn phone_options(&self) -> Element<'_, Message> {
        let option = |id: &str, name, label, active, message| {
            Element::from(
                labelled(format!("phone-{id}"), name, label, active, Some(message))
                    .width(Length::Fill),
            )
        };
        fn hint<'a>(hint: impl text::IntoFragment<'a>) -> Vec<Element<'a, Message>> {
            vec![
                container(text(hint).size(13).center().style(muted_text))
                    .center_x(Length::Fill)
                    .into(),
            ]
        }
        let bonds = [
            ("single", "Single bond", "Single", BondPreset::Single),
            ("double", "Double bond", "Double", BondPreset::Double),
            ("triple", "Triple bond", "Triple", BondPreset::Triple),
        ];
        let delete = || {
            option(
                "delete",
                "Delete selection",
                "Delete",
                None,
                Message::Delete,
            )
        };
        let duplicate = || {
            option(
                "duplicate",
                "Duplicate selection",
                "Duplicate",
                None,
                Message::Duplicate,
            )
        };
        let properties = |name, width: Length| {
            Element::from(
                labelled(
                    "phone-select-properties",
                    name,
                    "Properties",
                    None,
                    (!self.tab.doc.atoms.is_empty())
                        .then_some(Message::Phone(Action::Show(Some(Sheet::Properties)))),
                )
                .width(width),
            )
        };
        let options: Vec<Element<'_, Message>> = match self.tool {
            Tool::Atom => ELEMENTS
                .iter()
                .map(|&symbol| {
                    option(
                        &format!("element-{symbol}"),
                        symbol,
                        symbol,
                        Some(self.element == symbol),
                        Message::Element(symbol.into()),
                    )
                })
                .chain([option(
                    "elements",
                    "More elements",
                    if ELEMENTS.contains(&self.element.as_str()) {
                        "…"
                    } else {
                        self.element.as_str()
                    },
                    Some(!ELEMENTS.contains(&self.element.as_str())),
                    Message::Phone(Action::Show(Some(Sheet::Elements))),
                )])
                .collect(),
            tool if let Some(current) = tool.bond_preset() => [
                (bonds[0], Tool::Bond(1)),
                (bonds[1], Tool::Bond(2)),
                (bonds[2], Tool::Bond(3)),
                (
                    ("wedge", "Wedge bond", "Wedge", BondPreset::Wedge),
                    Tool::Wedge,
                ),
                (
                    ("hash", "Hashed bond", "Hash", BondPreset::HashedWedge),
                    Tool::Hash,
                ),
            ]
            .into_iter()
            .map(|((id, name, label, preset), tool)| {
                option(
                    id,
                    name,
                    label,
                    Some(current == preset),
                    Message::Tool(tool),
                )
            })
            .collect(),
            Tool::Ring | Tool::RingPreset(_) => std::iter::once(option(
                "benzene",
                "Benzene ring",
                "Benzene",
                Some(matches!(self.tool, Tool::RingPreset(_))),
                Message::Tool(Tool::RingPreset(rings::Preset::Benzene)),
            ))
            .chain(
                [
                    (6, "Six-membered ring", "6"),
                    (5, "Five-membered ring", "5"),
                    (4, "Four-membered ring", "4"),
                    (3, "Three-membered ring", "3"),
                ]
                .map(|(size, name, label)| {
                    option(
                        &format!("ring-{size}"),
                        name,
                        label,
                        Some(self.tool == Tool::Ring && self.ring_size == size),
                        Message::Palette(palettes::Action::Ring(size, false)),
                    )
                }),
            )
            .collect(),
            Tool::Erase => hint("Tap an atom or bond to erase it"),
            Tool::Select if self.tab.selected.is_empty() => {
                hint(if self.tab.doc.object_ids().next().is_none() {
                    "Choose Bond, Atom or Ring to draw"
                } else {
                    "Tap to select\nDouble-tap empty space to fit"
                })
                .into_iter()
                .chain([properties("Drawing properties", Length::Fixed(2. * TARGET))])
                .collect()
            }
            // A connected keyboard also chooses tools the phone has no button for.
            _ if self.tab.selected.is_empty() => hint(tool_name(self.tool).0),
            _ if self.selected_bond().is_some() => bonds
                .map(|(id, name, label, preset)| {
                    option(id, name, label, None, Message::ApplyBondPreset(preset))
                })
                .into_iter()
                .chain([delete()])
                .collect(),
            _ if self
                .tab
                .selected
                .iter()
                .any(|&id| self.tab.doc.atom(id).is_some()) =>
            {
                vec![
                    option(
                        "charge-minus",
                        "Decrease charge",
                        "Charge −",
                        None,
                        Message::Charge(-1),
                    ),
                    option(
                        "charge-plus",
                        "Increase charge",
                        "Charge +",
                        None,
                        Message::Charge(1),
                    ),
                    duplicate(),
                    delete(),
                ]
                .into_iter()
                .chain(
                    (self.tool == Tool::Select)
                        .then(|| properties("Selection properties", Length::Fill)),
                )
                .collect()
            }
            _ => vec![duplicate(), delete()],
        };
        row(options)
            .width(Length::Fill)
            .height(TARGET)
            .align_y(Alignment::Center)
            .into()
    }

    fn phone_menu(&self) -> Element<'_, Message> {
        let command =
            |id, name, message: Option<Message>| menu_row(id, name, false, message.map(choose));
        let export = self.picture_export_enabled() && !self.active_is_studio3d();
        let mut list = column![
            command("phone-new", "New drawing", Some(Message::New)),
            command("phone-open", "Open…", Some(Message::Open)),
            command("phone-save", "Save", Some(Message::Save)),
            command(
                "phone-save-as",
                super::files::SAVE_AS,
                Some(Message::SaveAs)
            ),
            command(
                "phone-export-png",
                "Export PNG",
                export.then(|| Message::ExportFigure("png", self.export_editable())),
            ),
            command(
                "phone-properties",
                "Properties",
                (!self.active_is_studio3d())
                    .then_some(Message::Phone(Action::Show(Some(Sheet::Properties)))),
            ),
            button(
                "phone-fit",
                "Fit drawing",
                container(column![
                    text("Fit drawing").size(15),
                    text("In Select, double-tap empty space")
                        .size(12)
                        .style(muted_text),
                ],)
                .center_y(Length::Fill),
            )
            .width(Length::Fill)
            .height(TARGET)
            .padding([0, 12])
            .style(control(false))
            .on_press_maybe((!self.active_is_studio3d()).then(|| choose(Message::Fit))),
            container(text("Open drawings").size(12).style(muted_text))
                .height(28)
                .padding([6, 12]),
        ];
        for tab in self.strip() {
            let name = tab.label();
            let label = if self.shown_edited(tab) {
                format!("{name} •")
            } else {
                name.clone()
            };
            list = list.push(row![
                menu_row(
                    format!("phone-tab-{}", tab.id.0),
                    label,
                    tab.id == self.tab.id,
                    Some(choose(Message::Tabs(super::tabs::Action::Select(tab.id)))),
                ),
                icon_target(
                    format!("phone-close-tab-{}", tab.id.0),
                    format!("Close {name}"),
                    Icon::Close,
                    Some(choose(Message::Tabs(super::tabs::Action::Close(Some(
                        tab.id,
                    ))))),
                ),
            ]);
        }
        column![sheet_header("Menu"), swipe::list(list)].into()
    }

    fn phone_elements(&self) -> Element<'_, Message> {
        let grid = MORE_ELEMENTS.chunks(5).map(|symbols| {
            row(symbols.iter().map(|&symbol| {
                Element::<'_, Message>::from(
                    labelled(
                        format!("phone-element-{symbol}"),
                        symbol,
                        symbol,
                        Some(self.element == symbol),
                        Some(choose(Message::Element(symbol.into()))),
                    )
                    .width(Length::Fill),
                )
            }))
            .into()
        });
        column![sheet_header("Elements"), swipe::list(column(grid))].into()
    }

    fn phone_properties_sheet(&self) -> Element<'_, Message> {
        let mut body = column![].spacing(10).width(Length::Fill);
        if let Some(properties) = &self.phone.properties {
            body = body.push(text(properties.scope).size(12).style(muted_text));
            body = match &properties.values {
                Ok([formula, weight, exact]) => {
                    let line = |label: &'static str, value| {
                        row![
                            text(label).size(14).style(muted_text).width(Length::Fill),
                            text(value).size(15),
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center)
                    };
                    body.push(
                        text(formula)
                            .size(20)
                            .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
                    )
                    .push(line("Weight (g/mol)", weight))
                    .push(line("Exact mass (Da)", exact))
                }
                Err(reason) => body.push(text(reason).size(14)),
            };
            body = body.push(
                properties
                    .note
                    .map(|note| text(note).size(12).style(muted_text)),
            );
        }
        column![
            sheet_header("Properties"),
            swipe::list(container(body).padding([4, 12])),
        ]
        .into()
    }

    /// The selection's formula and masses, or the whole drawing's, as the side
    /// panel on a computer gives them. The panel's other values take a
    /// background calculation and stay there.
    fn phone_properties(&self) -> Properties {
        let doc = &self.tab.doc;
        let selection = !self.tab.selected.is_empty();
        let atoms = self.property_request_key().atoms;
        let composition = if atoms.is_empty() {
            Err(if selection {
                "No atoms selected. Clear the selection for the whole drawing."
            } else if doc.atoms.is_empty() {
                "Draw or open a molecule first."
            } else {
                "Illustrations have no molecular properties."
            }
            .to_owned())
        } else {
            self.molecular_composition(&atoms, &self.tab.selected)
                .map_err(|error| match deferred_generic_properties(&error) {
                    Some(notice) => notice.to_owned(),
                    None => error,
                })
        };
        let cut = || {
            let atoms: HashSet<_> = atoms.iter().collect();
            doc.bonds
                .iter()
                .any(|bond| atoms.contains(&bond.a) != atoms.contains(&bond.b))
        };
        let note = match &composition {
            Err(_) => None,
            Ok((_, true)) => Some("Drawn atoms only"),
            Ok(_) if crystal::touches(doc, &atoms) => Some(crystal::analysis_notice(doc)),
            Ok(_) if self.attachments_in_scope(&self.tab.selected) => {
                Some("Attachment points excluded")
            }
            Ok(_) => (selection && cut()).then_some("Implicit H recalculated at cut bonds"),
        };
        Properties {
            scope: if selection {
                "Selection"
            } else {
                "Whole drawing"
            },
            values: composition.map(|(properties, _)| {
                [
                    self.shown_formula(&properties.display_formula),
                    molecular_weight(properties.mass, self.appearance.two_decimal_weight),
                    format!("{:.5}", properties.exact_mass),
                ]
            }),
            note,
        }
    }
}

fn choose(message: Message) -> Message {
    Message::Phone(Action::Choose(Box::new(message)))
}

fn icon_target<'a>(
    id: impl Into<String>,
    name: impl Into<String>,
    icon: Icon,
    message: Option<Message>,
) -> reshiki::accessibility::Button<'a, Message> {
    button(
        id,
        name,
        canvas(Glyph(icon, message.is_some())).width(24).height(24),
    )
    .width(TARGET)
    .height(TARGET)
    .padding(12)
    .style(control(false))
    .on_press_maybe(message)
}

/// A choice says whether it is `active`; an action has no such state.
fn labelled<'a>(
    id: impl Into<String>,
    name: &str,
    label: &str,
    active: Option<bool>,
    message: Option<Message>,
) -> reshiki::accessibility::Button<'a, Message> {
    let label = text(label.to_owned())
        .size(13)
        .center()
        .width(Length::Fill)
        .height(Length::Fill);
    let button = button(id, name, label)
        .height(TARGET)
        .padding(0)
        .style(control(active == Some(true)))
        .on_press_maybe(message);
    match active {
        Some(active) => button.checked(active),
        None => button,
    }
}

fn menu_row<'a>(
    id: impl Into<String>,
    name: impl Into<String>,
    active: bool,
    message: Option<Message>,
) -> Element<'a, Message> {
    let name = name.into();
    button(
        id,
        name.clone(),
        container(
            text(name)
                .size(15)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .clip(true)
        .center_y(Length::Fill),
    )
    .width(Length::Fill)
    .height(TARGET)
    .padding([0, 12])
    .style(control(active))
    .on_press_maybe(message)
    .into()
}

fn sheet_header<'a>(title: &'a str) -> Element<'a, Message> {
    row![
        text(title).size(17),
        Space::new().width(Length::Fill),
        icon_target(
            "phone-sheet-close",
            format!("Close {}", title.to_lowercase()),
            Icon::Close,
            Some(Message::Phone(Action::Show(None))),
        )
        .height(44)
        .padding([10, 12]),
    ]
    .align_y(Alignment::Center)
    .into()
}

#[cfg(test)]
mod tests;
