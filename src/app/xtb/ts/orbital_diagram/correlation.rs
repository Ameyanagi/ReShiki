//! The Woodward–Hoffmann correlation diagram of a transition-state path: reactant
//! frontier levels on the left, product levels on the right, each joined to the level
//! its orbital becomes along the path, colored by mirror symmetry, with the verdict.
use super::symmetry::{color, hue};
use super::{Axes, Chart, Plot};
use crate::app::Message;
use iced::widget::canvas::{self, Frame, Path, Stroke, Text};
use iced::widget::{column, text};
use iced::{Color, Element, Point};
use reshiki::qcdata::walsh::symmetry::{Configuration, PathVerdict, Verdict};
use std::ops::RangeInclusive;

/// Horizontal extent of the level bars, as fractions of the plot width.
pub(crate) const LEFT_BARS: (f32, f32) = (0.06, 0.28);
pub(crate) const RIGHT_BARS: (f32, f32) = (0.72, 0.94);

/// One correlated orbital: its energy in eV at the reactant and product ends of the
/// symmetric stretch, its label there and its electrons at the reactant end.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Level {
    pub track: usize,
    pub reactant: f64,
    pub product: f64,
    /// The labels measured at each end of the stretch.
    pub label: Option<String>,
    pub product_label: Option<String>,
    pub electrons: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Correlation {
    pub verdict: Verdict,
    /// The samples the diagram reads: the stretch around the saddle where every
    /// reacting orbital keeps its labels.
    pub range: RangeInclusive<usize>,
    pub levels: Vec<Level>,
    /// No verdict for a cause in the path's symmetry: the rigid path may give one.
    pub rigid: bool,
}

impl Correlation {
    /// The names of the two columns: the path's ends where the stretch reaches them,
    /// otherwise the frames it starts and ends on.
    pub(crate) fn columns(&self, plot: &Plot) -> [String; 2] {
        let last = plot.samples().saturating_sub(1);
        let name = |sample: usize, end: usize, at_end: &str| {
            if sample == end {
                at_end.to_owned()
            } else {
                format!("Frame {}", sample + 1)
            }
        };
        [
            name(*self.range.start(), 0, plot.ends[0]),
            name(*self.range.end(), last, plot.ends[1]),
        ]
    }
}

fn configuration(light: bool) -> Configuration {
    if light {
        Configuration::Photoexcited
    } else {
        Configuration::Thermal
    }
}

impl Plot {
    /// The correlation diagram of a path in its labelled view: the frontier levels
    /// HOMO−2 … LUMO+2 at the reactant end of the symmetric stretch, and the two the
    /// verdict names.
    pub(crate) fn correlation(&self, light: bool) -> Option<Correlation> {
        let labels = self.path_labels.as_ref()?;
        // Without the drawn reactants and product at its ends, or with open shells,
        // there is no correlation to draw.
        let refuse = |reason: &str| Correlation {
            verdict: Verdict::Unknown {
                reason: reason.into(),
            },
            range: self.ts..=self.ts,
            levels: vec![],
            rigid: false,
        };
        if self.ends[0] != "R" || matches!(self.ends[1], "R" | "End") {
            return Some(refuse(
                "The path does not join the drawn reactants and product",
            ));
        }
        if self.alpha_only() {
            return Some(refuse("The WH diagram needs a closed-shell path"));
        }
        let mirrors: Vec<usize> = self.mirrors.iter().map(|&(m, _)| m).collect();
        let PathVerdict {
            verdict,
            range,
            rigid,
        } = self
            .diagram
            .path_verdict(labels, &mirrors, self.ts, configuration(light));
        // Without a verdict there is no stretch to read: no bars.
        if matches!(verdict, Verdict::Unknown { .. }) {
            return Some(Correlation {
                verdict,
                range,
                levels: vec![],
                rigid,
            });
        }
        let (start, end) = (*range.start(), *range.end());
        let s = self.diagram.frames.get(start)?.channels.first()?;
        let filled = (s.occupations.iter().sum::<f64>() / 2.).round() as usize;
        let electrons = |rank: usize| -> u8 {
            if light && (rank + 1 == filled || rank == filled) {
                1
            } else if rank < filled {
                2
            } else {
                0
            }
        };
        let named = match &verdict {
            Verdict::Forbidden {
                occupied_track,
                virtual_track,
                ..
            } => vec![*occupied_track, *virtual_track],
            _ => vec![],
        };
        let levels = self
            .tracks()
            .filter(|&(id, track)| {
                let rank = self.level(track, start);
                named.contains(&id) || (filled.saturating_sub(3)..filled + 3).contains(&rank)
            })
            .map(|(id, track)| Level {
                track: id,
                reactant: self.track_energy(track, start),
                product: self.track_energy(track, end),
                label: self.label(id, start),
                product_label: self.label(id, end),
                electrons: electrons(self.level(track, start)),
            })
            .collect();
        Some(Correlation {
            verdict,
            range,
            levels,
            rigid,
        })
    }

    /// How much of an orbital sits on the forming bonds at the saddle, in percent: what
    /// decides whether it takes part in the verdict.
    pub(crate) fn forming_share(&self, track: usize) -> Option<f32> {
        Some(self.path_labels.as_ref()?.forming(track, self.ts)? * 100.)
    }

