//! Input inspector for file formats, calculation parameters and generated file previews.
use super::super::compute::ComputeTask;
use super::super::input::{InputFormat, generate_files, vasp_potcar_order};
use super::super::{Action, InputField, Studio};
use super::{
    code_surface, labeled_input, labeled_input_with_hint, notice_surface, section_card,
    segmented_pair_fill, slim_scrollbar,
};
use crate::app::workspace::{error_text, muted_text, segment, segment_track};
use crate::appearance::{primary, secondary};
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Font, Length};
use reshiki::qc_input::Job as QcJob;

pub(super) fn input_page(studio: &Studio) -> Element<'_, Action> {
    let inp = &studio.input;
    let is_periodic = studio.structure.cell.is_some();
    let mut col = column![].spacing(10);

    let mol_track = container(
        row(InputFormat::MOLECULAR.into_iter().map(|fmt| {
            button(
                text(fmt.label())
                    .size(11)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([5, 2])
            .style(segment(inp.format == fmt))
            .on_press(Action::SetInputFormat(fmt))
            .into()
        }))
        .spacing(2),
    )
    .padding(2)
    .style(segment_track);

    let per_track = container(
        row(InputFormat::PERIODIC_AND_MLIP.into_iter().map(|fmt| {
            button(
                text(fmt.label())
                    .size(11)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([5, 2])
            .style(segment(inp.format == fmt))
            .on_press(Action::SetInputFormat(fmt))
            .into()
        }))
        .spacing(2),
    )
    .padding(2)
    .style(segment_track);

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
        mol_track,
        text(per_hdr).size(10.5).style(muted_text),
        per_track,
    ]
    .spacing(4);

    if let Some(res) = &studio.compute_result
        && res.applied_frame.is_none()
        && res.frames.len() > 1
    {
        cfg_col = cfg_col.push(
            container(
                row![
                    text(format!(
                        "Exporting unoptimized geometry (frame {} ready)",
                        res.active_frame
                    ))
                    .size(10.5)
                    .style(muted_text)
                    .width(Length::Fill),
                    button(text("Apply").size(10.5))
                        .padding([3, 9])
                        .style(primary)
                        .on_press(Action::ApplyTrajectoryFrame),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 7])
            .style(notice_surface),
        );
    } else {
        let geom_src = match studio.compute_result.as_ref().and_then(|r| r.applied_frame) {
            Some(k) => format!("Geometry source: Working structure (applied frame {k})"),
            None => "Geometry source: Working structure".into(),
        };
        cfg_col = cfg_col.push(text(geom_src).size(10.5).style(muted_text));
    }

    if is_periodic && inp.format.is_molecular_qc() {
        cfg_col = cfg_col.push(
            container(
                row![
                    text("Periodic cell active — molecular QC exports cluster coordinates only.")
                        .size(10.5)
                        .style(error_text)
                        .width(Length::Fill),
                    button(text("Use VASP").size(10.5))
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
            let job_track = container(
                row(
                    [QcJob::SinglePoint, QcJob::Optimize, QcJob::OptFreq].map(|job| {
                        button(
                            text(job.label())
                                .size(10.5)
                                .center()
                                .wrapping(text::Wrapping::None),
                        )
                        .width(Length::Fill)
                        .padding([4, 2])
                        .style(segment(inp.qc_job == job))
                        .on_press(Action::SetQcJob(job))
                        .into()
                    }),
                )
                .spacing(2),
            )
            .padding(2)
            .style(segment_track);
            cfg_col = cfg_col.push(job_track);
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
                cfg_col = cfg_col.push(text(warn).size(10.5).style(error_text));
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
            for warn in inp.numeric_warnings() {
                cfg_col = cfg_col.push(text(warn).size(10.5).style(error_text));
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
                button(text("Switch to extXYZ").size(11))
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
        cfg_col = cfg_col.push(
            text(format!(
                "{frozen_n} frozen {} included as constraints.",
                if frozen_n == 1 { "atom" } else { "atoms" }
            ))
            .size(10.5)
            .style(muted_text),
        );
    }
    col = col.push(section_card("Calculation Input", cfg_col.into()));

    match generate_files(&studio.structure, inp, &studio.compute) {
        Ok(files) => {
            let active_idx = inp.active_file.min(files.len().saturating_sub(1));
            let mut prev_col = column![].spacing(7);
            for warning in files.iter().flat_map(|file| &file.warnings) {
                prev_col = prev_col.push(text(warning.clone()).size(10.5).style(muted_text));
            }
            if files.len() > 1 {
                let file_track = container(
                    row(files.iter().enumerate().map(|(i, f)| {
                        button(
                            text(f.name.clone())
                                .size(11)
                                .center()
                                .wrapping(text::Wrapping::None),
                        )
                        .width(Length::Fill)
                        .padding([4, 4])
                        .style(segment(i == active_idx))
                        .on_press(Action::SelectInputFile(i))
                        .into()
                    }))
                    .spacing(2),
                )
                .padding(2)
                .style(segment_track);
                prev_col = prev_col.push(file_track);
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
                    let slab_note = if studio.structure.is_slab() {
                        " · Slab k_c = 1"
                    } else {
                        ""
                    };
                    prev_col = prev_col.push(
                        text(format!("POTCAR order: {order}{slab_note}"))
                            .size(10.5)
                            .font(Font::MONOSPACE)
                            .style(muted_text),
                    );
                }

                let mut btn_row = row![
                    button(
                        text(format!("Copy {}", active.name))
                            .size(12)
                            .width(Length::Fill)
                            .center(),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(secondary)
                    .on_press(Action::CopyActiveInput),
                ]
                .spacing(6);
                if files.len() > 1 {
                    btn_row = btn_row.push(
                        button(
                            text(format!("Save bundle ({})", files.len()))
                                .size(12)
                                .width(Length::Fill)
                                .center(),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(primary)
                        .on_press(Action::SaveInputBundle),
                    );
                } else {
                    btn_row = btn_row.push(
                        button(text("Save file…").size(12).width(Length::Fill).center())
                            .width(Length::Fill)
                            .padding([6, 10])
                            .style(primary)
                            .on_press(Action::SaveActiveInput),
                    );
                }
                prev_col = prev_col.push(btn_row);
            }
            col = col.push(section_card("Preview & Export", prev_col.into()));
        }
        Err(err) => {
            col = col.push(section_card(
                "Preview & Export",
                text(err).size(11.5).style(error_text).into(),
            ));
        }
    }

    col.into()
}
