//! The buried-volume picks identify the donor. Each half-angle still
//! uses the entire substituent, including its explicit hydrogens.
use super::{Action, Studio, muted_text, notice_surface, pill_toggle, secondary, semibold};
use crate::app::studio3d::{
    TolmanMode, plural,
    tolman::{CLEARANCE, STANDARD_DISTANCE},
};
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Element, Length};
use reshiki::accessibility::{button, static_text};

pub(super) fn card(studio: &Studio) -> Option<Element<'_, Action>> {
    let result = studio.tolman_cone()?;
    let title = text("Tolman cone angle").size(11.5).font(semibold());
    let modes = row![
        pill_toggle(
            studio,
            "studio3d-tolman-current",
            "Current geometry",
            studio.tolman_mode == TolmanMode::Current,
            Action::SetTolmanMode(TolmanMode::Current)
        ),
        pill_toggle(
            studio,
            "studio3d-tolman-minimum",
            "Minimum cone",
            studio.tolman_mode == TolmanMode::Minimum,
            Action::SetTolmanMode(TolmanMode::Minimum)
        ),
    ]
    .spacing(5)
    .align_y(Alignment::Center);
    let cone = match result {
        Ok(c) => c,
        Err(problem) => {
            let reason = problem.message;
            return Some(
                column![
                    title,
                    modes,
                    static_text(
                        "studio3d-tolman-hint",
                        format!("Tolman cone angle. {reason}"),
                        text(reason).size(11.).style(muted_text),
                    ),
                ]
                .extend(
                    problem
                        .observed_distance
                        .map(|d| distance_controls(studio, Some(d))),
                )
                .spacing(4)
                .into(),
            );
        }
    };
    let label = |i: usize| studio.atom_label(i);
    let donor = label(cone.donor);
    let axis = match cone.metal {
        Some(m) => format!("{} → {donor}", label(m)),
        None => format!("{donor} · inferred axis"),
    };
    let observed = studio.tolman_observed && cone.metal.is_some();
    let distance = cone
        .observed_distance
        .filter(|_| observed)
        .unwrap_or(STANDARD_DISTANCE);
    let degrees = format!("{:.1}°", cone.degrees());
    let h = cone.hydrogens;
    let (mode, detail) = match &cone.minimum {
        Some(minimum) => {
            let current = minimum.current_degrees;
            let delta = current - cone.degrees();
            let detail = if minimum.torsions == 0 {
                "No rotatable bonds".into()
            } else if minimum.pose.is_none() {
                "No smaller cone found".into()
            } else if delta < 0.05 {
                format!("Current {current:.1}° · <0.1° smaller")
            } else {
                format!("Current {current:.1}° · −{delta:.1}°")
            };
            ("Minimum cone", detail)
        }
        None => ("Current geometry", "No torsion search".to_owned()),
    };
    // Keep both modes the same height. A bottom-aligned inspector would
    // otherwise move the mode buttons out from under the pointer.
    let (scope, method) = match &cone.minimum {
        Some(minimum) if minimum.torsions > 0 => {
            let rotors = plural(minimum.torsions, "torsion", "torsions");
            (
                format!("Best sampled · {rotors} · {h} H included"),
                format!("Ligand only · {:.0}% vdW clash screen", CLEARANCE * 100.),
            )
        }
        _ => (
            format!("All three arms · {h} H included"),
            "Unscaled Bondi-based radii".to_owned(),
        ),
    };
    let mut values = row![].spacing(6);
    let mut summary = format!(
        "Tolman cone angle estimate {degrees}. {mode}. {detail}. {axis}, {distance:.2} Å. {h} explicit H included. Unscaled Bondi-based radii. Contact half-angles"
    );
    for contact in cone.contacts {
        let half = contact.half_degrees;
        let arm = label(contact.atom);
        summary.push_str(&format!(" {arm} {half:.1}°"));
        values = values.push(
            column![
                text(arm).size(10.).style(muted_text),
                text(format!("{half:.1}°")).size(12.).font(semibold())
            ]
            .spacing(1)
            .width(Length::Fill),
        );
    }
    let result = container(static_text(
        "studio3d-tolman-result",
        summary,
        column![
            row![
                column![
                    text(axis).size(11.5).font(semibold()),
                    text(detail).size(10.5).style(muted_text),
                ]
                .spacing(2),
                Space::new().width(Length::Fill),
                text(degrees).size(21.).font(semibold()),
            ]
            .align_y(Alignment::Center),
            text("vdW contacts · half-angles")
                .size(10.5)
                .style(muted_text),
            values,
        ]
        .spacing(5),
    ))
    .padding([8, 10])
    .width(Length::Fill)
    .style(notice_surface);
    Some(
        column![
            row![
                title,
                Space::new().width(Length::Fill),
                pill_toggle(
                    studio,
                    "studio3d-tolman-cone",
                    "3D cone",
                    studio.show_tolman_cone,
                    Action::ToggleTolmanCone
                ),
                button(
                    "studio3d-tolman-side",
                    "Show the cone from the side and fit it in the viewport",
                    text("Side view").size(10.5),
                )
                .owner(studio.image_owner)
                .padding([4, 9])
                .style(secondary)
                .on_press(Action::AlignTolmanCone),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            modes,
            distance_controls(studio, cone.observed_distance),
            result,
            static_text(
                "studio3d-tolman-hydrogens",
                scope.clone(),
                text(scope).size(10.5).style(muted_text)
            ),
            static_text(
                "studio3d-tolman-method",
                method.clone(),
                text(method).size(10.5).style(muted_text),
            ),
        ]
        .spacing(5)
        .into(),
    )
}

fn distance_controls(studio: &Studio, actual: Option<f64>) -> Element<'_, Action> {
    let observed = studio.tolman_observed;
    if let Some(actual) = actual {
        row![
            pill_toggle(
                studio,
                "studio3d-tolman-standard",
                "Standard 2.28 Å",
                !observed,
                Action::SetTolmanObserved(false)
            ),
            button(
                "studio3d-tolman-observed",
                format!("Use the measured metal to phosphorus distance, {actual:.2} Å"),
                text(format!("M–P {actual:.2} Å")).size(10.5),
            )
            .owner(studio.image_owner)
            .checked(observed)
            .padding([4, 9])
            .style(super::super::toggle_button(observed))
            .on_press(Action::SetTolmanObserved(true)),
        ]
        .spacing(5)
        .align_y(Alignment::Center)
        .into()
    } else {
        text("Virtual metal at 2.28 Å · Select M and P to set the axis.")
            .size(10.5)
            .style(muted_text)
            .into()
    }
}
