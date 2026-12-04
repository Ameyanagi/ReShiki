//! Mirror labels, line colors, occupations and the verdict of a forming-bond scan diagram.
use super::{Axes, Chart, Plot};
use crate::app::Message;
use crate::app::workspace::accessible_command;
use iced::widget::canvas::{self, Frame, Path, Stroke, Text};
use iced::widget::{column, row, text};
use iced::{Color, Element, Point};
use reshiki::palette::Hue;
use reshiki::qcdata::CalcResult;
use reshiki::qcdata::walsh::symmetry::{Configuration, Parity, ScanSymmetry, Verdict};

pub(crate) const BETWEEN_BONDS: &str = "mirror between the forming bonds";
pub(crate) const BETWEEN_REACTANTS: &str = "mirror between the reactants";

/// The planes a Woodward–Hoffmann diagram names, in label order: the one exchanging the
/// two forming bonds, then the one exchanging the ends of every forming bond. A plane
/// that leaves the forming atoms in place cannot tell their orbitals apart and is not
/// named. Without either plane, the first two mirrors keep their own order.
pub(super) fn named_mirrors(
    symmetry: &ScanSymmetry,
    forming: &[[usize; 2]],
) -> Vec<(usize, &'static str)> {
    let mut named: Vec<_> = symmetry
        .mirrors
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let p = |a: usize| m.permutation.get(a).copied();
            let swaps_bonds = forming.len() == 2
                && forming
                    .iter()
                    .zip(forming.iter().rev())
                    .all(|(&[a, b], &[c, d])| {
                        (p(a), p(b)) == (Some(c), Some(d)) || (p(a), p(b)) == (Some(d), Some(c))
                    });
            let swaps_ends = !forming.is_empty() && forming.iter().all(|&[a, b]| p(a) == Some(b));
            if swaps_bonds {
                Some((0, i, BETWEEN_BONDS))
            } else if swaps_ends {
                Some((1, i, BETWEEN_REACTANTS))
            } else {
                None
            }
        })
        .collect();
    if named.is_empty() {
        return (0..symmetry.mirrors.len())
            .zip(["first mirror", "second mirror"])
            .collect();
    }
    named.sort_unstable();
    named.dedup_by_key(|(rank, ..)| *rank);
    named.into_iter().map(|(_, i, name)| (i, name)).collect()
}

/// Blue S and red A for one mirror; four hues for two. Mixed labels stay grey.
pub(crate) fn hue(label: &str) -> Option<Hue> {
    Some(match label {
        "S" | "SS" => Hue::Blue,
        "A" | "AA" => Hue::Red,
        "SA" => Hue::Green,
        "AS" => Hue::Orange,
        _ => return None,
    })
}

/// Line and legend color of a hue on the panel, readable on its background.
pub(crate) fn color(hue: Option<Hue>, theme: &iced::Theme) -> Color {
    let seed = match hue {
        Some(Hue::Blue) => Color::from_rgb8(47, 111, 219),
        Some(Hue::Red) => Color::from_rgb8(210, 59, 46),
        Some(Hue::Green) => Color::from_rgb8(46, 139, 62),
        Some(_) => Color::from_rgb8(217, 119, 6),
        None => return crate::appearance::muted(theme),
    };
    crate::appearance::readable(
        seed,
        &[theme.palette().background],
        reshiki::color_contrast::OUTLINE_TARGET,
    )
}

/// What marks the verdict on the diagram.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mark {
    /// The forbidden exchange, circled at its interpolated distance and energy.
    Crossing { distance: f64, energy: f64 },
    /// The smallest HOMO–LUMO gap of an allowed thermal path.
    Gap { sample: usize, ev: f64 },
}

impl Plot {
    pub(crate) fn is_scan(&self) -> bool {
        self.diagram.symmetry.is_some()
    }

    fn configuration(light: bool) -> Configuration {
        if light {
            Configuration::Photoexcited
        } else {
            Configuration::Thermal
        }
    }

    /// A track's label over the named mirrors, with '?' for a mixed parity.
    pub(crate) fn label(&self, track: usize, sample: usize) -> Option<String> {
        if self.mirrors.is_empty() {
            return None;
        }
        let parities: Vec<Parity> = self
            .diagram
            .symmetry
            .as_ref()?
            .parities(track, sample)?
            .collect();
        Some(
            self.mirrors
                .iter()
                .map(|&(m, _)| parities.get(m).map_or('?', |p| p.symbol()))
                .collect(),
        )
    }

