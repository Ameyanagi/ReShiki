use super::{App, InspectorTab, Job, Message, Request, Tool};
use crate::canvas::{DrawingThumbnail, layered::canvas};
use iced::widget::{column, container, row, scrollable, text};
use iced::{Element, Length, Task};
use reshiki::arrows::Preset;
use reshiki::reactions::{Reaction, Role};

#[derive(Default)]
pub struct State {
    arrow: Option<u64>,
    epoch: u64,
    /// What takes part in a reaction, shown until the drawing changes.
    pub(super) preview: Option<(u64, Reaction)>,
    /// Color this arrow's reaction once its reviewed atom maps are applied.
    pub(super) color_after_maps: Option<u64>,
    pub(super) notebook: notebook::State,
}

/// The title of the panel column around `arrow`, in the smallest titled
/// panel that holds it, such as "This work". Columns follow the panel's own
/// axes, so a turned panel names its arrows as drawn.
fn panel_title<'a>(
    doc: &'a reshiki::document::Document,
    arrow: &reshiki::document::Arrow,
) -> Option<&'a str> {
    doc.graphics
        .iter()
        .filter_map(|g| {
            let panel = g.panel.as_ref()?;
            let (x, y) = (g.axis_x, g.axis_y);
            let det = x.x * y.y - x.y * y.x;
            // Where a point sits across (0 to 1) and down the panel.
            let local = |p: reshiki::document::Point| {
                let (dx, dy) = (p.x - g.origin.x, p.y - g.origin.y);
                ((dx * y.y - dy * y.x) / det, (x.x * dy - x.y * dx) / det)
            };
            let ends = [local(arrow.start), local(arrow.end)];
            if !ends
                .iter()
                .all(|(u, v)| (0. ..=1.).contains(u) && (0. ..=1.).contains(v))
            {
                return None;
            }
            let at = (ends[0].0 + ends[1].0) / 2.;
            let column = panel
                .columns()
                .iter()
                .position(|(l, r)| (*l..=*r).contains(&at))?;
            let title = panel.titles.get(column)?.trim();
            (!title.is_empty()).then_some((title, det.abs()))
        })
        .min_by(|(_, x), (_, y)| x.total_cmp(y))
        .map(|(title, _)| title)
}

mod notebook;
#[cfg(test)]
mod tests;
#[derive(Debug, Clone)]
pub enum Action {
    Open,
    Choose(u64),
    Assign(Role),
    ClearSelected,
    Unlink,
    SelectAll,
    SelectParticipant(Role, usize),
    Export(&'static str),
    /// Outline what takes part in the chosen arrow's reaction, or hide it.
    Preview,
    /// Color the reaction by origin, mapping its atoms first if needed.
    ColorByOrigin,
    ColorSetting(ColorSetting),
    ClearColors,
    /// Read the drawing's recorded steps into the notebook preview.
    ReadNotebook,
    NotebookRead(
        notebook::Snapshot,
        Result<std::sync::Arc<reshiki::notebook::Notebook>, String>,
    ),
    /// Select the drawing objects of this zero-based notebook step.
    SelectStep(usize),
    /// Save the previewed notebook as JSON.
    SaveNotebook,
}

/// One color by origin setting of the chosen reaction.
#[derive(Debug, Clone, Copy)]
pub enum ColorSetting {
    Reactant(usize, HueChoice),
    Formed(HueChoice),
    Bonds(bool),
    Changes(bool),
    Rings(bool),
    Legend(bool),
}

/// A palette hue in a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HueChoice(pub reshiki::palette::Hue);
/// `doc` with its map numbers hidden, as a colored figure reads best.
pub(super) fn maps_hidden(doc: &reshiki::document::Document) -> reshiki::document::Document {
    reshiki::reaction_mapping::set_maps_visible(doc, false)
}

/// The status after coloring by origin, which hides the map numbers.
pub(super) const COLORED: &str = "Colored by origin; Show maps shows the map numbers";

impl std::fmt::Display for HueChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.name())
    }
}
const HUES: [HueChoice; 8] = [
    HueChoice(reshiki::palette::Hue::Red),
    HueChoice(reshiki::palette::Hue::Orange),
    HueChoice(reshiki::palette::Hue::Amber),
    HueChoice(reshiki::palette::Hue::Green),
    HueChoice(reshiki::palette::Hue::Teal),
    HueChoice(reshiki::palette::Hue::Blue),
    HueChoice(reshiki::palette::Hue::Indigo),
    HueChoice(reshiki::palette::Hue::Purple),
];
impl App {
    pub(super) fn selected_reaction_arrow(&self) -> Option<&reshiki::document::Arrow> {
        let mut selected = self.selected_arrows();
        let arrow = selected.next()?;
        selected.next().is_none().then_some(arrow)
    }

