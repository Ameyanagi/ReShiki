//! Per-center UFF coordination choices for Relaxed 3D previews.
use super::*;
use iced::widget::{column, row};
use reshiki::geometry::UffCoordination;

const NOTE: &str = "These UFF settings apply only to this preview. Changing one restarts it and clears pins. No ligands are added.";

/// One row per UFF center with a genuine alternative (Fe, Ti, Mo, Re).
/// Returns `None` when the molecule has no such center. Repeated elements are
/// numbered in atom order, and a center selected in the drawing gets a marker.
pub(super) fn controls(
    prepared: &Prepared,
    editable: bool,
    selected: &[u64],
) -> Option<Element<'static, Message>> {
    let centers = prepared.uff_centers();
    if centers.is_empty() {
        return None;
    }
    let mut rows = column![].spacing(6);
    let mut any_repeated = false;
    for (index, &(id, symbol, choice)) in centers.iter().enumerate() {
        // Number repeated elements in atom order so "Fe 1" and "Fe 2" differ.
        let repeated = centers.iter().filter(|c| c.1 == symbol).count() > 1;
        any_repeated |= repeated;
        let marked = repeated && selected.contains(&id);
        let label = if repeated {
            let ordinal = centers
                .iter()
                .take(index + 1)
                .filter(|c| c.1 == symbol)
                .count();
            format!("{symbol} {ordinal}")
        } else {
            symbol.to_owned()
        };
        let name = if marked {
            format!("{label} (selected atom)")
        } else {
            label.clone()
        };
        let option = |key: &str, short: &'static str, value: Option<UffCoordination>| {
            let checked = choice == value;
            let hint = match (value, symbol) {
                (None, _) => "Use ReShiki's default UFF type for this center".to_owned(),
                (Some(UffCoordination::Tetrahedral), "Re") => {
                    "Use tetrahedral UFF parameters (Re +7)".to_owned()
                }
                (Some(UffCoordination::Octahedral), "Re") => {
                    "Use octahedral UFF parameters (Re +5)".to_owned()
                }
                (Some(_), _) => format!("Use {} UFF parameters", short.to_lowercase()),
            };
            let control = reshiki::accessibility::button(
                format!("optimization.coordination.{id}.{key}"),
                format!("{name} coordination: {short}"),
                text(short).size(12),
            )
            .on_press_maybe(
                editable.then_some(Message::Optimization(Action::Coordination(id, value))),
            )
            .checked(checked)
            .value(short)
            .padding([5, 7])
            .style(if checked {
                crate::appearance::primary
            } else {
                crate::appearance::secondary
            });
            super::super::workspace::hover_hint(
                control,
                format!("{hint}. Restarts the preview and clears pins."),
                tooltip::Position::Left,
            )
        };
        rows = rows.push(
            row![
                text(if marked {
                    format!("{label} •")
                } else {
                    label
                })
                .size(12)
                .wrapping(text::Wrapping::None)
                .width(Length::Fixed(52.)),
                option("auto", "Auto", None),
                option(
                    "tetrahedral",
                    "Tetrahedral",
                    Some(UffCoordination::Tetrahedral)
                ),
                option(
                    "octahedral",
                    "Octahedral",
                    Some(UffCoordination::Octahedral)
                ),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .wrap()
            .vertical_spacing(4),
        );
    }
    let identify = any_repeated.then(|| {
        text("• marks the center selected in the drawing.")
            .size(11)
            .style(super::super::workspace::muted_text)
    });
    Some(
        column![
            text("Metal geometry (UFF)")
                .size(11)
                .style(super::super::workspace::muted_text),
            rows,
        ]
        .push(identify)
        .push(
            text(NOTE)
                .size(11)
                .style(super::super::workspace::muted_text),
        )
        .spacing(5)
        .into(),
    )
}
