//! The chosen state's panel: each main orbital pair as from → to pictures
//! with its weight, a small level diagram with the excitation arrows, the
//! state's NTO pairs, and every state in one list kept in step with the plot.
use super::pictures::End;
use super::{Action, Chart, ExcitedState, ntos, orbital_name, pairs, state_name, strength};
use crate::app::App;
use crate::app::Message;
use crate::app::models3d::thumbnail::Thumbnail;
use crate::app::workspace::{control, muted_text};
use crate::app::xtb::tone::{Tone, line};
use iced::widget::{Column, Space, canvas, column, container, row, scrollable, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use reshiki::orbital_levels;
use reshiki::qcdata::uv_vis::HC_EV_NM;
use reshiki::qcdata::{CalcResult, Spin};
use std::rc::Rc;
use std::sync::Arc;

/// A picture's side.
pub(super) const PICTURE: f32 = 38.;
/// The level diagram's size.
pub(super) const LADDER: Size = Size::new(58., 104.);
/// An open shell's α or β level diagram.
const SPIN_LADDER_WIDTH: f32 = 46.;
/// A pair row's least width: both pictures, the arrow and room for the
/// label and weight. A narrower panel puts the level diagram below the pairs.
pub(super) const PAIR_MIN_WIDTH: f32 = 2. * PICTURE + 120.;
/// The list's height before it scrolls: about eight single-line rows.
const LIST_HEIGHT: f32 = 152.;
const LIST_SPACING: f32 = 3.;
const LIST_SIZE: f32 = 11.;
const HEADER_SIZE: f32 = 10.;
const HEADER: [&str; 5] = ["State", "nm", "eV", "f", "Main pair"];
/// A state is weak below this fraction of the strongest oscillator strength.
const WEAK: f64 = 0.01;
/// Below this weight for the strongest orbital pair, NTOs come first.
pub(super) const NTO_FIRST: f64 = 0.7;

#[cfg(test)]
mod tests;

/// One state in the list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub state: usize,
    pub name: String,
    pub nm: String,
    pub ev: String,
    pub f: String,
    pub pair: String,
    pub weak: bool,
}

/// The widths of the list's state, nm, eV and f columns: their widest text
/// as this platform's font draws it, so no value runs into the next.
pub(super) fn widths(rows: &[Row]) -> [f32; 4] {
    let width = crate::app::workspace::text_width;
    let mut widths = [0_f32; 4];
    for (k, column) in widths.iter_mut().enumerate() {
        let header = HEADER.get(k).map_or(0., |h| width(h, HEADER_SIZE));
        *column = rows
            .iter()
            .map(|row| {
                let value = [&row.name, &row.nm, &row.ev, &row.f]
                    .get(k)
                    .map_or("", |v| v.as_str());
                width(value, LIST_SIZE)
            })
            .fold(header, f32::max)
            .ceil()
            + 1.;
    }
    widths
}

/// Every state, in the result's order, with its main pair.
pub(super) fn rows(states: &[ExcitedState], columns: &[orbital_levels::Column]) -> Vec<Row> {
    let strongest = states
        .iter()
        .filter_map(|s| s.oscillator_strength)
        .fold(0., f64::max);
    states
        .iter()
        .enumerate()
        .map(|(i, state)| Row {
            state: i,
            name: state_name(states, i),
            nm: if state.energy_ev > 0. {
                format!("{:.0}", HC_EV_NM / state.energy_ev)
            } else {
                "–".into()
            },
            ev: format!("{:.2}", state.energy_ev),
            f: state
                .oscillator_strength
                .map_or_else(|| "–".into(), strength),
            pair: pairs(state)
                .first()
                .map(|(config, weight)| super::pair_text(columns, config, *weight))
                .unwrap_or_default(),
            weak: state
                .oscillator_strength
                .is_none_or(|f| f <= 0. || f < strongest * WEAK),
        })
        .collect()
}

/// Whether the NTO pairs come first: no orbital pair reaches [`NTO_FIRST`].
pub(super) fn nto_first(state: &ExcitedState) -> bool {
    !ntos(state).is_empty() && pairs(state).first().is_none_or(|(_, w)| *w < NTO_FIRST)
}

