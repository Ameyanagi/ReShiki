//! Buried-volume controls and an axial projection of the sampled sphere.
use super::{
    Action, Studio, muted_text, notice_surface, pill_toggle, secondary, semibold, stat_cell,
};
use crate::app::studio3d::{BuriedPick, analyze::BuriedVolumeResult};
use iced::widget::{Space, canvas, column, container, image::Handle, row, slider, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use reshiki::accessibility::{button, image, static_text};
use reshiki_buried_volume::color;
use std::{
    cell::RefCell,
    sync::{Arc, Weak},
};

pub(super) fn card(studio: &Studio) -> Element<'_, Action> {
    let Some(center_atom) = studio.steric_center() else {
        return Space::new().into();
    };
    let solid = studio.solid_angle_mode;
    let center = studio.selection.first().copied();
    let pinned = studio.buried_center_atom.is_some();
    let label = studio.atom_label(center_atom);
    let radius = if solid {
        if studio.buried_contributors.is_some() {
            String::from("No cutoff")
        } else {
            format!("Center {label}")
        }
    } else {
        format!("Sphere R = {:.1} Å", studio.buried_radius_a)
    };
    let selection_center = studio.buried_selection_center();
    let selection = selection_center.is_ok_and(|i| studio.selection.iter().any(|&j| j != i));
    let pick = |kind, id: &'static str, label: &'static str, name: &'static str| {
        let active = studio.buried_pick == Some(kind);
        button(
            id,
            name,
            text(label).size(10.5).center().width(Length::Fill),
        )
        .owner(studio.image_owner)
        .checked(active)
        .width(Length::Fill)
        .padding([4, 3])
        .style(super::super::toggle_button(active))
        .on_press(Action::PickBuried((!active).then_some(kind)))
    };
    let mut filters = column![
        row![
            pick(
                BuriedPick::Ligand,
                "studio3d-buried-ligand",
                "Pick ligand",
                "Pick a ligand by any atom. Stop at the center and other metals."
            ),
            pick(
                BuriedPick::Atom,
                "studio3d-buried-atom",
                "Pick atom",
                "Pick individual atoms for steric analysis"
            ),
            if studio.buried_pick.is_some() {
                button(
                    "studio3d-buried-done",
                    "Finish picking",
                    text("Done").size(10.5).center().width(Length::Fill),
                )
                .on_press(Action::PickBuried(None))
            } else {
                button(
                    "studio3d-buried-selection",
                    "Use the selected atoms except the center",
                    text("Use selection")
                        .size(10.5)
                        .center()
                        .width(Length::Fill),
                )
                .on_press_maybe(selection.then_some(Action::UseBuriedSelection))
            }
            .owner(studio.image_owner)
            .width(Length::FillPortion(1))
            .padding([4, 2])
            .style(secondary)
        ]
        .align_y(Alignment::Center)
        .spacing(5)
    ]
    .spacing(5);
    if studio.buried_pick.is_none() && !studio.selection.is_empty() {
        let hint = match selection_center {
            Ok(i) if i != center_atom => Some(format!(
                "Use selection will center on {}.",
                studio.atom_label(i)
            )),
            Err(message) => Some(message.to_string()),
            _ => None,
        };
        if let Some(hint) = hint {
            filters = filters.push(static_text(
                "studio3d-buried-selection-center",
                hint.clone(),
                text(hint).size(10.5).style(muted_text),
            ));
        }
    }
    let mut scope = String::new();
    let mut pick_summary = None;
    if let Some(set) = &studio.buried_contributors {
        let mut visible = set.count;
        let rule = if set.exclude {
            "Excluded"
        } else {
            "Included only"
        };
        scope = if set.count == 0 {
            "All surrounding atoms until you pick a site".into()
        } else {
            let mut marked = studio.marked_sites(set);
            let labels = marked
                .by_ref()
                .take(4)
                .map(|i| studio.atom_label(i))
                .collect::<Vec<_>>();
            if !studio.buried_include_h {
                visible = labels.len() + marked.count();
            }
            let remaining = visible - labels.len();
            let sites = labels.join(", ");
            if sites.is_empty() {
                "Only H picked · Turn on Include H to use these picks".into()
            } else if remaining > 0 {
                format!("{rule} · {sites} +{remaining}")
            } else {
                format!("{rule} · {sites}")
            }
        };
        pick_summary = Some(format!("{label} fixed · {}", set.pick_count_label(visible)));
        filters = filters
            .push(
                row![
                    pill_toggle(
                        studio,
                        "studio3d-buried-only",
                        "Include only",
                        !set.exclude,
                        Action::ExcludeBuriedPicks(false)
                    ),
                    pill_toggle(
                        studio,
                        "studio3d-buried-exclude",
                        "Exclude",
                        set.exclude,
                        Action::ExcludeBuriedPicks(true)
                    ),
                    Space::new().width(Length::Fill),
                    button(
                        "studio3d-buried-reset",
                        "Reset to all atoms",
                        text("Reset").size(10.5)
                    )
                    .owner(studio.image_owner)
                    .padding([4, 6])
                    .style(secondary)
                    .on_press(Action::ResetBuriedPicks)
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .push(static_text(
                "studio3d-buried-scope",
                scope.clone(),
                text(scope.clone()).size(10.5).style(muted_text),
            ));
    }
    if let Some(kind) = studio.buried_pick {
        let hint = match kind {
            BuriedPick::Ligand => {
                "Click a ligand atom to add or remove the connected group. Picks stop at the center and other metals."
            }
            BuriedPick::Atom => "Click atoms to add or remove them. The center stays fixed.",
        };
        filters = filters.push(static_text(
            "studio3d-buried-hint",
            hint,
            text(hint).size(10.5).style(muted_text),
        ));
    }
    let header = column![
        row![
            pill_toggle(
                studio,
                "studio3d-steric-volume",
                "Buried volume",
                !solid,
                Action::SetSolidAngleMode(false)
            ),
            pill_toggle(
                studio,
                "studio3d-steric-solid",
                "Solid angle",
                solid,
                Action::SetSolidAngleMode(true)
            ),
            Space::new().width(Length::Fill),
            pill_toggle(
                studio,
                "studio3d-buried-h",
                "Include H",
                studio.buried_include_h,
                Action::ToggleBuriedIncludeH
            ),
        ]
        .align_y(Alignment::Center)
        .spacing(5),
        row![
            static_text(
                if solid {
                    "studio3d-solid-center"
                } else {
                    "studio3d-buried-radius"
                },
                radius.clone(),
                text(radius.clone()).size(11.).style(muted_text)
            ),
            Space::new().width(Length::Fill),
            if let Some(summary) = pick_summary {
                Element::from(static_text(
                    "studio3d-buried-count",
                    summary.clone(),
                    text(summary).size(10.5).font(semibold()),
                ))
            } else {
                button(
                    "studio3d-buried-pin",
                    if pinned {
                        "Unpin the analysis center and follow selection"
                    } else {
                        "Pin selected atom as the analysis center"
                    },
                    text(if pinned {
                        "Unpin center"
                    } else {
                        "Pin selected atom"
                    })
                    .size(10.5),
                )
                .owner(studio.image_owner)
                .padding([3, 8])
                .style(secondary)
                .on_press_maybe(if pinned {
                    Some(Action::UnpinBuriedCenter)
                } else {
                    center.map(Action::SetBuriedCenterAtom)
                })
                .into()
            },
        ]
        .align_y(Alignment::Center)
        .spacing(6),
    ]
    .spacing(5);
    if solid {
        return header
            .push(filters)
            .push(super::solid::card(studio, &label, &scope))
            .into();
    }
    let Some(volume) = studio.buried_volume_result() else {
        return header.into();
    };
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
    let mut description = format!(
        "Buried volume at {}, radius {:.1} Å. Color shows the occupied fraction of depth. Northwest {nw:.1}%, northeast {ne:.1}%, southwest {sw:.1}%, southeast {se:.1}%.",
        volume.center_label, volume.sphere_radius_a,
    );
    if !scope.is_empty() {
        description.push(' ');
        description.push_str(&scope);
    }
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
        if studio.show_buried_volume && studio.minimum_pose().is_none() {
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
        header,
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
                studio.show_buried_volume && studio.minimum_pose().is_none(),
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
        filters,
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
