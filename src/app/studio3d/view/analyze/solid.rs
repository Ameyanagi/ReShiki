//! Two equal-area hemispheres share a camera frame and a single analysis.
use super::{Action, Studio, muted_text, notice_surface, pill_toggle, secondary, stat_cell};
use crate::app::studio3d::{solid::SolidAngle, structure::dot3};
use iced::widget::{Space, canvas, column, container, image::Handle, row, text};
use iced::{Alignment, Color, Element, Length, Rectangle, Renderer, Theme, mouse};
use reshiki::accessibility::{button, image, static_text};
use std::{
    cell::RefCell,
    sync::{Arc, Weak},
};

pub(super) fn card<'a>(studio: &'a Studio, center: &str, scope: &str) -> Element<'a, Action> {
    let angle = match studio.solid_angle_result() {
        Ok(result) => result,
        Err(reason) => {
            return static_text(
                "studio3d-solid-hint",
                reason.clone(),
                text(reason).size(11.).style(muted_text),
            );
        }
    };
    let coverage = &angle.coverage;
    let blocked = 100. * coverage.fraction();
    let open = 100. - blocked;
    let description = format!(
        "Solid angle at {center}, {:.3} steradians. {blocked:.1}% blocked, {open:.1}% open. Equal-area views of front and back. {scope}",
        coverage.steradians
    );
    let align = |back: bool| {
        let (id, label) = if back {
            ("studio3d-solid-back", "View back")
        } else {
            ("studio3d-solid-front", "View front")
        };
        button(
            id,
            label,
            text(label).size(10.5).width(Length::Fill).center(),
        )
        .owner(studio.image_owner)
        .width(Length::Fill)
        .padding([4, 6])
        .style(secondary)
        .on_press(Action::AlignSolidAngle { back })
    };
    let legend = |name: &'static str, value: f64, rgb: [u8; 3]| {
        let color = Color::from_rgb8(rgb[0], rgb[1], rgb[2]);
        row![
            container(Space::new())
                .width(8)
                .height(8)
                .style(move |_| container::Style::default()
                    .background(color)
                    .border(iced::border::rounded(4))),
            text(format!("{name} {value:.1}%")).size(10.5),
        ]
        .spacing(5)
        .align_y(Alignment::Center)
    };
    let scope = if angle.periodic {
        " · One complex"
    } else {
        ""
    };
    let counts = format!(
        "{} atoms · {} H included{scope}",
        angle.count, angle.hydrogens
    );
    column![
        row![
            pill_toggle(studio, "studio3d-solid-shadow", "3D shadow", studio.show_solid_shadow && studio.minimum_pose().is_none(), Action::ToggleSolidShadow),
            Space::new().width(Length::Fill),
            static_text("studio3d-solid-count",counts.clone(),text(counts).size(10.5).style(muted_text)),
        ].align_y(Alignment::Center).spacing(4),
        container(column![
            row![
                stat_cell("Ω", format!("{:.3} sr",coverage.steradians)),
                stat_cell("Blocked (%G)",format!("{blocked:.1}%")),
                stat_cell("Equiv. cone",format!("{:.1}°",coverage.equivalent_degrees())),
            ].spacing(6),
            image("studio3d-solid-map",description,canvas(Hemispheres(angle)).width(Length::Fill).height(126)),
            row![align(false),align(true)].spacing(7),
            row![
                legend("Blocked",blocked,[232,151,56]),
                Space::new().width(Length::Fill),
                legend("Open",open,[58,161,191]),
            ].align_y(Alignment::Center).spacing(5)
        ].spacing(6)).padding([8,9]).width(Length::Fill).style(notice_surface),
        text("Unscaled Bondi-based radii · No distance cutoff. The equivalent cone covers the same solid angle.").size(10.5).style(muted_text),
    ].spacing(5).into()
}

struct Hemispheres(Arc<SolidAngle>);

#[derive(Default)]
struct Maps(RefCell<Option<(Weak<SolidAngle>, [Handle; 2])>>);

impl canvas::Program<Action> for Hemispheres {
    type State = Maps;
    fn draw(
        &self,
        state: &Maps,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let source = Arc::downgrade(&self.0);
        let mut cache = state.0.borrow_mut();
        if cache.as_ref().is_some_and(|(old, _)| !old.ptr_eq(&source)) {
            *cache = None;
        }
        let (_, images) = cache.get_or_insert_with(|| {
            let local = self
                .0
                .coverage
                .rotated(|n| self.0.axes.map(|axis| dot3(axis, n)));
            let images = [false, true].map(|back| {
                let map = local.hemisphere(back);
                Handle::from_rgba(map.width(), map.height(), map.into_raw())
            });
            (source, images)
        });
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let side = bounds.height.min((bounds.width - 7.) * 0.5).max(1.);
        for (i, handle) in images.iter().enumerate() {
            let cx = (bounds.width + 7.) * (0.25 + 0.5 * i as f32) - 3.5;
            let rect = Rectangle {
                x: cx - side / 2.,
                y: (bounds.height - side) / 2.,
                width: side,
                height: side,
            };
            frame.draw_image(rect, canvas::Image::new(handle.clone()));
        }
        vec![frame.into_geometry()]
    }
}
