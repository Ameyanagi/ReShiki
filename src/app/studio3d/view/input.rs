//! Input inspector for file formats, calculation parameters and generated file previews.
use super::super::compute::ComputeTask;
use super::super::hpc::HpcScheduler;
use super::super::input::{InputFormat, templates_for, vasp_potcar_order};
use super::super::structure::{OniomLayer, Structure};
use super::super::{Action, InputField, Studio};
use super::{
    code_surface, full_button, labeled_input, labeled_input_with_hint, notice_surface,
    section_card, section_card_lazy, segmented_pair_fill, semibold, slim_scrollbar, tab_row,
};
use crate::app::workspace::{control, error_text, muted_text};
use crate::appearance::{primary, secondary};
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Alignment, Element, Font, Length};
use reshiki::accessibility::{button, select, static_text, status};
use reshiki::qc_input::{self, Job as QcJob, Template as QcTemplate};

pub(super) fn input_page<'a>(
    studio: &'a Studio,
    saved_templates: &'a [QcTemplate],
) -> Element<'a, Action> {
    let inp = &studio.input;
    let endpoints = studio.input_endpoints();
    let source = endpoints.map_or(&studio.structure, |(reactant, _)| reactant);
    let is_periodic = source.cell.is_some();
    let save_note = "Save keeps the working structure and calculation input setup. Results, trajectories, overlay references, NEB endpoints, drawing links, the batch queue, HPC and worker settings are excluded.";
    let mut col = column![static_text(
        "studio3d-save-scope",
        save_note,
        text(save_note).size(11).style(muted_text)
    )]
    .spacing(10);
    if studio.has_trajectory() {
        col = col.push(
            button(
                "studio3d-export-trajectory",
                "Export trajectory (.xyz)",
                text("Export trajectory (.xyz)")
                    .size(11.5)
                    .width(Length::Fill)
                    .center(),
            )
            .width(Length::Fill)
            .padding([6, 10])
            .style(secondary)
            .on_press(Action::ExportTrajectory),
        );
    }

    let format_tabs =
        |fmt: InputFormat| (fmt.label(), inp.format == fmt, Action::SetInputFormat(fmt));

    // Keep format groups in a fixed order for muscle memory; mark the matching group.
    let mol_hdr = if is_periodic {
        "Molecular QC (cluster)"
    } else {
        "Molecular QC · recommended"
    };
    let per_hdr = if is_periodic {
        "Periodic DFT & MLIP · recommended"
    } else {
        "Periodic DFT & MLIP"
    };
    let mut cfg_col = column![
        text(mol_hdr).size(10.5).style(muted_text),
        tab_row(InputFormat::MOLECULAR.map(format_tabs), 11.0, [5, 2]),
        text(per_hdr).size(10.5).style(muted_text),
        tab_row(
            InputFormat::PERIODIC_AND_MLIP.map(format_tabs),
            11.0,
            [5, 2]
        ),
    ]
    .spacing(4);

    if studio.has_neb_endpoints() {
        cfg_col = cfg_col.push(segmented_pair_fill(
            (
                "Single structure",
                !studio.neb_input_mode,
                Action::SetNebInputMode(false),
            ),
            (
                if inp.format.is_periodic_code() {
                    "NEB path"
                } else {
                    "TS / NEB (QST2 / NEB-TS)"
                },
                studio.neb_input_mode,
                Action::SetNebInputMode(true),
            ),
        ));
    }

    if endpoints.is_some() {
        let note = if studio.showing_neb_images()
            && studio
                .neb_summary
                .as_ref()
                .is_some_and(|n| !n.energies_kcal.is_empty() && !n.has_ts_guess())
        {
            "Using only the endpoints. The marked image is not above both endpoints."
        } else {
            "Using the captured reactant and product geometries."
        };
        cfg_col = cfg_col.push(static_text(
            "studio3d-input-geometry",
            note,
            text(note).size(10.5).style(muted_text),
        ));
    } else {
        let geometry = if let Some(res) = &studio.compute_result
            && let Some(k) = res.applied_frame
        {
            format!("Working structure (applied {})", res.frame_label(k))
        } else {
            "Exporting working structure".into()
        };
        let mut row = row![static_text(
            "studio3d-input-geometry",
            geometry.clone(),
            text(geometry)
                .size(10.5)
                .style(muted_text)
                .width(Length::Fill)
        ),]
        .spacing(6)
        .align_y(Alignment::Center);
        if let Some(res) = &studio.compute_result
            && studio.has_trajectory()
            && res.applied_frame != Some(res.active_frame)
        {
            let label = format!("Apply {}", res.frame_label(res.active_frame));
            row = row.push(
                button(
                    "studio3d-input-apply",
                    label.clone(),
                    text(label).size(10.5),
                )
                .padding([3, 9])
                .style(primary)
                .on_press(Action::ApplyTrajectoryFrame),
            );
        }
        cfg_col = cfg_col.push(
            container(row)
                .width(Length::Fill)
                .padding([5, 7])
                .style(notice_surface),
        );
    }

    if is_periodic && inp.format.is_molecular_qc() {
        let warning = "Periodic cell active — molecular QC exports cluster coordinates only.";
        cfg_col = cfg_col.push(
            container(
                row![
                    status(
                        "studio3d-input-cluster-warning",
                        warning,
                        text(warning)
                            .size(10.5)
                            .style(error_text)
                            .width(Length::Fill)
                    ),
                    button(
                        "studio3d-input-use-vasp",
                        "Use VASP",
                        text("Use VASP").size(10.5)
                    )
                    .padding([4, 8])
                    .style(secondary)
                    .on_press(Action::SetInputFormat(InputFormat::Vasp)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([5, 7])
            .style(notice_surface),
        );
    }

    match inp.format {
        InputFormat::Gaussian | InputFormat::Orca | InputFormat::Gamess => {
            let templates = templates_for(inp.format, saved_templates);
            let selected_template = inp
                .preset_name
                .as_deref()
                .and_then(|name| templates.iter().find(|t| t.0.name == name).cloned());
            cfg_col = cfg_col.push(
                column![
                    text("Preset").size(10.5).style(muted_text),
                    select(
                        "studio3d-input-template",
                        "Preset",
                        templates.clone(),
                        selected_template
                            .as_ref()
                            .map(ToString::to_string)
                            .unwrap_or_default(),
                        |choice| Action::ApplyQcTemplate(choice.0),
                        crate::appearance::pick_list(templates, selected_template, |choice| {
                            Action::ApplyQcTemplate(choice.0)
                        })
                        .placeholder("Custom settings…")
                        .width(Length::Fill)
                        .text_size(11.5)
                    ),
                ]
                .spacing(2),
            );
            cfg_col = cfg_col.push(tab_row(
                [QcJob::SinglePoint, QcJob::Optimize, QcJob::OptFreq]
                    .map(|job| (job.label(), inp.qc_job == job, Action::SetQcJob(job))),
                10.5,
                [4, 2],
            ));
            if !matches!(
                inp.qc_job,
                QcJob::SinglePoint | QcJob::Optimize | QcJob::OptFreq
            ) {
                cfg_col = cfg_col.push(
                    text(format!("Active job: {}", inp.qc_job.label()))
                        .size(10.5)
                        .style(muted_text),
                );
            }
            cfg_col = cfg_col.push(
                row![
                    labeled_input("Method", &inp.method, |v| {
                        Action::InputField(InputField::Method, v)
                    }),
                    labeled_input("Basis", &inp.basis, |v| {
                        Action::InputField(InputField::Basis, v)
                    }),
                ]
                .spacing(6),
            );
            cfg_col = cfg_col.push(labeled_input_with_hint(
                "Keywords",
                "Optional extra keywords…",
                &inp.extra,
                |v| Action::InputField(InputField::Extra, v),
            ));
            let mult_hint = inp
                .electronic_state(source)
                .map_or_else(|_| "Auto".to_owned(), |(_, mult)| format!("Auto ({mult})"));
            cfg_col = cfg_col.push(
                row![
                    labeled_input_with_hint(
                        "Charge",
                        &format!("Auto ({})", source.total_charge()),
                        &inp.charge,
                        |v| { Action::InputField(InputField::Charge, v) }
                    ),
                    labeled_input_with_hint("Multiplicity", &mult_hint, &inp.multiplicity, |v| {
                        Action::InputField(InputField::Multiplicity, v)
                    }),
                ]
                .spacing(6),
            );
            cfg_col = cfg_col.push(
                text(qc_input::output_check(inp.qc_job, &inp.method))
                    .size(10.5)
                    .style(muted_text),
            );
            if let Some(warn) = inp.parity_warning(source) {
                cfg_col = cfg_col.push(status(
                    "studio3d-input-parity",
                    warn.clone(),
                    text(warn).size(10.5).style(error_text),
                ));
            }
        }
        InputFormat::Vasp | InputFormat::QuantumEspresso => {
            cfg_col = cfg_col.push(
                row![
                    labeled_input("ENCUT (eV)", &inp.encut_ev, |v| {
                        Action::InputField(InputField::Encut, v)
                    }),
                    labeled_input("k-spacing (Å⁻¹)", &inp.kspacing, |v| {
                        Action::InputField(InputField::Kspacing, v)
                    }),
                ]
                .spacing(6),
            );
            for (i, warn) in inp.numeric_warnings().into_iter().enumerate() {
                cfg_col = cfg_col.push(status(
                    format!("studio3d-input-numeric-{i}"),
                    warn.clone(),
                    text(warn).size(10.5).style(error_text),
                ));
            }
            cfg_col = cfg_col.push(segmented_pair_fill(
                (
                    "Fractional (Direct)",
                    inp.direct_coords,
                    Action::SetDirectCoords(true),
                ),
                (
                    "Cartesian (Å)",
                    !inp.direct_coords,
                    Action::SetDirectCoords(false),
                ),
            ));
        }
        InputFormat::AseMlip => {
            cfg_col = cfg_col.push(
                button(
                    "studio3d-input-extxyz",
                    "Switch to extXYZ",
                    text("Switch to extXYZ").size(11),
                )
                .padding([5, 8])
                .style(secondary)
                .on_press(Action::SetInputFormat(InputFormat::ExtXyz)),
            );
        }
        InputFormat::Xyz | InputFormat::ExtXyz => {}
    }

    let frozen_n = source.frozen_count();
    let moves_atoms = if inp.format.is_periodic_code() {
        endpoints.is_some()
            || matches!(
                studio.compute.task,
                ComputeTask::GeometryOpt | ComputeTask::CellOpt | ComputeTask::MolecularDynamics
            )
    } else {
        super::super::input::InputConfig::moves_atoms_qc_job(inp.qc_job)
    };
    if frozen_n > 0 && moves_atoms && inp.includes_frozen_atoms() {
        let note = format!(
            "{frozen_n} frozen {} included as constraints.",
            if frozen_n == 1 { "atom" } else { "atoms" }
        );
        cfg_col = cfg_col.push(static_text(
            "studio3d-input-frozen",
            note.clone(),
            text(note).size(10.5).style(muted_text),
        ));
    }
    col = col.push(section_card(studio, "Calculation Input", cfg_col.into()));

    col = col.push(section_card_lazy(studio, "Preview & Export", || {
        preview(studio)
    }));
    if let Some((reactant, product)) = endpoints.filter(|_| inp.format.is_periodic_code()) {
        col = col.push(section_card_lazy(studio, "Captured initial spin", || {
            column![
                text(format!("Reactant · {}",spin_summary(reactant))).size(10.5),
                text(format!("Product · {}",spin_summary(product))).size(10.5),
                text("To change a moment, edit the single structure and recapture that endpoint in Compute.").size(10.5).style(muted_text),
            ].spacing(6).into()
        }));
    } else {
        col = col.push(section_card(
            studio,
            "QM/MM Layers & Initial Spin",
            oniom_spin_card(studio),
        ));
    }
    col = col.push(section_card_lazy(
        studio,
        "Z-Matrix (XYZ ↔ Internal)",
        || zmatrix_card(studio),
    ));
    col = col.push(section_card(
        studio,
        "Batch Project & Remote HPC",
        batch_hpc_card(studio),
    ));
    col.into()
}

fn spin_summary(structure: &Structure) -> String {
    let mut spins = structure
        .atoms
        .iter()
        .enumerate()
        .filter(|(_, a)| a.magmom != 0.);
    let listed: Vec<_> = spins
        .by_ref()
        .take(12)
        .map(|(i, a)| format!("{}{} ({:+.2} μB)", a.display_symbol(), i + 1, a.magmom))
        .collect();
    if listed.is_empty() {
        return "No initial magnetic moments.".into();
    }
    let mut summary = listed.join(", ");
    let remaining = spins.count();
    if remaining > 0 {
        summary.push_str(&format!(" and {remaining} more"));
    }
    summary
}

fn oniom_spin_card(studio: &Studio) -> Element<'_, Action> {
    let sel_count = studio.selection.len();
    let has_sel = sel_count > 0;
    let (h_n, m_n, l_n) = studio.structure.layer_counts();
    let layer_summary = if studio.structure.has_oniom_layers() {
        format!("ONIOM active · High: {h_n} · Med: {m_n} · Low: {l_n}")
    } else {
        "No ONIOM / QM-MM layers assigned (all atoms single-level).".into()
    };

    let layer_row = row(OniomLayer::ALL.into_iter().map(|layer| {
        full_button(layer.label(), 10.5, [4, 4])
            .style(secondary)
            .on_press_maybe(has_sel.then_some(Action::SetSelectedLayer(layer)))
            .into()
    }))
    .spacing(4);

    let mut card = column![
        row![
            text(layer_summary)
                .size(10.5)
                .style(muted_text)
                .width(Length::Fill),
            button(
                "studio3d-clear-layers",
                "Clear ONIOM layers",
                text("Clear").size(10.0)
            )
            .padding([3, 7])
            .style(secondary)
            .on_press_maybe(
                studio
                    .structure
                    .has_oniom_layers()
                    .then_some(Action::ClearAllLayers)
            ),
        ]
        .align_y(Alignment::Center)
        .spacing(6),
        layer_row,
        row![
            container(labeled_input(
                "Initial spin (μB)",
                &studio.spin_input,
                Action::SetSpinInput
            ))
            .width(110),
            full_button(
                if has_sel {
                    "Apply spin to selection"
                } else {
                    "Select atoms first"
                },
                11.0,
                [5, 8]
            )
            .style(secondary)
            .on_press_maybe(has_sel.then_some(Action::ApplySelectedSpin)),
        ]
        .spacing(6)
        .align_y(Alignment::End),
        text(spin_summary(&studio.structure))
            .size(10.5)
            .style(muted_text),
    ]
    .spacing(7);
    if !has_sel {
        card = card.push(
            text("Tip: select atoms in the 3D viewport to tag High (QM) / Med / Low (MM) layers or set spin moments.")
                .size(10.0)
                .style(muted_text),
        );
    }
    card.into()
}

fn zmatrix_card(studio: &Studio) -> Element<'_, Action> {
    let cached_preview;
    let has_input = !studio.zmatrix_input.trim().is_empty();
    let draft = has_input && !studio.zmatrix_synced;
    let preview_text: &str = if !has_input {
        cached_preview = studio.zmatrix_preview();
        &cached_preview
    } else {
        &studio.zmatrix_input
    };
    let lines = column(
        preview_text
            .lines()
            .take(super::super::zmatrix::PREVIEW_ROWS)
            .enumerate()
            .map(|(i, l)| {
                row![
                    text(format!("{:>2}│", i + 1))
                        .size(9.5)
                        .font(Font::MONOSPACE)
                        .style(muted_text)
                        .width(24),
                    text(l.to_owned()).size(9.8).font(Font::MONOSPACE),
                ]
                .spacing(4)
                .into()
            }),
    )
    .spacing(1);

    column![
        row![
            full_button("Sync from 3D", 11.0, [5, 7])
                .style(secondary)
                .on_press_maybe(
                    (!studio.structure.atoms.is_empty())
                        .then_some(Action::SyncZMatrixFromStructure)
                ),
            full_button(if draft { "Copy draft" } else { "Copy" }, 11.0, [5, 7])
                .style(secondary)
                .on_press_maybe(
                    (has_input || !studio.structure.atoms.is_empty())
                        .then_some(Action::CopyZMatrix)
                ),
            full_button("Apply to 3D", 11.0, [5, 7])
                .style(primary)
                .on_press_maybe(has_input.then_some(Action::ApplyZMatrix)),
        ]
        .spacing(5),
        container(scrollable(lines).height(142).style(slim_scrollbar))
            .width(Length::Fill)
            .padding([6, 8])
            .style(code_surface),
        labeled_input(
            "Edit / paste Z-Matrix (';' separates rows)",
            &studio.zmatrix_input,
            Action::SetZMatrixInput
        ),
    ]
    .spacing(6)
    .into()
}

