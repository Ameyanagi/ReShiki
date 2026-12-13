//! The Steps tab's energy chart, its step list and the controls that use a
//! previewed step.
use super::super::{Action, Shown};
use crate::app::widgets::back_link;
use crate::app::workspace::{accessible_command, control, muted_text};
use crate::app::xtb::tone::{Tone, line};
use crate::app::xtb::{self, results, state};
use crate::app::{App, Message};
use iced::widget::{Column, canvas, column, container, row, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme, mouse};

impl App {
    pub(super) fn xtb_steps<'a>(
        &'a self,
        shown: &Shown<'a>,
        inspector: bool,
    ) -> Element<'a, Message> {
        let energies = results::energies(&shown.stored.result).to_vec();
        let last = energies.len().saturating_sub(1);
        let selected = self.xtb_step();
        // Steps preview only between runs: a run owns the model preview.
        let live = !shown.stale && self.tab.xtb.run.is_none();
        // Without a preview, the list marks the step the model shows (the
        // last one unless another step was used).
        let shows = (live && selected.is_none())
            .then(|| self.xtb_model_step(shown))
            .flatten();
        let chart = canvas(StepChart {
            energies: energies.clone(),
            selected: selected.or(shows).unwrap_or(last),
            live,
        })
        .width(if inspector {
            Length::Fill
        } else {
            Length::Fixed(420.)
        })
        .height(140.);
        let list = Column::with_children(energies.iter().enumerate().map(|(index, energy)| {
            let delta = index
                .checked_sub(1)
                .and_then(|before| energies.get(before))
                .map_or_else(
                    || "start".into(),
                    |before| state::scientific(energy - before),
                );
            let active = selected.or(shows).unwrap_or(last) == index;
            reshiki::accessibility::button(
                format!("xtb-step-{index}"),
                format!("Step {index}"),
                row![
                    text(format!("Step {index}")).size(12).width(70),
                    text(format!("{} Eh", state::signed(*energy, 6)))
                        .size(12)
                        .width(Length::Fill),
                    text(delta).size(11).style(muted_text),
                ]
                .spacing(8),
            )
            .padding([3, 8])
            .width(Length::Fill)
            .checked(active)
            .style(control(active))
            .on_press_maybe(live.then(|| Action::Step(index).into()))
            .into()
        }))
        .spacing(1);
        let index = selected.or(shows).unwrap_or(last);
        let mut side = column![
            text(format!("Step {index} of {last}")).size(12),
            self.xtb_use_step_controls(shown, live, "step", "geometry"),
        ]
        .spacing(6);
        if !self.xtb_step_confirming() {
            side = side.push(line(
                if live {
                    "Click a step to preview it on the 3D model. Esc returns to the result."
                } else {
                    "Recalculate to preview steps."
                },
                Tone::Muted,
            ));
        }
        if inspector {
            return column![chart, list, side].spacing(10).into();
        }
        row![
            chart,
            container(list).width(Length::FillPortion(3)),
            container(side).width(Length::FillPortion(2)),
        ]
        .spacing(16)
        .into()
    }

    /// Whether "Use this geometry" waits on its stereo question.
    pub(in crate::app::xtb) fn xtb_step_confirming(&self) -> bool {
        !self.tab.xtb.palette.confirm.is_empty() && self.xtb_step().is_some()
    }

    /// "Use this geometry" or "Use this conformer" for the previewed step
    /// with Back to model; while its stereo question is open, the reasons
    /// with Use anyway and Keep model. `key` names the controls' ids.
    pub(in crate::app::xtb) fn xtb_use_step_controls(
        &self,
        shown: &Shown<'_>,
        live: bool,
        key: &'static str,
        noun: &'static str,
    ) -> Element<'static, Message> {
        let selected = self.xtb_step();
        if self.xtb_step_confirming() {
            let use_anyway = format!("Use this {noun} anyway");
            return column(
                self.tab
                    .xtb
                    .palette
                    .confirm
                    .iter()
                    .map(|reason| text(reason.clone()).size(12).into()),
            )
            .push(
                row![
                    reshiki::accessibility::button(
                        format!("xtb-use-{key}-anyway"),
                        use_anyway,
                        text("Use anyway").size(12),
                    )
                    .padding([6, 12])
                    .style(crate::appearance::primary)
                    .on_press(Action::UseStepAnyway.into()),
                    accessible_command(
                        format!("xtb-{key}-keep"),
                        "Keep the 3D model",
                        "Keep model"
                    )
                    .on_press(Action::KeepModel.into()),
                ]
                .spacing(8),
            )
            .spacing(6)
            .into();
        }
        // Any step the model does not show already.
        let usable = live
            && self.xtb_step_preview().is_some()
            && selected
                .and_then(|index| shown.step_positions(index))
                .is_some_and(|positions| !xtb::model_shows(&self.tab.doc, shown.atoms, &positions));
        let label = format!("Use this {noun}");
        let mut actions = row![
            reshiki::accessibility::button(
                format!("xtb-use-{key}"),
                label.clone(),
                text(label).size(12)
            )
            .padding([6, 12])
            .style(crate::appearance::primary)
            .on_press_maybe(usable.then(|| Action::UseStep.into())),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if selected.is_some() {
            actions = actions.push(
                back_link(format!("xtb-{key}-back"), "Back to model")
                    .on_press(Action::StepBack.into()),
            );
        }
        actions.wrap().vertical_spacing(4).into()
    }
}

