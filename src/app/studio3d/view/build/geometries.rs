//! Visual 3D coordination-geometry tiles for Element & organometallic building.
use super::{Action, control, studio_hint};
use crate::app::studio3d::structure::ElementGeometry;
use crate::appearance;
use iced::widget::canvas::{self, Frame, Geometry, LineCap, Path, Stroke, gradient};
use iced::widget::{Space, column, row, tooltip};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use std::cell::Cell;

const TILE_HEIGHT: f32 = 38.;

pub(super) fn picker(
    element: &str,
    active: ElementGeometry,
    options: &'static [ElementGeometry],
) -> Element<'static, Action> {
    let rgb = ColorTheme::Jmol
        .element_swatch(element, CanvasTheme::Light)
        .unwrap_or([128, 140, 156]);
    let double_terminal = matches!(element, "O" | "S");
    let cols = if options.len() > 5 {
        options.len().div_ceil(2)
    } else {
        options.len().max(1)
    };
    let mut rows = column![].spacing(4);
    for chunk in options.chunks(cols) {
        let mut r = row![].spacing(4);
        for &geom in chunk {
            let selected = geom == active;
            let btn = reshiki::accessibility::button(
                format!("studio3d-geom-{geom:?}"),
                geom.full_label(),
                canvas::Canvas::new(GeometryTile {
                    geom,
                    center_rgb: rgb,
                    double_terminal,
                })
                .width(Length::Fill)
                .height(TILE_HEIGHT),
            )
            .checked(selected)
            .width(Length::Fill)
            .padding([3, 3])
            .style(move |theme, status| {
                let mut style = control(selected)(theme, status);
                if !selected {
                    let colors = appearance::panel_colors(theme);
                    style.background.get_or_insert(colors.raised.into());
                    style.border.color = colors.border;
                }
                style
            })
            .on_press(Action::SetElementGeometry(geom));
            r = r.push(studio_hint(btn, geom.full_label(), tooltip::Position::Top));
        }
        for _ in chunk.len()..cols {
            r = r.push(Space::new().width(Length::Fill));
        }
        rows = rows.push(r);
    }
    rows.into()
}

struct GeometryTile {
    geom: ElementGeometry,
    center_rgb: [u8; 3],
    double_terminal: bool,
}

type TileKey = (ElementGeometry, [u8; 3], bool, bool, Color);

#[derive(Default)]
struct TileState {
    cache: canvas::Cache,
    key: Cell<Option<TileKey>>,
}

impl canvas::Program<Action> for GeometryTile {
    type State = TileState;

    fn draw(
        &self,
        state: &TileState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let dark = appearance::is_dark(theme);
        let accent = theme.palette().primary;
        let key = Some((
            self.geom,
            self.center_rgb,
            self.double_terminal,
            dark,
            accent,
        ));
        if state.key.replace(key) != key {
            state.cache.clear();
        }
        vec![state.cache.draw(renderer, bounds.size(), |frame| {
            draw_geometry(
                frame,
                self.geom,
                self.center_rgb,
                self.double_terminal,
                dark,
                accent,
            );
        })]
    }
}

/// Canonical textbook 3D ligand unit vectors (with Y up, X right, Z toward viewer)
/// and optional equatorial/basal ring polygons to visually clarify planar vs 3D polyhedra.
struct GeometryDiagram {
    ligands: Vec<[f32; 3]>,
    planes: Vec<Vec<usize>>,
}

