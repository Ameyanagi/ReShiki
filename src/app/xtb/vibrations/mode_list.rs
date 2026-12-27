use super::super::state::signed;
use super::view::wavenumber;
use super::{Action, State};
use crate::app::Message;
use crate::app::widgets::{Fit, Segment, padded_scrollable, segmented};
use crate::app::workspace::{control, muted_text};
use iced::widget::{column, row, text};
use iced::{Alignment, Color, Element, Length, Task, Theme};
use reshiki::qcdata::{CalcResult, Vibrations};
use std::sync::{Arc, Weak};

const LIST_ID: &str = "xtb-vibration-modes";
const ROW_HEIGHT: f32 = 21.;
const FREQUENCY_WIDTH: f32 = 43.;
const INTENSITY_WIDTH: f32 = 61.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    #[default]
    Intensity,
    Wavenumber,
}

fn intensity(vibrations: &Vibrations, index: usize) -> Option<f64> {
    vibrations.ir_intensities_km_mol.get(index).copied()
}

/// Imaginary frequencies keep their original order. Real bands are ranked by
/// intensity or frequency, with the higher frequency first when bands tie.
pub(super) fn order(vibrations: &Vibrations, sort: Sort) -> Vec<usize> {
    let mut bands: Vec<_> = vibrations
        .frequencies_cm1
        .iter()
        .copied()
        .enumerate()
        .collect();
    bands.sort_by(|&(a, fa), &(b, fb)| match (fa < 0., fb < 0.) {
        (true, true) => a.cmp(&b),
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => {
            if sort == Sort::Intensity {
                intensity(vibrations, b)
                    .unwrap_or_default()
                    .partial_cmp(&intensity(vibrations, a).unwrap_or_default())
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| fb.total_cmp(&fa))
            } else {
                fb.total_cmp(&fa)
            }
        }
    });
    bands.into_iter().map(|(index, _)| index).collect()
}

struct ModeRow {
    index: usize,
    id: String,
    label: String,
    imaginary: bool,
    band: String,
    intensity: String,
    motion: String,
}

/// The sorted labels stay the same while animating, scrubbing, or selecting a
/// different mode. Light results gain motion names after recomputation.
pub(super) struct Rows {
    result: Weak<CalcResult>,
    sort: Sort,
    named: bool,
    rows: Arc<[ModeRow]>,
}

impl State {
    fn mode_rows(
        &self,
        result: &Arc<CalcResult>,
        vibrations: &Vibrations,
        names: &[String],
    ) -> Arc<[ModeRow]> {
        let named = !names.is_empty();
        let mut cache = self.rows.borrow_mut();
        if let Some(cached) = cache.as_ref()
            && cached.sort == self.sort
            && cached.named == named
            && super::super::is(&cached.result, result)
        {
            return Arc::clone(&cached.rows);
        }
        let rows: Arc<[ModeRow]> = order(vibrations, self.sort)
            .into_iter()
            .filter_map(|index| {
                let frequency = *vibrations.frequencies_cm1.get(index)?;
                let imaginary = frequency < 0.;
                let band = if imaginary {
                    format!("{}i", signed(frequency, 0))
                } else {
                    format!("{frequency:.0}")
                };
                let ir = intensity(vibrations, index);
                let motion = names.get(index).map_or("", String::as_str);
                let mut label = format!("Mode {}, {}", index + 1, wavenumber(frequency));
                if let Some(ir) = ir {
                    label.push_str(&format!(", {ir:.0} km/mol"));
                }
                if !motion.is_empty() {
                    label.push_str(&format!(", {motion}"));
                }
                if imaginary {
                    label.push_str(", imaginary");
                }
                Some(ModeRow {
                    index,
                    id: mode_id(index),
                    label,
                    imaginary,
                    band,
                    intensity: ir.map_or_else(|| "—".into(), |value| format!("{value:.0}")),
                    motion: motion.into(),
                })
            })
            .collect();
        *cache = Some(Rows {
            result: Arc::downgrade(result),
            sort: self.sort,
            named,
            rows: Arc::clone(&rows),
        });
        rows
    }
}

