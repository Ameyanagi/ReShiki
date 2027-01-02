//! Energy and force charts for Studio calculation trajectories.
use super::{ComputeResult, ComputeTask, TrajectoryFrame};
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

/// Crisp dual-axis vector plot with labeled Left Y-axis (Energy eV), Right Y-axis (Fmax eV/Å),
/// dashed target threshold line, and synchronized active-frame marker.
pub(in super::super) struct ConvergenceChart<'a> {
    pub result: &'a ComputeResult,
    /// Studio tab and result revision. The same widget may host a different tab.
    pub source: (u64, u64),
}

impl<Message> canvas::Program<Message> for ConvergenceChart<'_> {
    type State = crate::app::widgets::PlotCache<((u64, u64), usize)>;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let key = (self.source, self.result.active_frame);
        vec![state.draw(renderer, theme, bounds.size(), key, |frame| {
            self.draw_chart(frame, theme, bounds);
        })]
    }
}

impl ConvergenceChart<'_> {
    fn draw_chart(&self, frame: &mut Frame, theme: &Theme, bounds: Rectangle) {
        let dark = crate::appearance::is_dark(theme);
        let palette = theme.palette();
        let bg = if dark {
            Color::from_rgb8(17, 20, 25)
        } else {
            Color::from_rgb8(245, 247, 250)
        };
        let grid = if dark {
            Color::from_rgba(1.0, 1.0, 1.0, 0.08)
        } else {
            Color::from_rgba(0.10, 0.14, 0.20, 0.09)
        };
        let teal = palette.primary;
        let amber = palette.warning;
        let muted = crate::appearance::muted(theme);

        frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);

        let pad_l = 52.0_f32;
        let pad_r = 42.0_f32;
        let pad_t = 22.0_f32;
        let pad_b = 18.0_f32;
        let pw = (bounds.width - pad_l - pad_r).max(20.0);
        let ph = (bounds.height - pad_t - pad_b).max(20.0);

        let has_stress_series = self.result.task == ComputeTask::CellOpt
            && self
                .result
                .frames
                .iter()
                .any(|s| s.stress_max_gpa.is_some());
        let has_temp_series = self.result.task == ComputeTask::MolecularDynamics
            && self.result.frames.iter().any(|s| s.temperature_k.is_some());
        let sec_target = if has_stress_series {
            self.result.smax_target_gpa
        } else if matches!(
            self.result.task,
            ComputeTask::GeometryOpt | ComputeTask::CellOpt | ComputeTask::Frequencies
        ) {
            Some(self.result.force_target())
        } else {
            None
        };
        let secondary_val = |s: &TrajectoryFrame| -> Option<f64> {
            if has_stress_series {
                s.stress_max_gpa
            } else if has_temp_series {
                s.temperature_k
            } else {
                self.result.frame_criterion(s)
            }
        };
        let steps = &self.result.frames;
        let secondary: Vec<_> = steps
            .iter()
            .enumerate()
            .filter_map(|(i, s)| secondary_val(s).map(|v| (i, v)))
            .collect();
        let targets: Vec<_> = steps
            .iter()
            .enumerate()
            .filter_map(|(i, s)| {
                s.target_temperature_k
                    .filter(|_| has_temp_series)
                    .map(|v| (i, v))
            })
            .collect();
        let has_secondary = !secondary.is_empty();
        let energies: Vec<_> = steps
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.delta_e_ev.map(|v| (i, v)))
            .collect();
        if !energies.is_empty() {
            frame.fill_text(Text {
                content: "● ΔE (eV)".into(),
                position: Point::new(8.0, 4.0),
                color: teal,
                size: iced::Pixels(10.0),
                ..Text::default()
            });
        }
        if has_secondary {
            let f_legend = if has_stress_series {
                match sec_target {
                    Some(t) => format!("● σmax (GPa, ≤ {t:.2})"),
                    None => "● σmax (GPa)".to_owned(),
                }
            } else if has_temp_series && !targets.is_empty() {
                "● T (K)  ·  thin line = target".to_owned()
            } else if has_temp_series {
                "● T (K)".to_owned()
            } else if let Some(target) = sec_target {
                if self.result.uses_projected_force() {
                    format!("● max |Fα| (eV/Å, ≤ {target:.3})")
                } else {
                    format!("● Fmax (eV/Å, ≤ {target:.3})")
                }
            } else {
                "● Fmax (eV/Å)".to_owned()
            };
            frame.fill_text(Text {
                content: f_legend,
                position: Point::new(bounds.width - 8.0, 4.0),
                color: amber,
                size: iced::Pixels(10.0),
                align_x: iced::widget::text::Alignment::Right,
                ..Text::default()
            });
        }

        for g in 0..=2 {
            let y = pad_t + ph * (g as f32 / 2.0);
            frame.stroke(
                &Path::line(Point::new(pad_l, y), Point::new(pad_l + pw, y)),
                Stroke::default().with_width(1.0).with_color(grid),
            );
        }

        if steps.is_empty() {
            return;
        }

        let n_max = (steps.len().saturating_sub(1)).max(1) as f32;
        // Every energy series includes the zero change at its first frame.
        let (e_min, e_max) = energies
            .iter()
            .fold((0.0_f64, 0.0_f64), |(lo, hi), &(_, e)| {
                (lo.min(e), hi.max(e))
            });
        let e_span = (e_max - e_min).max(1e-4);
        let e_bot = e_max - e_span;
        let fmt_e = |v: f64| -> String {
            if e_span >= 0.05 {
                format!("{v:+.2}")
            } else if e_span >= 0.005 {
                format!("{v:+.3}")
            } else {
                format!("{v:+.4}")
            }
        };

        let sec_max = secondary
            .iter()
            .chain(&targets)
            .map(|&(_, v)| v)
            .fold(sec_target.unwrap_or(0.05) * 2.0, f64::max)
            .max(if has_temp_series { 50.0 } else { 0.1 });

        // Numeric Left Y-axis (ΔE eV) & Right Y-axis (Fmax / σmax / T)
        if !energies.is_empty() {
            frame.fill_text(Text {
                content: fmt_e(e_max),
                position: Point::new(pad_l - 4.0, pad_t - 4.0),
                color: teal,
                size: iced::Pixels(9.0),
                align_x: iced::widget::text::Alignment::Right,
                ..Text::default()
            });
            frame.fill_text(Text {
                content: fmt_e(e_bot),
                position: Point::new(pad_l - 4.0, pad_t + ph - 6.0),
                color: teal,
                size: iced::Pixels(9.0),
                align_x: iced::widget::text::Alignment::Right,
                ..Text::default()
            });
        }
        if has_secondary {
            let (top_lbl, bot_lbl) = if has_temp_series {
                (format!("{sec_max:.0}"), "0".to_owned())
            } else {
                (format!("{sec_max:.2}"), "0.00".to_owned())
            };
            frame.fill_text(Text {
                content: top_lbl,
                position: Point::new(pad_l + pw + 4.0, pad_t - 4.0),
                color: amber,
                size: iced::Pixels(9.0),
                ..Text::default()
            });
            frame.fill_text(Text {
                content: bot_lbl,
                position: Point::new(pad_l + pw + 4.0, pad_t + ph - 6.0),
                color: amber,
                size: iced::Pixels(9.0),
                ..Text::default()
            });
        }

        // Unified Y-axis transforms: traces, markers, axis limits, and target threshold share one scale.
        let e_y = |val: f64| -> f32 {
            let norm = ((val - e_bot) / e_span).clamp(0.0, 1.0) as f32;
            pad_t + ph * (1.0 - norm)
        };
        let f_y = |val: f64| -> f32 {
            let norm = (val / sec_max).clamp(0.0, 1.0) as f32;
            pad_t + ph * (1.0 - norm)
        };
        let e_pt = |idx: usize, val: f64| -> Point {
            let px = pad_l + (idx as f32 / n_max) * pw;
            Point::new(px, e_y(val))
        };
        let f_pt = |idx: usize, val: f64| -> Point {
            let px = pad_l + (idx as f32 / n_max) * pw;
            Point::new(px, f_y(val))
        };

        // Use the same threshold for the dashed line and the legend.
        if has_secondary && let Some(target_val) = sec_target {
            let target_y = f_y(target_val);
            let mut x = pad_l;
            while x < pad_l + pw {
                let x2 = (x + 5.0).min(pad_l + pw);
                frame.stroke(
                    &Path::line(Point::new(x, target_y), Point::new(x2, target_y)),
                    Stroke::default()
                        .with_width(1.0)
                        .with_color(Color { a: 0.65, ..amber }),
                );
                x += 9.0;
            }
        }

        if steps.len() > 1 {
            // Draw only consecutive measurements. A gap has no implied value.
            let mut trace = |samples: &[(usize, f64)],
                             point: &dyn Fn(usize, f64) -> Point,
                             color: Color,
                             width: f32,
                             shade: bool| {
                for run in samples.chunk_by(|a, b| b.0 == a.0 + 1) {
                    let Some((&(start, value), rest)) = run.split_first() else {
                        continue;
                    };
                    if rest.is_empty() {
                        frame.fill(&Path::circle(point(start, value), 3.0), color);
                        continue;
                    }
                    if shade {
                        let area = Path::new(|b| {
                            b.move_to(point(start, e_bot));
                            for &(i, v) in run {
                                b.line_to(point(i, v));
                            }
                            b.line_to(point(start + run.len() - 1, e_bot));
                            b.close();
                        });
                        frame.fill(
                            &area,
                            Color {
                                a: if dark { 0.22 } else { 0.18 },
                                ..color
                            },
                        );
                    }
                    let path = Path::new(|b| {
                        b.move_to(point(start, value));
                        for &(i, v) in rest {
                            b.line_to(point(i, v));
                        }
                    });
                    frame.stroke(&path, Stroke::default().with_width(width).with_color(color));
                }
            };
            trace(&energies, &e_pt, teal, 2.0, true);
            trace(&targets, &f_pt, muted, 1.0, false);
            trace(&secondary, &f_pt, amber, 1.7, false);

            // Highlight unconverged PES scan points with hollow amber-ringed dots.
            for (i, s) in steps.iter().enumerate() {
                if s.scan_value.is_some()
                    && s.point_converged == Some(false)
                    && let Some(energy) = s.delta_e_ev
                {
                    let p = e_pt(i, energy);
                    frame.fill(&Path::circle(p, 3.3), bg);
                    frame.stroke(
                        &Path::circle(p, 3.3),
                        Stroke::default().with_width(1.6).with_color(amber),
                    );
                }
            }
        }

        let active = self.result.active_frame.min(steps.len().saturating_sub(1));
        if let Some(st) = steps.get(active) {
            let ax = pad_l + (active as f32 / n_max) * pw;
            frame.stroke(
                &Path::line(Point::new(ax, pad_t), Point::new(ax, pad_t + ph)),
                Stroke::default()
                    .with_width(1.0)
                    .with_color(Color { a: 0.45, ..muted }),
            );
            if let Some(energy) = st.delta_e_ev {
                frame.fill(&Path::circle(e_pt(active, energy), 3.6), teal);
            }
            if let Some(fv) = secondary_val(st) {
                frame.fill(&Path::circle(f_pt(active, fv), 3.2), amber);
            }
        }

        let scan_label = |frame: &TrajectoryFrame| {
            let v = frame.scan_value?;
            let unit = frame.scan_unit.as_deref()?;
            if unit == "°" {
                Some(format!("{v:.1}°"))
            } else {
                Some(format!("{v:.2} {unit}"))
            }
        };
        frame.fill_text(Text {
            content: steps
                .first()
                .and_then(scan_label)
                .unwrap_or_else(|| "Frame 1".into()),
            position: Point::new(pad_l, bounds.height - 13.0),
            color: muted,
            size: iced::Pixels(9.0),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: steps
                .last()
                .and_then(scan_label)
                .unwrap_or_else(|| format!("Frame {}", steps.len())),
            position: Point::new(pad_l + pw, bounds.height - 13.0),
            color: muted,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });

        frame.stroke(
            &Path::rectangle(
                Point::new(0.5, 0.5),
                Size::new(bounds.width - 1.0, bounds.height - 1.0),
            ),
            Stroke::default().with_width(1.0).with_color(grid),
        );
    }
}
