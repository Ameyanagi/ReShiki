//! Nanoparticle controls and fixed, small examples for the shape gallery.
use super::studio_hint;
use crate::app::studio3d::{
    Action,
    icons::{StudioGlyph, StudioIcon},
    particles::{Builder, Edit, PRESETS, Shape, SpacingSource, TABLE_ID},
};
use crate::app::workspace::{control, error_text, muted_text};
use crate::appearance::{self, primary};
use iced::widget::canvas::{self, Geometry, Path, Stroke};
use iced::widget::{column, row, text, tooltip};
use iced::{Color, Element, Length, Rectangle, Renderer, Theme, Vector, mouse};
use reshiki::accessibility::{button, text_input};

pub(super) fn builder<'a>(
    builder: &'a Builder,
    owner: u64,
    opener: Option<&'static str>,
) -> Element<'a, Action> {
    use Shape::*;
    let mut panel = column![text(builder.shape.title()).size(12)].spacing(6);
    for choices in [
        &[(Fcc, "FCC cut"), (Bcc, "BCC cut"), (Hcp, "HCP cut")][..],
        &[
            (Cuboctahedron, "Cuboctahedron"),
            (TruncatedOctahedron, "Trunc. octahedron"),
        ],
        &[
            (Icosahedron, "Icosahedron"),
            (TruncatedIcosahedron, "Hollow cage"),
        ],
    ] {
        let mut tiles = row![].spacing(5);
        for &(shape, label) in choices {
            let active = shape == builder.shape;
            let tile = button(
                format!("studio3d-particle-{shape:?}"),
                shape.title(),
                column![
                    canvas::Canvas::new(Tile(shape))
                        .width(Length::Fill)
                        .height(42.),
                    text(label).size(11).width(Length::Fill).center(),
                ],
            )
            .owner(owner)
            .checked(active)
            .padding([3, 2])
            .width(Length::Fill)
            .style(move |theme, status| {
                let mut style = control(active)(theme, status);
                if !active {
                    let colors = appearance::panel_colors(theme);
                    style.background.get_or_insert(colors.raised.into());
                    style.border.color = colors.border;
                }
                style
            })
            .on_press(Action::EditParticle(Edit::Shape(shape)));
            tiles = tiles.push(studio_hint(tile, shape.title(), tooltip::Position::Top));
        }
        panel = panel.push(tiles);
    }
    let note = match builder.shape {
        Fcc | Bcc | Hcp => "Cut a sphere from an ideal lattice around a central atom.",
        Cuboctahedron => "Filled FCC cluster with complete shells around a central atom.",
        TruncatedOctahedron => "Filled FCC cluster. Count neighbor intervals along each edge.",
        Icosahedron => {
            "Strained Mackay shells. Surface edge steps are 5.15% longer than radial steps."
        }
        TruncatedIcosahedron => "Hollow 60-site cage. Carbon gives C₆₀ with 30 double bonds.",
    };
    panel = panel.push(text(note).style(muted_text).size(11));
    let expanded = opener == Some(TABLE_ID);
    let table = button(
        TABLE_ID,
        "Choose nanoparticle element from the periodic table, all 118 elements",
        row![
            canvas::Canvas::new(StudioGlyph {
                icon: StudioIcon::PeriodicTable,
                active: expanded,
            })
            .width(14)
            .height(14),
            text("Periodic table…").size(11)
        ]
        .spacing(4)
        .align_y(iced::Alignment::Center),
    )
    .owner(owner)
    .expanded(expanded)
    .padding([4, 5])
    .width(112)
    .style(move |theme, status| {
        if expanded {
            control(true)(theme, status)
        } else {
            appearance::outline(theme, status)
        }
    })
    .on_press(Action::SetPeriodicPicker((!expanded).then_some(TABLE_ID)));
    let mut presets = row![table].spacing(4);
    for (element, spacing) in PRESETS {
        let active = builder.element == element && builder.spacing == spacing;
        let label = format!("{element} · {spacing} Å");
        let preset = button(
            format!("studio3d-particle-preset-{element}"),
            label.clone(),
            text(element).size(11).width(Length::Fill).center(),
        )
        .owner(owner)
        .checked(active)
        .padding([4, 1])
        .width(Length::Fill)
        .style(control(active))
        .on_press(Action::EditParticle(Edit::Preset(element, spacing)));
        presets = presets.push(studio_hint(preset, label, tooltip::Position::Top));
    }
    let field = |id: &'static str, label: &'static str, value: &str, edit: fn(String) -> Edit| {
        column![
            text(label).size(10.5).style(muted_text),
            text_input(format!("studio3d-particle-{id}"), label, "", value)
                .owner(owner)
                .on_input(move |value| Action::EditParticle(edit(value)))
                .style(appearance::input_style)
                .size(11.5)
                .padding(5)
        ]
        .spacing(3)
        .width(Length::Fill)
    };
    let mut fields = row![
        field("element", "Element", &builder.element, Edit::Element),
        field("spacing", "Nearest (Å)", &builder.spacing, Edit::Spacing),
    ]
    .spacing(6);
    fields = match builder.shape {
        Fcc | Bcc | Hcp => {
            fields.push(field("radius", "Radius (Å)", &builder.radius, Edit::Radius))
        }
        TruncatedIcosahedron => fields,
        _ => {
            let label = if builder.shape == TruncatedOctahedron {
                "Edge steps"
            } else {
                "Shells"
            };
            fields.push(field("shells", label, &builder.shells, Edit::Shells))
        }
    };
    let spacing = match builder.spacing_source {
        SpacingSource::Example => "",
        SpacingSource::CovalentRadii => " · Covalent estimate",
        SpacingSource::Manual => " · Custom spacing",
    };
    let preview = builder.preview();
    panel = panel.push(presets).push(fields);
    panel = match preview {
        Ok(particle) => panel.push(studio_hint(
            text(format!(
                "{} · {} atoms · Ø {:.2} Å{spacing}",
                particle.element,
                particle.sites.positions.len(),
                2. * particle.sites.radius
            ))
            .size(12),
            match builder.spacing_source {
                SpacingSource::CovalentRadii => "Spacing uses two covalent radii. Check the distance for your material.",
                SpacingSource::Manual => "Your distance stays fixed when changing the element. Choose a preset to reset it.",
                SpacingSource::Example => "Diameter is twice the largest atom-center radius.",
            },
            tooltip::Position::Top,
        )),
        Err(reason) => panel.push(text(reason).size(11).style(error_text)),
    };
    panel
        .push(
            button(
                "studio3d-particle-create",
                "Create nanoparticle in a new tab",
                text("Create in new tab")
                    .size(12)
                    .width(Length::Fill)
                    .center(),
            )
            .owner(owner)
            .style(primary)
            .width(Length::Fill)
            .padding([6, 8])
            .on_press_maybe(preview.is_ok().then_some(Action::CreateNanoparticle)),
        )
        .into()
}