pub(super) fn mode_list<'a>(
    result: &Arc<CalcResult>,
    vibrations: &Vibrations,
    settings: &State,
    names: &[String],
    selected: usize,
    stale: bool,
    inspector: bool,
) -> Element<'a, Message> {
    let mut list = column![].spacing(3);
    if !vibrations.ir_intensities_km_mol.is_empty() {
        list = list.push(segmented(
            [
                (Sort::Intensity, "Strongest first", "intensity"),
                (Sort::Wavenumber, "By wavenumber", "wavenumber"),
            ]
            .map(|(sort, label, id)| {
                Segment::new(
                    format!("xtb-vibration-sort-{id}"),
                    label,
                    settings.sort == sort,
                    Some(Action::Sort(sort).into()),
                )
            }),
            Fit::Fill,
        ));
    }
    let header = |label| text(label).size(11).style(muted_text);
    list = list.push(
        row![
            header("cm⁻¹")
                .width(FREQUENCY_WIDTH)
                .align_x(Alignment::End),
            header("IR (km/mol)")
                .width(INTENSITY_WIDTH)
                .align_x(Alignment::End),
            header("Motion"),
        ]
        .spacing(6)
        .padding([0, 8]),
    );
    let recomputing = settings.recomputing(result);
    let table = settings.mode_rows(result, vibrations, names);
    let rows = column(table.iter().map(|row| {
        let index = row.index;
        let imaginary = row.imaginary;
        let cell = |value: String| {
            text(value)
                .size(12)
                .wrapping(text::Wrapping::None)
                .style(move |theme: &Theme| text::Style {
                    color: Some(if imaginary {
                        theme.palette().danger
                    } else if stale {
                        Color {
                            a: 0.55,
                            ..crate::appearance::muted(theme)
                        }
                    } else {
                        theme.palette().text
                    }),
                })
        };
        let active = selected == index;
        reshiki::accessibility::button(
            row.id.clone(),
            row.label.clone(),
            row![
                cell(row.band.clone())
                    .width(FREQUENCY_WIDTH)
                    .align_x(Alignment::End),
                cell(row.intensity.clone())
                    .width(INTENSITY_WIDTH)
                    .align_x(Alignment::End),
                cell(if recomputing {
                    "…".into()
                } else {
                    row.motion.clone()
                }),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([0, 8])
        .width(Length::Fill)
        .height(ROW_HEIGHT)
        .checked(active)
        .style(control(active))
        .on_press(Action::Mode(index).into())
        .into()
    }));
    list.push(
        padded_scrollable(rows)
            .id(LIST_ID)
            .width(Length::Fill)
            .height(if inspector { 147. } else { 105. }),
    )
    .into()
}

fn mode_id(index: usize) -> String {
    format!("xtb-mode-{}", index + 1)
}

/// Scroll the sorted row and its enclosing dock or inspector into view.
pub(super) fn reveal(index: usize) -> Task<Message> {
    iced::advanced::widget::operate(reshiki::accessibility::FocusControl::reveal(mode_id(index)))
        .discard()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_rows_follow_sort_result_and_recovered_motion_names() {
        let app = super::super::tests::opened();
        let result = &app.xtb_shown().unwrap().stored.result;
        let mut settings = State::default();
        let rows = |s: &State, r: &Arc<CalcResult>, names: &[String]| {
            s.mode_rows(r, r.vibrations.as_ref().unwrap(), names)
        };
        let first = rows(&settings, result, &[]);
        assert_eq!(first[0].index, 0);
        settings.mode = 2;
        settings.playing = true;
        assert!(Arc::ptr_eq(&first, &rows(&settings, result, &[])));
        let names = ["O–H stretch".into()];
        let named = rows(&settings, result, &names);
        assert!(named[0].label.contains("O–H stretch"));
        settings.sort = Sort::Wavenumber;
        let sorted = rows(&settings, result, &names);
        assert_eq!(sorted[0].index, 2);
        let mut next = (**result).clone();
        next.vibrations.as_mut().unwrap().frequencies_cm1[2] = -25.;
        let other = rows(&settings, &Arc::new(next), &names);
        assert!(other[0].imaginary);
        assert!(other[0].label.contains("imaginary"));
    }
}
