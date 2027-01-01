//! Input inspector for file formats, calculation parameters and generated file previews.
use super::super::compute::ComputeTask;
use super::super::input::{InputFormat, generate_files, vasp_potcar_order};
use super::super::{Action, InputField, Studio};
use super::{
    code_surface, full_button, labeled_input, labeled_input_with_hint, notice_surface,
    section_card, section_card_lazy, segmented_pair_fill, slim_scrollbar, tab_row,
};
use crate::app::workspace::{error_text, muted_text};
use crate::appearance::{primary, secondary};
use iced::widget::{column, container, row, scrollable, text};
use iced::{Alignment, Element, Font, Length};
use reshiki::accessibility::{button, static_text, status};
use reshiki::qc_input::Job as QcJob;

pub(super) fn input_page(studio: &Studio) -> Element<'_, Action> {
    let inp = &studio.input;
    let is_periodic = studio.structure.cell.is_some();
    let save_note = "Save keeps the working structure and input setup. Calculation results, trajectory frames and the link to the drawing are excluded.";
    let mut col = column![static_text(
        "studio3d-save-scope",
        save_note,
        text(save_note).size(11).style(muted_text)
    )]
    .spacing(10);
    if studio
        .compute_result
        .as_ref()
        .is_some_and(|result| result.frames.len() > 1)
    {
        col = col.push(
            full_button("Export trajectory (.xyz)", 11.5, [6, 10])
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

    let applied = studio.compute_result.as_ref().and_then(|r| r.applied_frame);
    let geometry = match applied {
        Some(k) => format!("Exporting working structure (applied frame {})", k + 1),
        None => "Exporting working structure".into(),
    };
    let mut source = row![static_text(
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
        && res.current_frame().is_some()
        && applied != Some(res.active_frame)
    {
        let label = format!("Apply frame {}", res.active_frame + 1);
        source = source.push(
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
        container(source)
            .width(Length::Fill)
            .padding([5, 7])
            .style(notice_surface),
    );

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
            cfg_col = cfg_col.push(tab_row(
                [QcJob::SinglePoint, QcJob::Optimize, QcJob::OptFreq]
                    .map(|job| (job.label(), inp.qc_job == job, Action::SetQcJob(job))),
                10.5,
                [4, 2],
            ));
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
            let mult_hint = inp
                .electronic_state(&studio.structure)
                .map_or_else(|_| "Auto".to_owned(), |(_, mult)| format!("Auto ({mult})"));
            cfg_col = cfg_col.push(
                row![
                    labeled_input_with_hint(
                        "Charge",
                        &format!("Auto ({})", studio.structure.total_charge()),
                        &inp.charge,
                        |v| { Action::InputField(InputField::Charge, v) }
                    ),
                    labeled_input_with_hint("Multiplicity", &mult_hint, &inp.multiplicity, |v| {
                        Action::InputField(InputField::Multiplicity, v)
                    }),
                ]
                .spacing(6),
            );
            if let Some(warn) = inp.parity_warning(&studio.structure) {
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

    let frozen_n = studio.structure.frozen_count();
    let moves_atoms = if inp.format.is_periodic_code() {
        matches!(
            studio.compute.task,
            ComputeTask::GeometryOpt | ComputeTask::CellOpt | ComputeTask::MolecularDynamics
        )
    } else {
        matches!(inp.qc_job, QcJob::Optimize | QcJob::OptFreq)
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

    col.push(section_card_lazy(studio, "Preview & Export", || {
        preview(studio)
    }))
    .into()
}

fn preview(studio: &Studio) -> Element<'_, Action> {
    let inp = &studio.input;
    match generate_files(&studio.structure, inp, &studio.compute) {
        Ok(files) => {
            let active_idx = studio.active_input_file.min(files.len().saturating_sub(1));
            let mut prev_col = column![].spacing(7);
            for (i, warning) in files.iter().flat_map(|file| &file.warnings).enumerate() {
                prev_col = prev_col.push(static_text(
                    format!("studio3d-export-warning-{i}"),
                    warning,
                    text(warning.clone()).size(10.5).style(muted_text),
                ));
            }
            if files.len() > 1 {
                prev_col = prev_col.push(tab_row(
                    files.iter().enumerate().map(|(i, f)| {
                        (f.name.clone(), i == active_idx, Action::SelectInputFile(i))
                    }),
                    11.0,
                    [4, 4],
                ));
            }
            if let Some(active) = files.get(active_idx) {
                let code_lines = column(active.text.lines().enumerate().map(|(i, line)| {
                    row![
                        text(format!("{:>2}│", i + 1))
                            .size(9.5)
                            .font(Font::MONOSPACE)
                            .style(muted_text)
                            .width(24),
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
                    .style(code_surface),
                );

                if inp.format == InputFormat::Vasp {
                    let order = vasp_potcar_order(&studio.structure);
                    let slab_note = if studio.analysis().is_slab {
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
                        format!("Save bundle in new folder ({} files)", files.len())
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