fn batch_hpc_card(studio: &Studio) -> Element<'_, Action> {
    let has_atoms = !studio.structure.atoms.is_empty();
    let has_traj = studio.has_trajectory();
    let remote_enabled = !cfg!(target_arch = "wasm32") && !studio.hpc.ssh_host.trim().is_empty();
    let sched_tabs = tab_row(
        HpcScheduler::ALL.map(|s| {
            (
                s.label(),
                studio.hpc.scheduler == s,
                Action::SetHpcScheduler(s),
            )
        }),
        11.0,
        [4, 4],
    )
    .padding(2);

    let mut card = column![
        row![
            text(format!("Batch Queue ({})", studio.batch_queue.len()))
                .size(11.0)
                .font(semibold()),
            Space::new().width(Length::Fill),
            button(
                "studio3d-batch-current",
                "Add current structure to queue",
                text("+ Current").size(10.5)
            )
            .padding([3, 7])
            .style(secondary)
            .owner(studio.image_owner)
            .on_press_maybe(has_atoms.then_some(Action::BatchAddCurrent)),
            button(
                "studio3d-batch-trajectory",
                "Add trajectory to queue",
                text(if studio.showing_neb_images() {
                    "+ Images"
                } else {
                    "+ Frames"
                })
                .size(10.5)
            )
            .padding([3, 7])
            .style(secondary)
            .owner(studio.image_owner)
            .on_press_maybe(has_traj.then_some(Action::BatchAddTrajectory)),
            button(
                "studio3d-batch-clear",
                "Clear batch queue",
                text("Clear").size(10.5)
            )
            .padding([3, 7])
            .style(secondary)
            .owner(studio.image_owner)
            .on_press_maybe((!studio.batch_queue.is_empty()).then_some(Action::BatchClear)),
        ]
        .align_y(Alignment::Center)
        .spacing(4),
    ]
    .spacing(7);

    if !studio.batch_queue.is_empty() {
        let molecular = studio.input.format.is_molecular_qc();
        let mut q_rows = column![].spacing(2);
        for (i, entry) in studio.batch_queue.iter().enumerate() {
            let meta = match (entry.rel_kcal, entry.energy_ev) {
                (Some(dk), _) => format!("{dk:+.2} kcal/mol · {} at", entry.structure.atoms.len()),
                (None, Some(e)) => format!("{e:.3} eV · {} at", entry.structure.atoms.len()),
                (None, None) => format!("{} atoms", entry.structure.atoms.len()),
            };
            let mut label = format!("job {} · {} · {meta}", i + 1, entry.name);
            let mut job = column![
                row![
                    text(&entry.name)
                        .width(Length::Fill)
                        .size(11.0)
                        .font(semibold()),
                    text(meta).size(10.0).style(muted_text),
                ]
                .spacing(4)
            ];
            if molecular {
                let charge = entry.charge.trim();
                let mult = entry.multiplicity.trim();
                let state = format!(
                    "Charge {} · Multiplicity {}",
                    if charge.is_empty() { "Auto" } else { charge },
                    if mult.is_empty() { "Auto" } else { mult }
                );
                label.push_str(&format!(" · {state}"));
                job = job.push(text(state).size(10.0).style(muted_text));
            }
            q_rows = q_rows.push(
                row![
                    button(
                        format!("studio3d-batch-load-{i}"),
                        format!("Load {label}"),
                        row![
                            text(format!("{:02}", i + 1))
                                .width(22)
                                .size(10.5)
                                .style(muted_text),
                            job.width(Length::Fill),
                        ]
                        .align_y(Alignment::Center)
                    )
                    .padding([4, 7])
                    .width(Length::Fill)
                    .style(control(false))
                    .owner(studio.image_owner)
                    .on_press(Action::BatchLoadEntry(i)),
                    button(
                        format!("studio3d-batch-remove-{i}"),
                        format!("Remove {label} from queue"),
                        text("×").size(11.0)
                    )
                    .padding([4, 6])
                    .style(secondary)
                    .owner(studio.image_owner)
                    .on_press(Action::BatchRemoveEntry(i)),
                ]
                .align_y(Alignment::Center)
                .spacing(4),
            );
        }
        let row_height = if molecular { 40.0 } else { 28.0 };
        card = card.push(
            scrollable(q_rows)
                .height((studio.batch_queue.len() as f32 * row_height).clamp(32.0, 120.0))
                .style(slim_scrollbar),
        );
        if molecular {
            let hint = "Each job keeps its charge and multiplicity. To change them, remove the job and add it again.";
            card = card.push(static_text(
                "studio3d-batch-state",
                hint,
                text(hint).size(10.5).style(muted_text),
            ));
        }
    }

    card = card.push(
        column![
            text(if cfg!(target_arch = "wasm32") {
                "Scheduler · Project export and SSH require desktop"
            } else {
                "Scheduler & Remote SSH"
            })
            .size(10.5)
            .style(muted_text),
            sched_tabs,
            row![
                labeled_input("SSH host", &studio.hpc.ssh_host, Action::SetHpcHost),
                labeled_input(
                    "Remote dir",
                    &studio.hpc.remote_dir,
                    Action::SetHpcRemoteDir
                ),
            ]
            .spacing(6),
            row![
                labeled_input("Partition", &studio.hpc.partition, Action::SetHpcPartition),
                labeled_input("Walltime", &studio.hpc.walltime, Action::SetHpcWalltime),
            ]
            .spacing(6),
            row![
                text(studio.script_target()).size(11.0).font(semibold()),
                Space::new().width(Length::Fill),
                match studio.input.format {
                    InputFormat::Vasp => text("Add POTCAR before running"),
                    InputFormat::QuantumEspresso => text("Add UPF files before running"),
                    _ => text(""),
                }
                .size(10.5)
                .style(muted_text),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            row![
                full_button("Export project…", 11.0, [5, 7])
                    .style(secondary)
                    .owner(studio.image_owner)
                    .on_press_maybe(
                        (!cfg!(target_arch = "wasm32") && !studio.batch_queue.is_empty())
                            .then_some(Action::ExportBatchProject)
                    ),
                full_button("Copy submit.sh", 11.0, [5, 7])
                    .style(secondary)
                    .owner(studio.image_owner)
                    .on_press(Action::CopyHpcScript),
            ]
            .spacing(5),
            row![
                full_button(
                    if studio.hpc_submitting {
                        "Submitting…"
                    } else {
                        "Submit via SSH"
                    },
                    11.0,
                    [5, 7]
                )
                .style(primary)
                .owner(studio.image_owner)
                .on_press_maybe(
                    (remote_enabled
                        && !studio.hpc_submitting
                        && !studio.input.format.is_periodic_code())
                    .then_some(Action::SubmitHpcRemote)
                ),
                full_button("Poll queue", 11.0, [5, 7])
                    .style(secondary)
                    .owner(studio.image_owner)
                    .on_press_maybe(remote_enabled.then_some(Action::PollHpcQueue)),
            ]
            .spacing(5),
        ]
        .spacing(6),
    );

    for (label, output) in [
        ("Last submission", &studio.hpc_receipt),
        ("Last queue check", &studio.hpc_queue_output),
    ] {
        if output.trim().is_empty() {
            continue;
        }
        card = card.push(text(label).size(10.5).style(muted_text)).push(
            container(text(output).size(10.0).font(Font::MONOSPACE))
                .width(Length::Fill)
                .padding([6, 8])
                .style(code_surface),
        );
    }
    card.into()
}