struct Tile(Shape);

#[derive(Default)]
struct TileState {
    cache: canvas::Cache,
    key: std::cell::Cell<Option<(Shape, Color, bool)>>,
}

impl canvas::Program<Action> for Tile {
    type State = TileState;

    fn draw(
        &self,
        state: &Self::State,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let accent = theme.palette().primary;
        let dark = appearance::is_dark(theme);
        let key = Some((self.0, accent, dark));
        if state.key.replace(key) != key {
            state.cache.clear();
        }
        vec![state.cache.draw(renderer, bounds.size(), |frame| {
            // At most 60 sites, independent of the requested particle size.
            let n = if self.0 == Shape::TruncatedOctahedron {
                1
            } else {
                2
            };
            let Ok(sites) = self.0.generate(1., 1.85, n) else {
                return;
            };
            let scale =
                (frame.width().min(frame.height()) - 2.).max(1.) / (2. * sites.radius as f32 + 1.);
            let (sy, cy) = 0.43_f32.sin_cos();
            let (sx, cx) = 0.35_f32.sin_cos();
            let mut points = sites
                .positions
                .iter()
                .map(|&p| {
                    let [x, y, z] = p.map(|v| v as f32);
                    let v = x * sy + y * cy;
                    let pos =
                        frame.center() + Vector::new(x * cy - y * sy, v * sx - z * cx) * scale;
                    (pos, (v * cx + z * sx) / sites.radius as f32)
                })
                .collect::<Vec<_>>();
            let cage = self.0 == Shape::TruncatedIcosahedron;
            if cage {
                let stroke = Stroke::default().with_color(accent).with_width(0.85);
                for (i, j) in sites.cage_edges(1.) {
                    if let (Some(a), Some(b)) = (points.get(i), points.get(j)) {
                        frame.stroke(&Path::line(a.0, b.0), stroke);
                    }
                }
            }
            let r = scale * if cage { 0.2 } else { 0.47 };
            let edge = if dark { Color::BLACK } else { Color::WHITE };
            points.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (pos, depth) in points {
                let disk = Path::circle(pos, r);
                frame.fill(
                    &disk,
                    Color {
                        a: 0.75 + 0.25 * depth,
                        ..accent
                    },
                );
                frame.stroke(&disk, Stroke::default().with_color(edge).with_width(0.55));
                if !cage {
                    frame.fill(
                        &Path::circle(pos - Vector::new(r * 0.26, r * 0.26), r * 0.36),
                        Color {
                            a: 0.40,
                            ..Color::WHITE
                        },
                    );
                }
            }
        })]
    }
}
