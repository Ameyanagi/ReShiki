//! Barycentric projection shared by drawing, hover and hit testing.
use super::{Action, Browser, Diagram, Hull, gap_label, semibold};
use crate::appearance::{is_dark, muted, panel_colors};
use iced::widget::{
    canvas::{self, Frame, Path, Stroke, Text},
    row, text,
};
use iced::{
    Alignment, Color, Element, Event, Point, Rectangle, Renderer, Size, Theme, Vector, mouse,
};

#[derive(Clone, Copy, PartialEq)]
enum Band {
    Hull,
    Near,
    Higher,
    Unknown,
}

fn band(gap: Option<f64>) -> Band {
    match gap {
        Some(x) if x <= 1e-7 => Band::Hull,
        Some(x) if x <= 50. => Band::Near,
        Some(_) => Band::Higher,
        None => Band::Unknown,
    }
}

impl Band {
    fn color(self, theme: &Theme) -> Color {
        let dark = is_dark(theme);
        match self {
            Self::Hull if dark => Color::from_rgb8(59, 219, 170),
            Self::Hull => Color::from_rgb8(0, 124, 94),
            Self::Near if dark => Color::from_rgb8(255, 192, 85),
            Self::Near => Color::from_rgb8(193, 106, 0),
            Self::Higher if dark => Color::from_rgb8(139, 171, 227),
            Self::Higher => Color::from_rgb8(84, 117, 174),
            Self::Unknown => muted(theme),
        }
    }
}

pub(super) fn legend(b: &Browser, compact: bool) -> Element<'static, Action> {
    let mut legend = row![]
        .spacing(if compact { 8 } else { 17 })
        .align_y(Alignment::Center);
    for (kind, symbol, label) in [
        (Band::Hull, "◆", "On hull"),
        (Band::Near, "●", "0–50 meV/atom"),
        (Band::Higher, "●", ">50 meV/atom"),
        (Band::Unknown, "●", "No hull data"),
    ] {
        let n = (0..b.diagram.points.len())
            .filter(|&i| band(b.gap(b.best(i))) == kind)
            .count();
        if n == 0 {
            continue;
        }
        legend = legend.push(
            row![
                text(symbol)
                    .size(13)
                    .style(move |theme: &Theme| text::Style {
                        color: Some(kind.color(theme))
                    }),
                text(format!("{label} ({n})")).size(if compact { 11. } else { 12. })
            ]
            .spacing(4)
            .align_y(Alignment::Center),
        );
    }
    legend.into()
}

struct Triangle([Point; 3]);

impl Triangle {
    fn new(size: Size) -> Self {
        let width = (size.width - 100.)
            .min((size.height - 82.) / 0.8660254)
            .max(1.);
        let half_height = width * 0.4330127;
        let (x, y) = (size.width / 2., size.height / 2.);
        Self([
            Point::new(x - width / 2., y + half_height),
            Point::new(x + width / 2., y + half_height),
            Point::new(x, y - half_height),
        ])
    }

    fn project(&self, f: [f64; 3]) -> Point {
        let [a, b, c] = self.0;
        a + (b - a) * (f[1] as f32) + (c - a) * (f[2] as f32)
    }

    fn nearest(&self, d: &Diagram, pos: Point) -> Option<usize> {
        d.points
            .iter()
            .enumerate()
            .map(|(index, p)| (index, self.project(p.fractions).distance(pos)))
            .filter(|(_, r)| *r <= 13.)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }
}

pub(super) struct Plot<'a>(pub &'a Browser);

