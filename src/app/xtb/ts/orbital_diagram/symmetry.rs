//! Mirror labels, line colors, occupations and the verdict of a scan diagram, and the
//! same labels measured along a transition-state path.
use super::{Axes, Chart, Plot};
use crate::app::Message;
use crate::app::workspace::accessible_command;
use iced::widget::canvas::{self, Frame, Path, Stroke, Text};
use iced::widget::{column, row, text};
use iced::{Color, Element, Point, Rectangle};
use reshiki::palette::Hue;
pub(crate) use reshiki::path_orbitals::symmetry::*;
use reshiki::qcdata::walsh::WalshDiagram;
use reshiki::qcdata::walsh::symmetry::{Mirror, PathSymmetry};
use reshiki::qcdata::{CalcResult, IrcPath};
use std::cell::RefCell;
use std::sync::{Arc, Weak};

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
        let n = plot.samples();
        let point = |k: usize, e: f64| Point::new(axes.x(plot.coordinate(k)), axes.y(e));
        let class = |id: usize, k: usize| electrons_class(plot.electrons(self.light, id, k));
        let paint = |frame: &mut Frame, points: &[Point], (label, class): &LineStyle| {
            let color = match (label, self.stale) {
                (_, true) => muted,
                (Some(label), _) => color(hue(label), theme),
                (None, _) if *class > 0 => ink,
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
                if *class == 0 {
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
        };
        for (id, track) in plot.tracks() {
            let mut run: Option<(LineStyle, Vec<Point>)> = None;
            for k in 1..=n {
                let joined = k < n && plot.joined(id, k);
                let style = joined.then(|| (plot.segment_label(id, k), class(id, k - 1)));
                if let Some((current, points)) = &mut run
                    && style.as_ref() == Some(&*current)
                {
                    points.push(point(k, plot.track_energy(track, k)));
                    continue;
                }
                if let Some((style, points)) = run.take() {
                    paint(frame, &points, &style);
                }
                // A line that does not carry over breaks with a short cap on each
                // side, rather than jumping.
                if k < n && !joined {
                    for (sample, dx) in [(k - 1, CAP), (k, -CAP)] {
                        let at = point(sample, plot.track_energy(track, sample));
                        let style = (plot.label(id, sample), class(id, sample));
                        paint(frame, &[at, Point::new(at.x + dx, at.y)], &style);
                    }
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
            if !plot.joined(id, k) {
                k += 1;
                continue;
            }
            let class = electrons_class(plot.electrons(self.light, id, k - 1));
            let start = k - 1;
            while k < plot.samples()
                && plot.joined(id, k)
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

    /// The smallest gap's bracket at `sample`: its x, HOMO and LUMO y,
    /// value and side.
    fn gap(&self, axes: &Axes, sample: usize, ev: f64) -> Option<(f32, [f32; 2], String, bool)> {
        let plot = &self.plot;
        let homo = plot.diagram.scan_homo()?;
        let x = axes.x(plot.coordinate(sample));
        let y = [
            axes.y(plot.energy(sample, homo)),
            axes.y(plot.energy(sample, homo + 1)),
        ];
        Some((x, y, format!("{ev:.2}\u{a0}eV"), x > axes.plot.center_x()))
    }

    /// The box the gap marker and its value cover, stroke and a label's
    /// border included, for labels to keep off. Only a scan's ground state
    /// marks it.
    pub(crate) fn gap_box(&self, axes: &Axes) -> Option<Rectangle> {
        if self.light || !self.plot.is_scan() {
            return None;
        }
        let Some(Mark::Gap { sample, ev }) = self.plot.mark(&self.plot.verdict(false), false)
        else {
            return None;
        };
        let (x, [y0, y1], label, left) = self.gap(axes, sample, ev)?;
        let width = label.chars().count() as f32 * super::TIP_CHAR;
        let (left, right) = if left {
            (x - 6. - width, x + 4.)
        } else {
            (x - 4., x + 6. + width)
        };
        let middle = (y0 + y1) / 2.;
        let top = y0.min(y1).min(middle - super::FONT / 2.);
        let bottom = y0.max(y1).max(middle + super::FONT / 2.);
        // Half the bracket's 1.8 px stroke and the label's 0.8 px border.
        let pad = 1.5;
        Some(Rectangle::new(
            Point::new(left - pad, top - pad),
            iced::Size::new(right - left + 2. * pad, bottom - top + 2. * pad),
        ))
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
                let Some((x, [y0, y1], label, left)) = self.gap(axes, sample, ev) else {
                    return;
                };
                let bracket = Path::new(|p| {
                    for y in [y0, y1] {
                        p.move_to(Point::new(x - 4., y));
                        p.line_to(Point::new(x + 4., y));
                    }
                    p.move_to(Point::new(x, y0));
                    p.line_to(Point::new(x, y1));
                });
                frame.stroke(&bracket, stroke);
                frame.fill_text(Text {
                    content: label,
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

/// Length of the cap that ends a broken line, in pixels.
const CAP: f32 = 5.;
/// Paths whose labels stay cached: returning to one never recomputes.
const CACHED: usize = 4;

#[derive(Clone, Debug)]
enum Work {
    Idle,
    Working,
    Done(Result<Arc<PathSymmetry>, String>),
}

/// One diagram's reacting mirrors, or why it has none, and the labels along its path.
#[derive(Clone, Debug)]
pub(crate) struct PathLabels {
    diagram: Weak<WalshDiagram>,
    mirrors: Result<Vec<Mirror>, &'static str>,
    work: Work,
}

/// The last few paths' labels, most recently shown last. Kept on the tab, so a new
/// view of the same path finds them.
pub(crate) type LabelCache = RefCell<Vec<PathLabels>>;

/// A diagram, compared by allocation: the key a finished label job reports back to.
#[derive(Clone, Debug)]
pub(crate) struct Diagram(pub Weak<WalshDiagram>);

impl PartialEq for Diagram {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

/// What the Symmetry view can show for a path now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Labels {
    /// Why Symmetry is off.
    Off(String),
    Idle,
    Working,
    Ready(Arc<PathSymmetry>),
}

/// The diagram's entry, found or made, as the most recently shown.
fn entry<'a>(
    cache: &'a mut Vec<PathLabels>,
    path: &IrcPath,
    diagram: &Arc<WalshDiagram>,
    forming: &[[usize; 2]],
) -> Option<&'a mut PathLabels> {
    let found = cache
        .iter()
        .position(|e| std::ptr::eq(e.diagram.as_ptr(), Arc::as_ptr(diagram)));
    let entry = match found {
        Some(i) => cache.remove(i),
        None => PathLabels {
            diagram: Arc::downgrade(diagram),
            mirrors: reacting_mirrors(path, diagram, forming),
            work: Work::Idle,
        },
    };
    cache.push(entry);
    if cache.len() > CACHED {
        cache.remove(0);
    }
    cache.last_mut()
}

pub(crate) fn labels(
    cache: &LabelCache,
    path: &IrcPath,
    diagram: &Arc<WalshDiagram>,
    forming: &[[usize; 2]],
) -> Labels {
    let mut cache = cache.borrow_mut();
    let Some(entry) = entry(&mut cache, path, diagram, forming) else {
        return Labels::Idle;
    };
    match (&entry.mirrors, &entry.work) {
        (Err(reason), _) => Labels::Off((*reason).to_owned()),
        (_, Work::Done(Err(error))) => Labels::Off(error.clone()),
        (_, Work::Done(Ok(labels))) => Labels::Ready(labels.clone()),
        (_, Work::Working) => Labels::Working,
        (_, Work::Idle) => Labels::Idle,
    }
}

/// Mark the diagram's labels as being worked out, once, and hand back its mirrors.
pub(crate) fn begin(
    cache: &LabelCache,
    path: &IrcPath,
    diagram: &Arc<WalshDiagram>,
    forming: &[[usize; 2]],
) -> Option<Vec<Mirror>> {
    let mut cache = cache.borrow_mut();
    let entry = entry(&mut cache, path, diagram, forming)?;
    match (&entry.mirrors, &entry.work) {
        (Ok(mirrors), Work::Idle) => {
            let mirrors = mirrors.clone();
            entry.work = Work::Working;
            Some(mirrors)
        }
        _ => None,
    }
}

/// Store finished labels, if their diagram is still cached.
pub(crate) fn finish(
    cache: &LabelCache,
    diagram: &Weak<WalshDiagram>,
    labels: Result<Arc<PathSymmetry>, String>,
) {
    if let Some(entry) = cache
        .borrow_mut()
        .iter_mut()
        .find(|e| e.diagram.ptr_eq(diagram))
    {
        entry.work = Work::Done(labels);
    }
}

/// How a path's canonical diagram is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Coloring {
    Energy,
    Symmetry,
    /// The Woodward–Hoffmann correlation diagram.
    Correlation,
}

/// "Energy | Symmetry | WH" over a path's canonical diagram. Symmetry and WH wait
/// while the labels are worked out, and stay off with the reason where the path has
/// none.
pub(super) fn symmetry_switch(shown: Coloring, labels: &Labels) -> Element<'static, Message> {
    let (available, note) = match labels {
        Labels::Off(reason) => (false, Some(reason.clone())),
        Labels::Working => (false, Some(WORKING.to_owned())),
        Labels::Idle | Labels::Ready(_) => (true, None),
    };
    let mode = |id: &'static str, name: &'static str, label: &'static str, value: Coloring| {
        let active = shown == value;
        let action = match value {
            Coloring::Energy => super::Action::Symmetry(false),
            Coloring::Symmetry => super::Action::Symmetry(true),
            Coloring::Correlation => super::Action::Correlation(true),
        };
        accessible_command(id, name, label)
            .padding([2, 6])
            .checked(active)
            .style(crate::app::workspace::control(active))
            .on_press_maybe((available || value == Coloring::Energy).then(|| super::send(action)))
    };
    let mut switch = row![
        mode(
            "xtb-orbitals-energy",
            "Draw the lines by energy and filling",
            "Energy",
            Coloring::Energy
        ),
        mode(
            "xtb-orbitals-symmetry",
            "Color the lines by mirror symmetry",
            "Symmetry",
            Coloring::Symmetry
        ),
        mode(
            "xtb-orbitals-correlation",
            "Show the Woodward–Hoffmann correlation diagram",
            "WH",
            Coloring::Correlation
        ),
    ]
    .spacing(4)
    .align_y(iced::Alignment::Center);
    if let Some(note) = note {
        switch = switch.push(text(note).size(11).style(crate::app::workspace::muted_text));
    }
    switch.wrap().into()
}

/// Under a colored diagram: a scan's verdict or a path's symmetry note, what the
/// colors and lines mean, the light caveat and any note the scan saved.
pub(super) fn below(
    plot: &Plot,
    light: bool,
    range: (f64, f64),
    result: &CalcResult,
) -> Element<'static, Message> {
    let muted = crate::app::workspace::muted_text;
    let scan = plot.is_scan();
    let headline = if scan {
        plot.verdict_text(light)
    } else {
        plot.symmetry_note(range).unwrap_or_default()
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
