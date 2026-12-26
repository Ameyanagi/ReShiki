//! The Summary and Reaction tabs' key numbers, label and value rows, bond and
//! orbital tables, and the ESP surface's controls.
use super::super::{Action, BondHover, Shown, hover};
use super::greyed;
use crate::app::workspace::{hover_hint, muted_text};
use crate::app::xtb::level::Level;
use crate::app::xtb::results;
use crate::app::xtb::tone::{Tone, line};
use crate::app::xtb::{esp, state};
use crate::app::{App, Message};
use iced::widget::{Column, column, container, row, text, tooltip};
use iced::{Alignment, Element, Length};

const LABEL_WIDTH: f32 = 130.;

impl App {
    pub(super) fn xtb_reaction_energy_results(
        &self,
        arrow: u64,
        level: Option<Level>,
    ) -> Element<'_, Message> {
        let unit = self.appearance.energy_unit;
        let idle = self.xtb_drawing_idle();
        let numbers = |energy, gibbs: Option<f64>, stale| {
            let delta = format!("ΔE {}", state::energy(unit, energy));
            let gibbs = gibbs.map(|value| format!("ΔG {}", state::energy(unit, value)));
            let name = format!(
                "{}{}{}",
                if stale { "Outdated · " } else { "" },
                delta,
                gibbs
                    .as_ref()
                    .map_or_else(String::new, |g| format!(", {g}"))
            );
            reshiki::accessibility::static_text(
                "xtb-reaction-energies",
                name,
                row![
                    text(delta).size(22).style(greyed(stale)),
                    gibbs.map(|gibbs| text(gibbs).size(22).style(greyed(stale))),
                ]
                .spacing(18)
                .wrap()
                .vertical_spacing(6),
            )
        };
        let Some((species, inputs, totals)) =
            level.and_then(|level| self.xtb_reaction_energy_for_dock(arrow, level))
        else {
            if let Some((shown, energy, gibbs, label)) = self.xtb_palette_path_reaction(arrow) {
                return column![]
                    .push(shown.stale.then(|| self.xtb_stale_banner(&shown)))
                    .push(numbers(energy, gibbs, shown.stale))
                    .push(line(label, Tone::Muted))
                    .push(
                        (!shown.unverified_path())
                            .then(|| self.xtb_place_profile_button(arrow, !shown.stale && idle)),
                    )
                    .spacing(6)
                    .into();
            }
            let message = level.map_or_else(
                || "Calculate again for current reaction energies.".into(),
                |level| {
                    format!(
                        "No current reaction energy at {}. Calculate again for current energies.",
                        level.label()
                    )
                },
            );
            return line(message, Tone::Muted);
        };
        let mut rows = column![
            numbers(totals.energy, totals.gibbs, false),
            // Its own basis: the path's endpoints can be complexed.
            line(
                format!("{} · separated species", totals.level.label()),
                Tone::Muted
            ),
            self.xtb_place_profile_button(arrow, idle),
        ]
        .spacing(6);
        for (index, (species, input)) in species.iter().zip(inputs).enumerate() {
            let Some(frame) = input.frame(&self.tab.doc) else {
                continue;
            };
            let formula = state::display_formula(&frame.numbers);
            let role = if species.product {
                "Product"
            } else {
                "Reactant"
            };
            let name = if species.coefficient > 1 {
                format!("{role} · {} × {formula}", species.coefficient)
            } else {
                format!("{role} · {formula}")
            };
            let energy = input.result().energy_hartree.map_or_else(
                || "Energy unavailable".into(),
                |energy| format!("{} Eh", state::signed(energy, 6)),
            );
            let values = row![
                text(name.clone()).size(13).width(Length::Fill),
                text(energy.clone()).size(13)
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            let can_open = input.attachment().is_some();
            rows = rows.push(if can_open {
                reshiki::accessibility::button(
                    format!("xtb-reaction-species-{index}"),
                    format!("Show {name}, {energy}"),
                    values,
                )
                .padding([5, 8])
                .width(Length::Fill)
                .style(crate::app::workspace::control(false))
                .on_press(Action::ReactionSpecies(arrow, index).into())
                .into()
            } else {
                reshiki::accessibility::static_text(
                    format!("xtb-reaction-species-{index}"),
                    format!("{name}, {energy}"),
                    container(values).padding([5, 8]),
                )
            });
        }
        rows.into()
    }