    /// The label a segment is drawn with: its start, unless mixed there.
    pub(crate) fn segment_label(&self, track: usize, k: usize) -> Option<String> {
        let start = self.label(track, k - 1)?;
        if !start.contains('?') {
            return Some(start);
        }
        self.label(track, k)
            .filter(|end| !end.contains('?'))
            .or(Some(start))
    }

    /// Electrons on a track at a sample: the SCF occupation of that frame in the
    /// ground state, the engine's promoted occupation with light.
    pub(crate) fn electrons(&self, light: bool, track: usize, sample: usize) -> f64 {
        let config = if light {
            Configuration::Photoexcited
        } else {
            Configuration::Thermal
        };
        self.diagram
            .scan_occupation(config, track, sample)
            .unwrap_or(0.)
    }

    /// The engine's verdict with its labels read over the named mirrors, as the legend
    /// shows them.
    pub(crate) fn verdict(&self, light: bool) -> Verdict {
        let mut verdict = self.diagram.scan_verdict(Self::configuration(light));
        if let Verdict::Forbidden {
            occupied_track,
            virtual_track,
            distance_angstrom,
            occupied_label,
            virtual_label,
            ..
        } = &mut verdict
        {
            // The sample just before the exchange, where the engine read the labels.
            let k = (0..self.samples())
                .rev()
                .find(|&k| self.coordinate(k) >= *distance_angstrom)
                .unwrap_or(0);
            if let (Some(a), Some(b)) = (
                self.label(*occupied_track, k),
                self.label(*virtual_track, k),
            ) {
                *occupied_label = a;
                *virtual_label = b;
            }
        }
        verdict
    }

    /// The verdict line. Numbers keep their units on the same line; a forbidden pair
    /// the named mirrors cannot tell apart says so.
    pub(crate) fn verdict_text(&self, light: bool) -> String {
        let verdict = self.verdict(light);
        let mut text = verdict.text(Self::configuration(light));
        if let Verdict::Forbidden {
            occupied_label,
            virtual_label,
            ..
        } = &verdict
            && (occupied_label == virtual_label
                || occupied_label.contains('?')
                || virtual_label.contains('?'))
        {
            text.push_str(" · the shown mirrors do not tell this pair apart");
        }
        with_units(&text)
    }

    /// Where the verdict shows on the diagram. The gap is marked for the ground state only.
    pub(crate) fn mark(&self, verdict: &Verdict, light: bool) -> Option<Mark> {
        match *verdict {
            Verdict::Forbidden {
                occupied_track,
                virtual_track,
                distance_angstrom,
                ..
            } => {
                let k = (1..self.samples()).find(|&k| {
                    let (a, b) = (self.coordinate(k - 1), self.coordinate(k));
                    (a.min(b)..=a.max(b)).contains(&distance_angstrom)
                })?;
                let (a, b) = (self.coordinate(k - 1), self.coordinate(k));
                let t = if a == b {
                    0.
                } else {
                    (distance_angstrom - a) / (b - a)
                };
                let at = |track: usize| {
                    let track = self.track(track);
                    let (e0, e1) = (self.track_energy(track, k - 1), self.track_energy(track, k));
                    e0 + (e1 - e0) * t
                };
                Some(Mark::Crossing {
                    distance: distance_angstrom,
                    energy: (at(occupied_track) + at(virtual_track)) / 2.,
                })
            }
            Verdict::Allowed {
                smallest_gap_ev,
                distance_angstrom,
                ..
            } if !light => {
                let sample = (0..self.samples()).min_by(|&a, &b| {
                    (self.coordinate(a) - distance_angstrom)
                        .abs()
                        .total_cmp(&(self.coordinate(b) - distance_angstrom).abs())
                })?;
                let homo = self.diagram.scan_homo()?;
                (homo + 1 < self.levels()).then_some(Mark::Gap {
                    sample,
                    ev: smallest_gap_ev,
                })
            }
            _ => None,
        }
    }

    /// Label hues in legend order, and what the letters mean.
    pub(crate) fn legend(&self) -> Option<(Vec<&'static str>, String)> {
        let labels: &[&str] = match self.mirrors.len() {
            1 => &["S", "A"],
            2 => &["SS", "SA", "AS", "AA"],
            _ => return None,
        };
        let meaning = match self.mirrors.as_slice() {
            [(_, name)] => format!("S · symmetric, A · antisymmetric — {name}"),
            [(_, first), (_, second)] => format!(
                "S · symmetric, A · antisymmetric — 1st letter: {first}, 2nd: {}",
                second.trim_start_matches("mirror ")
            ),
            _ => return None,
        };
        Some((labels.to_vec(), meaning))
    }
}

