//! Studio's cross-tab atom clipboard and rigid transforms.
use super::super::{AdsorbateSite, PendingCluster, TransformAxis, plural};
use super::{
    Action, Studio, Tool, accessible_button, error_text, muted_text, secondary, section_card_lazy,
    segment, segment_track, semibold,
};
use crate::appearance::primary;
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Element, Length};

pub(super) fn controls(studio: &Studio, copied_atoms: Option<usize>) -> Element<'_, Action> {
    if let Some(pending) = &studio.pending_cluster {
        return placement(studio, pending);
    }
    section_card_lazy(studio, "Studio clipboard", || {
        let n = studio.selection.len();
        let copy = if n == 0 {
            "Copy whole"
        } else {
            "Copy selection"
        };
        let paste = copied_atoms.map_or_else(
            || "Paste".to_owned(),
            |count| format!("Paste {}", plural(count, "atom", "atoms")),
        );
        let bulk = studio.structure.cell.is_some() && !studio.analysis().is_slab;
        let mut card = column![
            row![
                accessible_button(
                    "studio3d-copy-cluster",
                    copy,
                    text(copy).size(11.5).width(Length::Fill).center()
                )
                .owner(studio.image_owner)
                .width(Length::Fill)
                .padding([5, 4])
                .style(secondary)
                .on_press_maybe(
                    (!studio.structure.atoms.is_empty()).then_some(Action::CopyCluster)
                ),
                accessible_button(
                    "studio3d-paste-cluster",
                    paste.clone(),
                    text(paste).size(11.5).width(Length::Fill).center()
                )
                .owner(studio.image_owner)
                .width(Length::Fill)
                .padding([5, 4])
                .style(secondary)
                .on_press_maybe((copied_atoms.is_some() && !bulk).then_some(Action::PasteCluster)),
            ]
            .spacing(5)
        ]
        .spacing(7);
        if copied_atoms.is_some() && bulk {
            card = card.push(
                text("Paste into a molecule or a slab with vacuum.")
                    .size(11)
                    .style(muted_text),
            );
        }
        if n == 0 {
            return card.into();
        }
        let frozen = studio
            .selection
            .iter()
            .filter(|&&index| studio.structure.atoms.get(index).is_some_and(|a| a.frozen))
            .count();
        card = card.push(
            row![
                text(format!("{} selected", plural(n, "atom", "atoms")))
                    .size(11)
                    .font(semibold()),
                Space::new().width(Length::Fill),
                accessible_button(
                    "studio3d-cluster-deselect",
                    "Deselect",
                    text("Deselect").size(11)
                )
                .owner(studio.image_owner)
                .padding([3, 7])
                .style(secondary)
                .on_press(Action::ClearSelection),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        );
        if frozen > 0 {
            return card
                .push(
                    text(format!(
                        "{frozen} frozen. Unfreeze or deselect them to move the group."
                    ))
                    .size(11)
                    .style(muted_text),
                )
                .into();
        }
        let owner = studio.image_owner;
        let cell = studio.structure.cell.is_some();
        let axes = TransformAxis::ALL
            .into_iter()
            .filter(move |&a| cell || a != TransformAxis::Normal);
        let valid_axis = cell || studio.transform_axis != TransformAxis::Normal;
        card = card.push(choices(
            owner,
            "axis",
            axes.map(|a| {
                (
                    a.label(),
                    studio.transform_axis == a,
                    Action::SetTransformAxis(a),
                )
            }),
        ));
        if !valid_axis {
            card = card.push(text("Select a Cartesian axis.").size(11).style(muted_text));
        }
        card = card.push(
            row![
                field(
                    studio,
                    "step",
                    "Step (Å)",
                    &studio.transform_step,
                    Action::SetTransformStep
                ),
                motion(owner, "− Move", Action::MoveSelection(false), valid_axis),
                motion(owner, "+ Move", Action::MoveSelection(true), valid_axis),
            ]
            .spacing(5)
            .align_y(Alignment::End),
        );
        if n > 1 {
            card = card.push(
                row![
                    field(
                        studio,
                        "angle",
                        "Angle (°)",
                        &studio.transform_angle,
                        Action::SetTransformAngle
                    ),
                    motion(
                        owner,
                        "− Rotate",
                        Action::RotateSelection(false),
                        valid_axis
                    ),
                    motion(owner, "+ Rotate", Action::RotateSelection(true), valid_axis),
                ]
                .spacing(5)
                .align_y(Alignment::End),
            );
        }
        card.into()
    })
}