/// Energy against step; a click previews the nearest step.
struct StepChart {
    energies: Vec<f64>,
    selected: usize,
    live: bool,
}

impl StepChart {
    const LEFT: f32 = 70.;
    const TOP: f32 = 14.;
    const BOTTOM: f32 = 36.;

    fn x(&self, index: usize, bounds: Rectangle) -> f32 {
        let span = (bounds.width - Self::LEFT - 10.).max(1.);
        Self::LEFT + span * index as f32 / self.energies.len().saturating_sub(1).max(1) as f32
    }

    fn y(energy: f64, bounds: Rectangle, lo: f64, hi: f64) -> f32 {
        let height = bounds.height - Self::TOP - Self::BOTTOM;
        Self::TOP + 4. + ((hi - energy) / (hi - lo).max(1e-9)) as f32 * (height - 8.)
    }

    fn ticks(&self) -> Vec<usize> {
        let last = self.energies.len().saturating_sub(1);
        let mut ticks = vec![0, last / 2, last];
        ticks.dedup();
        ticks
    }

    fn axis_labels(
        &self,
        theme: &Theme,
        bounds: Rectangle,
        lo: f64,
        hi: f64,
    ) -> (canvas::Text, Vec<canvas::Text>) {
        let color = Color {
            a: 0.75,
            ..theme.palette().text
        };
        let mut labels = [hi, lo]
            .into_iter()
            .map(|energy| canvas::Text {
                content: state::signed(energy, 5),
                position: Point::new(Self::LEFT - 4., Self::y(energy, bounds, lo, hi) - 6.),
                color,
                size: 10.into(),
                align_x: iced::alignment::Horizontal::Right.into(),
                ..Default::default()
            })
            .collect::<Vec<_>>();
        labels.extend(self.ticks().into_iter().map(|index| canvas::Text {
            content: index.to_string(),
            position: Point::new(self.x(index, bounds), bounds.height - Self::BOTTOM + 4.),
            color,
            size: 10.into(),
            align_x: iced::alignment::Horizontal::Center.into(),
            ..Default::default()
        }));
        labels.push(canvas::Text {
            content: "Optimization step".into(),
            position: Point::new(
                Self::LEFT + (bounds.width - Self::LEFT - 10.) / 2.,
                bounds.height - 12.,
            ),
            color,
            size: 10.into(),
            align_x: iced::alignment::Horizontal::Center.into(),
            ..Default::default()
        });
        let y_title = canvas::Text {
            content: "Energy (Eh)".into(),
            position: Point::ORIGIN,
            color,
            size: 10.into(),
            align_x: iced::alignment::Horizontal::Center.into(),
            ..Default::default()
        };
        (y_title, labels)
    }
}

