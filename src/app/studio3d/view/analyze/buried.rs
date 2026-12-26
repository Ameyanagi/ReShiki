//! Buried-volume controls and an axial projection of the sampled sphere.
use super::{
    Action, Studio, muted_text, notice_surface, pill_toggle, secondary, semibold, stat_cell,
};
use crate::app::studio3d::{analyze::BuriedVolumeResult, structure::dot3};
use iced::widget::{Space, canvas, column, container, image::Handle, row, slider, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use reshiki::accessibility::{button, image, static_text};
use std::{
    cell::RefCell,
    sync::{Arc, Weak},
};

pub(super) fn card(studio: &Studio) -> Element<'_, Action> {
    let Some(volume) = studio.buried_volume_result() else {
        return Space::new().into();
    };
    let center = studio.selection.first().copied();
    let pinned = studio.buried_center_atom.is_some();
    let radius = format!("Sphere R = {:.1} Å", volume.sphere_radius_a);
    let adjust = |up: bool| {
        let (id, name, icon, step) = if up {
            (
                "studio3d-buried-increase",
                "Increase sphere radius by 0.1 Å",
                "+",
                1.,
            )
        } else {
            (
                "studio3d-buried-decrease",
                "Decrease sphere radius by 0.1 Å",
                "−",
                -1.,
            )
        };
        let next = ((volume.sphere_radius_a * 10.).round() + step) / 10.;
        button(id, name, text(icon).size(12.).center().width(14))
            .owner(studio.image_owner)
            .value(radius.clone())
            .padding([2, 5])
            .style(secondary)
            .on_press_maybe(
                (2.0..=6.0)
                    .contains(&next)
                    .then_some(Action::SetBuriedRadius(next)),
            )
    };
    let quadrant = |name: &'static str, value: f64| {
        column![
            text(name).size(10.).style(muted_text),
            text(format!("{value:.1}%")).size(12.).font(semibold()),
        ]
        .align_x(Alignment::Center)
        .spacing(1)
        .width(49)
    };
    let [nw, ne, sw, se] = volume.quadrants;
    let description = format!(
        "Buried volume at {}, radius {:.1} Å. Color shows the occupied fraction of depth. Northwest {nw:.1}%, northeast {ne:.1}%, southwest {sw:.1}%, southeast {se:.1}%.",
        volume.center_label, volume.sphere_radius_a,
    );
    let map = row![
        column![quadrant("NW", nw), quadrant("SW", sw)].spacing(48),
        canvas(DepthMap(Arc::clone(&volume)))
            .width(Length::Fill)
            .height(150),
        column![quadrant("NE", ne), quadrant("SE", se)].spacing(48),
    ]
    .align_y(Alignment::Center);
    let percentage = |name: &'static str, value: f64, color: Color| {
        let mut row = row![].align_y(Alignment::Center).spacing(5);
        if studio.show_buried_volume {
            row = row.push(container(Space::new()).width(7).height(7).style(move |_| {
                container::Style::default()
                    .background(color)
                    .border(iced::border::rounded(4))
            }));
        }
        row.push(stat_cell(name, format!("{value:.1}%")))
            .width(Length::Fill)
    };
    let result = container(
        column![
            row![
                stat_cell("Center", volume.center_label.clone()),
                percentage(
                    "Buried",
                    volume.percent_buried,
                    Color::from_rgb8(233, 152, 60)
                ),
                percentage("Free", volume.percent_free, Color::from_rgb8(75, 183, 194)),
            ]
            .spacing(8),
            image("studio3d-buried-map", description, map),
            row![
                text("Occupied depth").size(10.5).style(muted_text),
                Space::new().width(Length::Fill),
                text("0%").size(10.),
                canvas(Scale).height(7).width(Length::FillPortion(3)),
                text("100%").size(10.),
            ]
            .align_y(Alignment::Center)
            .spacing(5),
        ]
        .spacing(6),
    )
    .width(Length::Fill)
    .padding([8, 9])
    .style(notice_surface);
    column![
        row![
            text("Buried Volume (%Vbur)").size(11.5).font(semibold()),
            Space::new().width(Length::Fill),
            pill_toggle(
                studio,
                "studio3d-buried-h",
                "Include H",
                volume.include_hydrogens,
                Action::ToggleBuriedIncludeH
            ),
        ]
        .align_y(Alignment::Center)
        .spacing(5),
        row![
            static_text(
                "studio3d-buried-radius",
                radius.clone(),
                text(radius.clone()).size(11.).style(muted_text)
            ),
            Space::new().width(Length::Fill),
            button(
                "studio3d-buried-pin",
                if pinned {
                    "Unpin buried volume center and follow selection"
                } else {
                    "Pin selected atom as buried volume center"
                },
                text(if pinned {
                    "Unpin center"
                } else {
                    "Pin selected atom"
                })
                .size(10.5)
            )
            .owner(studio.image_owner)
            .padding([3, 8])
            .style(secondary)
            .on_press_maybe(if pinned {
                Some(Action::UnpinBuriedCenter)
            } else {
                center.map(Action::SetBuriedCenterAtom)
            }),
        ]
        .align_y(Alignment::Center)
        .spacing(6),
        row![
            adjust(false),
            slider(
                2.0_f64..=6.0_f64,
                volume.sphere_radius_a,
                Action::SetBuriedRadius
            )
            .step(0.1),
            adjust(true),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        row![
            pill_toggle(
                studio,
                "studio3d-buried-volume",
                "3D volume",
                studio.show_buried_volume,
                Action::ToggleBuriedVolume
            ),
            Space::new().width(Length::Fill),
            button(
                "studio3d-buried-align",
                "Show 3D volume and align view with the quadrant map",
                text("Match map").size(10.5)
            )
            .owner(studio.image_owner)
            .padding([4, 9])
            .style(secondary)
            .on_press(Action::AlignBuriedVolume),
        ]
        .align_y(Alignment::Center),
        result,
    ]
    .spacing(5)
    .into()
}