fn canonical_diagram(geom: ElementGeometry) -> GeometryDiagram {
    let norm = |[x, y, z]: [f32; 3]| -> [f32; 3] {
        let l = (x * x + y * y + z * z).sqrt().max(1e-6);
        [x / l, y / l, z / l]
    };
    let ring = |n: usize, y: f32, r: f32, phase_deg: f32| -> Vec<[f32; 3]> {
        (0..n)
            .map(|k| {
                let a = phase_deg.to_radians() + (k as f32) * std::f32::consts::TAU / (n as f32);
                norm([r * a.cos(), y, r * a.sin()])
            })
            .collect()
    };
    match geom {
        ElementGeometry::Bare => GeometryDiagram {
            ligands: vec![],
            planes: vec![],
        },
        ElementGeometry::Terminal => GeometryDiagram {
            ligands: vec![[1., 0., 0.]],
            planes: vec![],
        },
        ElementGeometry::Linear => GeometryDiagram {
            ligands: vec![[-1., 0., 0.], [1., 0., 0.]],
            planes: vec![],
        },
        ElementGeometry::Bent => {
            let half = (104.5_f32 * 0.5).to_radians();
            GeometryDiagram {
                ligands: vec![
                    [-half.sin(), -half.cos(), 0.],
                    [half.sin(), -half.cos(), 0.],
                ],
                planes: vec![],
            }
        }
        ElementGeometry::TrigonalPlanar => {
            let ligands = vec![
                [0., 1., 0.],
                [0.866_025_4, -0.5, 0.],
                [-0.866_025_4, -0.5, 0.],
            ];
            GeometryDiagram {
                ligands,
                planes: vec![vec![0, 1, 2]],
            }
        }
        ElementGeometry::TrigonalPyramidal => {
            let ligands = ring(3, -0.42, 0.91, 25.);
            GeometryDiagram {
                ligands,
                planes: vec![vec![0, 1, 2]],
            }
        }
        ElementGeometry::Tetrahedral => {
            let mut ligands = vec![[0., 1., 0.]];
            ligands.extend(ring(3, -1. / 3., (8.0_f32 / 9.0).sqrt(), 25.));
            GeometryDiagram {
                ligands,
                planes: vec![],
            }
        }
        ElementGeometry::SquarePlanar => {
            let ligands = ring(4, 0., 1., 32.);
            GeometryDiagram {
                ligands,
                planes: vec![vec![0, 1, 2, 3]],
            }
        }
        ElementGeometry::SeeSaw => GeometryDiagram {
            ligands: vec![
                [0., 1., 0.],
                [0., -1., 0.],
                norm([0.50, 0., 0.866_025_4]),
                norm([0.50, 0., -0.866_025_4]),
            ],
            planes: vec![],
        },
        ElementGeometry::TrigonalBipyramidal => {
            let mut ligands = vec![[0., 1., 0.], [0., -1., 0.]];
            ligands.extend(ring(3, 0., 1., 22.));
            GeometryDiagram {
                ligands,
                planes: vec![vec![2, 3, 4]],
            }
        }
        ElementGeometry::SquarePyramidal => {
            let mut ligands = vec![[0., 1., 0.]];
            ligands.extend(ring(4, -0.22, 0.975, 32.));
            GeometryDiagram {
                ligands,
                planes: vec![vec![1, 2, 3, 4]],
            }
        }
        ElementGeometry::Octahedral => {
            let mut ligands = vec![[0., 1., 0.], [0., -1., 0.]];
            ligands.extend(ring(4, 0., 1., 32.));
            GeometryDiagram {
                ligands,
                planes: vec![vec![2, 3, 4, 5]],
            }
        }
        ElementGeometry::PentagonalBipyramidal => {
            let mut ligands = vec![[0., 1., 0.], [0., -1., 0.]];
            ligands.extend(ring(5, 0., 1., 18.));
            GeometryDiagram {
                ligands,
                planes: vec![vec![2, 3, 4, 5, 6]],
            }
        }
        ElementGeometry::SquareAntiprismatic => {
            let c = (1.0_f32 / (1.0 + 2.0 * 2.0_f32.sqrt())).sqrt();
            let s = (1.0 - c * c).sqrt();
            let mut ligands = ring(4, c, s, 20.);
            ligands.extend(ring(4, -c, s, 65.));
            GeometryDiagram {
                ligands,
                planes: vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]],
            }
        }
    }
}

fn project(v: [f32; 3], geom: ElementGeometry, size: Size) -> (Point, f32) {
    // Tilt down slightly so equatorial planes (SqPl, TBP, SqPyr, Oct, PBP, SqAP) read clearly in 3D.
    let (pitch_deg, yaw_deg): (f32, f32) = match geom {
        ElementGeometry::Bare
        | ElementGeometry::Terminal
        | ElementGeometry::Linear
        | ElementGeometry::Bent => (0., 0.),
        ElementGeometry::TrigonalPlanar => (14., 0.),
        ElementGeometry::SquarePlanar => (28., 6.),
        ElementGeometry::SquareAntiprismatic => (20., 8.),
        ElementGeometry::SeeSaw => (16., -24.),
        _ => (20., 10.),
    };
    let (sy, cy) = yaw_deg.to_radians().sin_cos();
    let x1 = cy * v[0] + sy * v[2];
    let z1 = -sy * v[0] + cy * v[2];
    let (sp, cp) = pitch_deg.to_radians().sin_cos();
    let y2 = cp * v[1] - sp * z1;
    let z2 = sp * v[1] + cp * z1;

    let arm = (size.width.min(size.height) * 0.36).clamp(8.5, 14.5);
    let persp = 1. / (1. - z2 * 0.16);
    let cx = size.width * 0.5;
    let cy_px = match geom {
        ElementGeometry::Bent => size.height * 0.40,
        ElementGeometry::TrigonalPyramidal => size.height * 0.44,
        _ => size.height * 0.5,
    };
    (
        Point::new(cx + x1 * arm * persp, cy_px - y2 * arm * persp),
        z2,
    )
}

fn draw_shaded_ball(frame: &mut Frame, p: Point, r: f32, rgb: [u8; 3], rim_color: Option<Color>) {
    let light = Vector::new(r * 0.55, r * 0.72);
    let shaded = gradient::Linear::new(p - light, p + light)
        .add_stop(0., appearance::from_rgb(rgb.map(|c| c + (255 - c) / 2)))
        .add_stop(0.48, appearance::from_rgb(rgb))
        .add_stop(1., appearance::from_rgb(rgb.map(|c| c - c / 3)));
    let ball = Path::circle(p, r);
    frame.fill(&ball, shaded);
    if let Some(color) = rim_color {
        frame.stroke(&ball, Stroke::default().with_color(color).with_width(0.8));
    }
}