impl canvas::Program<Message> for StepChart {
    type State = ();

    fn update(
        &self,
        _: &mut (),
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let iced::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event else {
            return None;
        };
        let point = cursor.position_in(bounds).filter(|_| self.live)?;
        let nearest = (0..self.energies.len()).min_by(|&a, &b| {
            (self.x(a, bounds) - point.x)
                .abs()
                .total_cmp(&(self.x(b, bounds) - point.x).abs())
        })?;
        Some(canvas::Action::publish(Action::Step(nearest).into()).and_capture())
    }

    fn mouse_interaction(
        &self,
        _: &(),
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.live && cursor.is_over(bounds) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let muted = crate::appearance::muted(theme);
        let ink = if self.live {
            theme.palette().text
        } else {
            muted
        };
        let accent = theme.palette().primary;
        let height = bounds.height - Self::TOP - Self::BOTTOM;
        let width = bounds.width - Self::LEFT - 10.;
        frame.stroke(
            &canvas::Path::rectangle(
                Point::new(Self::LEFT, Self::TOP),
                iced::Size::new(width, height),
            ),
            canvas::Stroke::default()
                .with_color(Color { a: 0.4, ..muted })
                .with_width(1.),
        );
        let (lo, hi) = self
            .energies
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), e| {
                (lo.min(*e), hi.max(*e))
            });
        let y = |energy| Self::y(energy, bounds, lo, hi);
        let points: Vec<Point> = self
            .energies
            .iter()
            .enumerate()
            .map(|(index, e)| Point::new(self.x(index, bounds), y(*e)))
            .collect();
        frame.stroke(
            &canvas::Path::new(|path| {
                for (index, point) in points.iter().enumerate() {
                    if index == 0 {
                        path.move_to(*point);
                    } else {
                        path.line_to(*point);
                    }
                }
            }),
            canvas::Stroke::default().with_color(ink).with_width(1.4),
        );
        for (index, point) in points.iter().enumerate() {
            let chosen = index == self.selected;
            let dot = canvas::Path::circle(*point, if chosen { 4.5 } else { 2.5 });
            frame.fill(&dot, if chosen && self.live { accent } else { ink });
        }
        for index in self.ticks() {
            let x = self.x(index, bounds);
            frame.stroke(
                &canvas::Path::line(
                    Point::new(x, bounds.height - Self::BOTTOM),
                    Point::new(x, bounds.height - Self::BOTTOM + 3.),
                ),
                canvas::Stroke::default()
                    .with_color(Color { a: 0.4, ..muted })
                    .with_width(1.),
            );
        }
        let (y_title, labels) = self.axis_labels(theme, bounds, lo, hi);
        frame.with_save(|frame| {
            frame.translate(iced::Vector::new(1., Self::TOP + height / 2.));
            frame.rotate(-std::f32::consts::FRAC_PI_2);
            frame.fill_text(y_title);
        });
        for label in labels {
            frame.fill_text(label);
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod chart_tests {
    use super::*;

    #[test]
    fn step_axes_name_both_axes_and_use_theme_text_for_every_label() {
        let chart = StepChart {
            energies: vec![-20., -20.01, -20.012],
            selected: 2,
            live: true,
        };
        let bounds = Rectangle::with_size(iced::Size::new(420., 140.));
        for theme in [Theme::Light, Theme::Dark] {
            let (y_title, mut labels) = chart.axis_labels(&theme, bounds, -20.012, -20.);
            labels.push(y_title);
            for expected in ["Energy (Eh)", "Optimization step", "0", "1", "2"] {
                assert!(labels.iter().any(|label| label.content == expected));
            }
            for label in labels {
                assert_eq!(
                    label.color,
                    Color {
                        a: 0.75,
                        ..theme.palette().text
                    }
                );
                assert!(label.position.y >= 0. && label.position.y <= bounds.height - 10.);
            }
        }
    }
}