impl Chart {
    /// Every track along its character: colored by label, solid while it holds two
    /// electrons, thin with one and dashed when empty. One stroke per run of a track
    /// in one style: a dashed stroke over several subpaths bridges them with lines.
    pub(super) fn draw_scan(
        &self,
        frame: &mut Frame,
        theme: &iced::Theme,
        axes: &Axes,
        ink: Color,
        muted: Color,
    ) {
        let plot = &self.plot;
        let point = |k: usize, e: f64| Point::new(axes.x(plot.coordinate(k)), axes.y(e));
        for (id, track) in plot.tracks() {
            let mut run: Option<(LineStyle, Vec<Point>)> = None;
            for k in 1..=plot.samples() {
                let style = (k < plot.samples()).then(|| {
                    (
                        plot.segment_label(id, k),
                        electrons_class(plot.electrons(self.light, id, k - 1)),
                    )
                });
                if let Some((current, points)) = &mut run
                    && style.as_ref() == Some(&*current)
                {
                    points.push(point(k, plot.track_energy(track, k)));
                    continue;
                }
                if let Some(((label, class), points)) = run.take() {
                    let color = match (&label, self.stale) {
                        (_, true) => muted,
                        (Some(label), _) => color(hue(label), theme),
                        (None, _) if class > 0 => ink,
                        (None, _) => muted,
                    };
                    let path = Path::new(|p| {
                        if let Some((&first, rest)) = points.split_first() {
                            p.move_to(first);
                            for &at in rest {
                                p.line_to(at);
                            }
                        }
                    });
                    let stroke = Stroke::default()
                        .with_color(color)
                        .with_width(if class == 2 { 1.6 } else { 1. })
                        .with_line_join(canvas::LineJoin::Round);
                    frame.stroke(
                        &path,
                        if class == 0 {
                            Stroke {
                                line_dash: canvas::LineDash {
                                    segments: &[3., 2.],
                                    offset: 0,
                                },
                                ..stroke
                            }
                        } else {
                            stroke
                        },
                    );
                }
                run = style.map(|style| {
                    (
                        style,
                        vec![
                            point(k - 1, plot.track_energy(track, k - 1)),
                            point(k, plot.track_energy(track, k)),
                        ],
                    )
                });
            }
        }
    }

    /// A selected or pinned scan track over its lines, in its occupation style.
    pub(super) fn draw_scan_track(
        &self,
        frame: &mut Frame,
        axes: &Axes,
        id: usize,
        color: Color,
        width: f32,
    ) {
        let plot = &self.plot;
        let track = plot.track(id);
        let point = |k: usize| {
            Point::new(
                axes.x(plot.coordinate(k)),
                axes.y(plot.track_energy(track, k)),
            )
        };
        let mut k = 1;
        while k < plot.samples() {
            let class = electrons_class(plot.electrons(self.light, id, k - 1));
            let start = k - 1;
            while k < plot.samples()
                && electrons_class(plot.electrons(self.light, id, k - 1)) == class
            {
                k += 1;
            }
            let path = Path::new(|p| {
                p.move_to(point(start));
                for j in start + 1..k {
                    p.line_to(point(j));
                }
            });
            let stroke = Stroke::default()
                .with_color(color)
                .with_width(if class == 2 { width } else { width * 0.6 })
                .with_line_join(canvas::LineJoin::Round);
            frame.stroke(
                &path,
                if class == 0 {
                    Stroke {
                        line_dash: canvas::LineDash {
                            segments: &[4., 3.],
                            offset: 0,
                        },
                        ..stroke
                    }
                } else {
                    stroke
                },
            );
        }
    }

