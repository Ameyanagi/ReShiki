//! The Orbitals tab's widgets: level diagram, list with tick boxes, surface
//! controls and placing; and a 3D model's orbital panels in Properties.
// Column and level indices come from the choice made for these columns.
#![allow(clippy::indexing_slicing)]
use super::levels::{Diagram, window};
use super::{Action, DiagramEdit, ISO_RANGE, LookChoice, PRESETS, Pick};
use crate::app::widgets::{
    Fit, Segment, labelled_slider, padded_scrollable, place_button, segmented,
};
use crate::app::workspace::{
    accessible_checkbox, accessible_command, control, muted_text, named_checkbox,
};
use crate::app::xtb::tone::{Tone, line};
use crate::app::{App, Message};
use iced::widget::{Column, Space, canvas, column, container, row, slider, text};
use iced::{Alignment, Color, Element, Length, Theme};

/// The height of the diagram and level list in the bottom dock.
const LEVELS_HEIGHT: f32 = 142.;

impl App {
    pub(in crate::app::xtb) fn xtb_orbitals_tab(&self, inspector: bool) -> Element<'_, Message> {
        let Some(target) = self.xtb_orbital_target() else {
            return line("This result has no orbital levels.", Tone::Muted);
        };
        let choice = self.xtb_orbital_choice(&target);
        let live = target.problem.is_none();
        let localized = self.xtb_localized_shown(&target);
        let diagram = canvas(Diagram {
            columns: target.columns.clone(),
            selected: (!localized).then_some((choice.column, choice.index)),
            live,
        })
        .width(Diagram::width(target.columns.len()))
        .height(if inspector { 220. } else { LEVELS_HEIGHT });