impl canvas::Program<Action> for Plot<'_> {
    type State = Option<usize>;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Action>> {
        let triangle = Triangle::new(bounds.size());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(iced::touch::Event::FingerPressed { .. }) => {
                let target = triangle.nearest(&self.0.diagram, cursor.position_in(bounds)?)?;
                Some(canvas::Action::publish(Action::Select(target)).and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorLeft) => {
                let target = cursor
                    .position_in(bounds)
                    .and_then(|pos| triangle.nearest(&self.0.diagram, pos));
                if *state == target {
                    return None;
                }
                *state = target;
                Some(canvas::Action::request_redraw())
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        _: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor
            .position_in(bounds)
            .and_then(|p| Triangle::new(bounds.size()).nearest(&self.0.diagram, p))
            .is_some()
        {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        _: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let b = self.0;
        let d = &b.diagram;
        let size = bounds.size();
        if size.height < 100. || size.width < 120. {
            return vec![];
        }
        let mut frame = Frame::new(renderer, size);
        let t = Triangle::new(size);
        let [left, right, top] = t.0;
        let hover = cursor.position_in(bounds).and_then(|pos| t.nearest(d, pos));
        let ink = theme.palette().text;
        let subtle = muted(theme);
        let colors = panel_colors(theme);
        let line = |frame: &mut Frame, a: Point, b: Point, color, width| {
            frame.stroke(
                &Path::line(a, b),
                Stroke::default().with_color(color).with_width(width),
            );
        };
        let label = |frame: &mut Frame, at: Point, content: String, size: f32, color: Color| {
            frame.fill_text(Text {
                content,
                position: at - Vector::new(0., size * 0.65),
                size: size.into(),
                color,
                font: if size > 12. {
                    semibold()
                } else {
                    iced::Font::default()
                },
                align_x: text::Alignment::Center,
                ..Text::default()
            });
        };
        let shape = Path::new(|p| {
            p.move_to(left);
            p.line_to(right);
            p.line_to(top);
            p.close();
        });
        frame.fill(
            &shape,
            Color {
                a: 0.045,
                ..Band::Higher.color(theme)
            },
        );
        let selected = b.point();
        let offsets = [
            Vector::new(-24., -3.),
            Vector::new(0., 19.),
            Vector::new(24., -3.),
        ];
        for (axis, (fraction, offset)) in selected.fractions.into_iter().zip(offsets).enumerate() {
            let ends = |x: f64| {
                let mut a = [x, 1. - x, 0.];
                let mut z = [x, 0., 1. - x];
                a.rotate_right(axis);
                z.rotate_right(axis);
                (t.project(a), t.project(z))
            };
            for tick in 1..10 {
                let (a, z) = ends(f64::from(tick) / 10.);
                let major = tick % 2 == 0;
                line(
                    &mut frame,
                    a,
                    z,
                    Color {
                        a: if major { 0.29 } else { 0.12 },
                        ..subtle
                    },
                    1.,
                );
                if major && (right.x - left.x > 300. || tick == 4 || tick == 8) {
                    label(
                        &mut frame,
                        z + offset,
                        format!("{}%", tick * 10),
                        11.,
                        subtle,
                    );
                }
            }
            if b.guides && fraction > 0. {
                let (a, z) = ends(fraction);
                line(
                    &mut frame,
                    a,
                    z,
                    Color {
                        a: 0.55,
                        ..theme.palette().primary
                    },
                    1.4,
                );
            }
        }
        frame.stroke(&shape, Stroke::default().with_width(1.3).with_color(subtle));
        for ((corner, symbol), offset) in t.0.into_iter().zip(&d.elements).zip([
            Vector::new(-23., 18.),
            Vector::new(23., 18.),
            Vector::new(0., -24.),
        ]) {
            label(&mut frame, corner + offset, symbol.clone(), 19., ink);
        }
        let position = |i: usize| t.project(b.at(i).fractions);
        if b.ties && b.hull == Hull::Sampled {
            for &[i, j] in &d.ties {
                line(
                    &mut frame,
                    position(i),
                    position(j),
                    Color {
                        a: 0.74,
                        ..Band::Hull.color(theme)
                    },
                    1.8,
                );
            }
        }
        if b.ties
            && b.hull == Hull::Sampled
            && b.current().gap.is_some_and(|x| x > 1e-7)
            && let [first, rest @ ..] = selected.mixture.as_slice()
            && !rest.is_empty()
        {
            let bounds = Path::new(|path| {
                path.move_to(position(first.0));
                for &(i, _) in rest {
                    path.line_to(position(i));
                }
                path.close();
            });
            frame.fill(
                &bounds,
                Color {
                    a: 0.10,
                    ..Band::Hull.color(theme)
                },
            );
            frame.stroke(
                &bounds,
                Stroke::default()
                    .with_color(Band::Hull.color(theme))
                    .with_width(2.8),
            );
        }
        let dot = if d.points.len() > 120 {
            ((right.x - left.x) / 125.).clamp(2.4, 4.5)
        } else {
            5.5
        };
        for kind in [Band::Higher, Band::Unknown, Band::Near, Band::Hull] {
            for (i, p) in d.points.iter().enumerate() {
                if band(b.gap(b.best(i))) != kind {
                    continue;
                }
                let at = t.project(p.fractions);
                let path = if kind == Band::Hull {
                    let r = dot + 3.;
                    Path::new(|p| {
                        p.move_to(at - Vector::new(0., r));
                        p.line_to(at + Vector::new(r, 0.));
                        p.line_to(at + Vector::new(0., r));
                        p.line_to(at - Vector::new(r, 0.));
                        p.close();
                    })
                } else {
                    Path::circle(at, if kind == Band::Near { dot + 1. } else { dot })
                };
                frame.fill(&path, kind.color(theme));
                frame.stroke(
                    &path,
                    Stroke::default().with_color(colors.card).with_width(1.1),
                );
            }
        }
        for index in [Some(b.selected), hover].into_iter().flatten() {
            let ring = Path::circle(position(index), dot + 5.);
            frame.stroke(
                &ring,
                Stroke::default().with_color(colors.card).with_width(4.),
            );
            frame.stroke(&ring, Stroke::default().with_color(ink).with_width(2.));
        }
        if let Some(i) = hover {
            let p = b.at(i);
            let at = position(i);
            let width = 220_f32.min(size.width);
            let x = (at.x - width / 2.).clamp(0., size.width - width);
            let y = if at.y >= 72. { at.y - 69. } else { at.y + 16. };
            frame.fill_rectangle(Point::new(x, y), Size::new(width, 50.), colors.tooltip);
            label(
                &mut frame,
                Point::new(x + width / 2., y + 14.),
                format!("{} · best #{}", p.formula, b.best(i).id),
                14.,
                colors.tooltip_text,
            );
            label(
                &mut frame,
                Point::new(x + width / 2., y + 34.),
                gap_label(b.gap(b.best(i)), b.hull),
                12.,
                colors.tooltip_text,
            );
        }
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_matches_corners_and_interior_at_any_aspect_ratio() {
        for size in [Size::new(900., 550.), Size::new(350., 400.)] {
            let t = Triangle::new(size);
            for i in 0..3 {
                let mut f = [0.; 3];
                f[i] = 1.;
                assert!(t.project(f).distance(t.0[i]) < 0.001);
            }
            let mid = t.project([0.25, 0.25, 0.5]);
            assert!(mid.distance(Point::new(size.width / 2., size.height / 2.)) < 0.001);
        }
    }
}