fn choices(
    owner: u64,
    kind: &'static str,
    options: impl IntoIterator<Item = (&'static str, bool, Action)>,
) -> Element<'static, Action> {
    let buttons = options.into_iter().map(|(label, selected, action)| {
        accessible_button(
            format!("studio3d-cluster-{kind}-{label}"),
            label,
            text(label).size(11).center().wrapping(text::Wrapping::None),
        )
        .owner(owner)
        .checked(selected)
        .width(Length::Fill)
        .padding([4, 3])
        .style(segment(selected))
        .on_press(action)
        .into()
    });
    container(row(buttons).spacing(2))
        .padding(2)
        .style(segment_track)
        .into()
}

fn field(
    studio: &Studio,
    id: &'static str,
    label: &'static str,
    value: &str,
    edit: fn(String) -> Action,
) -> Element<'static, Action> {
    column![
        text(label).size(10.5).style(muted_text),
        reshiki::accessibility::text_input(format!("studio3d-cluster-{id}"), label, "", value)
            .owner(studio.image_owner)
            .on_input(edit)
            .style(crate::appearance::input_style)
            .size(11.5)
            .padding(5),
    ]
    .spacing(3)
    .width(Length::Fill)
    .into()
}

fn motion(
    owner: u64,
    label: &'static str,
    action: Action,
    enabled: bool,
) -> Element<'static, Action> {
    accessible_button(
        format!("studio3d-motion-{action:?}"),
        label,
        text(label).size(11.5).center().width(Length::Fill),
    )
    .owner(owner)
    .width(72)
    .padding([5, 3])
    .style(secondary)
    .on_press_maybe(enabled.then_some(action))
    .into()
}

fn placement<'a>(studio: &'a Studio, pending: &'a PendingCluster) -> Element<'a, Action> {
    let title = format!(
        "Place {} on surface",
        plural(pending.cluster.atoms.len(), "atom", "atoms")
    );
    let command = |id: &'static str, label: &'static str| {
        accessible_button(
            format!("studio3d-cluster-{id}"),
            label,
            text(label).size(11.5).width(Length::Fill).center(),
        )
        .owner(studio.image_owner)
        .width(Length::Fill)
        .padding([6, 4])
    };
    let mut card = column![
        text(title).size(12.5).font(semibold()),
        choices(
            studio.image_owner,
            "site",
            AdsorbateSite::ALL.map(|site| (
                site.label(),
                pending.site == site,
                Action::SetClusterSite(site)
            )),
        ),
        row![
            field(
                studio,
                "height",
                "Height (Å)",
                &pending.height,
                Action::SetClusterHeight
            ),
            field(
                studio,
                "tilt",
                "Tilt (°)",
                &pending.tilt,
                Action::SetClusterTilt
            ),
            field(
                studio,
                "azimuth",
                "Azimuth (°)",
                &pending.azimuth,
                Action::SetClusterAzimuth
            ),
        ]
        .spacing(5),
    ]
    .spacing(7);
    if !pending.sites.is_empty() {
        if studio.tool != Tool::Select {
            card = card.push(
                command("select", "Select a site on the slab")
                    .padding([5, 6])
                    .style(secondary)
                    .on_press(Action::SetTool(Tool::Select)),
            );
        } else {
            let hint = pending.selected_site.map_or_else(
                || "Click a free marker to choose a specific site.".to_owned(),
                |i| format!("Site #{} pinned · Choose a site type to reset.", i + 1),
            );
            card = card.push(text(hint).size(11).style(muted_text));
        }
    } else if pending.positions.is_ok() {
        card = card.push(
            text("Using a free site of the selected type.")
                .size(11)
                .style(muted_text),
        );
    }
    if let Err(reason) = &pending.positions {
        card = card.push(text(reason.as_str()).size(11).style(error_text));
    }
    card = card.push(
        row![
            command("cancel", "Cancel")
                .style(secondary)
                .on_press(Action::CancelCluster),
            command("fit", "Fit")
                .style(secondary)
                .on_press(Action::FitCamera),
            command("apply", "Apply")
                .style(primary)
                .on_press_maybe(pending.positions.is_ok().then_some(Action::ApplyCluster)),
        ]
        .spacing(5),
    );
    crate::app::inspector::card(container(card).padding(10).width(Length::Fill))
}