/// When the state's NTO pictures came from a file and another state printed
/// the same NTO weights, the note that the file was matched by its name
/// alone: an ORCA NTO file holds no state label or energy to tell them apart.
/// The print threshold can list more pairs for one state than the other, so
/// only the pairs both printed are compared.
pub(super) fn nto_twin_note(states: &[ExcitedState], index: usize) -> Option<String> {
    let state = states.get(index)?;
    if state.ntos.iter().all(|n| n.coefficients.is_empty()) {
        return None;
    }
    let same = |other: &ExcitedState| {
        !other.ntos.is_empty()
            && other.ntos.iter().zip(&state.ntos).all(|(a, b)| {
                (a.hole.index, a.hole.spin) == (b.hole.index, b.hole.spin)
                    && (a.weight - b.weight).abs() <= reshiki::qcdata::NTO_WEIGHT_TOLERANCE
            })
    };
    let twin = (0..states.len()).find(|&i| i != index && states.get(i).is_some_and(same))?;
    Some(format!(
        "Matched by file name only · {} and {} have the same NTO weights",
        state_name(states, index),
        state_name(states, twin)
    ))
}

/// "H−1" for "HOMO−1", "L+2" for "β LUMO+2": the level diagram's labels,
/// whose α or β column is named above them.
pub(super) fn short(name: &str) -> String {
    let name = name.trim_start_matches("α ").trim_start_matches("β ");
    name.replace("HOMO", "H")
        .replace("LUMO", "L")
        .replace("MO ", "")
}

/// The level diagram of a state's main pairs in one spin column: the
/// levels they use with the HOMO and LUMO, and an arrow per pair.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ladder {
    /// "α" or "β" for an open shell's column, else empty.
    pub label: String,
    /// Energy (eV), short name, occupied, used by a pair.
    pub levels: Vec<(f64, String, bool, bool)>,
    /// From and to level positions in `levels`, and the pair's weight.
    pub arrows: Vec<(usize, usize, f64)>,
}

/// One ladder per spin column the state's main pairs use: α then β.
pub(super) fn ladders(state: &ExcitedState, columns: &[orbital_levels::Column]) -> Vec<Ladder> {
    (0..columns.len())
        .filter_map(|at| ladder(state, columns, at))
        .collect()
}

fn ladder(state: &ExcitedState, columns: &[orbital_levels::Column], at: usize) -> Option<Ladder> {
    let pairs = pairs(state);
    let spin = |o: reshiki::qcdata::OrbitalRef| {
        usize::from(columns.len() > 1 && o.spin == Some(Spin::Beta))
    };
    let column = columns.get(at)?;
    let fits = |row: u32| (row as usize) < column.energies_ev.len();
    let used: Vec<_> = pairs
        .iter()
        .filter(|(c, _)| spin(c.from) == at && spin(c.to) == at)
        .filter(|(c, _)| fits(c.from.row_index()) && fits(c.to.row_index()))
        .map(|(c, w)| (c.from.row_index() as usize, c.to.row_index() as usize, *w))
        .collect();
    let mut rows: Vec<usize> = used
        .iter()
        .flat_map(|&(from, to, _)| [from, to])
        .chain(column.homo())
        .chain(column.lumo())
        .collect();
    rows.sort_unstable();
    rows.dedup();
    if used.is_empty() || rows.len() < 2 {
        return None;
    }
    let occupied = column.occupied.unwrap_or(0);
    let levels = rows
        .iter()
        .map(|&row| {
            (
                column.energies_ev.get(row).copied().unwrap_or_default(),
                short(&column.name(row)),
                row < occupied,
                used.iter().any(|&(from, to, _)| from == row || to == row),
            )
        })
        .collect();
    let position = |row| rows.iter().position(|&r| r == row).unwrap_or_default();
    let arrows = used
        .iter()
        .map(|&(from, to, weight)| (position(from), position(to), weight))
        .collect();
    Some(Ladder {
        label: column.label.clone(),
        levels,
        arrows,
    })
}

