//! Mirror labels, line colors, occupations and the verdict of a scan diagram, and the
//! same labels measured along a transition-state path.
use super::{Axes, Chart, Plot};
use crate::app::Message;
use crate::app::workspace::accessible_command;
use iced::widget::canvas::{self, Frame, Path, Stroke, Text};
use iced::widget::{column, row, text};
use iced::{Color, Element, Point};
use reshiki::palette::Hue;
use reshiki::qcdata::walsh::WalshDiagram;
use reshiki::qcdata::walsh::symmetry::{Configuration, Mirror, Parity, PathSymmetry, Verdict};
use reshiki::qcdata::{CalcResult, IrcPath};
use std::cell::RefCell;
use std::sync::{Arc, Weak};

pub(crate) const BETWEEN_BONDS: &str = "mirror between the forming bonds";
pub(crate) const BETWEEN_REACTANTS: &str = "mirror between the reactants";

/// The planes a Woodward–Hoffmann diagram names, in label order: the one exchanging the
/// two forming bonds, then the one exchanging the ends of every forming bond. A plane
/// that leaves the forming atoms in place cannot tell their orbitals apart and is not
/// named. Without either plane, the first two mirrors keep their own order.
pub(super) fn named_mirrors(
    mirrors: &[Mirror],
    forming: &[[usize; 2]],
) -> Vec<(usize, &'static str)> {
    let mut named: Vec<_> = mirrors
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
        return (0..mirrors.len())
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

    /// Lines colored by mirror label: a scan, or a path shown in its Symmetry view.
    pub(crate) fn colored(&self) -> bool {
        self.is_scan() || self.path_labels.is_some()
    }

    /// Where an orbital filled at R and empty at P trades places with one empty at R
    /// and filled at P, the two of different kept symmetry: the crossings a
    /// Woodward–Hoffmann diagram circles, as interpolated (coordinate, energy). Read
    /// from the lines themselves, since the tracker does not record every exchange; a
    /// sample where the two are degenerate is stepped over.
    pub(crate) fn symmetry_crossings(&self) -> Vec<(f64, f64)> {
        let n = self.samples();
        if self.path_labels.is_none() || n < 2 {
            return vec![];
        }
        let class = |t: usize, k: usize| electrons_class(self.electrons(false, t, k));
        let swapping: Vec<_> = self
            .tracks()
            .filter(|&(id, _)| class(id, 0) != class(id, n - 1))
            .collect();
        // A label at one of two samples, wherever it is kept.
        let kept = |t: usize, samples: [usize; 2]| {
            samples
                .into_iter()
                .filter_map(|k| self.label(t, k))
                .find(|l| !l.contains('?'))
        };
        let mut found = vec![];
        for (i, &(a, ta)) in swapping.iter().enumerate() {
            for &(b, tb) in swapping.iter().skip(i + 1) {
                if class(a, 0) == class(b, 0) {
                    continue;
                }
                let gap = |k: usize| self.track_energy(ta, k) - self.track_energy(tb, k);
                let mut last: Option<(usize, f64)> = None;
                for k in 0..n {
                    let d = gap(k);
                    if d.abs() < DEGENERATE_EV {
                        continue;
                    }
                    if let Some((j, before)) = last
                        && before * d < 0.
                        && let (Some(la), Some(lb)) = (kept(a, [j, k]), kept(b, [j, k]))
                        && la != lb
                    {
                        let t = before / (before - d);
                        let (x0, x1) = (self.coordinate(j), self.coordinate(k));
                        let (e0, e1) = (self.track_energy(ta, j), self.track_energy(ta, k));
                        found.push((x0 + t * (x1 - x0), e0 + t * (e1 - e0)));
                    }
                    last = Some((k, d));
                }
            }
        }
        found
    }

    /// How much of a path keeps its mirror symmetry, read on HOMO−1 … LUMO+1 at the
    /// saddle: "Symmetry kept on all 30 sampled frames", or on how many, and whether
    /// the saddle itself lost it. Grey lines show where.
    pub(crate) fn symmetry_note(&self) -> Option<String> {
        self.path_labels.as_ref()?;
        let homo = self.homo(self.ts)?;
        let tracks: Vec<usize> = (homo.saturating_sub(1)..(homo + 3).min(self.levels()))
            .filter_map(|rank| self.track_at(self.ts, rank))
            .collect();
        let kept = |k: usize| {
            tracks
                .iter()
                .all(|&t| self.label(t, k).is_some_and(|l| !l.contains('?')))
        };
        let n = self.samples();
        let lost: Vec<usize> = (0..n).filter(|&k| !kept(k)).collect();
        if lost.is_empty() {
            return Some(format!("Symmetry kept on all {n} sampled frames"));
        }
        let mut note = format!("Symmetry kept on {} / {n} sampled frames", n - lost.len());
        if lost.contains(&self.ts) {
            note.push_str(" · lost at TS‡");
        }
        Some(note)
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
        if let Some(labels) = &self.path_labels {
            return self
                .mirrors
                .iter()
                .map(|&(m, _)| labels.symbol(track, sample, m))
                .collect();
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
                        // Where symmetry is lost the line fades: grey and thin.
                        .with_width(match (class, label.as_deref()) {
                            (_, Some(l)) if l.contains('?') => 0.8,
                            (2, _) => 1.6,
                            _ => 1.,
                        })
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

/// Planes are found within this many Å at the saddle of a relaxed path.
const PLANE_TOLERANCE: f64 = 0.25;
/// Two orbitals closer than this, in eV, are degenerate at a sample.
const DEGENERATE_EV: f64 = 1e-3;
pub(crate) const NO_FORMING: &str = "No bond forms on this path";
pub(crate) const NO_ORBITALS: &str = "This save has no orbital coefficients";
pub(crate) const NO_MIRROR: &str = "No mirror plane between the reacting atoms";

/// One diagram's reacting mirrors, or why it has none, and their labels along the
/// path once the Symmetry view first shows them.
#[derive(Clone, Debug)]
pub(crate) struct PathLabels {
    diagram: Weak<WalshDiagram>,
    mirrors: Result<Vec<Mirror>, &'static str>,
    labels: Option<Result<Arc<PathSymmetry>, String>>,
}

/// Kept on the stored view: switching views reads it and never recomputes.
pub(crate) type LabelCache = RefCell<Option<PathLabels>>;

/// A path's mirror labels: Err with why the Symmetry view is unavailable, None until
/// `compute` first asks for them.
pub(crate) fn path_labels(
    cache: &LabelCache,
    path: &IrcPath,
    diagram: &Arc<WalshDiagram>,
    forming: &[[usize; 2]],
    compute: bool,
) -> Result<Option<Arc<PathSymmetry>>, String> {
    let mut cache = cache.borrow_mut();
    if cache
        .as_ref()
        .is_some_and(|e| !std::ptr::eq(e.diagram.as_ptr(), Arc::as_ptr(diagram)))
    {
        *cache = None;
    }
    let entry = cache.get_or_insert_with(|| PathLabels {
        diagram: Arc::downgrade(diagram),
        mirrors: if forming.is_empty() {
            Err(NO_FORMING)
        } else if diagram.frames.iter().any(|f| f.basis.is_none()) {
            Err(NO_ORBITALS)
        } else {
            Some(diagram.path_mirrors(path, forming, PLANE_TOLERANCE))
                .filter(|m| !m.is_empty())
                .ok_or(NO_MIRROR)
        },
        labels: None,
    });
    let mirrors = entry.mirrors.as_ref().map_err(|r| (*r).to_owned())?;
    if compute && entry.labels.is_none() {
        entry.labels = Some(
            diagram
                .label_path(path, mirrors, || false)
                .map(Arc::new)
                .map_err(|e| e.to_string()),
        );
    }
    entry.labels.clone().transpose()
}

/// "Energy | Symmetry" over a path's canonical diagram. Symmetry stays off, with its
/// reason beside it, where the path has no labels.
pub(super) fn symmetry_switch(on: bool, reason: Option<String>) -> Element<'static, Message> {
    let available = reason.is_none();
    let mode = |id: &'static str, name: &'static str, label: &'static str, value: bool| {
        let active = on == value;
        accessible_command(id, name, label)
            .padding([2, 6])
            .checked(active)
            .style(crate::app::workspace::control(active))
            .on_press_maybe(
                (available || !value).then(|| super::send(super::Action::Symmetry(value))),
            )
    };
    let mut switch = row![
        mode(
            "xtb-orbitals-energy",
            "Draw the lines by energy and filling",
            "Energy",
            false
        ),
        mode(
            "xtb-orbitals-symmetry",
            "Color the lines by mirror symmetry",
            "Symmetry",
            true
        ),
    ]
    .spacing(4)
    .align_y(iced::Alignment::Center);
    if let Some(reason) = reason {
        switch = switch.push(
            text(reason)
                .size(11)
                .style(crate::app::workspace::muted_text),
        );
    }
    switch.wrap().into()
}

/// Under a colored diagram: a scan's verdict or a path's symmetry note, what the
/// colors and lines mean, the light caveat and any note the scan saved.
pub(super) fn below(plot: &Plot, light: bool, result: &CalcResult) -> Element<'static, Message> {
    let muted = crate::app::workspace::muted_text;
    let scan = plot.is_scan();
    let headline = if scan {
        plot.verdict_text(light)
    } else {
        plot.symmetry_note().unwrap_or_default()
    };
    let mut rows = column![text(headline).size(12)].spacing(3);
    let lines = match (light, scan) {
        (true, _) => "Solid: filled · thin: one electron · dashed: empty",
        (false, true) => "Solid: filled · dashed: empty",
        (false, false) => "Solid: filled · dashed: empty · grey: symmetry lost",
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
    let diagnostics = super::super::saved_search(result)
        .filter(|_| scan)
        .map_or(&[][..], |s| &s.diagnostics);
    for (label, note) in diagnostics {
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
