//! Attached fragment previews. Geometry is independent of the open molecule and camera.
use super::{Action, FragmentCategory, control, semibold, studio_hint};
use crate::app::studio3d::structure::{FragmentKind, Structure};
use crate::appearance;
use iced::widget::canvas::{self, Frame, LineCap, LineDash, Path, Stroke, gradient};
use iced::widget::{Space, column, row, text, tooltip};
use iced::{
    Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse,
};
use reshiki::canvas_theme::{CanvasTheme, ColorTheme};
use std::cell::Cell;

const HEIGHT: f32 = 42.;

pub(super) fn picker(category: FragmentCategory, active: FragmentKind) -> Element<'static, Action> {
    let kinds = FragmentKind::for_category(category);
    let columns = if kinds.len() > 9 { 4 } else { 3 };
    let mut tray = column![
        row![
            text(active.full_label()).size(12).font(semibold()),
            Space::new().width(Length::Fill),
            text("○ Attachment")
                .size(11)
                .style(|theme: &Theme| text::Style {
                    color: Some(appearance::panel_colors(theme).selection_text),
                }),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(5);
    for chunk in kinds.chunks(columns) {
        let mut tiles = row![].spacing(5);
        for &kind in chunk {
            let selected = kind == active;
            let button = reshiki::accessibility::button(
                format!("studio3d-fragment-{kind:?}"),
                kind.full_label(),
                column![
                    canvas::Canvas::new(Thumbnail(kind))
                        .width(Length::Fill)
                        .height(HEIGHT),
                    text(kind.label()).size(11.5).width(Length::Fill).center(),
                ]
                .spacing(1),
            )
            .checked(selected)
            .padding([4, 3])
            .width(Length::Fill)
            .style(move |theme, status| {
                let mut style = control(selected)(theme, status);
                if !selected {
                    let colors = appearance::panel_colors(theme);
                    style.background.get_or_insert(colors.raised.into());
                    style.border.color = colors.border;
                }
                style
            })
            .on_press(Action::SelectFragmentKind(kind));
            tiles = tiles.push(studio_hint(
                button,
                kind.full_label(),
                tooltip::Position::Top,
            ));
        }
        for _ in chunk.len()..columns {
            tiles = tiles.push(Space::new().width(Length::Fill));
        }
        tray = tray.push(tiles);
    }
    tray.into()
}

struct Thumbnail(FragmentKind);

#[derive(Default)]
struct State {
    cache: canvas::Cache,
    key: Cell<Option<(FragmentKind, bool, Color)>>,
}

impl canvas::Program<Action> for Thumbnail {
    type State = State;

    fn draw(
        &self,
        state: &State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        // A category switch reuses canvas slots. The cache tracks size itself.
        let dark = appearance::is_dark(theme);
        let accent = theme.palette().primary;
        let key = Some((self.0, dark, accent));
        if state.key.replace(key) != key {
            state.cache.clear();
        }
        vec![state.cache.draw(renderer, bounds.size(), |frame| {
            Preview::new(self.0, frame.size()).draw(frame, dark, accent);
        })]
    }
}

struct Preview {
    attachment: Point,
    contacts: Vec<Point>,
    atoms: Vec<(&'static str, Point)>,
    bonds: Vec<(Point, Point, u8)>,
    radius: f32,
}

impl Preview {
    fn new(kind: FragmentKind, size: Size) -> Self {
        // A single parent at the origin gives +X as the attachment axis.
        // Use the attached plan so the free molecule's capping H is absent.
        let mut host = Structure::empty();
        let parent = host.add_atom(
            if kind.category() == FragmentCategory::Ligands {
                "Fe"
            } else {
                "C"
            },
            [0.; 3],
            None,
        );
        let plan = host.fragment_plan(Some(parent), kind);
        let show_h = plan.atoms.iter().filter(|(s, _)| *s != "H").count() == 1
            || matches!(kind, FragmentKind::Carboxyl | FragmentKind::Aldehyde);
        let project = |[x, y, z]: [f64; 3]| {
            let (x, y) = (x as f32, -y as f32);
            let z = -z as f32;
            let (x, y) = match kind {
                // Look between two of the three outer atoms, not along a bond.
                FragmentKind::Methyl
                | FragmentKind::TertButyl
                | FragmentKind::Trifluoromethyl
                | FragmentKind::Ammonia
                | FragmentKind::PMe3 => {
                    (0.866 * x - 0.5 * (0.5 * y + 0.866 * z), 0.866 * y - 0.5 * z)
                }
                FragmentKind::Cp => (0.8 * x - 0.6 * z, y),
                FragmentKind::Bipy => (y, -x),
                FragmentKind::Naphthyl => (0.866 * x - 0.5 * y, 0.5 * x + 0.866 * y),
                FragmentKind::Indolyl => (0.5 * x - 0.866 * y, 0.866 * x + 0.5 * y),
                _ => (x, y),
            };
            Point::new(x, y)
        };
        let mut points: Vec<_> = plan
            .atoms
            .iter()
            .map(|&(element, xyz)| (show_h || element != "H").then(|| project(xyz)))
            .collect();
        let mut lo = project(plan.parent_pos);
        let mut hi = lo;
        for p in points.iter().flatten() {
            lo.x = lo.x.min(p.x);
            lo.y = lo.y.min(p.y);
            hi.x = hi.x.max(p.x);
            hi.y = hi.y.max(p.y);
        }
        let scale = ((size.width - 12.) / (hi.x - lo.x).max(0.1))
            .min((size.height - 12.) / (hi.y - lo.y).max(0.1))
            .clamp(0., 18.);
        let fit = |p: Point| {
            Point::new(
                size.width * 0.5 + (p.x - (lo.x + hi.x) * 0.5) * scale,
                size.height * 0.5 + (p.y - (lo.y + hi.y) * 0.5) * scale,
            )
        };
        for p in points.iter_mut().flatten() {
            *p = fit(*p);
        }
        let site = |i: usize| points.get(i).copied().flatten();
        let contacts = if kind == FragmentKind::Cp {
            // The metal coordinates the whole ring through its centroid.
            vec![fit(project(plan.center))]
        } else {
            plan.contacts.iter().filter_map(|&i| site(i)).collect()
        };
        let bonds = plan
            .bonds
            .iter()
            .filter_map(|&(i, j, order)| Some((site(i)?, site(j)?, order)))
            .collect();
        let atoms = plan
            .atoms
            .iter()
            .zip(points)
            .filter_map(|(&(s, _), p)| Some((s, p?)))
            .collect();
        Self {
            attachment: fit(project(plan.parent_pos)),
            contacts,
            atoms,
            bonds,
            radius: (scale * 0.30).clamp(2.1, 5.),
        }
    }

    fn draw(&self, frame: &mut Frame, dark: bool, accent: Color) {
        let stroke = Stroke::default().with_line_cap(LineCap::Round);
        let connector = Stroke {
            line_dash: LineDash {
                segments: &[2., 3.],
                offset: 0,
            },
            ..stroke.with_color(accent).with_width(1.6)
        };
        for &p in &self.contacts {
            let d = p - self.attachment;
            let start = self.attachment + d * (4. / d.x.hypot(d.y).max(4.));
            frame.stroke(&Path::line(start, p), connector);
        }
        frame.stroke(
            &Path::circle(self.attachment, 3.),
            stroke.with_color(accent).with_width(1.8),
        );
        let ink = appearance::color(dark, Color::from_rgb8(106, 118, 135));
        for &(a, b, order) in &self.bonds {
            let d = b - a;
            let normal = Vector::new(-d.y, d.x) * (1. / d.x.hypot(d.y).max(1.));
            let rails = if matches!(order, 2 | 3) { order } else { 1 };
            let width = if rails == 1 { 0.52 } else { 0.34 };
            for n in 0..rails {
                let offset = normal
                    * ((f32::from(n) - f32::from(rails - 1) * 0.5)
                        * (self.radius * 0.82).max(2.25));
                frame.stroke(
                    &Path::line(a + offset, b + offset),
                    stroke
                        .with_color(ink)
                        .with_width((self.radius * width).max(1.)),
                );
            }
        }
        for &(element, p) in &self.atoms {
            let r = if element == "H" {
                self.radius * 0.65
            } else {
                self.radius
            };
            let rgb = match element {
                "C" if dark => [163, 177, 195],
                "C" => [66, 78, 95],
                "H" => [238, 243, 248],
                "O" => [228, 68, 63],
                "N" => [57, 116, 222],
                "F" => [75, 177, 98],
                _ => ColorTheme::Jmol
                    .element_swatch(element, CanvasTheme::Light)
                    .unwrap_or([149, 119, 206]),
            };
            let light = Vector::new(r * 0.6, r * 0.8);
            let shaded = gradient::Linear::new(p - light, p + light)
                .add_stop(0., appearance::from_rgb(rgb.map(|c| c + (255 - c) / 2)))
                .add_stop(0.47, appearance::from_rgb(rgb))
                .add_stop(1., appearance::from_rgb(rgb.map(|c| c - c / 3)));
            let ball = Path::circle(p, r);
            frame.fill(&ball, shaded);
            if element == "H" && !dark {
                frame.stroke(&ball, stroke.with_color(ink).with_width(0.8));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_templates_fit_narrow_tiles_and_leave_the_marker_clear() {
        for category in FragmentCategory::ALL {
            for &kind in FragmentKind::for_category(category) {
                let preview = Preview::new(kind, Size::new(64., HEIGHT));
                let inside = |p: Point, r: f32| {
                    (r..=64. - r).contains(&p.x) && (r..=HEIGHT - r).contains(&p.y)
                };
                assert!(inside(preview.attachment, 4.), "{kind:?}");
                assert!(!preview.contacts.is_empty(), "{kind:?}");
                assert!(!preview.atoms.is_empty(), "{kind:?}");
                for &(_, p) in &preview.atoms {
                    assert!(inside(p, preview.radius), "{kind:?}");
                    assert!(
                        p.distance(preview.attachment) > 4. + preview.radius,
                        "{kind:?}"
                    );
                }
                for &(a, b, _) in &preview.bonds {
                    assert!(a.distance(b) > 2. * preview.radius, "{kind:?}");
                }
            }
        }
    }

    #[test]
    fn previews_keep_substitution_sites_multiple_bonds_and_ligand_contacts() {
        let preview = |kind| Preview::new(kind, Size::new(90., HEIGHT));
        let methyl = preview(FragmentKind::Methyl);
        assert_eq!(methyl.atoms.len(), 4);
        assert_eq!(methyl.bonds.len(), 3);
        assert_eq!(methyl.contacts, [methyl.atoms[0].1]);
        for (_, p) in &methyl.atoms[1..] {
            assert_eq!(methyl.atoms.iter().filter(|(_, q)| p == q).count(), 1);
        }
        let phenyl = preview(FragmentKind::Phenyl);
        assert_eq!(phenyl.atoms.len(), 6);
        assert_eq!(phenyl.bonds.iter().filter(|b| b.2 == 2).count(), 3);
        assert_eq!(preview(FragmentKind::Cyano).bonds[0].2, 3);
        let bipy = preview(FragmentKind::Bipy);
        let nitrogen: Vec<_> = bipy
            .atoms
            .iter()
            .filter_map(|&(s, p)| (s == "N").then_some(p))
            .collect();
        assert_eq!(bipy.contacts, nitrogen);
        assert_eq!(bipy.contacts.len(), 2);
        let cp = preview(FragmentKind::Cp);
        assert_eq!(cp.contacts.len(), 1);
        assert!(cp.atoms.iter().all(|&(_, p)| p != cp.contacts[0]));
    }
}