fn draw_geometry(
    frame: &mut Frame,
    geom: ElementGeometry,
    center_rgb: [u8; 3],
    double_terminal: bool,
    dark: bool,
    accent: Color,
) {
    let size = frame.size();
    let diagram = canonical_diagram(geom);
    let (center_pt, _) = project([0., 0., 0.], geom, size);
    let projected: Vec<(Point, f32)> = diagram
        .ligands
        .iter()
        .map(|&v| project(v, geom, size))
        .collect();

    // Subtle translucent plane guide clarifies square planar, square pyramidal, octahedral, bipyramidal.
    for poly in &diagram.planes {
        let pts: Vec<Point> = poly
            .iter()
            .filter_map(|&idx| projected.get(idx).map(|&(p, _)| p))
            .collect();
        if pts.len() >= 3 {
            let path = Path::new(|b| {
                if let Some((&first, rest)) = pts.split_first() {
                    b.move_to(first);
                    for &pt in rest {
                        b.line_to(pt);
                    }
                    b.close();
                }
            });
            frame.fill(&path, Color { a: 0.11, ..accent });
            frame.stroke(
                &path,
                Stroke::default()
                    .with_color(Color { a: 0.34, ..accent })
                    .with_width(0.85),
            );
        }
    }

    let stick_color = if dark {
        Color::from_rgb8(176, 188, 204)
    } else {
        Color::from_rgb8(86, 98, 114)
    };
    let stick_back = Color {
        a: 0.58,
        ..stick_color
    };
    let ligand_rgb = if dark {
        [226, 232, 240]
    } else {
        [242, 246, 250]
    };
    let ligand_rim = Some(if dark {
        Color::from_rgba8(148, 163, 184, 0.7)
    } else {
        Color::from_rgba8(71, 85, 105, 0.65)
    });
    let center_r = if geom == ElementGeometry::Bare {
        (size.height * 0.22).clamp(6.0, 8.5)
    } else {
        (size.height * 0.145).clamp(4.2, 5.8)
    };
    let ligand_r = (center_r * 0.54).clamp(2.3, 3.2);

    // Painter's order: ligands behind center -> center ball -> ligands in front of center.
    let mut ordered: Vec<(usize, Point, f32)> = projected
        .iter()
        .enumerate()
        .map(|(i, &(p, z))| (i, p, z))
        .collect();
    ordered.sort_by(|a, b| a.2.total_cmp(&b.2));

    let draw_bond = |frame: &mut Frame, to: Point, z: f32| {
        let color = if z < -0.15 { stick_back } else { stick_color };
        let width = if z < -0.15 { 1.35 } else { 1.85 };
        let stroke = Stroke::default()
            .with_color(color)
            .with_width(width)
            .with_line_cap(LineCap::Round);
        if geom == ElementGeometry::Terminal && double_terminal {
            let d = to - center_pt;
            let len = d.x.hypot(d.y).max(1.);
            let n = Vector::new(-d.y / len, d.x / len) * 1.7;
            frame.stroke(&Path::line(center_pt + n, to + n), stroke);
            frame.stroke(&Path::line(center_pt - n, to - n), stroke);
        } else {
            frame.stroke(&Path::line(center_pt, to), stroke);
        }
    };

    let mut drew_center = false;
    for &(_, p, z) in &ordered {
        if !drew_center && z >= 0. {
            draw_shaded_ball(frame, center_pt, center_r, center_rgb, None);
            drew_center = true;
        }
        draw_bond(frame, p, z);
        draw_shaded_ball(frame, p, ligand_r * (1. + z * 0.12), ligand_rgb, ligand_rim);
    }
    if !drew_center {
        draw_shaded_ball(frame, center_pt, center_r, center_rgb, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_element_geometry_projects_all_ligands_inside_tile() {
        let size = Size::new(56., TILE_HEIGHT);
        for geom in [
            ElementGeometry::Bare,
            ElementGeometry::Terminal,
            ElementGeometry::Linear,
            ElementGeometry::Bent,
            ElementGeometry::TrigonalPlanar,
            ElementGeometry::TrigonalPyramidal,
            ElementGeometry::Tetrahedral,
            ElementGeometry::SquarePlanar,
            ElementGeometry::SeeSaw,
            ElementGeometry::TrigonalBipyramidal,
            ElementGeometry::SquarePyramidal,
            ElementGeometry::Octahedral,
            ElementGeometry::PentagonalBipyramidal,
            ElementGeometry::SquareAntiprismatic,
        ] {
            let diagram = canonical_diagram(geom);
            assert_eq!(diagram.ligands.len(), geom.coordination(), "{geom:?}");
            for &v in &diagram.ligands {
                let (p, _) = project(v, geom, size);
                assert!(
                    (2.0..=size.width - 2.0).contains(&p.x)
                        && (2.0..=size.height - 2.0).contains(&p.y),
                    "{geom:?} ligand {p:?} outside {size:?}"
                );
            }
        }
    }
}
