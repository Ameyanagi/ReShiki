//! Compute inspector for calculation settings, execution and results.
use super::super::compute::{
    BackendFamily, ComputeResult, ComputeTask, ConvergenceChart, Device, ForceFieldKind, MlipModel,
    Pressure, XtbMethod, has_frozen_internal, mlip_protocol_preview,
};
use super::super::{Action, Studio};
#[cfg(not(target_arch = "wasm32"))]
use super::run_scan_button;
use super::{
    amber_notice_surface, code_surface, destructive_button, labeled_input, notice_surface,
    section_card, segmented_pair_fill, slim_scrollbar, studio_hint,
};
use crate::app::mlip::State as MlipState;
use crate::app::workspace::{control, error_text, muted_text, segment, segment_track};
use crate::appearance::{primary, secondary};
use iced::widget::{
    Space, button, canvas, column, container, row, scrollable, slider, text, text_input, tooltip,
};
use iced::{Alignment, Element, Font, Length};

pub(super) fn compute_page<'a>(
    studio: &'a Studio,
    #[cfg_attr(target_arch = "wasm32", allow(unused_variables))] mlip: &'a MlipState,
) -> Element<'a, Action> {
    let cfg = &studio.compute;
    let is_periodic = studio.structure.cell.is_some();
    let unavailable = cfg.unavailability_for_structure(&studio.structure, false);
    let local_unavailable = cfg.unavailability_for_structure(&studio.structure, true);

    let mut col = column![].spacing(10);

    let family_track = container(
        row(BackendFamily::ALL.into_iter().map(|fam| {
            button(
                text(fam.label())
                    .size(11.5)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([5, 4])
            .style(segment(cfg.family == fam))
            .on_press(Action::SetBackendFamily(fam))
            .into()
        }))
        .spacing(2),
    )
    .padding(3)
    .style(segment_track);

    // Model and Device pickers on one row.
    let engine_picker: Element<'_, Action> = match cfg.family {
        BackendFamily::Mlip => column![
            row![
                text(if is_periodic {
                    "Periodic MLIP (PBC)"
                } else {
                    "Molecular MLIP"
                })
                .size(10.5)
                .style(muted_text)
                .width(Length::FillPortion(3)),
                text("Device")
                    .size(10.5)
                    .style(muted_text)
                    .width(Length::FillPortion(1)),
            ]
            .spacing(6),
            row![
                crate::appearance::pick_list(
                    MlipModel::options_for(is_periodic),
                    Some(cfg.mlip_model),
                    Action::SetMlipModel,
                )
                .width(Length::FillPortion(3))
                .text_size(12),
                crate::appearance::pick_list(
                    Device::ALL.as_slice(),
                    Some(cfg.device),
                    Action::SetDevice,
                )
                .width(Length::FillPortion(1))
                .text_size(12),
            ]
            .spacing(6),
        ]
        .spacing(3)
        .into(),
        BackendFamily::ForceField => segmented_pair_fill(
            (
                ForceFieldKind::Mmff94s.label(),
                cfg.force_field == ForceFieldKind::Mmff94s,
                Action::SetForceField(ForceFieldKind::Mmff94s),
            ),
            (
                ForceFieldKind::Uff.label(),
                cfg.force_field == ForceFieldKind::Uff,
                Action::SetForceField(ForceFieldKind::Uff),
            ),
        ),
        BackendFamily::Xtb => segmented_pair_fill(
            (
                XtbMethod::Gfn2Xtb.label(),
                cfg.xtb_method == XtbMethod::Gfn2Xtb,
                Action::SetXtbMethod(XtbMethod::Gfn2Xtb),
            ),
            (
                XtbMethod::GfnFf.label(),
                cfg.xtb_method == XtbMethod::GfnFf,
                Action::SetXtbMethod(XtbMethod::GfnFf),
            ),
        ),
    };

    let task_section = column![
        text("Task").size(10.5).style(muted_text),
        container(
            row([
                (ComputeTask::SinglePoint, "Single"),
                (ComputeTask::GeometryOpt, "Opt"),
                (ComputeTask::CellOpt, "Cell"),
                (ComputeTask::MolecularDynamics, "MD"),
                (ComputeTask::Frequencies, "Freq"),
            ]
            .into_iter()
            .map(|(t, short)| {
                button(
                    text(short)
                        .size(11.5)
                        .width(Length::Fill)
                        .center()
                        .wrapping(text::Wrapping::None),
                )
                .width(Length::Fill)
                .padding([5, 4])
                .style(segment(cfg.task == t))
                .on_press(Action::SetComputeTask(t))
                .into()
            }))
            .spacing(2),
        )
        .padding(2)
        .style(segment_track),
    ]
    .spacing(3);

    let native_ready = cfg.native_engine_ready(is_periodic);
    let uses_native_preset = cfg.task == ComputeTask::GeometryOpt
        && (has_frozen_internal(&studio.structure)
            || (native_ready && matches!(cfg.family, BackendFamily::Mlip | BackendFamily::Xtb)));

    let mut engine_card = column![family_track, engine_picker, task_section].spacing(7);
    match cfg.task {
        ComputeTask::SinglePoint => {}
        ComputeTask::Frequencies => {
            engine_card = engine_card.push(labeled_input(
                "T (K)",
                &cfg.temp_k_input,
                Action::SetTempInput,
            ));
        }
        ComputeTask::MolecularDynamics => {
            engine_card = engine_card.push(
                row![
                    labeled_input("Max steps", &cfg.steps_input, Action::SetStepsInput),
                    labeled_input("T (K)", &cfg.temp_k_input, Action::SetTempInput),
                ]
                .spacing(6),
            );
        }
        ComputeTask::GeometryOpt | ComputeTask::CellOpt => {
            let params_row = if uses_native_preset {
                let tol_ctrl = column![
                    text("Tolerance (|Fα|)").size(10.5).style(muted_text),
                    segmented_pair_fill(
                        ("Normal", !cfg.native_tight, Action::SetNativeTight(false)),
                        ("Tight", cfg.native_tight, Action::SetNativeTight(true)),
                    ),
                ]
                .spacing(3)
                .width(Length::FillPortion(3));
                row![
                    tol_ctrl,
                    container(labeled_input(
                        "Max steps",
                        &cfg.steps_input,
                        Action::SetStepsInput
                    ))
                    .width(Length::FillPortion(2)),
                ]
                .spacing(6)
                .align_y(Alignment::End)
            } else {
                row![
                    labeled_input("Fmax (eV/Å)", &cfg.fmax_input, Action::SetFmaxInput),
                    labeled_input("Max steps", &cfg.steps_input, Action::SetStepsInput),
                ]
                .spacing(6)
            };
            engine_card = engine_card.push(params_row);
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    let missing_checkpoint = cfg.family == BackendFamily::Mlip
        && cfg.mlip_model.is_native_mlip()
        && cfg.mlip_model.installed_checkpoint().is_none();
    #[cfg(target_arch = "wasm32")]
    let missing_checkpoint = false;
    #[cfg(not(target_arch = "wasm32"))]
    if missing_checkpoint
        && let Some(entry) = cfg
            .mlip_model
            .catalog_id()
            .and_then(reshiki_mlip::find_catalog)
    {
        if let Some(download) = &mlip.download {
            let description = if download.id == entry.id {
                let total = download.total.max(1);
                let percent = (100.0 * download.received as f64 / total as f64).min(100.0);
                format!("Downloading {} · {percent:.0}%", entry.short_label)
            } else {
                "Another model download is in progress.".into()
            };
            engine_card = engine_card.push(text(description).size(11).style(muted_text));
        } else {
            engine_card = engine_card.push(
                button(
                    text(format!(
                        "Download {} ({} MB)",
                        entry.short_label,
                        entry.size_mb()
                    ))
                    .size(12),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(primary)
                .on_press(Action::DownloadMlip(entry.id.into())),
            );
            if let Some(error) = &mlip.error {
                engine_card = engine_card.push(text(error).size(11).style(error_text));
            }
        }
    }

    if let Some(note) = cfg.native_engine_status(is_periodic)
        && unavailable.is_none()
    {
        engine_card = engine_card.push(
            container(text(note).size(10.5).style(muted_text))
                .width(Length::Fill)
                .padding([5, 8])
                .style(notice_surface),
        );
    }
    if let Some(reason) = unavailable.filter(|reason| *reason != "Model weights required.") {
        engine_card = engine_card.push(text(reason).size(11).style(error_text));
    }
    if cfg.task == ComputeTask::Frequencies
        && unavailable.is_none()
        && studio.structure.frozen_count() > 0
    {
        engine_card = engine_card.push(
            text("Frozen atoms stay fixed during relaxation. If forces remain on them, thermochemistry is withheld. Unfreeze them to relax the whole molecule.")
                .size(11)
                .style(muted_text),
        );
    }
    let has_unapplied_traj = studio
        .compute_result
        .as_ref()
        .is_some_and(|r| r.frames.len() > 1 && r.applied_frame != Some(r.active_frame));
    let worker_ready = cfg.worker_is_available();
    if studio.compute_running {
        engine_card = engine_card.push(
            row![
                button(
                    text(if studio.compute_is_scan {
                        "Running relaxed scan…"
                    } else if native_ready {
                        "Running native engine…"
                    } else if studio.compute_is_worker {
                        "Running worker…"
                    } else {
                        "Running local preview…"
                    })
                    .size(12)
                    .width(Length::Fill)
                    .center(),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(secondary),
                button(text("Cancel").size(12))
                    .padding([7, 12])
                    .style(destructive_button)
                    .on_press(Action::CancelCompute),
            ]
            .spacing(6),
        );
    } else if native_ready {
        let engine_lbl = cfg.target_engine_label(&studio.structure);
        engine_card = engine_card.push(
            button(
                text(format!("Run {engine_lbl} · {}", cfg.task.label()))
                    .size(12)
                    .width(Length::Fill)
                    .center(),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(primary)
            .on_press_maybe(unavailable.is_none().then_some(Action::RunCompute)),
        );
    } else if worker_ready {
        engine_card = engine_card.push(
            row![
                button(
                    text(format!(
                        "Run {} · {}",
                        cfg.mlip_model.label(),
                        cfg.task.label()
                    ))
                    .size(12)
                    .width(Length::Fill)
                    .center(),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(if has_unapplied_traj {
                    secondary
                } else {
                    primary
                })
                .on_press_maybe(unavailable.is_none().then_some(Action::RunCompute)),
                button(text("Local preview").size(11.5))
                    .padding([7, 9])
                    .style(secondary)
                    .on_press_maybe(
                        local_unavailable
                            .is_none()
                            .then_some(Action::RunLocalPreview)
                    ),
            ]
            .spacing(6),
        );
    } else if !missing_checkpoint && cfg.task != ComputeTask::Frequencies {
        engine_card = engine_card.push(
            button(
                text(format!("Run local preview · {}", cfg.task.label()))
                    .size(12)
                    .width(Length::Fill)
                    .center(),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(if has_unapplied_traj {
                secondary
            } else {
                primary
            })
            .on_press_maybe(
                local_unavailable
                    .is_none()
                    .then_some(Action::RunLocalPreview),
            ),
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (i, constraint) in studio.structure.constraints.iter().enumerate() {
        if let Some((steps, increment)) = constraint.scan {
            let kind = match constraint.atoms.len() {
                2 => "bond",
                3 => "angle",
                _ => "dihedral",
            };
            let unit = if constraint.atoms.len() == 2 {
                "Å"
            } else {
                "°"
            };
            let atoms = constraint
                .atoms
                .iter()
                .map(|i| (i + 1).to_string())
                .collect::<Vec<_>>()
                .join("–");
            let inc_str = if unit == "°" {
                format!("{increment:+.1}°")
            } else {
                format!("{increment:+.2} {unit}")
            };
            engine_card = engine_card.push(run_scan_button(
                i,
                format!("Run scan · {kind} {atoms} · {steps} × {inc_str}"),
                studio.compute_running,
            ));
        }
    }
    col = col.push(section_card("Potential & Task", engine_card.into()));

    if let Some(res) = &studio.compute_result
        && let Some(frame) = res.current_frame()
    {
        let max_frame = res.frames.len().saturating_sub(1);
        let final_criterion = res.final_frame().and_then(|f| res.frame_criterion(f));
        let crit_label = if res.uses_projected_force() {
            "max |Fα|"
        } else {
            "Fmax"
        };
        let is_scan = frame.scan_value.is_some();
        let imag_count = res.modes.iter().filter(|m| m.freq_cm1 < -25.0).count();
        let freq_non_stationary = res.non_stationary_frequencies();
        let (banner_title, banner_detail) = if is_scan {
            let title = if res.converged {
                format!("Relaxed PES · {} points", res.frames.len())
            } else {
                format!(
                    "Relaxed PES · {} points · step limit reached",
                    res.frames.len()
                )
            };
            (title, res.executed_backend.clone())
        } else {
            match res.task {
                ComputeTask::Frequencies => {
                    let title = if freq_non_stationary {
                        format!("Local curvature · {} modes", res.modes.len())
                    } else if imag_count > 0 {
                        format!(
                            "Freq / IR · {} modes ({imag_count} imaginary)",
                            res.modes.len()
                        )
                    } else {
                        format!("Freq / IR · {} modes", res.modes.len())
                    };
                    let relaxation = if res.converged {
                        "Relaxation converged"
                    } else {
                        "Relaxation reached the step limit"
                    };
                    let warning = if !freq_non_stationary {
                        ""
                    } else if final_criterion.is_some() {
                        " · Residual forces exceed the full-molecule limit. Thermochemistry withheld."
                    } else {
                        " · Final forces unavailable. Thermochemistry withheld."
                    };
                    let detail = format!("{} · {relaxation}{warning}", res.executed_backend);
                    (title, detail)
                }
                ComputeTask::SinglePoint => (
                    "Single-point completed".to_owned(),
                    match final_criterion {
                        Some(fm) => format!("{} · {crit_label} {fm:.3} eV/Å", res.executed_backend),
                        None => res.executed_backend.clone(),
                    },
                ),
                ComputeTask::MolecularDynamics => {
                    let time_part = res
                        .final_frame()
                        .and_then(|f| f.time_fs)
                        .map(|t| format!(" · {t:.1} fs"))
                        .unwrap_or_default();
                    (
                        format!("Trajectory · {max_frame} steps{time_part}"),
                        res.executed_backend.clone(),
                    )
                }
                ComputeTask::GeometryOpt | ComputeTask::CellOpt => {
                    let fmax_part = match final_criterion {
                        Some(fm) => {
                            let cmp_op = if fm <= res.force_target() { "≤" } else { ">" };
                            format!(
                                " · {crit_label} {fm:.3} {cmp_op} {:.3} eV/Å",
                                res.force_target()
                            )
                        }
                        None => String::new(),
                    };
                    let stress_part = match (
                        res.final_frame().and_then(|f| f.stress_max_gpa),
                        res.smax_target_gpa,
                    ) {
                        (Some(sm), Some(t)) => {
                            let cmp_op = if sm <= t { "≤" } else { ">" };
                            format!(" · σmax {sm:.2} {cmp_op} {t:.2} GPa")
                        }
                        _ => String::new(),
                    };
                    if res.converged {
                        (
                            format!("Converged · {max_frame} steps"),
                            format!("{}{fmax_part}{stress_part}", res.executed_backend),
                        )
                    } else {
                        (
                            format!("Not converged · {max_frame} steps"),
                            format!("{}{fmax_part}{stress_part}", res.executed_backend),
                        )
                    }
                }
            }
        };
        let banner_style = if res.converged && !freq_non_stationary && imag_count == 0 {
            notice_surface
        } else {
            amber_notice_surface
        };
        let frame_tag = if res.active_frame < max_frame {
            format!("frame {}", res.active_frame)
        } else {
            "final".into()
        };
        let fmax_row_label = if res.uses_projected_force() {
            format!("Projected max |Fα| ({frame_tag})")
        } else {
            format!("Max force ({frame_tag})")
        };
        let fmax_display = match res.frame_criterion(frame) {
            Some(fm) => format!("{fm:.3} eV/Å"),
            None => "—".into(),
        };

        let mut res_col = column![
            container(
                column![
                    text(banner_title).size(11.5).font(Font {
                        weight: iced::font::Weight::Semibold,
                        ..Font::with_name(reshiki::style::ui_font_family())
                    }),
                    text(banner_detail).size(10.5).style(muted_text),
                ]
                .spacing(2),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(banner_style),
            row![
                text(format!("ΔE ({frame_tag})"))
                    .size(11.5)
                    .style(muted_text),
                Space::new().width(Length::Fill),
                text(frame.energy_change_label(3))
                    .size(12)
                    .font(Font::MONOSPACE),
            ],
            row![
                text(fmax_row_label).size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(fmax_display).size(12).font(Font::MONOSPACE),
            ],
        ]
        .spacing(5);

        if res.frames.len() >= 2
            && res.active_frame > 0
            && let Some(first) = res.frames.first()
            && let Some((rms, max)) = frame.displacements_from(first)
        {
            res_col = res_col.push(row![
                text(if is_periodic {
                    "RMS shift (PBC)"
                } else {
                    "RMSD vs start"
                })
                .size(11.5)
                .style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{rms:.3} Å (max {max:.2} Å)"))
                    .size(11.5)
                    .font(Font::MONOSPACE),
            ]);
        }

        if let (Some(value), Some(unit)) = (frame.scan_value, frame.scan_unit.as_deref()) {
            let coord_val = if unit == "°" {
                format!("{value:.1}°")
            } else {
                format!("{value:.2} {unit}")
            };
            let status_tag = if frame.point_converged == Some(false) {
                " (step limit)"
            } else {
                ""
            };
            res_col = res_col.push(row![
                text("Scan coordinate").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{coord_val}{status_tag}"))
                    .size(12)
                    .font(Font::MONOSPACE),
            ]);
        }
        if let Some(pressure) = frame.pressure {
            let (label, p, unit) = match pressure {
                Pressure::CellGpa(p) => ("Cell pressure", p, "GPa"),
                Pressure::InPlaneNPerM(p) => ("In-plane pressure", p, "N/m"),
            };
            res_col = res_col.push(row![
                text(label).size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{p:+.2} {unit}"))
                    .size(12)
                    .font(Font::MONOSPACE),
            ]);
        }
        if let Some(sm) = frame.stress_max_gpa {
            let target_suffix = res
                .smax_target_gpa
                .map(|t| format!(" (≤ {t:.2})"))
                .unwrap_or_default();
            res_col = res_col.push(row![
                text("Max stress (σmax)").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{sm:.2} GPa{target_suffix}"))
                    .size(12)
                    .font(Font::MONOSPACE),
            ]);
        }
        if let Some(t_k) = frame.temperature_k {
            let time_suffix = frame
                .time_fs
                .map(|t| format!(" · {t:.1} fs"))
                .unwrap_or_default();
            res_col = res_col.push(row![
                text(format!("Temperature ({frame_tag})"))
                    .size(11.5)
                    .style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{t_k:.0} K{time_suffix}"))
                    .size(12)
                    .font(Font::MONOSPACE),
            ]);
        }

        if (res.task != ComputeTask::Frequencies || max_frame > 0)
            && res.frames.iter().any(|f| {
                f.delta_e_ev.is_some()
                    || res.frame_criterion(f).is_some()
                    || f.temperature_k.is_some()
                    || f.stress_max_gpa.is_some()
            })
        {
            res_col = res_col.push(
                canvas(ConvergenceChart { result: res })
                    .width(Length::Fill)
                    .height(106),
            );
        }
        if !res.modes.is_empty() {
            res_col = res_col.push(vibrational_modes(studio, res));
        }

        let has_forces = !frame.forces.is_empty();
        let forces_active = cfg.show_force_vectors && has_forces;
        if max_frame > 0 {
            let is_applied = res.applied_frame == Some(res.active_frame);
            let scrubber = row![
                button(text("‹").size(15).center())
                    .width(26)
                    .height(24)
                    .padding([1, 0])
                    .style(secondary)
                    .on_press_maybe(
                        (res.active_frame > 0)
                            .then(|| Action::ScrubTrajectory(res.active_frame - 1)),
                    ),
                slider(0.0_f32..=(max_frame as f32), res.active_frame as f32, |v| {
                    Action::ScrubTrajectory(v.round() as usize)
                },)
                .step(1.0_f32),
                button(text("›").size(15).center())
                    .width(26)
                    .height(24)
                    .padding([1, 0])
                    .style(secondary)
                    .on_press_maybe(
                        (res.active_frame < max_frame)
                            .then(|| Action::ScrubTrajectory(res.active_frame + 1)),
                    ),
            ]
            .spacing(4)
            .align_y(Alignment::Center);

            let mut action_row = row![
                text(format!("Frame {} / {}", res.active_frame, max_frame))
                    .size(11)
                    .font(Font::MONOSPACE),
                Space::new().width(Length::Fill),
                button(text("Forces").size(11))
                    .padding([4, 8])
                    .style(move |theme, status| {
                        if forces_active {
                            control(true)(theme, status)
                        } else {
                            secondary(theme, status)
                        }
                    })
                    .on_press_maybe(has_forces.then_some(Action::ToggleForceVectors)),
                button(
                    text(if is_applied { "Applied" } else { "Apply" })
                        .size(11)
                        .wrapping(text::Wrapping::None),
                )
                .padding([4, 10])
                .style(if is_applied { secondary } else { primary })
                .on_press_maybe((!is_applied).then_some(Action::ApplyTrajectoryFrame)),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            let has_frozen = studio.structure.atoms.iter().any(|a| a.frozen);
            if !is_periodic && !has_frozen && res.active_frame > 0 {
                action_row = action_row.push(studio_hint(
                    button(text("Align").size(11).wrapping(text::Wrapping::None))
                        .padding([4, 8])
                        .style(secondary)
                        .on_press(Action::AlignFrameToStart),
                    "Kabsch-align this frame and forces onto starting orientation",
                    tooltip::Position::Top,
                ));
            }
            if studio.pre_apply_structure.is_some() {
                action_row = action_row.push(
                    button(text("Revert").size(11).wrapping(text::Wrapping::None))
                        .padding([4, 8])
                        .style(secondary)
                        .on_press(Action::RevertTrajectory),
                );
            }
            res_col = res_col.push(action_row);
            res_col = res_col.push(scrubber);
        } else if has_forces {
            res_col = res_col.push(
                row![
                    text("Force vectors").size(11).style(muted_text),
                    Space::new().width(Length::Fill),
                    button(
                        text(if forces_active {
                            "Hide forces"
                        } else {
                            "Show forces"
                        })
                        .size(11)
                    )
                    .padding([4, 10])
                    .style(move |theme, status| {
                        if forces_active {
                            control(true)(theme, status)
                        } else {
                            secondary(theme, status)
                        }
                    })
                    .on_press(Action::ToggleForceVectors),
                ]
                .align_y(Alignment::Center),
            );
        }

        col = col.push(section_card("Calculation Results", res_col.into()));
    }

    if cfg.family == BackendFamily::Mlip && !cfg.mlip_model.is_native_mlip() {
        let mut proto = column![
            row![
                text("Worker stdio (reshiki.mlip.v1)")
                    .size(10.5)
                    .style(muted_text),
                Space::new().width(Length::Fill),
                text(&cfg.worker_status).size(10).style(muted_text),
            ]
            .align_y(Alignment::Center),
            row![
                text_input("worker command", &cfg.worker_cmd)
                    .on_input(Action::SetWorkerCmd)
                    .style(crate::appearance::input_style)
                    .size(11)
                    .padding(5)
                    .width(Length::Fill),
                button(text("Test").size(11.5))
                    .padding([5, 9])
                    .style(secondary)
                    .on_press(Action::TestMlipWorker),
                button(text("Copy").size(11.5))
                    .padding([5, 9])
                    .style(secondary)
                    .on_press(Action::CopyWorkerCmd),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            button(
                text(if cfg.show_protocol {
                    "Hide JSONL request payload"
                } else {
                    "Inspect JSONL request payload"
                })
                .size(11.5)
                .width(Length::Fill)
                .center(),
            )
            .width(Length::Fill)
            .padding([6, 10])
            .style(secondary)
            .on_press(Action::ToggleProtocolPreview),
        ]
        .spacing(6);
        if cfg.show_protocol {
            let payload = mlip_protocol_preview(&studio.structure, cfg);
            proto = proto.push(
                container(
                    scrollable(
                        text(payload)
                            .size(9.8)
                            .font(Font::MONOSPACE)
                            .wrapping(text::Wrapping::None),
                    )
                    .direction(scrollable::Direction::Both {
                        vertical: scrollable::Scrollbar::new().width(6).scroller_width(4),
                        horizontal: scrollable::Scrollbar::new().width(6).scroller_width(4),
                    })
                    .style(slim_scrollbar)
                    .width(Length::Fill)
                    .height(144),
                )
                .width(Length::Fill)
                .padding(7)
                .style(code_surface),
            );
        }
        col = col.push(section_card("MLIP Worker Protocol", proto.into()));
    }

    col.into()
}

fn vibrational_modes<'a>(studio: &Studio, result: &'a ComputeResult) -> Element<'a, Action> {
    let playable = result
        .modes
        .get(studio.active_mode)
        .is_some_and(|mode| !mode.displacements.is_empty());
    let mut modes = column![].spacing(2);
    for (i, mode) in result.modes.iter().enumerate() {
        let imaginary = mode.freq_cm1 < -10.0;
        let frequency = format!(
            "{:>8.1} cm⁻¹{}",
            mode.freq_cm1,
            if imaginary { " · Imaginary" } else { "" }
        );
        let intensity = mode
            .ir_intensity_km_mol
            .map_or_else(|| "—".into(), |v| format!("{v:.1} km/mol"));
        let entry = row![
            text((i + 1).to_string())
                .width(28)
                .size(11)
                .style(muted_text),
            text(frequency)
                .width(Length::Fill)
                .size(11)
                .style(if imaginary { error_text } else { muted_text }),
            text(intensity).size(11),
        ]
        .align_y(Alignment::Center);
        modes = modes.push(
            button(entry)
                .padding([4, 7])
                .width(Length::Fill)
                .style(control(studio.active_mode == i))
                .on_press(Action::SelectMode(i)),
        );
    }
    let mut content = column![
        row![
            button(
                text(if studio.mode_animating {
                    "Pause"
                } else {
                    "Play"
                })
                .size(11)
            )
            .padding([4, 10])
            .style(primary)
            .on_press_maybe(playable.then_some(Action::ToggleModeAnimation)),
            text("Amplitude").size(11).style(muted_text),
            slider(0.0..=2.0, studio.mode_amplitude, Action::SetModeAmplitude).step(0.05_f32),
            text(format!("{:.2} Å", studio.mode_amplitude)).size(11),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
        scrollable(modes)
            .height((result.modes.len() as f32 * 25.0).min(120.0))
            .style(slim_scrollbar),
    ]
    .spacing(5);
    for (label, value) in [
        ("Zero-point energy", result.zpe_ev),
        ("Enthalpy correction", result.enthalpy_correction_ev),
        ("Gibbs correction", result.gibbs_correction_ev),
    ] {
        if let Some(ev) = value {
            content = content.push(row![
                text(label).size(11).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{ev:.3} eV")).size(11),
            ]);
        }
    }
    content.into()
}