impl canvas::Program<Message> for Ladder {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let ink = theme.palette().text;
        let muted = crate::appearance::muted(theme);
        let accent = theme.palette().primary;
        let (lo, hi) = self
            .levels
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), l| {
                (lo.min(l.0), hi.max(l.0))
            });
        let top = if self.label.is_empty() { 6. } else { 16. };
        let height = bounds.height - top - 6.;
        if !self.label.is_empty() {
            frame.fill_text(canvas::Text {
                content: self.label.clone(),
                position: Point::new(4., 6.),
                color: muted,
                size: 10.into(),
                align_y: iced::alignment::Vertical::Center,
                ..Default::default()
            });
        }
        let y = |e: f64| {
            let t = if hi > lo { (hi - e) / (hi - lo) } else { 0.5 };
            top + height * t as f32
        };
        // Room on the right for labels such as "L+3".
        let (left, right) = (4., bounds.width - 24.);
        let mut last_label = f32::INFINITY;
        // From the top, so close levels keep the higher one's label.
        for (energy, name, occupied, used) in self.levels.iter().rev() {
            let at = y(*energy);
            let color = if *used {
                accent
            } else if *occupied {
                ink
            } else {
                muted
            };
            frame.stroke(
                &canvas::Path::line(Point::new(left, at), Point::new(right, at)),
                canvas::Stroke::default()
                    .with_color(Color { a: 0.85, ..color })
                    .with_width(if *used { 2. } else { 1.2 }),
            );
            if (last_label - at).abs() >= 9. || last_label.is_infinite() {
                last_label = at;
                frame.fill_text(canvas::Text {
                    content: name.clone(),
                    position: Point::new(right + 3., at),
                    color: muted,
                    size: 9.into(),
                    font: iced::Font::with_name(reshiki::style::ui_font_family()),
                    align_y: iced::alignment::Vertical::Center,
                    ..Default::default()
                });
            }
        }
        let count = self.arrows.len().max(1) as f32;
        for (k, &(from, to, weight)) in self.arrows.iter().enumerate() {
            let (Some(a), Some(b)) = (self.levels.get(from), self.levels.get(to)) else {
                continue;
            };
            let x = left + 4. + (right - left - 8.) * (k as f32 + 0.5) / count;
            let (y0, y1) = (y(a.0), y(b.0));
            let up = if y1 < y0 { 1. } else { -1. };
            let color = Color {
                a: 0.45 + 0.55 * weight.clamp(0., 1.) as f32,
                ..accent
            };
            let width = 1. + 2.5 * weight.clamp(0., 1.) as f32;
            frame.stroke(
                &canvas::Path::line(Point::new(x, y0), Point::new(x, y1 + up * 4.)),
                canvas::Stroke::default()
                    .with_color(color)
                    .with_width(width),
            );
            frame.fill(
                &canvas::Path::new(|p| {
                    p.move_to(Point::new(x, y1));
                    p.line_to(Point::new(x - 3., y1 + up * 5.));
                    p.line_to(Point::new(x + 3., y1 + up * 5.));
                    p.close();
                }),
                color,
            );
        }
        vec![frame.into_geometry()]
    }
}

/// An orbital picture: drawn once it exists, else a faint square.
struct Picture {
    thumbnail: Option<Rc<Thumbnail>>,
    shown: bool,
    failed: bool,
}

impl canvas::Program<Message> for Picture {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let size = bounds.size();
        let muted = crate::appearance::muted(theme);
        match &self.thumbnail {
            Some(thumbnail) => thumbnail.draw(
                &mut frame,
                Point::new(size.width / 2., size.height / 2.),
                Size::new(size.width - 2., size.height - 2.),
                theme,
            ),
            None => frame.fill_text(canvas::Text {
                content: if self.failed { "–" } else { "…" }.into(),
                position: Point::new(size.width / 2., size.height / 2.),
                color: muted,
                size: 11.into(),
                align_x: iced::alignment::Horizontal::Center.into(),
                align_y: iced::alignment::Vertical::Center,
                ..Default::default()
            }),
        }
        let color = if self.shown {
            theme.palette().primary
        } else {
            Color { a: 0.35, ..muted }
        };
        frame.stroke(
            &canvas::Path::rounded_rectangle(
                Point::new(0.5, 0.5),
                Size::new(size.width - 1., size.height - 1.),
                4.into(),
            ),
            canvas::Stroke::default()
                .with_color(color)
                .with_width(if self.shown { 2. } else { 1. }),
        );
        vec![frame.into_geometry()]
    }
}

/// A weight bar under a pair's text.
fn bar<'a>(weight: f64) -> Element<'a, Message> {
    let filled = (weight.clamp(0., 1.) * 100.).round() as u16;
    let fill = |theme: &Theme| container::Style {
        background: Some(theme.palette().primary.into()),
        border: iced::Border::default().rounded(1.5),
        ..container::Style::default()
    };
    row![
        container(Space::new())
            .width(Length::FillPortion(filled.max(1)))
            .height(3)
            .style(fill),
        Space::new()
            .width(Length::FillPortion(100_u16.saturating_sub(filled).max(1)))
            .height(3),
    ]
    .into()
}