    /// Summary's Surfaces group: the ESP surface's toggle with its progress,
    /// then, once placed, its isovalue, range and legend in a disclosure.
    pub(super) fn xtb_summary<'a>(
        &'a self,
        shown: &Shown<'a>,
        width: Option<f32>,
    ) -> Element<'a, Message> {
        let placed = self.xtb_esp_placed(shown);
        let progress = self.xtb_esp_progress();
        let enabled = self.xtb_drawing_idle() && self.tab.xtb.esp.is_none();
        let open = !self.tab.xtb.palette.esp_folded;
        let header = row![
            text("Surfaces").size(12).style(muted_text),
            self.xtb_esp_button(shown, placed.is_some()),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        let controls = placed
            .filter(|_| progress.is_none())
            .and_then(|index| self.cube_controls(index, enabled, true));
        let disclosure =
            crate::app::workspace::disclosure("xtb-esp-controls", "ESP controls", open)
                .on_press(Action::EspControls(!open).into());

        // Keep the disclosure in place when the two-column dock controls fold.
        if width.is_none()
            && let Some(controls) = controls
        {
            return column![header.push(disclosure.width(Length::Shrink)).wrap()]
                .push(open.then_some(controls))
                .push(summary(shown, width, false, None))
                .spacing(6)
                .into();
        }
        let surfaces = column![header]
            .extend(progress)
            .push(controls.is_some().then_some(disclosure))
            .extend(controls.filter(|_| open))
            .spacing(6);
        summary(shown, width, false, Some(surfaces.into()))
    }

    fn xtb_esp_button(&self, shown: &Shown<'_>, placed: bool) -> Element<'static, Message> {
        let label = if placed {
            "Remove ESP surface"
        } else {
            "Place ESP surface"
        };
        let problem = if placed {
            None
        } else {
            self.xtb_esp_target(shown).err()
        };
        let enabled = self.xtb_drawing_idle() && self.tab.xtb.esp.is_none();
        let button = crate::app::widgets::place_button("xtb-esp-surface", label, label)
            .on_press_maybe((enabled && problem.is_none()).then(|| esp::Action::Toggle.into()));
        if let Some(problem) = problem {
            hover_hint(
                button.value(problem.clone()),
                problem,
                tooltip::Position::Bottom,
            )
            .into()
        } else {
            button.into()
        }
    }
}