// Sequential, increasing luminance from empty (indigo) to filled (gold).
fn color(fraction: f32) -> [u8; 3] {
    let t = fraction.clamp(0., 1.) * 4.;
    let (lo, hi) = match t as u8 {
        0 => ([28, 42, 79], [39, 98, 155]),
        1 => ([39, 98, 155], [24, 157, 161]),
        2 => ([24, 157, 161], [102, 204, 154]),
        _ => ([102, 204, 154], [255, 223, 122]),
    };
    let mix = t - t.floor().min(3.);
    let channel = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * mix).round() as u8;
    [
        channel(lo[0], hi[0]),
        channel(lo[1], hi[1]),
        channel(lo[2], hi[2]),
    ]
}

struct Scale;

impl canvas::Program<Action> for Scale {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let mut gradient =
            canvas::gradient::Linear::new(Point::ORIGIN, Point::new(bounds.width, 0.));
        for t in [0., 0.25, 0.5, 0.75, 1.] {
            let [r, g, b] = color(t);
            gradient = gradient.add_stop(t, Color::from_rgb8(r, g, b));
        }
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), gradient);
        vec![frame.into_geometry()]
    }
}

struct DepthMap(Arc<BuriedVolumeResult>);

#[derive(Default)]
struct MapState {
    source: RefCell<Weak<BuriedVolumeResult>>,
    cache: canvas::Cache,
}

impl canvas::Program<Action> for DepthMap {
    type State = MapState;
    fn draw(
        &self,
        state: &MapState,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let current = Arc::downgrade(&self.0);
        if !current.ptr_eq(&state.source.borrow()) {
            state.source.replace(current);
            state.cache.clear();
        }
        vec![state.cache.draw(renderer, bounds.size(), |frame| {
            let side = bounds.width.min(bounds.height);
            let at = Point::new((bounds.width - side) * 0.5, (bounds.height - side) * 0.5);
            let rect = Rectangle::new(at, Size::new(side, side));
            let map = depth_map(&self.0);
            let handle = Handle::from_rgba(map.width(), map.height(), map.into_raw());
            frame.draw_image(rect, canvas::Image::new(handle));
        })]
    }
}

// Project the very same voxels used for %Vbur along the analysis Z axis.
// Each column has a different depth inside the sphere. Interpolate the
// occupied and total weights separately, then divide to avoid a dark rim.
fn depth_map(volume: &BuriedVolumeResult) -> image::RgbaImage {
    const N: usize = 33;
    const SIZE: u32 = 256;
    let weights = |v: f64| {
        let pos = ((v + 1.) * 0.5).clamp(0., 1.) * (N - 1) as f64;
        let i = pos as usize;
        let f = pos.fract() as f32;
        [(i, 1. - f), ((i + 1).min(N - 1), f)]
    };
    let mut grid = [[(0_f32, 0_f32); N]; N];
    let [east, north, _] = volume.axes;
    for (offset, occupied) in volume.samples() {
        let x = dot3(offset, east) / volume.sphere_radius_a;
        let y = -dot3(offset, north) / volume.sphere_radius_a;
        for (iy, wy) in weights(y) {
            for (ix, wx) in weights(x) {
                if let Some((filled, total)) = grid.get_mut(iy).and_then(|row| row.get_mut(ix)) {
                    *total += wx * wy;
                    if occupied {
                        *filled += wx * wy;
                    }
                }
            }
        }
    }

    image::RgbaImage::from_fn(SIZE, SIZE, |x, y| {
        let coord = |v: u32| (2. * f64::from(v) + 1.) / f64::from(SIZE) - 1.;
        let (x, y) = (coord(x), coord(y));
        let r2 = x * x + y * y;
        if r2 > 1. {
            return image::Rgba([0; 4]);
        }
        let (mut sum, mut depth) = (0., 0.);
        for (iy, wy) in weights(y) {
            for (ix, wx) in weights(x) {
                if let Some(&(filled, total)) = grid.get(iy).and_then(|row| row.get(ix)) {
                    sum += filled * wx * wy;
                    depth += total * wx * wy;
                }
            }
        }
        let t = if depth > 0. { sum / depth } else { 0. };
        let mut rgb = color(t);
        let grid_line = x.abs().min(y.abs()) < 0.006;
        if r2 > 0.974 || grid_line {
            let alpha = 0.57;
            rgb = rgb.map(|c| (f32::from(c) * (1. - alpha) + 255. * alpha) as u8);
        }
        if r2 < 0.0016 {
            rgb = if r2 < 0.00045 {
                [20, 30, 45]
            } else {
                [248, 252, 255]
            };
        }
        let [r, g, b] = rgb;
        image::Rgba([r, g, b, 255])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::{Structure, analyze::compute_buried_volume};

    #[test]
    fn buried_map_keeps_east_to_the_right_and_north_up() {
        let mut s = Structure::empty();
        s.add_atom("Fe", [0.; 3], None);
        s.add_atom("C", [-1.7, 1.5, 0.], None);
        let mut vb = compute_buried_volume(&s, 0, 3.5, 1.17, true).unwrap();
        vb.axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        let map = depth_map(&vb);
        let nw = map.get_pixel(66, 73);
        let se = map.get_pixel(190, 183);
        assert!(nw[1] > se[1] + 80);
        assert_eq!(se.0, [28, 42, 79, 255]);
        assert_eq!(map.get_pixel(0, 0)[3], 0);
        assert_eq!(color(1.), [255, 223, 122]);
    }
}