    /// The verdict's circled crossing, or the smallest gap as a bracket with its value.
    pub(super) fn draw_mark(&self, frame: &mut Frame, axes: &Axes, amber: Color) {
        let plot = &self.plot;
        let stroke = Stroke::default().with_color(amber).with_width(1.8);
        match plot.mark(&plot.verdict(self.light), self.light) {
            Some(Mark::Crossing { distance, energy }) => {
                let circle = Path::circle(Point::new(axes.x(distance), axes.y(energy)), 7.);
                frame.stroke(&circle, stroke);
            }
            Some(Mark::Gap { sample, ev }) => {
                let Some(homo) = plot.diagram.scan_homo() else {
                    return;
                };
                let x = axes.x(plot.coordinate(sample));
                let (y0, y1) = (
                    axes.y(plot.energy(sample, homo)),
                    axes.y(plot.energy(sample, homo + 1)),
                );
                let bracket = Path::new(|p| {
                    for y in [y0, y1] {
                        p.move_to(Point::new(x - 4., y));
                        p.line_to(Point::new(x + 4., y));
                    }
                    p.move_to(Point::new(x, y0));
                    p.line_to(Point::new(x, y1));
                });
                frame.stroke(&bracket, stroke);
                let left = x > axes.plot.center_x();
                frame.fill_text(Text {
                    content: format!("{ev:.2}\u{a0}eV"),
                    position: Point::new(if left { x - 6. } else { x + 6. }, (y0 + y1) / 2.),
                    color: amber,
                    size: super::FONT.into(),
                    align_x: if left {
                        iced::alignment::Horizontal::Right.into()
                    } else {
                        iced::alignment::Horizontal::Left.into()
                    },
                    align_y: iced::alignment::Vertical::Center,
                    ..Text::default()
                });
            }
            None => {}
        }
    }
}

/// Shown with the light configuration: the promotion is not an excited-state calculation.
pub(crate) const LIGHT_NOTE: &str = "Qualitative: one electron moved from HOMO to LUMO on the same orbitals, no excited-state calculation.";

/// "Ground state | Light (HOMO→LUMO)": redraws the occupations and the verdict.
pub(super) fn light_switch(light: bool) -> Element<'static, Message> {
    let mode = |id: &'static str, name: &'static str, label: &'static str, on: bool| {
        let active = light == on;
        accessible_command(id, name, label)
            .padding([2, 6])
            .checked(active)
            .style(crate::app::workspace::control(active))
            .on_press(super::send(super::Action::Light(on)))
    };
    row![
        mode(
            "xtb-scan-ground",
            "Show the ground state",
            "Ground state",
            false
        ),
        mode(
            "xtb-scan-light",
            "Show one electron promoted from HOMO to LUMO by light",
            "Light (HOMO→LUMO)",
            true
        ),
    ]
    .spacing(4)
    .into()
}

/// Under a scan diagram: the verdict, what the colors and lines mean, the light
/// caveat and any note the scan saved.
pub(super) fn below(plot: &Plot, light: bool, result: &CalcResult) -> Element<'static, Message> {
    let muted = crate::app::workspace::muted_text;
    let mut rows = column![text(plot.verdict_text(light)).size(12)].spacing(3);
    let lines = if light {
        "Solid: filled · thin: one electron · dashed: empty"
    } else {
        "Solid: filled · dashed: empty"
    };
    if let Some((labels, meaning)) = plot.legend() {
        let mut legend = row![].spacing(6).align_y(iced::Alignment::Center);
        for label in labels {
            let h = hue(label);
            legend = legend.push(text(format!("■ {label}")).size(11).style(
                move |theme: &iced::Theme| text::Style {
                    color: Some(color(h, theme)),
                },
            ));
        }
        rows = rows
            .push(legend.wrap())
            .push(text(meaning).size(11).style(muted));
    }
    rows = rows.push(text(lines).size(11).style(muted));
    if light {
        rows = rows.push(text(LIGHT_NOTE).size(11).style(muted));
    }
    for (label, note) in super::super::saved_search(result).map_or(&[][..], |s| &s.diagnostics) {
        rows = rows.push(
            text(with_units(&format!("{label}: {note}")))
                .size(11)
                .style(muted),
        );
    }
    rows.into()
}

/// Keep a number and its unit together: "2.27 Å" never wraps before the unit.
pub(crate) fn with_units(text: &str) -> String {
    text.replace(" Å", "\u{a0}Å").replace(" eV", "\u{a0}eV")
}

/// How a track segment is drawn: its label, then its electrons class.
pub(super) type LineStyle = (Option<String>, u8);

/// 2 for a filled track, 1 for one electron, 0 when empty.
pub(crate) fn electrons_class(electrons: f64) -> u8 {
    if electrons >= 1.5 {
        2
    } else if electrons >= 0.5 {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hues_follow_the_labels_and_mixed_stays_grey() {
        assert_eq!(hue("S"), Some(Hue::Blue));
        assert_eq!(hue("A"), Some(Hue::Red));
        assert_eq!(hue("SA"), Some(Hue::Green));
        assert_eq!(hue("AS"), Some(Hue::Orange));
        assert_eq!(hue("AA"), Some(Hue::Red));
        assert_eq!(hue("S?"), None);
        assert_eq!(hue("?"), None);
    }
}