fn preview(studio: &Studio) -> Element<'_, Action> {
    let inp = &studio.input;
    match studio.input_preview() {
        Ok(files) => {
            let active_idx = studio.active_input_file.min(files.len().saturating_sub(1));
            let mut prev_col = column![].spacing(7);
            for (i, warning) in files
                .iter()
                .flat_map(|item| &item.file.warnings)
                .enumerate()
            {
                prev_col = prev_col.push(static_text(
                    format!("studio3d-export-warning-{i}"),
                    warning,
                    text(warning.clone()).size(10.5).style(muted_text),
                ));
            }
            if files.len() > 1 {
                prev_col = prev_col.push(tab_row(
                    files.iter().enumerate().map(|(i, f)| {
                        (
                            f.file.name.clone(),
                            i == active_idx,
                            Action::SelectInputFile(i),
                        )
                    }),
                    11.0,
                    [4, 4],
                ));
            }
            if let Some(preview) = files.get(active_idx) {
                let active = &preview.file;
                let pages = preview.pages.len();
                let page = studio.input_preview_page.min(pages - 1);
                if pages > 1 {
                    prev_col = prev_col.push(
                        row![
                            button(
                                "studio3d-input-prev-page",
                                "Previous preview page",
                                text("Previous").size(11)
                            )
                            .style(secondary)
                            .on_press_maybe(page.checked_sub(1).map(Action::SelectInputPage)),
                            text(format!("{} / {pages}", page + 1))
                                .size(11)
                                .width(Length::Fill)
                                .center(),
                            button(
                                "studio3d-input-next-page",
                                "Next preview page",
                                text("Next").size(11)
                            )
                            .style(secondary)
                            .on_press_maybe(
                                (page + 1 < pages).then_some(Action::SelectInputPage(page + 1))
                            ),
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                    );
                }
                let code_lines = column(preview.lines(page).map(|(number, line)| {
                    row![
                        text(format!("{number:>2}│"))
                            .size(9.5)
                            .font(Font::MONOSPACE)
                            .style(muted_text)
                            .width(if pages > 1 { 42 } else { 28 }),
                        text(if line.is_empty() {
                            " ".to_owned()
                        } else {
                            line.to_owned()
                        })
                        .size(9.8)
                        .font(Font::MONOSPACE)
                        .wrapping(text::Wrapping::WordOrGlyph)
                        .width(Length::Fill),
                    ]
                    .spacing(3)
                    .into()
                }))
                .spacing(1)
                .width(Length::Fill);
                prev_col = prev_col.push(
                    iced::widget::keyed_column([(
                        (active_idx, page),
                        container(
                            scrollable(code_lines)
                                .direction(scrollable::Direction::Vertical(
                                    scrollable::Scrollbar::new().width(6).scroller_width(4),
                                ))
                                .style(slim_scrollbar)
                                .width(Length::Fill)
                                .height(204),
                        )
                        .width(Length::Fill)
                        .padding([7, 6])
                        .style(code_surface)
                        .into(),
                    )])
                    .width(Length::Fill),
                );

                if inp.format == InputFormat::Vasp {
                    let order = vasp_potcar_order(
                        studio
                            .input_endpoints()
                            .map_or(&studio.structure, |(r, _)| r),
                    );
                    let slab_note = if !studio.neb_input_mode && studio.analysis().is_slab {
                        " · Slab k_c = 1"
                    } else {
                        ""
                    };
                    let note = format!("POTCAR order: {order}{slab_note}");
                    prev_col = prev_col.push(static_text(
                        "studio3d-input-potcar",
                        note.clone(),
                        text(note)
                            .size(10.5)
                            .font(Font::MONOSPACE)
                            .style(muted_text),
                    ));
                }

                let copy = format!("Copy {}", active.name);
                let mut btn_row = row![
                    button(
                        "studio3d-copy-input",
                        copy.clone(),
                        text(copy).size(12).width(Length::Fill).center()
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(secondary)
                    .on_press(Action::CopyActiveInput),
                ]
                .spacing(6);
                if files.len() > 1 {
                    let label = if cfg!(target_arch = "wasm32") {
                        format!("Save bundle (.zip, {} files)", files.len())
                    } else {
                        format!("Save bundle ({} files, no overwrite)", files.len())
                    };
                    btn_row = btn_row.push(
                        button(
                            "studio3d-save-bundle",
                            label.clone(),
                            text(label).size(12).width(Length::Fill).center(),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(primary)
                        .on_press(Action::SaveInputBundle),
                    );
                } else {
                    btn_row = btn_row.push(
                        button(
                            "studio3d-save-input",
                            format!("Save file {}", active.name),
                            text("Save file…").size(12).width(Length::Fill).center(),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(primary)
                        .on_press(Action::SaveActiveInput),
                    );
                }
                prev_col = prev_col.push(btn_row);
            }
            prev_col.into()
        }
        Err(err) => status(
            "studio3d-input-error",
            err.clone(),
            text(err).size(11.5).style(error_text),
        ),
    }
}