        // The Canonical | Localized switch for xTB results, then either list.
        let mut list = Column::new().spacing(2).width(Length::Fill);
        let xtb = self
            .xtb_orbital_stored()
            .is_some_and(|(_, s)| matches!(s.result.settings, reshiki::qcdata::Settings::Xtb(_)));
        if xtb {
            list = list.push(segmented(
                [
                    ("canonical", "Canonical", false),
                    ("localized", "Localized", true),
                ]
                .map(|(id, label, on)| {
                    Segment::new(
                        format!("xtb-orbital-{id}"),
                        label,
                        localized == on,
                        Some(Action::Localized(on).into()),
                    )
                    .name(format!("Show {id} orbitals"))
                }),
                Fit::Compact,
            ));
        }
        let list = if localized {
            list.push(self.xtb_localized_list(&target, live))
        } else {
            self.xtb_canonical_list(&target, &choice, live, list)
        };
        let list: Element<'_, Message> = if inspector {
            list.into()
        } else {
            padded_scrollable(list)
                .height(LEVELS_HEIGHT)
                .width(230)
                .into()
        };

        let controls = self.xtb_orbital_controls(&target, &choice, live);
        if inspector {
            return column![diagram, list, controls].spacing(10).into();
        }
        row![diagram, list, container(controls).width(Length::Fill)]
            .spacing(18)
            .into()
    }

    /// HOMO and LUMO first, the spin switch for open shells, then the levels
    /// around the gap, highest first, each occupied one with its makeup.
    fn xtb_canonical_list<'a>(
        &'a self,
        target: &super::Target,
        choice: &super::Choice,
        live: bool,
        mut list: Column<'a, Message>,
    ) -> Column<'a, Message> {
        let spectrum = &target.columns[choice.column];
        let frontier = [
            ("HOMO", Action::Homo, spectrum.homo()),
            ("LUMO", Action::Lumo, spectrum.lumo()),
        ]
        .map(|(label, action, index)| {
            Segment::new(
                format!("xtb-orbital-{}", label.to_lowercase()),
                label,
                index == Some(choice.index),
                live.then(|| action.into()),
            )
            .name(format!("Show the {label}"))
        });
        let mut head = row![segmented(frontier, Fit::Compact)]
            .spacing(8)
            .align_y(Alignment::Center);
        if target.columns.len() > 1 {
            head = head.push(segmented(
                target.columns.iter().enumerate().map(|(index, column)| {
                    Segment::new(
                        format!("xtb-orbital-spin-{index}"),
                        column.label.clone(),
                        index == choice.column,
                        Some(Action::Column(index).into()),
                    )
                    .name(format!("{} spin orbitals", column.label))
                }),
                Fit::Compact,
            ));
        }
        list = list.push(head);
        let ticked = self.xtb_orbital_ticked(target);
        for index in window(spectrum, Some(choice.index)).rev() {
            let on = index == choice.index;
            let group = spectrum.group(index);
            let fold = group.end() - group.start() + 1;
            let mut name = spectrum.name(index);
            if fold > 1 {
                name.push_str(&format!(" · {fold}-fold"));
            }
            let placed = (target.panels.iter())
                .any(|o| !o.localized && o.spin == spectrum.spin && o.index as usize == index);
            if placed {
                name.push_str(" · on canvas");
            }
            let energy = format!(
                "{} eV",
                super::super::state::signed(spectrum.energies_ev[index], 2)
            );
            let mut content = Column::new().push(
                row![
                    text(name.clone()).size(12).width(Length::Fill),
                    text(energy.clone()).size(12).align_x(Alignment::End),
                ]
                .spacing(8),
            );
            if let Some(makeup) = self.xtb_makeup(target, spectrum, index) {
                content = content.push(makeup).spacing(3);
            }
            let button = reshiki::accessibility::button(
                format!("xtb-orbital-{}-{index}", choice.column),
                format!("{name}, {energy}"),
                content,
            )
            .padding([3, 8])
            .width(Length::Fill)
            .checked(on)
            .style(control(on))
            .on_press_maybe(live.then(|| Action::Choose(choice.column, index).into()));
            let pick = Pick::Level(choice.column, index);
            list = list.push(tickable(
                format!("xtb-orbital-tick-{}-{index}", choice.column),
                &name,
                pick,
                ticked.contains(&pick),
                live,
                button,
            ));
        }
        list = list.push(line(
            "Click a level to preview it, then ↑/↓ move through the levels. Tick levels to place several.",
            Tone::Muted,
        ));
        list
    }

    fn xtb_orbital_controls<'a>(
        &'a self,
        target: &super::Target,
        choice: &super::Choice,
        live: bool,
    ) -> Element<'a, Message> {
        let (iso, look) = self.xtb_orbital_settings(target);
        let field = |label: &'static str| text(label).size(12).width(70);
        let presets = segmented(
            PRESETS.into_iter().map(|preset| {
                Segment::new(
                    format!("xtb-orbital-iso-{preset}"),
                    format!("{preset:.2}"),
                    (iso - preset).abs() < 1e-4,
                    live.then(|| Action::Preset(preset).into()),
                )
                .name(format!("Isovalue {preset:.2}"))
            }),
            Fit::Compact,
        );
        let isovalue = column![
            labelled_slider(
                "xtb-orbital-iso-track",
                "Isovalue",
                format!("{iso:.3}"),
                move || {
                    slider(ISO_RANGE, iso, move |iso| {
                        Message::from(if live {
                            Action::Iso(iso)
                        } else {
                            Action::Settle
                        })
                    })
                    .step(0.005_f32)
                    .on_release(Action::Settle.into())
                },
            ),
            row![
                field("Presets"),
                presets,
                text("a.u.").size(11).style(muted_text)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .wrap()
            .vertical_spacing(4),
        ]
        .spacing(4);
        let chosen = LookChoice::of(look);
        let looks = segmented(
            LookChoice::ALL.into_iter().map(|choice| {
                Segment::new(
                    format!("xtb-orbital-look-{}", choice.name().to_lowercase()),
                    choice.name(),
                    choice == chosen,
                    live.then(|| Action::Look(choice).into()),
                )
                .name(format!("{} look", choice.name()))
            }),
            Fit::Compact,
        );
        let opacity_value = look.opacity;
        let opacity = labelled_slider(
            "xtb-orbital-opacity-track",
            "Opacity",
            format!("{opacity_value}%"),
            move || {
                slider(20_f32..=100., f32::from(opacity_value), move |v| {
                    Message::from(if live {
                        Action::Opacity(v.round() as u8)
                    } else {
                        Action::Settle
                    })
                })
                .step(1_f32)
                .on_release(Action::Settle.into())
            },
        );
        let mesh_lines = accessible_checkbox(
            "xtb-orbital-mesh-lines",
            "Mesh lines",
            look.mesh,
            (live && chosen != LookChoice::Mesh).then(|| Action::MeshLines(!look.mesh).into()),
        );
        let dark = self.tab.doc.canvas_theme.is_dark();
        let swatch = |rgb: [u8; 3]| {
            container(Space::new().width(14).height(14)).style(move |_: &Theme| container::Style {
                background: Some(Color::from_rgb8(rgb[0], rgb[1], rgb[2]).into()),
                border: iced::Border {
                    color: Color::from_rgba8(0, 0, 0, 0.25),
                    width: 1.,
                    radius: 3.0.into(),
                },
                ..Default::default()
            })
        };
        let [positive, negative] = reshiki::models3d::surface::draw::figure_colors(dark);
        let colors = row![
            field("Phases"),
            swatch(positive),
            text("+").size(12),
            swatch(negative),
            text("−").size(12),
            text("from the canvas theme").size(11).style(muted_text),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        // The shown orbital, then what places it: as a panel on the canvas
        // (several at once when ticked), or pinned on the model itself.
        let column = &target.columns[choice.column];
        let pick = self.xtb_orbital_pick(target);
        let current = pick.and_then(|pick| self.xtb_pick_panel(target, pick));
        let ready = live && pick.is_some_and(|pick| self.xtb_pick_ready(target, pick));
        let on_canvas =
            (current.as_ref()).is_some_and(|p| target.panels.contains(&p.figure.orbital));
        let mut controls = Column::new().spacing(8).max_width(400);
        if let Some(current) = &current {
            controls = controls.push(text(current.caption.clone()).size(13));
        }
        let toggle = if on_canvas {
            accessible_command(
                "xtb-orbital-remove-panel",
                "Remove this orbital from the canvas",
                "Remove from canvas",
            )
            .on_press(Action::TogglePanel.into())
        } else {
            reshiki::accessibility::button(
                "xtb-orbital-add-panel",
                "Add this orbital to the canvas under the molecule",
                text("Add to canvas").size(12),
            )
            .padding([4, 8])
            .style(crate::appearance::primary)
            .on_press_maybe(ready.then(|| Action::TogglePanel.into()))
        };
        let mut primary = row![toggle].spacing(10).align_y(Alignment::Center);
        let ticked: Vec<Pick> = (self.xtb_orbital_ticked(target).into_iter())
            .filter(|&pick| {
                (self.xtb_pick_panel(target, pick))
                    .is_some_and(|p| !target.panels.contains(&p.figure.orbital))
            })
            .collect();
        if !ticked.is_empty() {
            let count = ticked.len();
            let all_ready = ticked.iter().all(|&pick| self.xtb_pick_ready(target, pick));
            primary = primary.push(
                place_button(
                    "xtb-orbital-place-selected",
                    format!("Place the {count} selected orbitals on the canvas"),
                    format!("Place {count} selected"),
                )
                .on_press_maybe((live && all_ready).then(|| Action::PlaceChecked.into())),
            );
        }
        controls = controls.push(primary.wrap().vertical_spacing(6));

        let frontier_placed = [column.homo(), column.lumo()].iter().all(|index| {
            index.is_some_and(|index| {
                (target.panels.iter())
                    .any(|o| !o.localized && o.spin == column.spin && o.index as usize == index)
            })
        });
        let frontier = place_button(
            "xtb-orbital-place-frontier",
            "Place the HOMO and LUMO as panels under the molecule",
            "Place HOMO + LUMO",
        )
        .on_press_maybe(
            (live && !frontier_placed && self.xtb_orbital_frontier_ready(target))
                .then(|| Action::PlaceFrontier.into()),
        );
        let diagram = if let Some(id) = target.diagram {
            accessible_command(
                "xtb-orbital-remove-diagram",
                "Remove MO diagram",
                "Remove MO diagram",
            )
            .on_press(Action::EditDiagram(id, DiagramEdit::Remove).into())
        } else {
            place_button(
                "xtb-orbital-place-diagram",
                "Place MO diagram",
                "Place MO diagram",
            )
            .on_press_maybe((live && self.xtb_orbital_frontier_ready(target)).then(
                || {
                    Action::PlaceDiagram {
                        for_selection: false,
                    }
                    .into()
                },
            ))
        };
        let mut presets = row![frontier, diagram]
            .spacing(10)
            .align_y(Alignment::Center);
        if let Some((id, column, index, label)) = self.xtb_diagram_toggle(target, choice) {
            presets = presets.push(
                accessible_command("xtb-orbital-toggle-diagram-picture", label, label)
                    .on_press(Action::ToggleDiagramPicture(id, column, index).into()),
            );
        }
        controls = controls.push(presets.wrap().vertical_spacing(6));

        // The model's own orbital: pinned, or replaced only when asked.
        let remove = || {
            accessible_command(
                "xtb-orbital-remove",
                "Remove the orbital from the model",
                "Remove",
            )
            .on_press(Action::Remove.into())
        };
        let pinned: Element<'_, Message> = match &target.placed {
            None => place_button(
                "xtb-orbital-place",
                "Pin this orbital to the 3D model",
                "Pin to model",
            )
            .on_press_maybe(ready.then(|| Action::Place.into()))
            .into(),
            Some(placed)
                if current
                    .as_ref()
                    .is_some_and(|c| c.figure.orbital == placed.orbital) =>
            {
                row![line("Pinned to the model", Tone::Good), remove()]
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .into()
            }
            Some(_) => row![
                place_button(
                    "xtb-orbital-replace",
                    "Replace the model's orbital with this one",
                    "Replace on model",
                )
                .on_press_maybe(ready.then(|| Action::Place.into())),
                remove(),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into(),
        };
        controls = controls.push(pinned);
        if let (false, Some(model)) = (target.panels.is_empty(), target.linked) {
            let count = target.panels.len();
            controls = controls.push(
                row![
                    line(
                        if count == 1 {
                            "1 orbital panel on the canvas".to_owned()
                        } else {
                            format!("{count} orbital panels on the canvas")
                        },
                        Tone::Muted
                    ),
                    accessible_command(
                        "xtb-orbital-clear-panels",
                        "Remove every orbital panel of this molecule",
                        "Clear panels",
                    )
                    .on_press(Action::RemovePanels(model, None).into()),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
        }
        // A degenerate canonical level: which member is shown, and its partner.
        let group = column.group(choice.index);
        if group.end() > group.start() && !self.xtb_localized_shown(target) {
            let members = group.end() - group.start() + 1;
            let partner = if choice.index == *group.end() {
                *group.start()
            } else {
                choice.index + 1
            };
            let name = column.name(choice.index);
            controls = controls.push(
                row![
                    text(format!(
                        "{name} is {} of {members} (degenerate)",
                        choice.index - group.start() + 1
                    ))
                    .size(12),
                    accessible_command(
                        "xtb-orbital-partner",
                        "Show the degenerate partner",
                        "Show partner"
                    )
                    .on_press_maybe(live.then(|| Action::Choose(choice.column, partner).into())),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        // Appearance, folded away until asked for: the pinned orbital's, else
        // the preview's and the next placed one's.
        let open = self.tab.xtb.orbitals.appearance;
        controls = controls.push(
            crate::app::workspace::disclosure("xtb-orbital-appearance", "Appearance", open)
                .on_press(Action::Appearance(!open).into()),
        );
        if open {
            controls = controls.push(
                column![
                    isovalue,
                    row![field("Look"), looks]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    mesh_lines,
                    opacity,
                    colors,
                ]
                .spacing(8),
            );
        }
        if let Some(problem) = &target.problem {
            controls = controls.push(line(problem.clone(), Tone::Warning));
        } else if let Some(busy) = self.xtb_orbital_busy(target) {
            controls = controls.push(line(busy, Tone::Muted));
        }
        controls.into()
    }

    /// Model `model`'s orbital panels in its Properties: each removable, all
    /// at once, and the way back to their results.
    pub(in crate::app) fn xtb_orbital_panel_controls(
        &self,
        model: usize,
        enabled: bool,
    ) -> Option<Element<'_, Message>> {
        let panels = &self.tab.doc.models.get(model)?.panels;
        if panels.is_empty() {
            return None;
        }
        let on = |action: Action| enabled.then(|| action.into());
        let mut body = column![text("Orbital panels").size(12).style(muted_text)].spacing(4);
        for (at, panel) in panels.iter().enumerate() {
            body = body.push(
                row![
                    text(panel.caption.clone()).size(12).width(Length::Fill),
                    accessible_command(
                        format!("model-orbital-panel-remove-{at}"),
                        format!("Remove the {} panel", panel.caption),
                        "Remove",
                    )
                    .padding([2, 6])
                    .on_press_maybe(on(Action::RemovePanels(model, Some(at)))),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        let commands = row![
            accessible_command(
                "model-orbital-panels-clear",
                "Remove every orbital panel",
                "Clear panels",
            )
            .on_press_maybe(on(Action::RemovePanels(model, None))),
            accessible_command(
                "model-orbital-panels-open",
                "Open these orbitals in the calculation results",
                "Open in Orbitals",
            )
            .on_press(Action::ShowPanels(model).into()),
        ]
        .spacing(8)
        .wrap()
        .vertical_spacing(4);
        Some(body.push(commands).into())
    }

    /// The chosen canonical level's MO diagram toggle: diagram, column, level
    /// and label. None while localized orbitals are shown, since an MO diagram
    /// holds canonical levels.
    pub(super) fn xtb_diagram_toggle(
        &self,
        target: &super::Target,
        choice: &super::Choice,
    ) -> Option<(u64, u8, usize, &'static str)> {
        if self.xtb_localized_shown(target) {
            return None;
        }
        let id = target.diagram?;
        let graphic = self.tab.doc.graphics.iter().find(|g| g.id == id)?;
        let mo = graphic.mo.as_deref()?;
        let label = &target.columns[choice.column].label;
        let column = mo.columns.iter().position(|c| c.label == *label)? as u8;
        let label = if super::diagram::has_picture(mo, column, choice.index) {
            "Remove from MO diagram"
        } else {
            "Add to MO diagram"
        };
        Some((id, column, choice.index, label))
    }
}

/// A list row with its tick box for Place N selected.
pub(super) fn tickable<'a>(
    id: String,
    name: &str,
    pick: Pick,
    ticked: bool,
    live: bool,
    row_button: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let tick = named_checkbox(
        id,
        format!("Select {name} to place"),
        "",
        ticked,
        live.then(|| Action::Check(pick, !ticked).into()),
    );
    row![tick, row_button.into()]
        .spacing(4)
        .align_y(Alignment::Center)
        .into()
}