/// How the panel can show an orbital: pictures (desktop, with shapes),
/// name buttons for the Orbitals tab (browser, with shapes), or text only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pictures {
    Drawn,
    Names,
    None,
}

pub(super) fn pictures(result: &CalcResult) -> Pictures {
    let shapes = result.orbitals.as_ref().is_some_and(|o| o.basis.is_some());
    match (shapes, cfg!(target_arch = "wasm32")) {
        (false, _) => Pictures::None,
        (true, true) => Pictures::Names,
        (true, false) => Pictures::Drawn,
    }
}

const NO_TRANSITION_ORBITALS: &str = "Transition orbitals not in this file";
const NTO_EXPORT_HINT: &str = "In ORCA Export input, turn on NTOs or add DoNTO true to %tddft.";

fn missing_transition_orbitals(result: &CalcResult, state: &ExcitedState) -> bool {
    !state.has_nto
        && state.ntos.is_empty()
        && result
            .provenance
            .program
            .to_ascii_lowercase()
            .contains("orca")
}

impl App {
    /// The chosen state's pairs, NTOs and hints; and the list of states.
    pub(super) fn xtb_uv_panel<'a>(
        &'a self,
        result: &'a Arc<CalcResult>,
        chart: &Chart,
        selected: Option<usize>,
        hint: String,
        width: f32,
    ) -> (Element<'a, Message>, Element<'a, Message>) {
        let chosen = match selected.and_then(|i| Some((i, result.excited_states.get(i)?))) {
            Some((index, state)) => {
                self.xtb_uv_state(result, index, state, &chart.columns, hint, width)
            }
            None => line("Click a stick or a state to see its orbitals.", Tone::Muted),
        };
        let detail = selected.and_then(|index| {
            missing_transition_orbitals(result, result.excited_states.get(index)?)
                .then_some(NTO_EXPORT_HINT)
        });
        (chosen, list(&chart.rows, chart.widths, selected, detail))
    }

    fn xtb_uv_state<'a>(
        &'a self,
        result: &'a Arc<CalcResult>,
        index: usize,
        state: &'a ExcitedState,
        columns: &[orbital_levels::Column],
        hint: String,
        width: f32,
    ) -> Element<'a, Message> {
        let states = &result.excited_states;
        let mut heading = format!(
            "{} · {:.2} eV · {:.0} nm",
            state_name(states, index),
            state.energy_ev,
            HC_EV_NM / state.energy_ev
        );
        if let Some(f) = state.oscillator_strength {
            heading.push_str(&format!(" · f {}", strength(f)));
        }
        let mode = pictures(result);
        let picture = |end: End, name: String| -> Element<'a, Message> {
            self.xtb_uv_picture(result, index, end, name, mode)
        };
        let pairs = pairs(state);
        let mut orbitals = Column::new().spacing(5);
        for (config, weight) in &pairs {
            let (from, to) = (
                orbital_name(columns, config.from),
                orbital_name(columns, config.to),
            );
            let end = |o: reshiki::qcdata::OrbitalRef| {
                End::Mo(o.spin.unwrap_or(Spin::Alpha), o.row_index())
            };
            orbitals = orbitals.push(pair_row(
                picture(end(config.from), from.clone()),
                picture(end(config.to), to.clone()),
                format!("{from} → {to} · {:.0}%", weight * 100.),
                *weight,
                mode,
            ));
        }
        if pairs.is_empty() {
            orbitals = orbitals.push(line(
                "No orbital pairs printed for this state.",
                Tone::Muted,
            ));
        }
        let ladders = ladders(state, columns);
        let orbitals: Element<'a, Message> = if ladders.is_empty() {
            orbitals.into()
        } else {
            // α and β side by side, each a little narrower.
            let count = ladders.len() as f32;
            let ladder_width = if ladders.len() == 1 {
                LADDER.width
            } else {
                SPIN_LADDER_WIDTH
            };
            let mut diagrams = row![].spacing(4).align_y(Alignment::Start);
            for ladder in ladders {
                // Room for each level, up to the full height.
                let extra = if ladder.label.is_empty() { 0. } else { 10. };
                let height =
                    (16. * ladder.levels.len() as f32 + 12. + extra).clamp(48., LADDER.height);
                diagrams = diagrams.push(canvas(ladder).width(ladder_width).height(height));
            }
            let beside = ladder_width * count + 10.;
            // The pictures and weights come first: a narrow panel puts the
            // level diagram below the pairs rather than squeezing them.
            if width >= PAIR_MIN_WIDTH + beside {
                row![diagrams, orbitals.width(Length::Fill)]
                    .spacing(6)
                    .into()
            } else {
                column![orbitals, diagrams].spacing(6).into()
            }
        };
        let ntos = ntos(state);
        let mut nto_rows = Column::new().spacing(5);
        for (k, (pair, nto, share)) in ntos.iter().enumerate() {
            let label = if ntos.len() == 1 {
                "Hole → electron".to_owned()
            } else {
                format!("Pair {}", k + 1)
            };
            nto_rows = nto_rows.push(pair_row(
                picture(End::Nto(*pair, false), format!("{label} hole")),
                picture(End::Nto(*pair, true), format!("{label} electron")),
                format!("{label} · {:.0}%", share * 100.),
                *share,
                if nto.coefficients.is_empty() {
                    Pictures::None
                } else {
                    mode
                },
            ));
        }
        let mut body = column![text(heading).size(12)].spacing(6);
        let nto_section = (!ntos.is_empty()).then(|| {
            let mut section = column![
                text("NTOs · hole → electron").size(10).style(muted_text),
                nto_rows
            ]
            .spacing(3);
            if let Some(note) = nto_twin_note(states, index) {
                section = section.push(line(note, Tone::Warning));
            }
            section
        });
        let titled =
            |content| column![text("Orbital pairs").size(10).style(muted_text), content].spacing(3);
        match nto_section {
            Some(ntos) if nto_first(state) => {
                body = body.push(ntos).push(titled(orbitals));
            }
            Some(ntos) => body = body.push(titled(orbitals)).push(ntos),
            None => body = body.push(orbitals),
        }
        for note in self.xtb_uv_notes(result, index, state, mode, hint) {
            let detail = (note == NO_TRANSITION_ORBITALS).then_some(NTO_EXPORT_HINT);
            let line = line(note, Tone::Muted);
            let note: Element<'_, Message> = match detail {
                Some(detail) => crate::app::workspace::hover_hint(
                    line,
                    detail,
                    iced::widget::tooltip::Position::Top,
                )
                .into(),
                None => line,
            };
            body = body.push(note);
        }
        body.into()
    }

    /// The short lines under the pairs: how pictures work, how to get NTOs
    /// or their pictures, and what adds orbital pictures.
    pub(super) fn xtb_uv_notes(
        &self,
        result: &Arc<CalcResult>,
        index: usize,
        state: &ExcitedState,
        mode: Pictures,
        hint: String,
    ) -> Vec<String> {
        let mut notes = Vec::new();
        if mode == Pictures::Drawn {
            let shown = &self.tab.xtb.uv_vis.pictures;
            let on_model = super::pictures::ends(state)
                .into_iter()
                .any(|end| shown.is_shown(result, index, end));
            notes.push(if on_model {
                "On the model · click the picture again to hide it.".into()
            } else {
                "Click a picture to see it large on the model.".into()
            });
        }
        let orca = result
            .provenance
            .program
            .to_ascii_lowercase()
            .contains("orca");
        if orca && state.has_nto && state.ntos.is_empty() {
            notes.push("No NTO pair above the print threshold.".into());
        } else if missing_transition_orbitals(result, state) {
            notes.push(NO_TRANSITION_ORBITALS.into());
        } else if orca
            && mode != Pictures::None
            && super::ntos(state)
                .iter()
                .any(|(_, n, _)| n.coefficients.is_empty())
        {
            notes.push(format!(
                "For NTO pictures, convert .s{0}.nto to .s{0}.molden with orca_2mkl and open again.",
                state.index
            ));
        }
        if !hint.is_empty() {
            notes.push(hint);
        }
        notes
    }

    fn xtb_uv_picture<'a>(
        &'a self,
        result: &'a Arc<CalcResult>,
        state: usize,
        end: End,
        name: String,
        mode: Pictures,
    ) -> Element<'a, Message> {
        let pictures = &self.tab.xtb.uv_vis.pictures;
        let id = match end {
            End::Mo(spin, row) => format!("xtb-uv-picture-{spin:?}-{row}"),
            End::Nto(pair, electron) => format!("xtb-uv-picture-nto-{pair}-{electron}"),
        };
        // A light save can keep a basis but not this orbital's row: its name
        // stands in, with nothing to load or click.
        let missing = result
            .excited_states
            .get(state)
            .is_none_or(|s| super::pictures::row(result, s, end).is_none());
        match mode {
            Pictures::Drawn if missing => container(text(name).size(10).style(muted_text))
                .width(PICTURE)
                .center_x(PICTURE)
                .into(),
            Pictures::Drawn => reshiki::accessibility::button(
                id,
                format!("Show {name} on the model"),
                canvas(Picture {
                    thumbnail: pictures.thumbnail(result, state, end),
                    shown: pictures.is_shown(result, state, end),
                    failed: pictures.failed(result, state, end),
                })
                .width(PICTURE)
                .height(PICTURE),
            )
            .padding(0)
            .style(control(false))
            .on_press(Action::Show(end).into())
            .into(),
            Pictures::Names => match end {
                End::Mo(spin, row) => {
                    crate::app::workspace::accessible_command(id, format!("Show {name}"), name)
                        .padding([2, 6])
                        .on_press(
                            Action::ShowOrbital(reshiki::qcdata::OrbitalRef {
                                index: row,
                                spin: Some(spin),
                                row: None,
                            })
                            .into(),
                        )
                        .into()
                }
                End::Nto(..) => Space::new().into(),
            },
            Pictures::None => Space::new().into(),
        }
    }
}

