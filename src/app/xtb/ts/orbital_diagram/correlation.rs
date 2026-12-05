//! The Woodward–Hoffmann correlation diagram of a transition-state path: reactant
//! frontier levels on the left, product levels on the right, each joined to the level
//! its orbital becomes along the path, colored by mirror symmetry, with the verdict.
use super::symmetry::{color, hue};
use super::{Axes, Chart, Plot};
use crate::app::Message;
use iced::widget::canvas::{self, Frame, Path, Stroke, Text};
use iced::widget::{column, text};
use iced::{Color, Element, Point};
pub(crate) use reshiki::path_orbitals::correlation::*;
use reshiki::qcdata::walsh::symmetry::Verdict;

impl Chart {
    /// The correlation diagram on the canvas: bars at both ends, lines between them,
    /// and the forbidden crossing circled.
    pub(super) fn draw_correlation(
        &self,
        frame: &mut Frame,
        theme: &iced::Theme,
        axes: &Axes,
        (ink, muted, amber): (Color, Color, Color),
    ) {
        let Some(c) = self.plot.correlation(self.light) else {
            return;
        };
        let at = |fraction: f32| axes.plot.x + axes.plot.width * fraction;
        let tone_of = |label: &Option<String>, level: &Level| match (label, self.stale) {
            (_, true) => muted,
            (Some(label), _) if !label.contains('?') => color(hue(label), theme),
            _ if level.electrons > 0 => ink,
            _ => muted,
        };
        let tone = |level: &Level| tone_of(&level.label, level);
        let style = |level: &Level, width: f32| {
            let stroke =
                Stroke::default()
                    .with_color(tone(level))
                    .with_width(if level.electrons == 1 {
                        width * 0.6
                    } else {
                        width
                    });
            if level.electrons == 0 {
                Stroke {
                    line_dash: canvas::LineDash {
                        segments: &[3., 2.],
                        offset: 0,
                    },
                    ..stroke
                }
            } else {
                stroke
            }
        };
        for level in &c.levels {
            let (y0, y1) = (axes.y(level.reactant), axes.y(level.product));
            for ((from, to), y, label) in [
                (LEFT_BARS, y0, &level.label),
                (RIGHT_BARS, y1, &level.product_label),
            ] {
                frame.stroke(
                    &Path::line(Point::new(at(from), y), Point::new(at(to), y)),
                    Stroke::default()
                        .with_color(tone_of(label, level))
                        .with_width(2.4),
                );
            }
            frame.stroke(
                &Path::line(
                    Point::new(at(LEFT_BARS.1), y0),
                    Point::new(at(RIGHT_BARS.0), y1),
                ),
                style(level, 1.4),
            );
        }
        for (product, x, align) in [
            (false, at(LEFT_BARS.0), iced::alignment::Horizontal::Left),
            (true, at(RIGHT_BARS.1), iced::alignment::Horizontal::Right),
        ] {
            let column = axes.plot.width * 0.45;
            let fits = |text: &str| text.chars().count() as f32 * super::TIP_CHAR <= column;
            for (energy, content) in tags(&c.levels, product, |e| axes.y(e), 11., fits) {
                frame.fill_text(Text {
                    content,
                    position: Point::new(x, axes.y(energy) - 6.),
                    color: muted,
                    size: super::FONT.into(),
                    align_x: align.into(),
                    align_y: iced::alignment::Vertical::Center,
                    ..Text::default()
                });
            }
        }
        if let Some((t, energy)) = self.plot.correlation_ring(&c) {
            let x = at(LEFT_BARS.1) + (at(RIGHT_BARS.0) - at(LEFT_BARS.1)) * t as f32;
            frame.stroke(
                &Path::circle(Point::new(x, axes.y(energy)), 7.),
                Stroke::default().with_color(amber).with_width(1.8),
            );
        }
    }
}

/// Under the correlation diagram: the verdict, which stretch it reads, what the
/// colors and lines mean and the light caveat. Without a verdict, why not.
pub(super) fn below(plot: &Plot, c: &Correlation, light: bool) -> Element<'static, Message> {
    let muted = crate::app::workspace::muted_text;
    let mut rows = column![text(plot.correlation_text(c, light)).size(12)].spacing(3);
    if matches!(c.verdict, Verdict::Unknown { .. }) {
        if c.rigid {
            rows = rows.push(
                text("Follow the orbitals on a rigid path instead.")
                    .size(11)
                    .style(muted),
            );
        }
        return rows.into();
    }
    let (start, end) = (*c.range.start(), *c.range.end());
    rows = rows.push(
        text(format!(
            "Read from frame {} to {} of {}, where the reacting orbitals keep their symmetry",
            start + 1,
            end + 1,
            plot.samples()
        ))
        .size(11)
        .style(muted),
    );
    if let Some((_, meaning)) = plot.legend() {
        rows = rows.push(text(meaning).size(11).style(muted));
    }
    rows = rows.push(
        text(if light {
            "Solid: filled · thin: one electron · dashed: empty"
        } else {
            "Solid: filled · dashed: empty"
        })
        .size(11)
        .style(muted),
    );
    if light {
        rows = rows.push(text(super::symmetry::LIGHT_NOTE).size(11).style(muted));
    }
    rows.into()
}
