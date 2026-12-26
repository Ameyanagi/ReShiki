//! Buried-volume controls and an axial projection of the sampled sphere.
use super::{
    Action, Studio, muted_text, notice_surface, pill_toggle, secondary, semibold, stat_cell,
};
use crate::app::studio3d::analyze::BuriedVolumeResult;
use iced::widget::{Space, canvas, column, container, image::Handle, row, slider, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use reshiki::accessibility::{button, image, static_text};
use reshiki_buried_volume::color;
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
    let [nw, ne, sw, se] = volume.grid.quadrants;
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
                Action::SlideBuriedRadius
            )
            .step(0.1)
            .on_release(Action::EndSliderDrag),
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
    image: RefCell<Option<(Weak<BuriedVolumeResult>, Handle)>>,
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
        // A resized inspector needs the same map at a different scale.
        let mut cached = state.image.borrow_mut();
        let current = Arc::downgrade(&self.0);
        if cached
            .as_ref()
            .is_some_and(|(source, _)| !source.ptr_eq(&current))
        {
            *cached = None;
        }
        let (_, handle) = cached.get_or_insert_with(|| {
            let map = self.0.grid.depth_map();
            (
                current,
                Handle::from_rgba(map.width(), map.height(), map.into_raw()),
            )
        });
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let side = bounds.width.min(bounds.height);
        let at = Point::new((bounds.width - side) * 0.5, (bounds.height - side) * 0.5);
        let rect = Rectangle::new(at, Size::new(side, side));
        frame.draw_image(rect, canvas::Image::new(handle.clone()));
        vec![frame.into_geometry()]
    }
}
