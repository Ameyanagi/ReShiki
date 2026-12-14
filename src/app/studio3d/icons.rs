//! Minimalist monochrome vector glyphs for ReShiki 3D Studio, matching ReShiki's
//! native `src/app/icons.rs` line weight and visual grammar.
use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, LineJoin, Path, Stroke};
use iced::{Point, Rectangle, Renderer, Theme, Vector};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StudioIcon {
    Cube3d,
    Arrow,
    BoxSelect,
    Lasso,
    Atom,
    AddValence,
    Bond,
    Move,
    Measure,
    Erase,
    Fragment,
    PeriodicTable,
    Help,
}

pub(crate) struct StudioGlyph {
    pub icon: StudioIcon,
    pub active: bool,
}

impl<Message> canvas::Program<Message> for StudioGlyph {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let palette = theme.palette();
        let color = if self.active {
            palette.primary
        } else {
            palette.text
        };
        let stroke = Stroke::default()
            .with_color(color)
            .with_width(1.55)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        let thin = Stroke::default()
            .with_color(color)
            .with_width(1.2)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);

        let w = bounds.width;
        let h = bounds.height;
        let s = w.min(h);
        let cx = w * 0.5;
        let cy = h * 0.5;
        let pt = |nx: f32, ny: f32| Point::new(cx + nx * s * 0.42, cy + ny * s * 0.42);

        match self.icon {
            StudioIcon::Cube3d => {
                // Isometric hexagon outline + 3 internal cube edges.
                let top = pt(0.0, -0.92);
                let tr = pt(0.82, -0.46);
                let br = pt(0.82, 0.46);
                let bot = pt(0.0, 0.92);
                let bl = pt(-0.82, 0.46);
                let tl = pt(-0.82, -0.46);
                let mid = pt(0.0, 0.0);
                let hex = Path::new(|b| {
                    b.move_to(top);
                    b.line_to(tr);
                    b.line_to(br);
                    b.line_to(bot);
                    b.line_to(bl);
                    b.line_to(tl);
                    b.close();
                });
                frame.stroke(&hex, stroke);
                frame.stroke(&Path::line(tl, mid), thin);
                frame.stroke(&Path::line(tr, mid), thin);
                frame.stroke(&Path::line(mid, bot), thin);
            }
            StudioIcon::Arrow => {
                // Clean cursor arrow matching ReShiki's 2D Select pointer.
                let arrow = Path::new(|b| {
                    b.move_to(pt(-0.45, -0.78));
                    b.line_to(pt(-0.45, 0.65));
                    b.line_to(pt(-0.08, 0.28));
                    b.line_to(pt(0.24, 0.80));
                    b.line_to(pt(0.46, 0.68));
                    b.line_to(pt(0.14, 0.16));
                    b.line_to(pt(0.62, 0.12));
                    b.close();
                });
                frame.stroke(&arrow, stroke);
            }
            StudioIcon::BoxSelect => {
                // Dashed square marquee matching ReShiki's box select.
                let corners = [
                    (pt(-0.68, -0.68), pt(-0.22, -0.68)),
                    (pt(0.22, -0.68), pt(0.68, -0.68)),
                    (pt(0.68, -0.68), pt(0.68, -0.22)),
                    (pt(0.68, 0.22), pt(0.68, 0.68)),
                    (pt(0.68, 0.68), pt(0.22, 0.68)),
                    (pt(-0.22, 0.68), pt(-0.68, 0.68)),
                    (pt(-0.68, 0.68), pt(-0.68, 0.22)),
                    (pt(-0.68, -0.22), pt(-0.68, -0.68)),
                ];
                for (a, b) in corners {
                    frame.stroke(&Path::line(a, b), stroke);
                }
            }
            StudioIcon::Lasso => {
                // Smooth freehand lasso loop with knot tail matching ReShiki's 2D Lasso.
                let loop_path = Path::new(|b| {
                    b.move_to(pt(-0.12, 0.36));
                    b.bezier_curve_to(pt(-0.88, 0.32), pt(-0.84, -0.66), pt(0.02, -0.68));
                    b.bezier_curve_to(pt(0.86, -0.70), pt(0.84, 0.30), pt(0.08, 0.36));
                    b.close();
                });
                frame.stroke(&loop_path, stroke);
                frame.fill(&Path::circle(pt(-0.02, 0.36), s * 0.085), color);
                let tail = Path::new(|b| {
                    b.move_to(pt(-0.02, 0.42));
                    b.quadratic_curve_to(pt(-0.18, 0.72), pt(0.22, 0.84));
                });
                frame.stroke(&tail, thin);
            }
            StudioIcon::AddValence => {
                // Central atom bonded to a small valence H with a + badge.
                frame.stroke(&Path::circle(pt(-0.34, 0.24), s * 0.19), stroke);
                frame.stroke(&Path::line(pt(-0.06, -0.02), pt(0.32, -0.36)), stroke);
                frame.stroke(&Path::circle(pt(0.50, -0.52), s * 0.13), thin);
                frame.stroke(&Path::line(pt(0.30, 0.48), pt(0.76, 0.48)), stroke);
                frame.stroke(&Path::line(pt(0.53, 0.25), pt(0.53, 0.71)), stroke);
            }
            StudioIcon::Atom => {
                // Sphere with small orbital + plus badge.
                frame.stroke(&Path::circle(pt(-0.12, 0.08), s * 0.23), stroke);
                frame.stroke(&Path::line(pt(0.32, -0.58), pt(0.82, -0.58)), stroke);
                frame.stroke(&Path::line(pt(0.57, -0.83), pt(0.57, -0.33)), stroke);
            }
            StudioIcon::Bond => {
                // Two spheres connected by a double-bar bond.
                let a = pt(-0.56, 0.48);
                let b = pt(0.56, -0.48);
                frame.stroke(&Path::circle(a, s * 0.14), stroke);
                frame.stroke(&Path::circle(b, s * 0.14), stroke);
                frame.stroke(&Path::line(pt(-0.34, 0.29), pt(0.34, -0.29)), stroke);
            }
            StudioIcon::Move => {
                // 4-way translation arrows.
                frame.stroke(&Path::line(pt(-0.78, 0.0), pt(0.78, 0.0)), stroke);
                frame.stroke(&Path::line(pt(0.0, -0.78), pt(0.0, 0.78)), stroke);
                let tips = [
                    (
                        pt(0.0, -0.78),
                        Vector::new(-0.22, 0.24),
                        Vector::new(0.22, 0.24),
                    ),
                    (
                        pt(0.0, 0.78),
                        Vector::new(-0.22, -0.24),
                        Vector::new(0.22, -0.24),
                    ),
                    (
                        pt(-0.78, 0.0),
                        Vector::new(0.24, -0.22),
                        Vector::new(0.24, 0.22),
                    ),
                    (
                        pt(0.78, 0.0),
                        Vector::new(-0.24, -0.22),
                        Vector::new(-0.24, 0.22),
                    ),
                ];
                for (tip, d1, d2) in tips {
                    let p1 = Point::new(tip.x + d1.x * s * 0.42, tip.y + d1.y * s * 0.42);
                    let p2 = Point::new(tip.x + d2.x * s * 0.42, tip.y + d2.y * s * 0.42);
                    frame.stroke(&Path::line(p1, tip), thin);
                    frame.stroke(&Path::line(p2, tip), thin);
                }
            }
            StudioIcon::Measure => {
                // Angle / distance caliper with tick marks.
                frame.stroke(&Path::line(pt(-0.72, 0.56), pt(0.76, 0.56)), stroke);
                frame.stroke(&Path::line(pt(-0.72, 0.56), pt(0.42, -0.68)), stroke);
                let arc = Path::new(|b| {
                    b.move_to(pt(0.08, 0.56));
                    b.quadratic_curve_to(pt(0.10, 0.10), pt(-0.18, -0.02));
                });
                frame.stroke(&arc, thin);
            }
            StudioIcon::Erase => {
                // Angled block eraser matching ReShiki's 2D eraser.
                let body = Path::new(|b| {
                    b.move_to(pt(-0.12, -0.62));
                    b.line_to(pt(0.72, -0.05));
                    b.line_to(pt(0.14, 0.68));
                    b.line_to(pt(-0.68, 0.12));
                    b.close();
                });
                frame.stroke(&body, stroke);
                frame.stroke(&Path::line(pt(-0.34, -0.26), pt(0.48, 0.30)), thin);
                frame.stroke(&Path::line(pt(-0.76, 0.72), pt(0.74, 0.72)), thin);
            }
            StudioIcon::Fragment => {
                // Aromatic hexagon with substituent stem.
                let hex = Path::new(|b| {
                    for k in 0..6 {
                        let a =
                            (k as f32) * std::f32::consts::FRAC_PI_3 - std::f32::consts::FRAC_PI_6;
                        let p = pt(a.cos() * 0.65 - 0.14, a.sin() * 0.65);
                        if k == 0 {
                            b.move_to(p);
                        } else {
                            b.line_to(p);
                        }
                    }
                    b.close();
                });
                frame.stroke(&hex, stroke);
                frame.stroke(&Path::circle(pt(-0.14, 0.0), s * 0.13), thin);
                frame.stroke(&Path::line(pt(0.42, -0.32), pt(0.84, -0.56)), stroke);
            }
            StudioIcon::PeriodicTable => {
                // Clean 3x2 periodic table cells.
                for r in 0..2 {
                    for c in 0..3 {
                        if r == 0 && c == 1 {
                            continue;
                        }
                        let x = cx - s * 0.36 + (c as f32) * s * 0.25;
                        let y = cy - s * 0.24 + (r as f32) * s * 0.27;
                        frame.stroke(
                            &Path::rectangle(Point::new(x, y), iced::Size::new(s * 0.20, s * 0.20)),
                            thin,
                        );
                    }
                }
            }
            StudioIcon::Help => {
                // Minimalist keyboard glyph matching ReShiki's 2D Help icon.
                frame.stroke(
                    &Path::rectangle(
                        Point::new(cx - s * 0.38, cy - s * 0.24),
                        iced::Size::new(s * 0.76, s * 0.48),
                    ),
                    thin,
                );
                for k in 0..3 {
                    let x = cx - s * 0.22 + (k as f32) * s * 0.22;
                    frame.fill(
                        &Path::circle(Point::new(x, cy - s * 0.06), s * 0.045),
                        color,
                    );
                }
                frame.stroke(
                    &Path::line(
                        Point::new(cx - s * 0.18, cy + s * 0.10),
                        Point::new(cx + s * 0.18, cy + s * 0.10),
                    ),
                    thin,
                );
            }
        }

        vec![frame.into_geometry()]
    }
}
