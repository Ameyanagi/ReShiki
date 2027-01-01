//! A finite guide through the measured ligand. The translucent spheres
//! and their tangent points use the same coordinates as the calculation.
use super::{
    Color, Frame, Path, Point, Projection, Stroke, Vector, add3, canvas, dashed_stroke,
    draw_ghost_tag, ghost_tag_width, len3, scale3, sub3,
};
use crate::app::studio3d::{
    analyze::{norm3, orthonormal_basis},
    tolman::{Cone, RIM_STEPS},
};

pub(super) fn draw(
    frame: &mut Frame,
    guides: &mut Frame,
    projection: &Projection,
    cone: &Cone,
    dark: bool,
) {
    let ink = if dark {
        Color::from_rgb8(150, 186, 255)
    } else {
        Color::from_rgb8(53, 76, 184)
    };
    let shade = |a| Color { a, ..ink };
    let contact_ink = if dark {
        Color::from_rgb8(255, 207, 118)
    } else {
        Color::from_rgb8(173, 93, 18)
    };
    let edge = |a| Color { a, ..contact_ink };
    let project = |p| projection.project_world(p).0;
    let apex = project(cone.apex);
    let mut rim = cone.rim.map(project);
    let [x, y, z] = projection.camera.rotate_vec(cone.axis);
    let side_on = z.abs() < 1e-5 && projection.camera.is_ortho();

    // A winding change marks a silhouette ray. Start with a transition
    // to keep the near and far runs continuous across the azimuth seam.
    let facing = |a: Point, b: Point| {
        let a = a - apex;
        let b = b - apex;
        a.x * b.y > a.y * b.x
    };
    let last_face = facing(rim[RIM_STEPS - 1], rim[0]);
    let split = rim
        .array_windows()
        .position(|&[a, b]| facing(a, b) != last_face);
    if let Some(i) = split {
        rim.rotate_left(i);
    }
    let near = facing(rim[0], rim[1]);
    let count = if split.is_none() {
        rim.len()
    } else {
        rim.array_windows()
            .take_while(|&&[a, b]| facing(a, b) == near)
            .count()
    };
    let (first, second) = rim.split_at(count);
    let base = rim[0] + (rim[RIM_STEPS / 2] - rim[0]) * 0.5;
    for (arc, end, front) in [
        (first, second.first().copied().unwrap_or(rim[0]), near),
        (second, rim[0], !near),
    ] {
        let Some((&start, rest)) = arc.split_first() else {
            continue;
        };
        let trace = |p: &mut canvas::path::Builder| {
            for &pt in rest {
                p.line_to(pt)
            }
            p.line_to(end);
        };
        let surface = Path::new(|p| {
            p.move_to(apex);
            p.line_to(start);
            trace(p);
            p.close()
        });
        // Fade the mantle toward its open end. A straight line joining
        // both sides of the side view would look like a physical lid.
        let opacity = if front { 0.04 } else { 0.075 };
        if apex.distance(base) > 1. {
            let fill = canvas::gradient::Linear::new(apex, base)
                .add_stop(0., shade(opacity))
                .add_stop(0.56, shade(opacity * 0.75))
                .add_stop(1., shade(0.));
            frame.fill(&surface, fill);
        }
        if !side_on {
            let path = Path::new(|p| {
                p.move_to(start);
                trace(p)
            });
            let alpha = ((z.abs() * 5.) as f32).clamp(0.12, 1.);
            if front || split.is_none() {
                guides.stroke(
                    &path,
                    Stroke::default()
                        .with_width(1.35)
                        .with_color(shade(alpha * 0.78)),
                );
            } else {
                frame.stroke(&path, dashed_stroke(shade(alpha * 0.53), 1.1, &[5., 4.]));
            }
        }
        if split.is_some() {
            frame.stroke(
                &Path::line(apex, start),
                Stroke::default().with_width(1.8).with_color(ink),
            );
        }
    }

    // The apparent outline of a sphere in perspective is the projected
    // circle of tangency from the eye, offset toward the camera.
    let sight = projection.camera.unrotate_vec([0., 0., 1.]);
    let eye = projection
        .camera_distance()
        .map(|d| add3(projection.scene.center, scale3(sight, d)));
    for contact in &cone.contacts {
        let r = contact.radius;
        let center = project(contact.center);
        let touch = project(contact.tangent);
        let outline = if let Some(eye) = eye {
            let v = sub3(eye, contact.center);
            let k = r / len3(v);
            let normal = norm3(v);
            let circle = add3(contact.center, scale3(normal, k * r));
            let radius = r * (1. - k * k).max(0.).sqrt();
            let (e, f) = orthonormal_basis(normal);
            Path::new(|p| {
                for i in 0..96 {
                    let (s, c) = (std::f64::consts::TAU * i as f64 / 96.).sin_cos();
                    let unit = add3(scale3(e, c), scale3(f, s));
                    let pt = project(add3(circle, scale3(unit, radius)));
                    if i == 0 {
                        p.move_to(pt);
                    } else {
                        p.line_to(pt);
                    }
                }
                p.close()
            })
        } else {
            Path::circle(center, (r * projection.pixels_per_angstrom(0.)) as f32)
        };
        let offset = Vector::new(0.55, 0.83) * (r * projection.pixels_per_angstrom(0.)) as f32;
        let fill = canvas::gradient::Linear::new(center - offset, center + offset)
            .add_stop(0., edge(0.23))
            .add_stop(0.4, edge(0.065))
            .add_stop(0.86, edge(0.025))
            .add_stop(1., edge(0.12));
        frame.fill(&outline, fill);
        frame.stroke(
            &outline,
            Stroke::default().with_width(1.25).with_color(edge(0.78)),
        );
        frame.stroke(
            &Path::line(center, touch),
            dashed_stroke(edge(0.9), 1.1, &[3., 3.]),
        );
        frame.stroke(
            &Path::line(apex, touch),
            dashed_stroke(shade(0.86), 1.1, &[5., 4.]),
        );
        guides.fill(&Path::circle(touch, 3.1), contact_ink);
        guides.stroke(
            &Path::circle(touch, 3.1),
            Stroke::default().with_width(0.95).with_color(if dark {
                Color::BLACK
            } else {
                Color::WHITE
            }),
        );
    }
    if side_on {
        let alpha = (cone.degrees() / 2.).to_radians();
        let middle = y.atan2(x);
        let radius = (projection.pixels_per_angstrom(0.) * 1.12) as f32;
        let arc = Path::new(|p| {
            for i in 0..=48 {
                let (sin, cos) = (middle - alpha + 2. * alpha * i as f64 / 48.).sin_cos();
                let pt = Point::new(apex.x + radius * cos as f32, apex.y - radius * sin as f32);
                if i == 0 {
                    p.move_to(pt);
                } else {
                    p.line_to(pt);
                }
            }
        });
        guides.stroke(&arc, Stroke::default().with_color(ink).with_width(1.35));
    }
    guides.stroke(
        &Path::circle(apex, 3.),
        Stroke::default().with_width(1.5).with_color(ink),
    );
    let label = if cone.minimum.is_some() {
        format!("Minimum {:.1}°", cone.degrees())
    } else {
        format!("θ {:.1}°", cone.degrees())
    };
    let width = ghost_tag_width(&label);
    let size = guides.size();
    let area = super::super::fit_area(size);
    let top = rim.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let right = rim.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
    if top < size.height && right > 0. && top > 0. && size.width > width + 12. {
        let pos = Point::new(
            (right - width).clamp(6., size.width - width - 6.),
            (top - 16.).max(area.y + 10.),
        );
        draw_ghost_tag(guides, pos, &label, dark);
    }
}
