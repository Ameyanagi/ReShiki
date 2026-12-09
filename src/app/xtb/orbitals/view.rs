//! The Orbitals tab's widgets: level diagram, list, surface controls and
//! Place on canvas.
// Column and level indices come from the choice made for these columns.
#![allow(clippy::indexing_slicing)]
use super::levels::{Diagram, window};
use super::{Action, DiagramEdit, ISO_RANGE, LookChoice, PRESETS, send};
use crate::app::workspace::{accessible_checkbox, accessible_command, control, muted_text};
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
        let mut list = Column::new().spacing(2);
        let xtb = self
            .xtb_orbital_stored()
            .is_some_and(|(_, s)| matches!(s.result.settings, reshiki::qcdata::Settings::Xtb(_)));
        if xtb {
            let mode = |id: &'static str, name: &'static str, label: &'static str, on: bool| {
                let active = localized == on;
                accessible_command(id, name, label)
                    .padding([2, 6])
                    .checked(active)
                    .style(control(active))
                    .on_press(send(Action::Localized(on)))
            };
            list = list.push(
                row![
                    mode(
                        "xtb-orbital-canonical",
                        "Show canonical orbitals",
                        "Canonical",
                        false
                    ),
                    mode(
                        "xtb-orbital-localized",
                        "Show localized orbitals",
                        "Localized",
                        true
                    ),
                ]
                .spacing(4),
            );
        }
        let list = if localized {
            list.push(self.xtb_localized_list(&target, live))
        } else {
            self.xtb_canonical_list(&target, &choice, live, list)
        };
        let list: Element<'_, Message> = if inspector {
            list.into()
        } else {
            iced::widget::scrollable(container(list).padding(iced::Padding::ZERO.right(10)))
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
        let quick = |id: &'static str, label: &'static str, action, on: bool| {
            reshiki::accessibility::button(id, format!("Show the {label}"), text(label).size(12))
                .padding([4, 10])
                .checked(on)
                .style(control(on))
                .on_press_maybe(live.then(|| send(action)))
        };
        let mut head = row![
            quick(
                "xtb-orbital-homo",
                "HOMO",
                Action::Homo,
                spectrum.homo() == Some(choice.index)
            ),
            quick(
                "xtb-orbital-lumo",
                "LUMO",
                Action::Lumo,
                spectrum.lumo() == Some(choice.index)
            ),
        ]
        .spacing(4);
        if target.columns.len() > 1 {
            head = head.push(Space::new().width(8));
            for (index, column) in target.columns.iter().enumerate() {
                let on = index == choice.column;
                head = head.push(
                    reshiki::accessibility::button(
                        format!("xtb-orbital-spin-{index}"),
                        format!("{} spin orbitals", column.label),
                        text(column.label.clone()).size(12),
                    )
                    .padding([4, 10])
                    .checked(on)
                    .style(control(on))
                    .on_press(send(Action::Column(index))),
                );
            }
        }
        list = list.push(head);
        for index in window(spectrum, Some(choice.index)).rev() {
            let on = index == choice.index;
            let group = spectrum.group(index);
            let fold = group.end() - group.start() + 1;
            let mut name = spectrum.name(index);
            if fold > 1 {
                name.push_str(&format!(" · {fold}-fold"));
            }
            let energy = format!(
                "{} eV",
                super::super::state::signed(spectrum.energies_ev[index], 2)
            );
            let mut content = Column::new().push(
                row![
                    text(name.clone()).size(12).width(Length::Fill),
                    text(energy.clone()).size(12),
                ]
                .spacing(8),
            );
            if let Some(makeup) = self.xtb_makeup(target, spectrum, index) {
                content = content.push(makeup).spacing(3);
            }
            list = list.push(
                reshiki::accessibility::button(
                    format!("xtb-orbital-{}-{index}", choice.column),
                    format!("{name}, {energy}"),
                    content,
                )
                .padding([3, 8])
                .width(Length::Fill)
                .checked(on)
                .style(control(on))
                .on_press_maybe(live.then(|| send(Action::Choose(choice.column, index)))),
            );
        }
        list = list.push(line(
            "Click a level, then ↑/↓ move through the levels.",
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
        let presets = row(PRESETS.into_iter().map(|preset| {
            let on = (iso - preset).abs() < 1e-4;
            reshiki::accessibility::button(
                format!("xtb-orbital-iso-{preset}"),
                format!("Isovalue {preset:.2}"),
                text(format!("{preset:.2}")).size(11),
            )
            .padding([2, 6])
            .checked(on)
            .style(control(on))
            .on_press_maybe(live.then(|| send(Action::Preset(preset))))
            .into()
        }))
        .spacing(2);
        let isovalue = column![
            row![
                field("Isovalue"),
                slider(ISO_RANGE, iso, move |iso| {
                    send(if live {
                        Action::Iso(iso)
                    } else {
                        Action::Settle
                    })
                })
                .step(0.005_f32)
                .on_release(send(Action::Settle))
                .width(Length::Fill),
                text(format!("{iso:.3}")).size(12).width(42),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            row![
                Space::new().width(76),
                presets,
                text("a.u.").size(11).style(muted_text)
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(4);
        let chosen = LookChoice::of(look);
        let looks = row(LookChoice::ALL.into_iter().map(|choice| {
            let on = choice == chosen;
            reshiki::accessibility::button(
                format!("xtb-orbital-look-{}", choice.name().to_lowercase()),
                format!("{} look", choice.name()),
                text(choice.name()).size(12),
            )
            .padding([4, 8])
            .checked(on)
            .style(control(on))
            .on_press_maybe(live.then(|| send(Action::Look(choice))))
            .into()
        }))
        .spacing(2);
        let opacity = row![
            field("Opacity"),
            slider(20_f32..=100., f32::from(look.opacity), move |v| {
                send(if live {
                    Action::Opacity(v.round() as u8)
                } else {
                    Action::Settle
                })
            })
            .step(1_f32)
            .on_release(send(Action::Settle))
            .width(Length::Fill),
            text(format!("{}%", look.opacity)).size(12).width(42),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let mesh_lines = accessible_checkbox(
            "xtb-orbital-mesh-lines",
            "Mesh lines",
            look.mesh,
            (live && chosen != LookChoice::Mesh).then(|| send(Action::MeshLines(!look.mesh))),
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

        // What a chemist needs first: the frontier figure, then this orbital.
        let column = &target.columns[choice.column];
        let frontier: Element<'_, Message> = if target.frontier {
            accessible_command(
                "xtb-orbital-remove-frontier",
                "Remove the HOMO and LUMO figure",
                "Remove HOMO + LUMO figure",
            )
            .on_press(send(Action::RemoveFrontier))
            .into()
        } else {
            accessible_command(
                "xtb-orbital-place-frontier",
                "Place the HOMO and LUMO side by side under the molecule",
                "Place HOMO + LUMO figure",
            )
            .padding(crate::app::xtb::PLACE_BUTTON_PADDING)
            .style(crate::appearance::outline)
            .on_press_maybe(
                (live && self.xtb_orbital_frontier_ready(target))
                    .then(|| send(Action::PlaceFrontier)),
            )
            .into()
        };
        let this: Element<'_, Message> = if target.placed.is_some() {
            row![
                line("Placed on the model", Tone::Good),
                accessible_command(
                    "xtb-orbital-remove",
                    "Remove the orbital from the model",
                    "Remove"
                )
                .on_press(send(Action::Remove)),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .into()
        } else {
            accessible_command(
                "xtb-orbital-place",
                "Place this orbital on the model",
                "Place orbital",
            )
            .padding(crate::app::xtb::PLACE_BUTTON_PADDING)
            .style(crate::appearance::outline)
            .on_press_maybe(
                (live && self.xtb_orbital_ready(target, choice)).then(|| send(Action::Place)),
            )
            .into()
        };
        let diagram = if let Some(id) = target.diagram {
            accessible_command(
                "xtb-orbital-remove-diagram",
                "Remove MO diagram",
                "Remove MO diagram",
            )
            .on_press(send(Action::EditDiagram(id, DiagramEdit::Remove)))
        } else {
            accessible_command(
                "xtb-orbital-place-diagram",
                "Place MO diagram",
                "Place MO diagram",
            )
            .padding(crate::app::xtb::PLACE_BUTTON_PADDING)
            .style(crate::appearance::outline)
            .on_press_maybe((live && self.xtb_orbital_frontier_ready(target)).then(|| {
                send(Action::PlaceDiagram {
                    for_selection: false,
                })
            }))
        };
        let mut chosen = row![this].spacing(10).align_y(Alignment::Center);
        if let Some((id, column, index, label)) = self.xtb_diagram_toggle(target, choice) {
            chosen = chosen.push(
                accessible_command("xtb-orbital-toggle-diagram-picture", label, label)
                    .on_press(send(Action::ToggleDiagramPicture(id, column, index))),
            );
        }
        let mut controls = column![
            row![frontier, diagram]
                .spacing(10)
                .align_y(Alignment::Center),
            chosen,
        ]
        .spacing(8)
        .max_width(400);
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
                    .on_press_maybe(live.then(|| send(Action::Choose(choice.column, partner)))),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        // Appearance, folded away until asked for.
        let open = self.tab.xtb.orbitals.appearance;
        controls = controls.push(
            crate::app::workspace::disclosure("xtb-orbital-appearance", "Appearance", open)
                .on_press(send(Action::Appearance(!open))),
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