    /// The energy window of the correlation diagram: its levels at both ends, padded.
    pub(crate) fn correlation_range(&self, light: bool) -> Option<(f64, f64)> {
        let c = self.correlation(light)?;
        let energies = c.levels.iter().flat_map(|l| [l.reactant, l.product]);
        let (lo, hi) = energies.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), e| {
            (lo.min(e), hi.max(e))
        });
        let pad = ((hi - lo) * 0.08).max(0.3);
        (lo.is_finite() && hi.is_finite()).then_some((lo - pad, hi + pad))
    }

    /// Where the verdict's two lines cross, as (fraction from the reactant bars to the
    /// product bars, energy).
    pub(crate) fn correlation_ring(&self, c: &Correlation) -> Option<(f64, f64)> {
        let Verdict::Forbidden {
            occupied_track,
            virtual_track,
            ..
        } = c.verdict
        else {
            return None;
        };
        let line = |id: usize| c.levels.iter().find(|l| l.track == id);
        let (a, b) = (line(occupied_track)?, line(virtual_track)?);
        let (da, db) = (a.product - a.reactant, b.product - b.reactant);
        let t = (b.reactant - a.reactant) / (da - db);
        (t.is_finite() && (0. ..=1.).contains(&t)).then_some((t, a.reactant + t * da))
    }

    /// The verdict line of the correlation diagram, in words for a path: no distance.
    pub(crate) fn correlation_text(&self, c: &Correlation, light: bool) -> String {
        match &c.verdict {
            Verdict::Forbidden {
                occupied_label,
                virtual_label,
                occupations: [a, b],
                ..
            } => {
                if light {
                    format!(
                        "Symmetry-forbidden (qualitative promotion) · {a}e {occupied_label} crosses {b}e {virtual_label}"
                    )
                } else {
                    format!(
                        "Symmetry-forbidden (thermal) · filled {occupied_label} crosses empty {virtual_label}"
                    )
                }
            }
            Verdict::Allowed {
                all_occupied_stay_occupied,
                ..
            } if !light => {
                if *all_occupied_stay_occupied {
                    "Symmetry-allowed · every filled level correlates with a filled level".into()
                } else {
                    "Symmetry-allowed · no forbidden crossing between reacting orbitals".into()
                }
            }
            verdict => verdict.text(configuration(light)),
        }
    }
}

/// The text beside each end's bars, one per group of levels closer than `gap` in
/// screen or page units: "SS ↑↓ / SA ↑↓" for a degenerate pair. Each entry is the
/// group's mean energy and its text.
pub(crate) fn tags(
    levels: &[Level],
    product: bool,
    to_y: impl Fn(f64) -> f32,
    gap: f32,
    fits: impl Fn(&str) -> bool,
) -> Vec<(f64, String)> {
    let mut sorted: Vec<&Level> = levels.iter().collect();
    let energy = |l: &Level| if product { l.product } else { l.reactant };
    sorted.sort_by(|a, b| energy(a).total_cmp(&energy(b)));
    let tag = |l: &Level| {
        let arrows = match (product, l.electrons) {
            (false, 2) => " ↑↓",
            (false, 1) => " ↑",
            _ => "",
        };
        let label = if product { &l.product_label } else { &l.label };
        format!("{}{arrows}", label.as_deref().unwrap_or_default())
            .trim()
            .to_owned()
    };
    let mut groups: Vec<(Vec<f64>, Vec<String>, f32)> = vec![];
    for level in sorted {
        let y = to_y(energy(level));
        match groups.last_mut() {
            Some((energies, tags, last)) if (y - *last).abs() < gap => {
                energies.push(energy(level));
                let tag = tag(level);
                if !tag.is_empty() && !tags.contains(&tag) {
                    tags.push(tag);
                }
            }
            _ => groups.push((vec![energy(level)], vec![tag(level)], y)),
        }
    }
    groups
        .into_iter()
        .map(|(energies, tags, _)| {
            let mean = energies.iter().sum::<f64>() / energies.len() as f64;
            let tags: Vec<_> = tags.into_iter().filter(|t| !t.is_empty()).collect();
            let full = tags.join(" / ");
            if fits(&full) {
                return (mean, full);
            }
            // Too wide for its column: labels alone, then the first and a count.
            let bare: Vec<&str> = tags
                .iter()
                .map(|t| t.split(' ').next().unwrap_or_default())
                .collect();
            let short = bare.join("/");
            if fits(&short) || bare.len() < 2 {
                return (mean, short);
            }
            let first = bare.first().copied().unwrap_or_default();
            (mean, format!("{first} +{}", bare.len() - 1))
        })
        .filter(|(_, text)| !text.is_empty())
        .collect()
}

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

/// The correlation diagram for a screen reader: the verdict and every level shown.
pub(crate) fn describe(plot: &Plot, c: &Correlation, light: bool) -> String {
    let mut text = format!(
        "Woodward–Hoffmann correlation diagram · {}",
        plot.correlation_text(c, light)
    );
    for level in &c.levels {
        let filling = match level.electrons {
            2 => "filled",
            1 => "one electron",
            _ => "empty",
        };
        text.push_str(&format!(
            " · {} {filling} {:.1} eV → {} {:.1} eV",
            level.label.as_deref().unwrap_or("?"),
            level.reactant,
            level.product_label.as_deref().unwrap_or("?"),
            level.product
        ));
        if let Some(share) = plot.forming_share(level.track) {
            text.push_str(&format!(", {share:.0}% on the forming bonds"));
        }
    }
    text
}
