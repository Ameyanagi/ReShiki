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
use crate::app::xtb::state;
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
                    text(state::unbroken(&name)).size(12).width(Length::Fill),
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
            .style(row_style(on))
            .on_press_maybe(live.then(|| Action::Choose(choice.column, index).into()));
            let tick = Tickable {
                id: format!("xtb-orbital-tick-{}-{index}", choice.column),
                name: &name,
                pick: Pick::Level(choice.column, index),
                live,
                on,
            };
            list = list.push(self.xtb_tickable(target, tick, button));
        }
        list = list.push(line(
            "Click a level to preview it, then ↑/↓ move through the levels. A ticked level is on the canvas.",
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
        let [positive, negative] = reshiki::models3d::surface::draw::resolved_figure_colors(
            &self.tab.doc,
            look,
            self.tab.doc.canvas_theme,
        );
        let editing_phase = self.tab.xtb.orbitals.editing_phase;
        let phase_button = |phase: usize, id: &'static str, sign: &'static str, rgb: [u8; 3]| {
            let active = editing_phase == Some(phase);
            let next = (!active).then_some(phase);
            let box_swatch =
                container(Space::new().width(14).height(14)).style(move |_: &Theme| {
                    container::Style {
                        background: Some(Color::from_rgb8(rgb[0], rgb[1], rgb[2]).into()),
                        border: iced::Border {
                            color: if active {
                                Color::from_rgb8(20, 145, 120)
                            } else {
                                Color::from_rgba8(0, 0, 0, 0.25)
                            },
                            width: if active { 2. } else { 1. },
                            radius: 3.0.into(),
                        },
                        ..Default::default()
                    }
                });
            reshiki::accessibility::button(
                id,
                format!("Choose {sign} orbital phase color"),
                row![box_swatch, text(sign).size(12)]
                    .spacing(4)
                    .align_y(Alignment::Center),
            )
            .padding([2, 5])
            .checked(active)
            .style(control(active))
            .on_press_maybe(live.then(|| Action::EditPhase(next).into()))
        };
        let mut phase_row = row![
            field("Phases"),
            phase_button(0, "xtb-orbital-phase-pos", "+", positive),
            phase_button(1, "xtb-orbital-phase-neg", "−", negative),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if look.phase_colors.is_some() {
            phase_row = phase_row.push(
                accessible_command(
                    "xtb-orbital-phase-reset",
                    "Reset orbital phase colors to the theme",
                    "Reset",
                )
                .padding([2, 6])
                .on_press_maybe(live.then(|| Action::ResetPhaseColors.into())),
            );
        } else {
            phase_row = phase_row.push(text("from the theme").size(11).style(muted_text));
        }
        let mut colors = column![phase_row].spacing(6);
        if let Some(phase) = editing_phase {
            use reshiki::palette::{Color as Paint, Hues, Palette, Row};
            let palette = Palette::of(&self.tab.doc);
            let hues = Hues::of(&self.tab.doc);
            let current = look.phase_colors.map(|p| p[phase]);
            let sign = if phase == 0 { "+" } else { "−" };
            let pick = |c: Paint| live.then(|| Action::PhaseColor(phase, c).into());
            colors = colors.push(
                column![
                    row![
                        text(format!("{sign} phase color"))
                            .size(11)
                            .style(muted_text)
                            .width(Length::Fill),
                    ]
                    .push(live.then(|| {
                        self.color_well(crate::app::color_popover::Entry::OrbitalPhase(
                            phase,
                            [positive, negative][phase],
                        ))
                    }))
                    .align_y(Alignment::Center),
                    crate::app::color_popover::paper(
                        crate::app::color_popover::palette_row(
                            &palette,
                            Row::Strong,
                            hues,
                            20.,
                            (current == Some(Paint::Ink), pick(Paint::Ink)),
                            |hue| {
                                let c = Paint::Palette(hue, Row::Strong);
                                (current == Some(c), pick(c))
                            },
                        ),
                        self.tab.doc.canvas_theme,
                    )
                    .padding([6, 6]),
                ]
                .spacing(4),
            );
        }

        // The shown orbital, then the presets that place several; the list's
        // ticks place one at a time.
        let column = &target.columns[choice.column];
        let pick = self.xtb_orbital_pick(target);
        let current = pick.and_then(|pick| self.xtb_pick_panel(target, pick));
        let ready = live && pick.is_some_and(|pick| self.xtb_pick_ready(target, pick));
        let mut controls = Column::new().spacing(8).max_width(400);
        if let Some(current) = &current {
            controls = controls.push(text(state::unbroken(&current.caption)).size(13));
        }
        // Beside the level's name, above the controls it leaves disabled.
        if crate::branding::LITE
            && live
            && !self.xtb_localized_shown(target)
            // A pinned orbital's saved picture shows without its coefficients.
            && !(target.placed.as_ref().zip(current.as_ref())).is_some_and(|(placed, current)| {
                placed.snapshot.is_some() && placed.orbital == current.figure.orbital
            })
            && self.xtb_orbital_stored().is_some_and(|(_, stored)| {
                self.xtb_orbital_row(stored, column.spin, choice.index).is_none()
            })
        {
            controls = controls.push(line(
                format!(
                    "{} is not saved in this file, and ReShiki Lite cannot calculate it. Choose another level.",
                    column.name(choice.index)
                ),
                Tone::Muted,
            ));
            // Full recomputes levels of xTB results, not of imported files.
            #[cfg(feature = "desktop-lite")]
            if self.xtb_orbital_stored().is_some_and(|(_, stored)| {
                matches!(stored.result.settings, reshiki::qcdata::Settings::Xtb(_))
            }) {
                use crate::app::files::feedback;
                controls = controls.push(
                    accessible_command(
                        "xtb-orbital-open-full",
                        feedback::full::OPEN,
                        feedback::full::OPEN,
                    )
                    .on_press(Message::FileFeedback(feedback::Action::OpenInFull)),
                );
            }
        }
        let frontier = place_button(
            "xtb-orbital-place-frontier",
            "Place the HOMO and LUMO as panels under the molecule",
            "Place HOMO + LUMO",
        )
        .on_press_maybe(
            self.xtb_frontier_placeable(target)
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
            .on_press_maybe(self.xtb_orbital_frontier_ready(target).then(|| {
                Action::PlaceDiagram {
                    for_selection: false,
                }
                .into()
            }))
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
        if let (false, Some(model)) = (target.panels.is_empty(), target.linked) {
            controls = controls.push(panels_status(
                "xtb-orbital-clear-panels",
                target.panels.len(),
                Some(Action::RemovePanels(model, None)),
            ));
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
            let mut appearance = column![
                pinned,
                isovalue,
                row![field("Look"), looks]
                    .spacing(6)
                    .align_y(Alignment::Center),
                mesh_lines,
                opacity,
                colors,
            ]
            .spacing(8);
            if let Some(model) = target.linked
                && let Some(model_ref) = self.tab.doc.models.get(model)
                && model_ref.has_panel_labels()
                && model_ref.show_panel_labels
            {
                appearance = appearance.push(self.xtb_panel_label_color_picker(
                    model,
                    model_ref.panel_label_color,
                    true,
                ));
            }
            controls = controls.push(appearance);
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
        let model_ref = self.tab.doc.models.get(model)?;
        let panels = &model_ref.panels;
        if panels.is_empty() {
            return None;
        }
        let on = |action: Action| enabled.then(|| action.into());
        let labels = accessible_checkbox(
            "model-orbital-panels-labels",
            "Show labels",
            model_ref.show_panel_labels,
            enabled.then(|| Action::PanelLabels(model, !model_ref.show_panel_labels).into()),
        );
        let mut body = column![
            panels_status(
                "model-orbital-panels-clear",
                panels.len(),
                enabled.then_some(Action::RemovePanels(model, None)),
            ),
            labels,
        ]
        .spacing(4);
        if model_ref.show_panel_labels {
            body = body.push(self.xtb_panel_label_color_picker(
                model,
                model_ref.panel_label_color,
                enabled,
            ));
        }
        for (at, panel) in panels.iter().enumerate() {
            body = body.push(
                row![
                    text(state::unbroken(&panel.caption))
                        .size(12)
                        .width(Length::Fill),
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
        let open = accessible_command(
            "model-orbital-panels-open",
            "Open these orbitals in the calculation results",
            "Open in Orbitals",
        )
        .on_press(Action::ShowPanels(model).into());
        Some(body.push(open).into())
    }

    fn xtb_panel_label_color_picker(
        &self,
        model: usize,
        current: reshiki::palette::Color,
        enabled: bool,
    ) -> Element<'_, Message> {
        use reshiki::palette::{Color as Paint, Hues, Palette, Row};
        let palette = Palette::of(&self.tab.doc);
        let hues = Hues::of(&self.tab.doc);
        let pick = |color: Paint| enabled.then(|| Action::PanelLabelColor(model, color).into());
        column![
            row![
                text("Label color")
                    .size(11)
                    .style(muted_text)
                    .width(Length::Fill)
            ]
            .push(enabled.then(|| {
                self.color_well(crate::app::color_popover::Entry::PanelLabel(
                    model,
                    palette.rgb(current),
                ))
            }))
            .align_y(Alignment::Center),
            crate::app::color_popover::paper(
                crate::app::color_popover::palette_row(
                    &palette,
                    Row::Strong,
                    hues,
                    20.,
                    (current == Paint::Ink, pick(Paint::Ink)),
                    |hue| {
                        let color = Paint::Palette(hue, Row::Strong);
                        (current == color, pick(color))
                    },
                ),
                self.tab.doc.canvas_theme,
            )
            .padding([6, 6]),
        ]
        .spacing(4)
        .into()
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

    /// A list row with its tick box, highlighted together while `on`: ticked
    /// while `pick` is a panel on the canvas or waits for its row; ticking
    /// places it (once its row is computed), clearing removes it. The row's
    /// button takes [`row_style`].
    pub(super) fn xtb_tickable<'a>(
        &self,
        target: &super::Target,
        Tickable {
            id,
            name,
            pick,
            live,
            on,
        }: Tickable<'_>,
        row_button: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        let placed = (self.xtb_pick_panel(target, pick))
            .is_some_and(|p| target.panels.contains(&p.figure.orbital));
        let ticked = placed || self.xtb_pick_queued(target, pick);
        let can_place =
            self.xtb_pick_ready(target, pick) || self.xtb_pick_recoverable(target, pick);
        let tick = named_checkbox(
            id,
            format!("{name} on the canvas"),
            "",
            ticked,
            (live && (ticked || can_place)).then(|| Action::Panel(pick, !ticked).into()),
        );
        container(
            row![tick, row_button.into()]
                .spacing(4)
                .align_y(Alignment::Center),
        )
        .padding(iced::Padding::ZERO.left(6))
        .style(move |theme| {
            let style = control(on)(theme, iced::widget::button::Status::Active);
            container::Style {
                background: style.background,
                border: style.border,
                ..Default::default()
            }
        })
        .into()
    }
}

/// An orbital list row's tick: its id and name, what it places, whether
/// the list is live and the row chosen.
pub(super) struct Tickable<'a> {
    pub(super) id: String,
    pub(super) name: &'a str,
    pub(super) pick: Pick,
    pub(super) live: bool,
    pub(super) on: bool,
}

/// A row button inside [`App::xtb_tickable`]'s highlight: the row draws
/// the chosen background, the button its text and hover.
pub(super) fn row_style(
    on: bool,
) -> impl Fn(&Theme, iced::widget::button::Status) -> iced::widget::button::Style {
    move |theme, status| {
        let style = control(on)(theme, status);
        if on {
            iced::widget::button::Style {
                background: None,
                border: iced::Border::default(),
                ..style
            }
        } else {
            style
        }
    }
}

/// "N orbital panels on the canvas" with Clear panels, which `clear` does.
fn panels_status<'a>(
    id: &'static str,
    count: usize,
    clear: Option<Action>,
) -> Element<'a, Message> {
    let count = if count == 1 {
        "1 orbital panel on the canvas".to_owned()
    } else {
        format!("{count} orbital panels on the canvas")
    };
    row![
        line(count, Tone::Muted),
        accessible_command(
            id,
            "Remove every orbital panel of this molecule",
            "Clear panels"
        )
        .on_press_maybe(clear.map(Message::from)),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .wrap()
    .vertical_spacing(4)
    .into()
}