/// "from → to · 92%" with pictures, and the weight bar.
fn pair_row<'a>(
    from: Element<'a, Message>,
    to: Element<'a, Message>,
    label: String,
    weight: f64,
    mode: Pictures,
) -> Element<'a, Message> {
    let words = column![text(label).size(11), bar(weight)].spacing(2);
    match mode {
        Pictures::Drawn => row![
            from,
            text("→").size(11).style(muted_text),
            to,
            words.width(Length::Fill)
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into(),
        Pictures::Names => column![words, row![from, to].spacing(4)].spacing(3).into(),
        Pictures::None => words.into(),
    }
}

/// Every state, the chosen one highlighted; weak ones muted. A click
/// chooses the state, as a click on its stick does.
fn list<'a>(
    rows: &[Row],
    widths: [f32; 4],
    selected: Option<usize>,
    selected_detail: Option<&str>,
) -> Element<'a, Message> {
    let cells = |values: [&str; 5], muted: bool, size: f32, one_line: bool| {
        let mut cells = row![].spacing(LIST_SPACING).align_y(Alignment::Center);
        for (k, value) in values.into_iter().enumerate() {
            let width = widths.get(k).map_or(Length::Fill, |&w| Length::Fixed(w));
            let cell = text(value.to_owned())
                .size(size)
                .width(width)
                .wrapping(if one_line {
                    iced::widget::text::Wrapping::None
                } else {
                    iced::widget::text::Wrapping::Word
                });
            cells = cells.push(if muted { cell.style(muted_text) } else { cell });
        }
        cells
    };
    let mut list = Column::new().spacing(0);
    for row in rows {
        let chosen = selected == Some(row.state);
        let mut name = format!("{}, {} nm, {} eV", row.name, row.nm, row.ev);
        if row.f != "–" {
            name.push_str(&format!(", f {}", row.f));
        }
        let control = reshiki::accessibility::button(
            row_id(row.state),
            name,
            cells(
                [&row.name, &row.nm, &row.ev, &row.f, &row.pair],
                row.weak && !chosen,
                LIST_SIZE,
                false,
            ),
        )
        .padding([2, 4])
        .width(Length::Fill)
        .checked(chosen)
        .style(control(chosen))
        .on_press(Action::Select(row.state).into());
        list = list.push(if let Some(detail) = selected_detail.filter(|_| chosen) {
            control.value(detail)
        } else {
            control
        });
    }
    // As tall as its rows, which may wrap, up to the scrolling height.
    column![
        // The header stays on one line, clipped if the panel is very narrow.
        container(cells(HEADER, true, HEADER_SIZE, true))
            .padding([0, 4])
            .clip(true),
        container(scrollable(list)).max_height(LIST_HEIGHT),
    ]
    .spacing(2)
    .into()
}

/// The list row's accessible ID, which a stick click scrolls into view.
pub(super) fn row_id(state: usize) -> String {
    format!("xtb-uv-state-{state}")
}