    pub(super) fn reaction_colors(&self) -> Option<&reshiki::reaction_colors::Colors> {
        let arrow = self.reaction_arrow()?;
        self.tab
            .doc
            .reactions
            .iter()
            .find(|r| r.arrow == arrow)?
            .colors
            .as_ref()
    }

    pub(super) fn reaction_arrow(&self) -> Option<u64> {
        if let Some(arrow) = self.selected_reaction_arrow() {
            return Some(arrow.id);
        }
        if self.tab.reactions.epoch == self.tab.file_epoch
            && let Some(id) = self.tab.reactions.arrow
            && self.tab.doc.arrows.iter().any(|a| a.id == id)
        {
            return Some(id);
        }
        if let [reaction] = self.tab.doc.reactions.as_slice() {
            return Some(reaction.arrow);
        }
        if let [arrow] = self.tab.doc.arrows.as_slice() {
            return Some(arrow.id);
        }
        None
    }
    /// The reaction preview, while the drawing is unchanged since it was made.
    pub(super) fn reaction_preview(&self) -> Option<&Reaction> {
        self.tab
            .reactions
            .preview
            .as_ref()
            .filter(|(revision, _)| *revision == self.tab.revision)
            .map(|(_, reaction)| reaction)
    }
    fn preview_reaction(&mut self) -> Task<Message> {
        let shown = self.reaction_preview().map(|r| r.arrow);
        self.tab.reactions.preview = None;
        let Some(arrow) = self.reaction_arrow() else {
            self.error = true;
            self.status = "Select a reaction arrow first.".into();
            return Task::none();
        };
        if shown == Some(arrow) {
            self.status = "Reaction preview hidden".into();
            return super::focus_drawing();
        }
        match reshiki::reactions::preview(&self.tab.doc, arrow) {
            Ok(reaction) => {
                let agents = match reaction.agents.len() {
                    0 => String::new(),
                    1 => " + 1 reagent".into(),
                    n => format!(" + {n} reagents"),
                };
                self.error = false;
                self.status = format!(
                    "Preview · {} → {}{agents} · Esc hides it",
                    reaction.reactants.len(),
                    reaction.products.len()
                );
                self.tab.reactions.preview = Some((self.tab.revision, reaction));
            }
            Err(reason) => {
                self.error = true;
                self.status = reason.into();
            }
        }
        super::focus_drawing()
    }
    /// Color `arrow`'s reaction by origin as one Undo step. Without atom
    /// maps, run Auto-map first; applying its maps colors the reaction.
    pub(super) fn color_by_origin(&mut self, arrow: u64) -> Task<Message> {
        use reshiki::reaction_colors::{Refusal, paint};
        let before = self.tab.doc.clone();
        // A colored figure reads without map numbers.
        self.tab.doc = maps_hidden(&before);
        match paint(&mut self.tab.doc, arrow) {
            Ok(()) => {
                self.changed(before);
                if !self.error {
                    self.status = COLORED.into();
                }
                Task::none()
            }
            Err(Refusal::Maps) => {
                self.tab.doc = before;
                self.tab.reactions.color_after_maps = Some(arrow);
                // The review stays with this arrow while its pairs are selected.
                self.tab.reactions.arrow = Some(arrow);
                self.tab.reactions.epoch = self.tab.file_epoch;
                self.inspector_open = true;
                self.inspector_tab = InspectorTab::Reactions;
                Task::done(Message::Mapping(super::reaction_mapping::Action::Auto))
            }
            Err(refusal) => {
                self.tab.doc = before;
                self.error = true;
                self.status = refusal.message().into();
                Task::none()
            }
        }
    }
    fn color_setting(&mut self, arrow: u64, setting: ColorSetting) {
        use reshiki::reaction_colors::{set_legend, update};
        let before = self.tab.doc.clone();
        let result = match setting {
            ColorSetting::Legend(shown) => set_legend(
                &mut self.tab.doc,
                arrow,
                shown,
                self.tab.caption_format.clone(),
            ),
            setting => update(&mut self.tab.doc, arrow, |colors| match setting {
                ColorSetting::Reactant(index, hue) => {
                    if let Some(slot) = colors.reactants.get_mut(index) {
                        *slot = hue.0;
                    }
                }
                ColorSetting::Formed(hue) => colors.formed = hue.0,
                ColorSetting::Bonds(on) => colors.bonds = on,
                ColorSetting::Changes(on) => colors.changes = on,
                ColorSetting::Rings(on) => colors.rings = on,
                ColorSetting::Legend(_) => {}
            }),
        };
        match result {
            Ok(()) => self.changed(before),
            Err(refusal) => {
                self.tab.doc = before;
                self.error = true;
                self.status = refusal.message().into();
            }
        }
    }
    fn remember_reaction(&mut self, arrow: u64) {
        let state = &mut self.tab.reactions;
        state.arrow = Some(arrow);
        state.epoch = self.tab.file_epoch;
        state.preview = state.preview.take().filter(|(_, r)| r.arrow == arrow);
        state.color_after_maps = state.color_after_maps.filter(|id| *id == arrow);
    }

