//! Input inspector for file formats, calculation parameters and generated file previews.
use super::super::compute::ComputeTask;
use super::super::input::{InputFormat, templates_for, vasp_potcar_order};
use super::super::{Action, InputField, Studio};
use super::{
    code_surface, full_button, labeled_input, labeled_input_with_hint, notice_surface,
    section_card, section_card_lazy, segmented_pair_fill, slim_scrollbar, tab_row,
};
use crate::app::workspace::{error_text, muted_text};
use crate::appearance::{primary, secondary};
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Font, Length};
use reshiki::qc_input::{self, Job as QcJob, Template as QcTemplate};

pub(super) fn input_page<'a>(
    studio: &'a Studio,
    saved_templates: &'a [QcTemplate],
) -> Element<'a, Action> {
    let inp = &studio.input;
    let is_periodic = studio.structure.cell.is_some();
    let mut col = column![].spacing(10);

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
                "TS / NEB (QST2 / NEB-TS)",
                studio.neb_input_mode,
                Action::SetNebInputMode(true),
            ),
        ));
    }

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
            let templates = templates_for(inp.format, saved_templates);
            let selected_template = inp
                .preset_name
                .as_deref()
                .and_then(|name| templates.iter().find(|t| t.0.name == name).cloned());
            cfg_col = cfg_col.push(
                column![
                    text("Preset").size(10.5).style(muted_text),
                    crate::appearance::pick_list(templates, selected_template, |choice| {
                        Action::ApplyQcTemplate(choice.0)
                    })
                    .placeholder("Custom settings…")
                    .width(Length::Fill)
                    .text_size(11.5),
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
            cfg_col = cfg_col.push(
                text(qc_input::output_check(inp.qc_job, &inp.method))
                    .size(10.5)
                    .style(muted_text),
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
        super::super::input::InputConfig::moves_atoms_qc_job(inp.qc_job)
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
    col = col.push(section_card(studio, "Calculation Input", cfg_col.into()));

    col.push(section_card_lazy(studio, "Preview & Export", || {
        preview(studio)
    }))
    .into()
}

fn preview(studio: &Studio) -> Element<'_, Action> {
    let inp = &studio.input;
    match studio.generated_input_files() {
        Ok(files) => {
            let active_idx = inp.active_file.min(files.len().saturating_sub(1));
            let mut prev_col = column![].spacing(7);
            for warning in files.iter().flat_map(|file| &file.warnings) {
                prev_col = prev_col.push(text(warning.clone()).size(10.5).style(muted_text));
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
                    prev_col = prev_col.push(
                        text(format!("POTCAR order: {order}{slab_note}"))
                            .size(10.5)
                            .font(Font::MONOSPACE)
                            .style(muted_text),
                    );
                }

                let mut btn_row = row![
                    full_button(format!("Copy {}", active.name), 12.0, [6, 10])
                        .style(secondary)
                        .on_press(Action::CopyActiveInput),
                ]
                .spacing(6);
                if files.len() > 1 {
                    btn_row = btn_row.push(
                        full_button(format!("Save bundle ({})", files.len()), 12.0, [6, 10])
                            .style(primary)
                            .on_press(Action::SaveInputBundle),
                    );
                } else {
                    btn_row = btn_row.push(
                        full_button("Save file…", 12.0, [6, 10])
                            .style(primary)
                            .on_press(Action::SaveActiveInput),
                    );
                }
                prev_col = prev_col.push(btn_row);
            }
            prev_col.into()
        }
        Err(err) => text(err).size(11.5).style(error_text).into(),
    }
}
