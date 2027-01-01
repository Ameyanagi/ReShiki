//! TLC lanes and spots, with plate settings one click away.
use super::*;
use crate::app::workspace::{muted_text, section};
use iced::widget::{checkbox, column, row, text};
use iced::{Alignment, Element, Length};
#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    index: usize,
    label: String,
}
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}
impl App {
    pub(in crate::app) fn tlc_panel(&self) -> Element<'_, Message> {
        let Some(g) = self.selected_tlc() else {
            return column![section("TLC plate"),text(if self.tool==crate::canvas::Tool::Graphic(reshiki::graphics::GraphicKind::TlcPlate){"Drag a frame to place a plate with three lanes. Then edit its lanes and spots here."}else{"Select one TLC plate to edit its lanes and spots."}).size(12).style(muted_text)].spacing(8).into();
        };
        let (Some(t), Some(k)) = (g.tlc.as_deref(), self.tab.tlc.target) else {
            return text("Select the TLC plate to show its controls")
                .size(12)
                .into();
        };
        let action = |id: &'static str, label: &'static str, a: Action| {
            reshiki::accessibility::button(id, label, text(label).size(12))
                .padding([5, 8])
                .style(crate::appearance::secondary)
                .on_press(Message::Tlc(a))
        };
        let lanes: Vec<_> = t
            .lanes
            .iter()
            .enumerate()
            .map(|(i, l)| Choice {
                index: i,
                label: format!(
                    "Lane {} · {} {}",
                    i + 1,
                    l.spots.len(),
                    if l.spots.len() == 1 { "spot" } else { "spots" }
                ),
            })
            .collect();
        let selected = lanes.get(k.lane).cloned();
        let mut body = column![
            section("TLC plate"),
            text("Lane").size(11),
            reshiki::accessibility::select(
                "tlc-lane",
                "Lane",
                lanes.clone(),
                selected
                    .as_ref()
                    .map_or_else(String::new, ToString::to_string),
                move |c| Message::Tlc(Action::Lane(k, c.index)),
                crate::appearance::pick_list(lanes, selected, move |c| {
                    Message::Tlc(Action::Lane(k, c.index))
                })
                .text_size(12)
                .padding(5)
                .width(Length::Fill),
            ),
            row![
                action("tlc-add-lane", "Add lane", Action::AddLane(k)),
                reshiki::accessibility::button(
                    "tlc-delete-lane",
                    "Delete lane",
                    text("Delete lane").size(12)
                )
                .padding([5, 8])
                .style(crate::appearance::secondary)
                .on_press_maybe(
                    t.lanes
                        .get(k.lane)
                        .map(|_| Message::Tlc(Action::DeleteLane(k)))
                )
            ]
            .spacing(8)
        ]
        .spacing(9);
        if let Some(lane) = t.lanes.get(k.lane) {
            let spots: Vec<_> = lane
                .spots
                .iter()
                .enumerate()
                .map(|(i, s)| Choice {
                    index: i,
                    label: format!("Spot {} · Rf {:.2}", i + 1, s.rf),
                })
                .collect();
            let selected = k.spot.and_then(|i| spots.get(i)).cloned();
            body = body
                .push(text("Spot").size(11))
                .push(reshiki::accessibility::select(
                    "tlc-spot",
                    "Spot",
                    spots.clone(),
                    selected
                        .as_ref()
                        .map_or_else(String::new, ToString::to_string),
                    move |c| Message::Tlc(Action::Spot(k, c.index)),
                    crate::appearance::pick_list(spots, selected, move |c| {
                        Message::Tlc(Action::Spot(k, c.index))
                    })
                    .text_size(12)
                    .padding(5)
                    .width(Length::Fill),
                ))
                .push(
                    row![
                        action("tlc-add-spot", "Add spot", Action::AddSpot(k)),
                        reshiki::accessibility::button(
                            "tlc-delete-spot",
                            "Delete spot",
                            text("Delete spot").size(12)
                        )
                        .padding([5, 8])
                        .style(crate::appearance::secondary)
                        .on_press_maybe(k.spot.map(|_| Message::Tlc(Action::DeleteSpot(k))))
                    ]
                    .spacing(8),
                );
            if let Some(s) = k.spot.and_then(|i| lane.spots.get(i)) {
                body = body
                    .push(self.tlc_input(k, "Rf", Field::Rf))
                    .push(
                        row![
                            self.tlc_input(k, "Width (pt)", Field::Width),
                            self.tlc_input(k, "Height (pt)", Field::Height)
                        ]
                        .spacing(8),
                    )
                    .push(
                        row![
                            tlc_checkbox(
                                k,
                                "tlc-filled",
                                "Filled",
                                s.style.fill.is_some(),
                                Switch::Filled
                            ),
                            tlc_checkbox(k, "tlc-show-rf", "Show Rf", s.show_rf, Switch::Rf)
                        ]
                        .spacing(12)
                        .align_y(Alignment::Center),
                    )
                    .push(text("Spot color").size(11))
                    .push(self.tlc_swatches(k, PaintScope::Spot, s.style.stroke))
                    .push(self.tlc_input(k, "Spot hex color", Field::SpotColor));
                if let Some(label) = &s.label {
                    body = body.push(text(label.text.as_str()).size(11).style(muted_text));
                }
            } else {
                body = body.push(text("Add a spot to this lane.").size(11).style(muted_text));
            }
        }
        body.push(self.tlc_plate_settings(g, k))
            .push(
                text("Enter applies a number or hex color. Each change has one Undo.")
                    .size(11)
                    .style(muted_text),
            )
            .into()
    }
    fn tlc_input(&self, k: Target, label: &'static str, field: Field) -> Element<'_, Message> {
        use crate::app::color_popover::Entry;
        let well = match field {
            Field::PlateColor => Some(self.color_well(Entry::TlcPlate(k))),
            Field::SpotColor => Some(self.color_well(Entry::TlcSpot(k))),
            _ => None,
        };
        let input =
            reshiki::accessibility::text_input(field.id(), label, "", self.tab.tlc.input(field))
                .style(crate::appearance::input_style)
                .on_input(move |v| Message::Tlc(Action::Draft(k, field, v)))
                .on_submit(Message::Tlc(Action::Apply(k, field)))
                .size(12)
                .padding(5)
                .width(Length::Fill);
        column![
            text(label).size(11).width(Length::Fill),
            row![input].push(well).spacing(6).align_y(Alignment::Center),
        ]
        .spacing(3)
        .width(Length::Fill)
        .into()
    }
    fn tlc_plate_settings<'a>(&'a self, g: &'a Graphic, k: Target) -> Element<'a, Message> {
        let open = self.tab.tlc.plate_settings;
        let mut body = column![
            crate::app::workspace::disclosure("tlc-plate-settings", "Plate settings", open)
                .on_press(Message::Tlc(Action::Details(k, !open)))
        ]
        .spacing(9);
        if open && let Some(t) = g.tlc.as_deref() {
            body = body
                .push(
                    row![
                        tlc_checkbox(k, "tlc-borders", "Border", t.show_borders, Switch::Borders),
                        tlc_checkbox(
                            k,
                            "tlc-show-origin",
                            "Origin",
                            t.show_origin,
                            Switch::Origin
                        )
                    ]
                    .spacing(10),
                )
                .push(tlc_checkbox(
                    k,
                    "tlc-show-front",
                    "Solvent front",
                    t.show_solvent_front,
                    Switch::Front,
                ))
                .push(
                    row![
                        self.tlc_input(k, "Origin from bottom (%)", Field::Origin),
                        self.tlc_input(k, "Front from top (%)", Field::Front)
                    ]
                    .spacing(8),
                )
                .push(self.tlc_input(k, "Line (pt)", Field::Line))
                .push(text("Plate color").size(11))
                .push(self.tlc_swatches(k, PaintScope::Plate, g.style.stroke))
                .push(self.tlc_input(k, "Plate hex color", Field::PlateColor));
        }
        body.into()
    }
    fn tlc_swatches(&self, k: Target, scope: PaintScope, current: Color) -> Element<'_, Message> {
        let p = reshiki::palette::Palette::of(&self.tab.doc);
        let hues = reshiki::palette::Hues::of(&self.tab.doc);
        let row = reshiki::palette::Row::Strong;
        crate::app::color_popover::paper(
            crate::app::color_popover::palette_row(
                &p,
                row,
                hues,
                20.,
                (
                    current == Color::Ink,
                    Some(Message::Tlc(Action::Paint(k, scope, Color::Ink))),
                ),
                |h| {
                    let c = Color::Palette(h, row);
                    (current == c, Some(Message::Tlc(Action::Paint(k, scope, c))))
                },
            ),
            self.tab.doc.canvas_theme,
        )
        .padding([6, 6])
        .into()
    }
}

// The shared accessible_checkbox uses compact 14 px boxes. Keep these existing
// 16 px checkbox children and attach the same checked button semantics.
fn tlc_checkbox<'a>(
    k: Target,
    id: &'static str,
    label: &'a str,
    checked: bool,
    switch: Switch,
) -> reshiki::accessibility::Button<'a, Message> {
    let message = Message::Tlc(Action::Toggle(k, switch, !checked));
    let toggle = message.clone();
    reshiki::accessibility::button(
        id,
        label,
        checkbox(checked)
            .label(label)
            .on_toggle(move |_| toggle.clone())
            .text_size(12),
    )
    .checked(checked)
    .on_press(message)
    .padding(0)
    .style(|theme, _| iced::widget::button::Style {
        text_color: theme.palette().text,
        ..Default::default()
    })
}