    pub(super) fn reaction_action(&mut self, action: Action) -> Task<Message> {
        // A finished read changes no panel or tool.
        if let Action::NotebookRead(..) = action {
            return self.notebook_action(action);
        }
        if let Action::Preview = action {
            return self.preview_reaction();
        }
        if let Action::ColorByOrigin = action {
            let Some(arrow) = self.reaction_arrow() else {
                self.error = true;
                self.status = "Select a reaction arrow first.".into();
                return Task::none();
            };
            return self.color_by_origin(arrow);
        }
        self.inspector_open = true;
        self.inspector_tab = InspectorTab::Reactions;
        self.tool = Tool::Select;
        if let Action::ReadNotebook | Action::SelectStep(_) | Action::SaveNotebook = action {
            return self.notebook_action(action);
        }
        if let Action::Choose(id) = action {
            self.remember_reaction(id);
            self.set_selection(vec![id]);
            return Task::none();
        }
        let Some(arrow) = self.reaction_arrow() else {
            return Task::none();
        };
        self.tab.reactions = State {
            arrow: Some(arrow),
            epoch: self.tab.file_epoch,
            preview: self.tab.reactions.preview.take(),
            color_after_maps: self
                .tab
                .reactions
                .color_after_maps
                .take()
                .filter(|a| *a == arrow),
            notebook: std::mem::take(&mut self.tab.reactions.notebook),
        };
        // A preview can describe a reaction with no saved role assignments.
        // Picking it is a selection change, never an edit to the drawing.
        if matches!(action, Action::SelectAll | Action::SelectParticipant(..)) {
            let reaction = self
                .reaction_preview()
                .filter(|r| r.arrow == arrow)
                .or_else(|| self.tab.doc.reactions.iter().find(|r| r.arrow == arrow));
            let ids = if let Action::SelectParticipant(role, index) = action {
                let Some(part) = reaction.and_then(|r| r.participants(role).get(index)) else {
                    return Task::none();
                };
                part.atoms.clone()
            } else if let Some(r) = reaction {
                r.ids()
            } else {
                match reshiki::reactions::preview(&self.tab.doc, arrow) {
                    Ok(r) => r.ids(),
                    Err(reason) => {
                        self.error = true;
                        self.status = reason.into();
                        return Task::none();
                    }
                }
            };
            self.set_selection(ids);
            self.error = false;
            self.status = if matches!(action, Action::SelectAll) {
                "Selected reaction"
            } else {
                "Selected molecule"
            }
            .into();
            return super::focus_drawing();
        }
        if let Action::Export(format) = action {
            if self.tab.busy {
                return Task::none();
            }
            let mut request = Request::molecule("export", self.tab.doc.clone());
            request.selected_ids = Some(vec![arrow]);
            request.format = Some(format.into());
            return self.run(request, Job::Export(format));
        }
        let before = self.tab.doc.clone();
        match action {
            Action::Assign(role) => {
                if let Err(error) =
                    reshiki::reactions::assign(&mut self.tab.doc, arrow, &self.tab.selected, role)
                {
                    self.error = true;
                    self.status = error;
                    return Task::none();
                }
            }
            Action::ClearSelected => {
                if let Some(reaction) = self.tab.doc.reactions.iter_mut().find(|r| r.arrow == arrow)
                {
                    for role in Role::ALL {
                        reaction
                            .participants_mut(role)
                            .retain(|p| !p.atoms.iter().any(|id| self.tab.selected.contains(id)));
                    }
                }
            }
            Action::Unlink => self.tab.doc.reactions.retain(|r| r.arrow != arrow),
            Action::ColorSetting(setting) => {
                self.color_setting(arrow, setting);
                return Task::none();
            }
            Action::ClearColors => {
                if !reshiki::reaction_colors::clear_paint(&mut self.tab.doc, arrow) {
                    return Task::none();
                }
                self.changed(before);
                if !self.error {
                    self.status = "Colors removed".into();
                }
                return Task::none();
            }
            _ => {}
        }
        self.changed(before);
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        Task::none()
    }
    pub(super) fn reactions_inspector(&self) -> Element<'_, Message> {
        use super::workspace::{accessible_command, muted_text};
        let ready = self
            .reaction_arrow()
            .and_then(|arrow| self.tab.doc.reactions.iter().find(|r| r.arrow == arrow))
            .is_some_and(Reaction::ready);
        let mut exports = row![].spacing(8);
        for (label, format) in [("RXN · V3000", "rxn"), ("Reaction SMILES", "rsmi")] {
            exports = exports.push(
                accessible_command(
                    format!("reaction.export-{format}"),
                    format!("Export {label}"),
                    label,
                )
                .on_press_maybe(
                    (ready && !self.tab.busy).then_some(Message::Reaction(Action::Export(format))),
                )
                .width(Length::Fill),
            );
        }
        column![
            container(
                column![
                    accessible_command("reaction.back", "Back to properties", "‹ Properties")
                        .on_press(Message::Inspector(InspectorTab::Properties)),
                    text("Reaction roles").size(20)
                ]
                .spacing(8)
            )
            .padding([12, 16]),
            scrollable(
                container(
                    column![
                        self.reactions_panel(),
                        self.notebook_section(),
                        self.mapping_section()
                    ]
                    .spacing(16)
                )
                .padding([0, 16])
            )
            .id("inspector-content")
            .height(Length::Fill),
            container(
                column![
                    text(if ready {
                        "Export reaction data"
                    } else {
                        "Assign reactants and products to export"
                    })
                    .size(12),
                    exports,
                    text("Save .rsk to retain the complete scheme and captions.")
                        .size(11)
                        .style(muted_text)
                ]
                .spacing(7)
            )
            .padding(16),
        ]
        .into()
    }
    pub(super) fn reactions_panel(&self) -> Element<'_, Message> {
        use super::workspace::{accessible_command, control, muted_text};
        let active = self.reaction_arrow();
        let preview = self.reaction_preview();
        let mut body = column![].spacing(12);
        if self.tab.doc.arrows.is_empty() {
            return body
                .push(text("Add a reaction arrow with A to begin.").size(13))
                .into();
        }
        if active.is_none() {
            body = body.push(
                text("Choose an arrow to preview or assign roles.")
                    .size(12)
                    .style(muted_text),
            );
        }
        for (index, arrow) in self.tab.doc.arrows.iter().enumerate() {
            let preset = Preset::from_kind(&arrow.kind);
            let reaction = self.tab.doc.reactions.iter().find(|r| r.arrow == arrow.id);
            let summary = if let Some(r) = preview.filter(|r| r.arrow == arrow.id) {
                format!("Preview · {} → {}", r.reactants.len(), r.products.len())
            } else if let Some(r) = reaction {
                format!("{} → {}", r.reactants.len(), r.products.len())
            } else if !arrow.purpose.is_chemistry() {
                arrow.purpose.label().into()
            } else if preset.reaction_role_refusal().is_some() {
                "Roles unavailable".into()
            } else {
                "Assign roles".into()
            };
            // Two "Arrow · Forward" rows read alike: a panel title names it.
            let place =
                panel_title(&self.tab.doc, arrow).map_or_else(|| preset.to_string(), str::to_owned);
            let title = format!("Arrow {} · {place}", index + 1);
            body = body.push(
                reshiki::accessibility::button(
                    format!("reaction.arrow-{}", arrow.id),
                    format!("{title}, {summary}"),
                    row![
                        text(title).size(13).width(Length::Fill),
                        text(summary).size(12)
                    ],
                )
                .owner(self.tab.file_epoch)
                .checked(active == Some(arrow.id))
                .padding([9, 10])
                .width(Length::Fill)
                .style(control(active == Some(arrow.id)))
                .on_press(Message::Reaction(Action::Choose(arrow.id))),
            );
        }
        let Some(arrow) = active.and_then(|id| self.tab.doc.arrows.iter().find(|a| a.id == id))
        else {
            return body.into();
        };
        let refusal = if arrow.purpose.is_chemistry() {
            Preset::from_kind(&arrow.kind).reaction_role_refusal()
        } else {
            Some("Only chemistry arrows can have reaction roles.")
        };
        let assigned = self.tab.doc.reactions.iter().find(|r| r.arrow == arrow.id);
        let shown = preview.filter(|r| r.arrow == arrow.id);
        // Previewing the geometry does not assign roles or enable export.
        let detected = shown.filter(|_| assigned.is_none());
        if let Some(reason) = refusal {
            body = body.push(text(reason).size(12).style(text::danger));
        } else {
            let label = if shown.is_some() {
                "Hide preview"
            } else {
                "Preview reaction"
            };
            body = body.push(
                row![
                    accessible_command("reaction.preview", label, label)
                        .on_press(Message::Reaction(Action::Preview))
                        .width(Length::Fill),
                    accessible_command("reaction.select", "Select reaction", "Select reaction")
                        .on_press(Message::Reaction(Action::SelectAll))
                        .width(Length::Fill),
                ]
                .spacing(6),
            );
            let help = if detected.is_some() {
                "Detected from the drawing. Select molecules and assign their roles to save them."
            } else {
                "Select any atom to assign its whole molecule. Assigning a new role moves it."
            };
            body = body.push(text(help).size(11).style(muted_text));
        }
        let empty = Reaction::new(arrow.id);
        let reaction = assigned.unwrap_or(&empty);
        let has_atoms = self
            .tab
            .selected
            .iter()
            .any(|id| self.tab.doc.atom(*id).is_some());
        for role in Role::ALL {
            let parts = reaction.participants(role);
            let count = detected.map_or_else(
                || format!("{} assigned", parts.len()),
                |r| format!("{} detected", r.participants(role).len()),
            );
            let mut card = column![row![
                text(role.label()).size(13).width(Length::Fill),
                text(count.clone()).size(12).style(muted_text)
            ]]
            .spacing(5);
            for (index, part) in parts.iter().enumerate() {
                let selected = part.atoms.iter().all(|id| self.tab.selected.contains(id));
                let mut preview = reshiki::editing::selection(&self.tab.doc, &part.atoms);
                for atom in &mut preview.atoms {
                    if let Some(source) = self.tab.doc.atom(atom.id) {
                        atom.label_h = source.label_h;
                    }
                }
                let name = self.part_name(&part.atoms);
                let label = if part.coefficient > 1 {
                    format!("{} × {name}", part.coefficient)
                } else {
                    name
                };
                card = card.push(
                    reshiki::accessibility::button(
                        format!("reaction.part-{role:?}-{index}"),
                        format!("Select {} · {label}", role.label()),
                        row![
                            canvas(DrawingThumbnail(preview)).width(92).height(28),
                            text(label).size(12),
                        ]
                        .align_y(iced::Alignment::Center),
                    )
                    .padding([3, 8])
                    .width(Length::Fill)
                    .style(control(selected))
                    .on_press(Message::Reaction(Action::SelectParticipant(role, index))),
                );
            }
            if refusal.is_none() {
                card = card.push(
                    accessible_command(
                        format!("reaction.assign-{role:?}"),
                        format!("Assign selected molecules to {}, {count}", role.label()),
                        "+ Assign selected molecules",
                    )
                    .on_press_maybe(has_atoms.then_some(Message::Reaction(Action::Assign(role))))
                    .width(Length::Fill),
                );
            }
            body = body.push(
                container(card)
                    .padding(10)
                    .width(Length::Fill)
                    .style(|theme| {
                        crate::appearance::container(
                            theme,
                            container::Style {
                                background: Some(iced::Color::WHITE.into()),
                                border: iced::Border {
                                    color: iced::Color::from_rgb8(218, 228, 225),
                                    width: 1.,
                                    radius: 8.into(),
                                },
                                ..Default::default()
                            },
                        )
                    }),
            );
        }
        if assigned.is_some() {
            let can_clear = has_atoms
                && Role::ALL.into_iter().any(|role| {
                    reaction
                        .participants(role)
                        .iter()
                        .any(|p| p.atoms.iter().any(|id| self.tab.selected.contains(id)))
                });
            body = body.push(
                accessible_command(
                    "reaction.clear-selected",
                    "Clear selected roles",
                    "Clear selected roles",
                )
                .on_press_maybe(can_clear.then_some(Message::Reaction(Action::ClearSelected)))
                .width(Length::Fill),
            );
        }
        if reaction.ready() || reaction.colors.is_some() {
            body = body.push(self.color_section(reaction));
        }
        if assigned.is_some() {
            body = body.push(
                accessible_command(
                    "reaction.unlink",
                    "Remove reaction roles",
                    "Remove reaction roles",
                )
                .on_press(Message::Reaction(Action::Unlink))
                .width(Length::Fill),
            );
        }
        body.into()
    }

    /// Color by origin: the command, then the settings once it has run.
    fn color_section(&self, reaction: &Reaction) -> Element<'static, Message> {
        use super::workspace::{accessible_checkbox, command, muted_text, section};
        let send = |setting| Message::Reaction(Action::ColorSetting(setting));
        let mut body = column![section("Color by origin")].spacing(6);
        let Some(colors) = &reaction.colors else {
            return body
                .push(
                    text("Color each reactant and carry it into the products along the atom maps.")
                        .size(11)
                        .style(muted_text),
                )
                .push(
                    command("Color by origin", Message::Reaction(Action::ColorByOrigin))
                        .width(Length::Fill),
                )
                .into();
        };
        for (index, hue) in colors.reactants.iter().enumerate() {
            body = body.push(
                row![
                    text(format!("Reactant {}", index + 1))
                        .size(12)
                        .width(Length::Fill),
                    crate::appearance::pick_list(HUES, Some(HueChoice(*hue)), move |h| {
                        send(ColorSetting::Reactant(index, h))
                    })
                    .text_size(12)
                    .width(120),
                ]
                .align_y(iced::Alignment::Center),
            );
        }
        body = body.push(
            row![
                text("New bonds and rings").size(12).width(Length::Fill),
                crate::appearance::pick_list(HUES, Some(HueChoice(colors.formed)), move |h| {
                    send(ColorSetting::Formed(h))
                })
                .text_size(12)
                .width(120),
            ]
            .align_y(iced::Alignment::Center),
        );
        for (id, label, on, setting) in [
            (
                "colors-bonds",
                "Mark new bonds",
                colors.bonds,
                ColorSetting::Bonds(!colors.bonds),
            ),
            (
                "colors-changes",
                "Mark broken and changed bonds",
                colors.changes,
                ColorSetting::Changes(!colors.changes),
            ),
            (
                "colors-rings",
                "Fill new rings",
                colors.rings,
                ColorSetting::Rings(!colors.rings),
            ),
            (
                "colors-legend",
                "Legend",
                colors.legend.is_some(),
                ColorSetting::Legend(colors.legend.is_none()),
            ),
        ] {
            body = body.push(accessible_checkbox(id, label, on, Some(send(setting))));
        }
        body.push(
            row![
                command("Color by origin", Message::Reaction(Action::ColorByOrigin))
                    .width(Length::Fill),
                command("Clear colors", Message::Reaction(Action::ClearColors)).width(Length::Fill),
            ]
            .spacing(4),
        )
        .into()
    }
}