/// Label and value rows: at the bottom the key numbers, `surfaces` and two
/// columns; in the inspector, of `inspector` width, one column of numbers,
/// then prose, `surfaces` and the tables.
pub(super) fn summary<'a>(
    shown: &Shown<'a>,
    inspector: Option<f32>,
    previous: bool,
    surfaces: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let result = &shown.stored.result;
    let stale = shown.stale || previous;
    // A narrow inspector gives its values the room to stay on two lines.
    let label_width = match inspector {
        Some(width) if width < 280. => 88.,
        Some(_) => 104.,
        None => LABEL_WIDTH,
    };
    let inspector = inspector.is_some();
    // One value column: numbers end at its right edge, prose reads from the
    // left, and a conversion such as ZPVE's kcal/mol sits quietly below.
    let prefix = if previous {
        "Previous result · "
    } else if stale {
        "Outdated · "
    } else {
        ""
    };
    let column_of = move |section: &str, rows: Vec<results::SummaryRow>| {
        Column::with_children(rows.into_iter().enumerate().map(|(index, row)| {
            let name = format!(
                "{prefix}{}, {}",
                row.full_label.unwrap_or(&row.label),
                row.joined()
            );
            let align = if row.numeric {
                Alignment::End
            } else {
                Alignment::Start
            };
            let value = column![
                text(row.value)
                    .size(12)
                    .width(Length::Fill)
                    .align_x(align)
                    .style(greyed(stale))
            ]
            .push(row.secondary.map(|secondary| {
                text(secondary)
                    .size(11)
                    .width(Length::Fill)
                    .align_x(align)
                    .style(muted_text)
            }))
            .width(Length::Fill);
            let label = text(row.label)
                .size(12)
                .width(label_width)
                .style(move |theme| {
                    if previous {
                        greyed(true)(theme)
                    } else {
                        muted_text(theme)
                    }
                });
            reshiki::accessibility::static_text(
                format!("xtb-summary-{section}-{index}"),
                name,
                row![label, value].spacing(8),
            )
        }))
        .spacing(6)
        .width(Length::Fill)
    };
    let mut metrics = results::key_numbers(result, shown.info);
    let mut rows = results::summary_grid_rows(result, shown.input, shown.frame);
    let tables = (!previous)
        .then(|| tables(shown, inspector, label_width))
        .flatten();
    if inspector {
        // One right-aligned block of numbers, a hairline, then the prose read
        // from the left; Surfaces opens below both, before the tables.
        let (numbers, prose): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.numeric);
        metrics.extend(numbers);
        return column![column_of("metrics", metrics)]
            .push((!prose.is_empty()).then(crate::app::workspace::hairline))
            .push(column_of("details", prose))
            .extend(surfaces)
            .extend(tables)
            .spacing(12)
            .into();
    }
    let metrics = column_of("metrics", metrics);
    let right = rows.split_off(rows.len().div_ceil(2));
    // The dock is short: Surfaces sits beside the key numbers, not under them.
    row![metrics]
        .extend(surfaces)
        .push(column_of("details", rows))
        .push(column_of("more", right))
        .extend(tables)
        .spacing(24)
        .into()
}

/// Bond orders and orbital levels as small two-column tables.
fn tables<'a>(
    shown: &Shown<'a>,
    inspector: bool,
    label_width: f32,
) -> Option<Element<'a, Message>> {
    let result = &shown.stored.result;
    // In the inspector's single column the values end with Energy's.
    let (name_width, value_width) = if inspector {
        (label_width, Length::Fill)
    } else {
        (72., Length::Fixed(72.))
    };
    let table = |title: &'static str,
                 rows: Vec<(String, String)>,
                 bonds: Vec<[u32; 2]>|
     -> Element<'a, Message> {
        let mut table = column![text(title).size(12).style(muted_text)].spacing(4);
        let kind = if bonds.is_empty() { "orbital" } else { "bond" };
        for (index, (name, value)) in rows.into_iter().enumerate() {
            let description = format!(
                "{}{title}, {name}, {value}",
                if shown.stale { "Outdated · " } else { "" }
            );
            let line = row![
                text(name)
                    .size(12)
                    .width(name_width)
                    .style(greyed(shown.stale)),
                text(value)
                    .size(12)
                    .width(value_width)
                    .align_x(Alignment::End)
                    .style(greyed(shown.stale)),
            ]
            .spacing(8);
            let line: Element<'a, Message> = match bonds.get(index) {
                Some(&pair) => hover::row(line, BondHover::new(shown, pair)),
                None => line.into(),
            };
            table = table.push(reshiki::accessibility::static_text(
                format!("xtb-summary-{kind}-{index}"),
                description,
                line,
            ));
        }
        table.into()
    };
    let bonds = results::bond_orders(result, shown.frame);
    let levels: Vec<_> = results::levels(result)
        .into_iter()
        .map(|(name, ev)| (name, format!("{} eV", state::signed(ev, 2))))
        .collect();
    if bonds.is_empty() && levels.is_empty() {
        return None;
    }
    let mut both = vec![];
    if !bonds.is_empty() {
        let pairs = results::displayed_bond_orders(result)
            .map(|bond| [bond.a, bond.b])
            .collect();
        both.push(table("Bond orders (≥ 0.1)", bonds, pairs));
    }
    if !levels.is_empty() {
        both.push(table("Orbital levels", levels, vec![]));
    }
    // The inspector stacks them, so each value ends at the card's edge.
    Some(if inspector {
        column(both).spacing(10).into()
    } else {
        row(both).spacing(24).into()
    })
}
