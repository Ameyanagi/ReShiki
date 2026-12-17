//! A separate single point for the currently displayed molecular geometry.
use super::compute_button;
use super::{
    Action, ComputeResult, ComputeTask, Studio, control, destructive_button, error_text,
    muted_text, notice_surface, primary, secondary, semibold, toggle_button,
};
use crate::app::xtb::orbitals::PRESETS;
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Element, Length};
use reshiki::orbital_levels::Column;

fn target_label(result: Option<&ComputeResult>) -> String {
    let Some(result) = result.filter(|r| r.current_frame().is_some()) else {
        return "Working geometry".into();
    };
    let last = result.frames.len() - 1;
    let index = result.active_frame.min(last);
    // IDPP and calculated bands both use one-based image numbers.
    if result.task == ComputeTask::Neb {
        format!("Image {} of {}", index + 1, result.frames.len())
    } else if last == 0 {
        "Result geometry".into()
    } else {
        format!("Frame {index} / {last}")
    }
}

pub(super) fn panel(studio: &Studio) -> Element<'_, Action> {
    let unavailable = studio.orbital_unavailable();
    let running = studio.orbital_running();
    let selected = studio.selected_orbital();
    let elsewhere = studio.orbitals_on_other_frame();
    let error = studio.orbital_error();
    let mut body = column![
        text("Separate GFN2-xTB single point")
            .size(12)
            .font(semibold())
    ]
    .spacing(6);
    if !studio.structure.atoms.is_empty() && studio.structure.cell.is_none() {
        let target = target_label(studio.compute_result.as_ref());
        let input = studio.engine_input();
        let charge = input.charge;
        let multiplicity = if input.electrons % 2 == 0 { 1 } else { 2 };
        body = body.push(
            text(format!(
                "{target} · Charge {charge} · Multiplicity {multiplicity} (auto)"
            ))
            .size(11)
            .style(muted_text),
        );
    }
    if let Some(reason) = unavailable {
        body = body.push(text(reason).size(11).style(muted_text));
    }
    if let Some(warning) = studio.orbital_warning() {
        body = body.push(text(warning).size(11).style(muted_text));
    }
    // Scrubbing must not move the image slider and arrow buttons below
    // this card. On another frame keep the rows but remove all values.
    if selected.is_some() || elsewhere.is_some() {
        body = body.push(levels(
            studio,
            elsewhere.map_or_else(|| studio.orbital_columns(), |(_, columns)| columns),
            selected,
            studio.orbital_isovalue(),
            !running && unavailable.is_none(),
        ));
    }
    if let Some(reason) = error {
        body = body.push(text(reason).size(11).style(error_text));
    }
    if running {
        return body
            .push(
                row![
                    text(if selected.is_some() {
                        "Building surface…"
                    } else {
                        "Calculating orbitals…"
                    })
                    .size(11.5)
                    .width(Length::Fill),
                    compute_button(
                        studio,
                        "studio3d-orbital-cancel",
                        "Cancel orbital calculation",
                        text("Cancel").size(11.5),
                        Some(Action::CancelOrbitals),
                    )
                    .padding([6, 10])
                    .style(destructive_button),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .into();
    }

    let available = unavailable.is_none();
    let run = compute_button(
        studio,
        "studio3d-orbital-run",
        if selected.is_some() {
            "Recalculate GFN2-xTB orbitals"
        } else {
            "Calculate GFN2-xTB orbitals"
        },
        text(if selected.is_some() {
            "Recalculate"
        } else {
            "Calculate orbitals"
        })
        .size(11.5)
        .width(Length::Fill)
        .center(),
        available.then_some(Action::RunOrbitals),
    )
    .padding([6, 4])
    .width(Length::Fill)
    .style(if selected.is_some() {
        secondary
    } else {
        primary
    });
    let run = if let Some(reason) = unavailable {
        run.value(reason)
    } else {
        run
    };
    let mut controls = row![run].spacing(6);
    if let Some((index, _)) = elsewhere {
        let label = if studio.showing_neb_images() {
            format!("Go to image {}", index + 1)
        } else {
            format!("Go to frame {index}")
        };
        controls = controls.push(
            super::result_button(
                studio,
                "orbital-return",
                label.clone(),
                text(label).size(11.5).width(Length::Fill).center(),
                Some(Action::ScrubTrajectory(index)),
            )
            .width(Length::Fill)
            .padding([6, 4])
            .style(secondary),
        );
    } else if selected.is_some() && error.is_none() {
        let label = if studio.visible_orbital().is_some() {
            "Hide surface"
        } else {
            "Show surface"
        };
        controls = controls.push(
            compute_button(
                studio,
                "studio3d-orbital-surface",
                label,
                text(label).size(11.5).width(Length::Fill).center(),
                available.then_some(Action::ToggleOrbital),
            )
            .padding([6, 4])
            .width(Length::Fill)
            .style(secondary),
        );
    }
    body.push(controls).into()
}

// Keep HOMO, LUMO and offsets relative to each spin's own frontier. For
// an empty spin channel or an out-of-range offset, use its nearest level.
fn corresponding_level(from: &Column, index: usize, to: &Column) -> Option<usize> {
    let last = to.energies_ev.len().checked_sub(1)?;
    let index = match (from.occupied, to.occupied) {
        (Some(a), Some(b)) => (index + b).saturating_sub(a),
        _ => index,
    };
    Some(index.min(last))
}

fn levels(
    studio: &Studio,
    columns: &[Column],
    pick: Option<(usize, usize)>,
    iso: f32,
    enabled: bool,
) -> Element<'static, Action> {
    let active_frame = pick.is_some();
    let enabled = enabled && active_frame;
    let (channel, index) = pick.unwrap_or_default();
    let Some((col, selected_energy)) = columns
        .get(channel)
        .and_then(|c| c.energies_ev.get(index).map(|e| (c, e)))
    else {
        return text("Orbital data unavailable.")
            .size(11)
            .style(error_text)
            .into();
    };
    let count = col.energies_ev.len();
    let mut body = column![].spacing(5);
    if columns.len() > 1 {
        let mut spins = row![].spacing(4);
        for (i, c) in columns.iter().enumerate() {
            let active = active_frame && i == channel;
            let label = if i == 0 { "Alpha (α)" } else { "Beta (β)" };
            let next = corresponding_level(col, index, c).filter(|_| enabled);
            spins = spins.push(
                compute_button(
                    studio,
                    format!("studio3d-orbital-spin-{i}"),
                    label,
                    text(label).size(11.5).width(Length::Fill).center(),
                    next.map(|level| Action::SelectOrbital(i, level)),
                )
                .padding([4, 3])
                .width(Length::Fill)
                .checked(active)
                .style(toggle_button(active)),
            );
        }
        body = body.push(spins);
    }
    let mut frontier = row![].spacing(4);
    for (label, target) in [("HOMO", col.homo()), ("LUMO", col.lumo())] {
        let active = active_frame && target == Some(index);
        let energy = if active_frame {
            target
                .and_then(|i| col.energies_ev.get(i))
                .map_or_else(|| "Unavailable".into(), |energy| format!("{energy:.2} eV"))
        } else {
            "—".into()
        };
        frontier = frontier.push(
            compute_button(
                studio,
                format!("studio3d-orbital-{label}"),
                format!("{label} · {energy}"),
                column![
                    text(label)
                        .size(11.5)
                        .font(semibold())
                        .width(Length::Fill)
                        .center(),
                    text(energy).size(11).width(Length::Fill).center(),
                ]
                .spacing(2),
                target
                    .filter(|_| enabled)
                    .map(|level| Action::SelectOrbital(channel, level)),
            )
            .checked(active)
            .padding([5, 3])
            .width(Length::Fill)
            .style(toggle_button(active)),
        );
    }
    let detail = if active_frame {
        let mut detail = row![
            text(col.name(index)).size(12).font(semibold()),
            Space::new().width(Length::Fill),
            text(format!("{selected_energy:.3} eV")).size(12),
        ]
        .spacing(5)
        .align_y(Alignment::Center);
        if let Some(n) = col.occupations.get(index) {
            detail = detail.push(text(format!("· {n:.2} e⁻")).size(11).style(muted_text));
        }
        detail
    } else {
        row![
            text("No orbitals for this geometry")
                .size(12)
                .style(muted_text)
        ]
    };
    body = body.push(frontier).push(
        container(detail)
            .width(Length::Fill)
            .padding([6, 7])
            .style(notice_surface),
    );

    // A bounded set of keyboard stops even for thousands of levels.
    let step = |id: &'static str, amount: isize| {
        let next = index.saturating_add_signed(amount).min(count - 1);
        compute_button(
            studio,
            format!("studio3d-orbital-{id}"),
            if active_frame {
                format!("Select {} · MO {}", col.name(next), next + 1)
            } else {
                format!("Step {amount:+} levels")
            },
            text(format!("{amount:+}"))
                .size(11)
                .width(Length::Fill)
                .center(),
            (enabled && next != index).then_some(Action::SelectOrbital(channel, next)),
        )
        .padding([4, 1])
        .width(Length::Fill)
        .style(control(false))
    };
    let jump = if count > 500 { 100 } else { 10 };
    let mut nav = row![].spacing(3).align_y(Alignment::Center);
    if count > 20 {
        nav = nav.push(step("jump-back", -jump));
    }
    nav = nav
        .push(step("previous", -1))
        .push(
            text(if active_frame {
                format!("MO {} / {count}", index + 1)
            } else {
                "MO —".into()
            })
            .size(11),
        )
        .push(step("next", 1));
    if count > 20 {
        nav = nav.push(step("jump-ahead", jump));
    }
    let mut presets = row![text("Isovalue (a.u.)").size(11)]
        .spacing(4)
        .align_y(Alignment::Center);
    for (i, preset) in PRESETS.into_iter().enumerate() {
        let active = active_frame && iso == preset;
        presets = presets.push(
            compute_button(
                studio,
                format!("studio3d-orbital-iso-{i}"),
                format!("Orbital isovalue ±{preset:.2} a.u."),
                text(format!("±{preset:.2}"))
                    .size(11)
                    .width(Length::Fill)
                    .center(),
                enabled.then_some(Action::SetOrbitalIsovalue(i)),
            )
            .padding([4, 2])
            .width(Length::Fill)
            .checked(active)
            .style(toggle_button(active)),
        );
    }
    body.push(nav).push(presets).into()
}

#[cfg(test)]
mod tests;
