//! Compute inspector for calculation settings, execution and results.
#[cfg(not(target_arch = "wasm32"))]
mod orbitals;

use super::super::compute::{
    BackendFamily, ComputeResult, ComputeTask, ConvergenceChart, Device, ForceFieldKind, MlipModel,
    Pressure, XtbMethod, has_frozen_internal, mlip_protocol_preview,
};
use super::super::ensemble::{ConformerEnsemble, NebPathSummary};
use super::super::{Action, Studio};
use super::ModelControls;
#[cfg(not(target_arch = "wasm32"))]
use super::run_scan_button;
use super::{
    amber_notice_surface, code_surface, destructive_button, full_button, labeled_input,
    notice_surface, section_card, segmented_pair_fill, segmented_with_reasons, semibold,
    slim_scrollbar, studio_hint, toggle_button,
};
use crate::app::workspace::{control, error_text, muted_text, segment, segment_track};
use crate::appearance::{primary, secondary};
use iced::widget::{Space, canvas, column, container, row, scrollable, slider, text, tooltip};
use iced::{Alignment, Element, Font, Length};

pub(super) fn mlip_picker<'a>(studio: &'a Studio, mlip: ModelControls<'a>) -> Element<'a, Action> {
    let cfg = &studio.compute;
    let periodic = studio.structure.cell.is_some();
    let expanded = studio.mlip_models_open;
    let label = |model| match model {
        MlipModel::OrbMolV2Fp16 => "OrbMol-v2 · FP16",
        MlipModel::OrbMolV2Fp32 => "OrbMol-v2 · FP32",
        MlipModel::OrbV3Omat => "Orb-v3 OMat",
        MlipModel::UmaS1p1 => "UMA-S-1p1",
        MlipModel::MaceMetal => "MACE-MP-0b3 · Metal",
        MlipModel::PetOamL => "PET-OAM-L",
        MlipModel::MaceMp0b3 => "MACE-MP-0b3",
        MlipModel::SevenNetOmpa => "SevenNet-MF",
        MlipModel::LocalDemo => "Local Preview",
        MlipModel::CustomStdio => "Custom JSONL worker",
    };
    let mut selectors = row![
        column![
            text(if periodic {
                "Periodic MLIP (PBC)"
            } else {
                "Molecular MLIP"
            })
            .size(10.5)
            .style(muted_text),
            reshiki::accessibility::button(
                "studio3d-model-picker",
                format!("Choose model · {}", label(cfg.mlip_model)),
                row![
                    text(label(cfg.mlip_model)).size(12).width(Length::Fill),
                    text(if expanded { "▴" } else { "▾" }).size(12),
                ]
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 9])
            .expanded(expanded)
            .style(secondary)
            .on_press(Action::ToggleMlipModels),
        ]
        .spacing(3)
        .width(Length::FillPortion(3))
    ]
    .spacing(6);
    if cfg.mlip_model.is_external_worker() || cfg.mlip_model == MlipModel::MaceMetal {
        selectors = selectors.push(
            column![
                text("Device").size(10.5).style(muted_text),
                crate::appearance::pick_list(
                    Device::ALL.as_slice(),
                    Some(cfg.device),
                    Action::SetDevice,
                )
                .width(Length::Fill)
                .text_size(12),
            ]
            .spacing(3)
            .width(Length::FillPortion(1)),
        );
    }

    let mut picker = column![selectors].spacing(4);
    if (cfg.mlip_model.catalog_id().is_some() || cfg.mlip_model == MlipModel::PetOamL)
        && !expanded
        && cfg.disabled_model(mlip.pet_disabled).is_none()
    {
        use crate::appearance::MlipDevicePref;
        let pet = cfg.mlip_model == MlipModel::PetOamL;
        let devices = row(MlipDevicePref::ALL.map(|device| {
            let label = match device {
                MlipDevicePref::Gpu if pet => "Metal",
                MlipDevicePref::Gpu => "Prefer GPU",
                _ => device.label(),
            };
            let metal_unavailable = pet
                && device == MlipDevicePref::Gpu
                && !cfg!(all(target_os = "macos", target_arch = "aarch64"));
            let selected = device == cfg.native_device;
            let button = reshiki::accessibility::button(
                format!("studio3d-native-device-{device:?}"),
                format!("Device · {label}"),
                text(label)
                    .size(11)
                    .width(Length::Fill)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .padding([4, 2])
            .checked(selected)
            .style(segment(selected))
            .on_press_maybe((!metal_unavailable).then_some(Action::SetNativeDevice(device)));
            if metal_unavailable {
                studio_hint(button, "PET Metal requires an Apple silicon Mac.", tooltip::Position::Top)
            } else if pet && device == MlipDevicePref::Auto {
                studio_hint(
                    button,
                    "Auto uses Metal on Apple silicon and CPU elsewhere unless RESHIKI_PET_DEVICE is set.",
                    tooltip::Position::Top,
                )
            } else {
                button.into()
            }
        }))
        .spacing(2);
        picker = picker.push(
            row![
                text("Device").size(10.5).style(muted_text),
                container(devices)
                    .width(Length::Fill)
                    .padding(2)
                    .style(segment_track),
            ]
            .align_y(Alignment::Center)
            .spacing(10),
        );
    }
    if expanded {
        let mut needs_worker = false;
        let mut input_warning = None;
        for (model, reason) in cfg.mlip_model_options(periodic) {
            let reason = reason.or((mlip.pet_disabled && model == MlipModel::PetOamL)
                .then_some(MlipModel::PET_DISABLED));
            let setup = model.is_external_worker() && !cfg!(target_arch = "wasm32");
            let input = model.input_unavailability(studio.engine_input());
            let detail = match reason {
                _ if input.is_some() => {
                    input_warning = input;
                    if input == Some(MlipModel::UNSUPPORTED_OG) {
                        "No Og (118)"
                    } else {
                        "Neutral only"
                    }
                }
                Some(_) if cfg!(target_arch = "wasm32") => "Desktop only",
                Some(_) if model == MlipModel::CustomStdio => "Needs setup",
                Some(_) if model.is_external_worker() => {
                    needs_worker = true;
                    "Worker missing"
                }
                Some(MlipModel::WEIGHTS_REQUIRED) => "No weights",
                Some(MlipModel::PET_DISABLED) => "Disabled",
                Some(MlipModel::PET_OVERRIDE_INVALID) => "Check path",
                Some(MlipModel::PET_SETUP_REQUIRED) => "Needs setup",
                Some(_) => "Engine unavailable",
                None if model == MlipModel::PetOamL => "Native Rust",
                None if model == MlipModel::LocalDemo => "Harmonic + LJ",
                None if model.is_external_worker() => "Worker found",
                None => "Installed",
            };
            let choice = reshiki::accessibility::button(
                format!("studio3d-model-{}", model.short_id()),
                format!("{} · {}", label(model), input.unwrap_or(detail)),
                row![
                    text(label(model)).size(11.5).width(Length::Fill),
                    text(detail).size(10.5)
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .checked(cfg.mlip_model == model)
            .style(control(cfg.mlip_model == model))
            .on_press_maybe(
                (reason.is_none() && input.is_none()).then_some(Action::SetMlipModel(model)),
            );
            let mut options = row![choice].spacing(5).align_y(Alignment::Center);
            if setup && reason.is_some() {
                options = options.push(
                    reshiki::accessibility::button(
                        format!("studio3d-worker-setup-{}", model.short_id()),
                        format!("Configure {}", label(model)),
                        text("Set up").size(11.0),
                    )
                    .padding([5, 8])
                    .style(secondary)
                    .on_press(Action::SetupMlipWorker(model))
                    .opens_editor(),
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            if reason == Some(MlipModel::PET_DISABLED) {
                options = options.push(
                    reshiki::accessibility::button(
                        "studio3d-enable-pet",
                        "Enable PET-OAM-L in Studio",
                        text("Enable").size(11),
                    )
                    .padding([5, 8])
                    .style(secondary)
                    .on_press(Action::EnablePet),
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            if reason == Some(MlipModel::WEIGHTS_REQUIRED)
                && let Some(entry) = reshiki::mlip_download::find(model.short_id())
            {
                options = options.push(
                    reshiki::accessibility::button(
                        format!("studio3d-download-{}", entry.id),
                        format!("Download {} ({} MB)", entry.short_label, entry.size_mb()),
                        text(format!("Get · {} MB", entry.size_mb())).size(10.5),
                    )
                    .padding([5, 7])
                    .style(secondary)
                    .on_press_maybe(
                        mlip.download
                            .is_none()
                            .then(|| Action::DownloadMlip(entry.id.into())),
                    ),
                );
            }
            picker = picker.push(options);
            if reason == Some(MlipModel::PET_OVERRIDE_INVALID) {
                picker = picker.push(
                    text(MlipModel::PET_OVERRIDE_INVALID)
                        .size(10.5)
                        .style(muted_text),
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            if reason == Some(MlipModel::PET_SETUP_REQUIRED)
                && input.is_none()
                && let Err(error) = reshiki_xtb_jobs::periodic::PetConfig::from_env(Some(false))
            {
                picker = picker.push(text(error).size(10.5).style(muted_text));
            }
        }
        if let Some(warning) = input_warning {
            picker = picker.push(text(warning).size(10.5).style(muted_text));
        }
        if needs_worker {
            picker = picker.push(text("External models need reshiki-mlip-worker. Choose Set up to enter the command or its full path.").size(10.5).style(muted_text));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(error) = mlip.error {
            picker = picker.push(text(error).size(11).style(error_text));
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(download) = mlip.download
        && let Some(entry) = reshiki::mlip_download::find(&download.id)
    {
        let percent = (100.0 * download.received as f64 / download.total.max(1) as f64).min(100.0);
        picker = picker.push(
            text(format!("Downloading {} · {percent:.0}%", entry.short_label))
                .size(11)
                .style(muted_text),
        );
    }
    if cfg.mlip_model == MlipModel::LocalDemo {
        let note = "Approximate preview using harmonic bonds and short-range repulsion. No ML model is used.";
        picker = picker.push(reshiki::accessibility::static_text(
            "studio3d-local-preview",
            note,
            text(note).size(10.5).style(muted_text),
        ));
    }
    if cfg.mlip_model.is_external_worker() && !expanded {
        let mut proto = column![
            text("Worker command · reshiki.mlip.v1")
                .size(10.5)
                .style(muted_text),
            row![
                reshiki::accessibility::text_input(
                    super::super::WORKER_COMMAND_ID,
                    "Worker command",
                    "worker command",
                    &cfg.worker_cmd
                )
                .track_focus(studio.image_owner, &studio.worker_focused)
                .on_input(Action::SetWorkerCmd)
                .on_submit(Action::TestMlipWorker)
                .style(crate::appearance::input_style)
                .size(11)
                .padding(5)
                .width(Length::Fill),
                reshiki::accessibility::button(
                    "studio3d-worker-check",
                    "Check worker path",
                    text("Check path").size(11.5)
                )
                .padding([5, 9])
                .style(secondary)
                .on_press(Action::TestMlipWorker),
                reshiki::accessibility::button(
                    "studio3d-worker-copy",
                    "Copy worker command",
                    text("Copy").size(11.5)
                )
                .padding([5, 9])
                .style(secondary)
                .on_press(Action::CopyWorkerCmd),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
            reshiki::accessibility::button(
                "studio3d-worker-protocol",
                "Inspect JSONL request payload",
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
            .expanded(cfg.show_protocol)
            .style(secondary)
            .on_press(Action::ToggleProtocolPreview),
        ]
        .spacing(6);
        if !cfg.worker_status.is_empty() {
            proto = proto.push(text(&cfg.worker_status).size(10.5).style(muted_text));
        }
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
        picker = picker.push(proto);
    }

    picker.into()
}

pub(super) fn compute_page<'a>(studio: &'a Studio, mlip: ModelControls<'a>) -> Element<'a, Action> {
    let cfg = &studio.compute;
    let is_periodic = studio.structure.cell.is_some();
    let input = studio.engine_input();
    let neb_error = if cfg.task == ComputeTask::Neb {
        studio.neb_setup().err()
    } else {
        None
    };
    // A valid pair has the working composition, charge and periodicity. The
    // constraints used for the calculation belong to the captured reactant.
    let run_structure = if cfg.task == ComputeTask::Neb && neb_error.is_none() {
        studio.neb_reactant.as_ref().unwrap_or(&studio.structure)
    } else {
        &studio.structure
    };
    let unavailable = cfg
        .disabled_model(mlip.pet_disabled)
        .or_else(|| cfg.unavailability_for_input(run_structure, false, input));

    let mut col = column![].spacing(10);

    let family_track = container(
        row(BackendFamily::ALL.map(|fam| {
            let selected = cfg.unavailable_saved_method.is_none() && cfg.family == fam;
            let reason = fam.unavailability(is_periodic).or_else(|| {
                (fam == BackendFamily::Xtb
                    && XtbMethod::ALL
                        .iter()
                        .all(|method| method.input_unavailability(input).is_some()))
                .then_some("No built-in xTB method supports these elements and electron count.")
            });
            let tab = reshiki::accessibility::button(
                format!("studio3d-engine-{fam:?}"),
                fam.label(),
                text(fam.label())
                    .size(11.5)
                    .center()
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .checked(selected)
            .padding([5, 4])
            .style(segment(selected))
            .on_press_maybe(reason.is_none().then_some(Action::SetBackendFamily(fam)));
            match reason {
                Some(reason) => studio_hint(tab, reason, tooltip::Position::Top),
                None => tab.into(),
            }
        }))
        .spacing(2),
    )
    .padding(3)
    .style(segment_track);

    let engine_picker: Element<'_, Action> = if let Some(saved) = &cfg.unavailable_saved_method {
        let note = if saved.trim().is_empty() {
            "Saved Compute method is not available in this build. Choose a method above before running."
                .to_owned()
        } else {
            format!(
                "Saved Compute method `{saved}` is not available in this build. Choose a method above before running."
            )
        };
        container(reshiki::accessibility::static_text(
            "studio3d-unavailable-saved-method",
            note.clone(),
            text(note).size(11).style(muted_text),
        ))
        .width(Length::Fill)
        .padding([6, 8])
        .style(amber_notice_surface)
        .into()
    } else {
        match cfg.family {
            BackendFamily::Mlip => {
                let scope = studio.viewport_scope();
                let model = cfg.mlip_model;
                mlip_picker(studio, mlip)
                    .map(move |input| Action::MlipInput(scope, model, Box::new(input)))
            }
            BackendFamily::ForceField if is_periodic => segmented_with_reasons(
                [(
                    "Polymer FF · PE, iPP, PET · CPU",
                    cfg.polymer_ff,
                    Action::SetBackendFamily(BackendFamily::ForceField),
                    BackendFamily::ForceField.unavailability(true),
                )],
                Length::Fill,
            ),
            BackendFamily::ForceField => segmented_with_reasons(
                [ForceFieldKind::Mmff94s, ForceFieldKind::Uff].map(|ff| {
                    (
                        ff.label(),
                        !cfg.polymer_ff && cfg.force_field == ff,
                        Action::SetForceField(ff),
                        BackendFamily::ForceField.unavailability(is_periodic),
                    )
                }),
                Length::Fill,
            ),
            BackendFamily::Xtb => segmented_with_reasons(
                XtbMethod::ALL.map(|method| {
                    (
                        method.label(),
                        cfg.xtb_method == method,
                        Action::SetXtbMethod(method),
                        method
                            .input_unavailability(input)
                            .or_else(|| BackendFamily::Xtb.unavailability(is_periodic)),
                    )
                }),
                Length::Fill,
            ),
        }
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
                reshiki::accessibility::button(
                    format!("studio3d-task-{t:?}"),
                    t.label(),
                    text(short)
                        .size(11.5)
                        .width(Length::Fill)
                        .center()
                        .wrapping(text::Wrapping::None),
                )
                .width(Length::Fill)
                .padding([5, 4])
                .checked(cfg.task == t)
                .style(segment(cfg.task == t))
                .on_press(Action::SetComputeTask(t))
                .into()
            }))
            .spacing(2),
        )
        .padding(2)
        .style(segment_track),
        segmented_pair_fill(
            (
                "Conformers",
                cfg.task == ComputeTask::Conformers,
                Action::SetComputeTask(ComputeTask::Conformers),
            ),
            (
                "NEB / TS",
                cfg.task == ComputeTask::Neb,
                Action::SetComputeTask(ComputeTask::Neb),
            ),
        ),
    ]
    .spacing(3);

    let native_ready = cfg.native_engine_ready(is_periodic);
    let uses_native_preset = !cfg!(target_arch = "wasm32")
        && cfg.task == ComputeTask::GeometryOpt
        && (has_frozen_internal(&studio.structure)
            || (native_ready && matches!(cfg.family, BackendFamily::Mlip | BackendFamily::Xtb)));

    let mut engine_card = column![family_track, engine_picker].spacing(7);
    if cfg.legacy_method_unset && cfg.unavailable_saved_method.is_none() {
        let note = "This older file did not save a Compute method. Using this machine's default until you choose one.";
        engine_card = engine_card.push(
            container(reshiki::accessibility::static_text(
                "studio3d-legacy-compute-method",
                note,
                text(note).size(10.5).style(muted_text),
            ))
            .width(Length::Fill)
            .padding([5, 8])
            .style(notice_surface),
        );
    }
    if cfg.unavailable_saved_method.is_none()
        && (cfg.family == BackendFamily::Xtb
            || cfg.family == BackendFamily::Mlip && cfg.mlip_model.catalog_id().is_some())
        && !studio.structure.atoms.is_empty()
    {
        let charge = input.charge;
        let electrons = input.electrons;
        let odd = electrons % 2 != 0;
        let spin = if odd { "Doublet (2)" } else { "Singlet (1)" };
        if electrons >= 0 {
            engine_card = engine_card.push(
                text(format!(
                    "Charge {charge} · {electrons} e⁻ · {spin} by parity"
                ))
                .size(11)
                .style(muted_text),
            );
        }
        if cfg.family == BackendFamily::Mlip && cfg.mlip_model == MlipModel::OrbV3Omat {
            if charge == 0 {
                engine_card = engine_card.push(
                    text("OMat energy and forces are spin-independent.")
                        .size(11)
                        .style(muted_text),
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            if (odd || charge != 0)
                && !is_periodic
                && reshiki_xtb_worker::MLIP_INCLUDED
                && let Some(model) = [MlipModel::OrbMolV2Fp32, MlipModel::OrbMolV2Fp16]
                    .into_iter()
                    .find(|model| {
                        model.input_unavailability(input).is_none()
                            && model.installed_checkpoint().is_some()
                    })
            {
                let precision = if model == MlipModel::OrbMolV2Fp32 {
                    "FP32"
                } else {
                    "FP16"
                };
                let label = format!("Use spin-aware OrbMol-v2 · {precision}");
                engine_card = engine_card.push(
                    reshiki::accessibility::button(
                        "studio3d-use-orbmol",
                        label.clone(),
                        text(label).size(11).width(Length::Fill).center(),
                    )
                    .padding([4, 7])
                    .width(Length::Fill)
                    .style(secondary)
                    .on_press(Action::SetMlipModel(model)),
                );
            }
        }
    }
    engine_card = engine_card.push(task_section);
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
            let native = native_ready && (is_periodic || cfg.family != BackendFamily::ForceField);
            let scheduled = !cfg.md_schedule_input.trim().is_empty();
            let show_controls = native || cfg.custom_md_protocol();
            if show_controls {
                engine_card = engine_card.push(super::labeled_input_with_hint(
                    "Schedule (step:K, optional)",
                    "0:300,500:500,1000:300",
                    &cfg.md_schedule_input,
                    Action::SetMdScheduleInput,
                ));
            }
            let mut settings = row![].spacing(6).align_y(Alignment::End);
            if !scheduled {
                settings = settings
                    .push(labeled_input(
                        "Steps",
                        cfg.step_count_input(),
                        Action::SetStepsInput,
                    ))
                    .push(labeled_input(
                        "T (K)",
                        &cfg.temp_k_input,
                        Action::SetTempInput,
                    ));
            }
            if show_controls {
                settings = settings.push(labeled_input(
                    "Step (fs)",
                    &cfg.md_timestep_input,
                    Action::SetMdTimestepInput,
                ));
                if scheduled {
                    settings = settings.push(
                        reshiki::accessibility::button(
                            "studio3d-clear-schedule",
                            "Clear schedule",
                            text("Clear schedule").size(11.5),
                        )
                        .style(secondary)
                        .on_press(Action::SetMdScheduleInput(String::new())),
                    );
                }
            }
            engine_card = engine_card.push(settings);
            if native && !scheduled {
                engine_card = engine_card.push(
                    reshiki::accessibility::button(
                        "studio3d-heat-cool",
                        "Use heat and cool example",
                        text("Heat & cool · 300 → 500 → 300 K")
                            .size(11.5)
                            .center()
                            .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .style(secondary)
                    .on_press(Action::UseHeatCoolExample),
                );
            }
            if native
                && unavailable.is_none()
                && !studio.compute_job.running()
                && let Ok(dt) = cfg.md_timestep_fs()
            {
                let steps = cfg.max_steps();
                let atoms = studio.structure.atoms.len();
                let stride = cfg.md_save_every(atoms);
                let frames = 1 + steps.div_ceil(stride);
                let mut note = format!(
                    "{atoms} atoms · {steps} steps · {:.3} ps · {frames} frames",
                    steps as f64 * dt / 1000.
                );
                if stride > 1 {
                    note.push_str(&format!(" · every {stride} steps + final"));
                }
                if scheduled {
                    note.push_str("\nFixed volume · linear ramps between targets.");
                }
                if is_periodic && studio.repeat != [1, 1, 1] {
                    note.push_str(
                        "\nMD excludes preview copies. To include them, choose Cell → Bake supercell.",
                    );
                }
                engine_card = engine_card.push(reshiki::accessibility::static_text(
                    "studio3d-md-plan",
                    note.clone(),
                    text(note).size(11).style(muted_text),
                ));
            }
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
        ComputeTask::Conformers => {
            engine_card = engine_card.push(
                row![
                    labeled_input(
                        "Starts",
                        &studio.conformer_starts_input,
                        Action::SetConformerStarts
                    ),
                    labeled_input(
                        "Window (kcal)",
                        &studio.conformer_window_input,
                        Action::SetConformerWindow
                    ),
                    labeled_input("T (K)", &cfg.temp_k_input, Action::SetTempInput),
                ]
                .spacing(6),
            );
        }
        ComputeTask::Neb => {
            engine_card = engine_card.push(neb_controls(studio, neb_error.as_deref()))
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    if unavailable.is_none()
        && let Some(note) = cfg.native_engine_status(is_periodic)
    {
        engine_card = engine_card.push(
            container(text(note).size(10.5).style(muted_text))
                .width(Length::Fill)
                .padding([5, 8])
                .style(notice_surface),
        );
    }
    if let Some(reason) = unavailable {
        let reason = cfg.launch_error(reason);
        engine_card = engine_card.push(reshiki::accessibility::status(
            "studio3d-run-blocked",
            reason.clone(),
            text(reason).size(11).style(error_text),
        ));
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
    // Keep engine settings visible while withholding every launch option for an incomplete path.
    let settings = engine_card;
    engine_card = column![].spacing(7);
    let has_unapplied_traj = studio.previewing();

    if let Some(md) = studio.live_md() {
        let fraction = md.step as f32 / md.steps as f32;
        let step = format!("Step {} / {} · {:.0}%", md.step, md.steps, 100. * fraction);
        engine_card = engine_card
            .push(reshiki::accessibility::status(
                "studio3d-md-progress",
                step.clone(),
                text(step).font(semibold()).size(12),
            ))
            .push(iced::widget::progress_bar(0.0..=1., fraction).girth(5));
        if md.step > 0 && md.seconds > 0. {
            let rate = md.step as f64 / md.seconds;
            let remaining = ((md.steps - md.step) as f64 / rate).ceil() as u64;
            let eta = if remaining < 60 {
                format!("{remaining} s")
            } else {
                format!("{} min {} s", remaining / 60, remaining % 60)
            };
            let detail = format!("{rate:.2} steps/s · ~{eta} left");
            engine_card = engine_card.push(reshiki::accessibility::status(
                "studio3d-md-rate",
                detail.clone(),
                text(detail).size(11).style(muted_text),
            ));
        }
    }
    if studio.compute_job.running() {
        engine_card = engine_card.push(
            row![
                full_button(format!("Running {}…", studio.running_engine), 12.0, [7, 10])
                    .style(secondary),
                compute_button(
                    studio,
                    "studio3d-cancel-compute",
                    "Cancel calculation",
                    text("Cancel").size(12),
                    Some(Action::CancelCompute)
                )
                .padding([7, 12])
                .style(destructive_button),
            ]
            .spacing(6),
        );
    } else {
        let preview = cfg.unavailable_saved_method.is_none()
            && cfg.family == BackendFamily::Mlip
            && cfg.mlip_model == MlipModel::LocalDemo;
        let (engine, action) = if preview {
            ("Local Preview".to_owned(), Action::RunLocalPreview)
        } else {
            (
                cfg.target_engine_label(&studio.structure),
                Action::RunCompute,
            )
        };
        if has_unapplied_traj && cfg.task != ComputeTask::Neb {
            let note = "Run uses the working structure and replaces these results.";
            engine_card = engine_card.push(reshiki::accessibility::static_text(
                "studio3d-run-target",
                note,
                text(note).size(11).style(muted_text),
            ));
        }
        let label = format!("Run {engine} · {}", cfg.task.label());
        engine_card = engine_card.push(
            compute_button(
                studio,
                "studio3d-run-compute",
                label.clone(),
                text(label).size(12).width(Length::Fill).center(),
                unavailable.is_none().then_some(action),
            )
            .width(Length::Fill)
            .padding([7, 10])
            .style(if has_unapplied_traj {
                secondary
            } else {
                primary
            }),
        );
    }
    engine_card = if neb_error.is_some() && !studio.compute_job.running() {
        settings
    } else {
        settings.push(engine_card)
    };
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
                studio,
            ));
        }
    }
    col = col.push(section_card(studio, "Potential & Task", engine_card.into()));
    #[cfg(not(target_arch = "wasm32"))]
    {
        col = col.push(super::section_card_lazy(studio, "Orbitals", || {
            orbitals::panel(studio)
        }));
    }

    if studio.live_md().is_none()
        && let Some(res) = &studio.compute_result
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
        let (banner_title, mut banner_detail) = if is_scan {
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
                    "Single point complete".to_owned(),
                    res.executed_backend.clone(),
                ),
                ComputeTask::MolecularDynamics => {
                    let time_part = res
                        .final_frame()
                        .and_then(|f| f.time_fs)
                        .map(|t| format!(" · {t:.1} fs"))
                        .unwrap_or_default();
                    (
                        format!(
                            "Trajectory · {}{time_part}",
                            super::super::plural(res.frames.len(), "frame", "frames")
                        ),
                        res.executed_backend.clone(),
                    )
                }
                ComputeTask::Conformers => {
                    let count = res.frames.len();
                    (
                        format!("Conformer ensemble · {count} unique"),
                        res.executed_backend.clone(),
                    )
                }
                ComputeTask::Neb => {
                    let count = res.frames.len();
                    let label = if let Some(n) = &studio.neb_summary {
                        if n.is_idpp_only {
                            format!("IDPP path preview · {count} images")
                        } else if n.energies_kcal.is_empty() {
                            format!("2D TS · {count} images · Geometry only")
                        } else if n.barriers_kcal().is_some() {
                            format!("{} · TS estimate", n.target_label())
                        } else {
                            format!("{} · No barrier estimate", n.target_label())
                        }
                    } else {
                        format!("NEB reaction path · {count} images")
                    };
                    let detail = if studio.neb_summary.as_ref().is_some_and(|n| n.is_idpp_only) {
                        "Geometry only. Run NEB / TS for energies.".to_owned()
                    } else if !res.converged && studio.neb_summary.is_some() {
                        format!("Not converged · {}", res.executed_backend)
                    } else {
                        res.executed_backend.clone()
                    };
                    (label, detail)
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
        let groups = res.final_frame().map_or(0, |f| f.pet_component_count);
        if groups > 1 {
            banner_detail.push_str(&format!(
                "\nPET sees {groups} disconnected groups in the final frame. Check fragment placement."
            ));
        }
        let banner_style =
            if res.converged && !freq_non_stationary && imag_count == 0 && groups <= 1 {
                notice_surface
            } else {
                amber_notice_surface
            };
        let frame_tag = if res.task == ComputeTask::Conformers {
            format!("#{}", res.active_frame + 1)
        } else if res.task == ComputeTask::Neb || res.active_frame < max_frame {
            res.frame_label(res.active_frame)
        } else {
            "final".into()
        };
        let (energy_label, energy_value) = if let Some(energy) = res.single_point_energy() {
            let label = if res.is_local_preview() {
                "Preview strain energy"
            } else {
                "Energy"
            };
            (label.to_owned(), energy)
        } else {
            let energy = studio.neb_summary.as_ref().map_or_else(
                || frame.energy_change_label(3),
                |neb| neb.energy_label(res.active_frame, 3),
            );
            (format!("ΔE ({frame_tag})"), energy)
        };
        let fmax_row_label = if res.uses_projected_force() {
            format!("Projected max |Fα| ({frame_tag})")
        } else if res.task == ComputeTask::SinglePoint {
            "Max force".into()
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
                    text(banner_title).size(11.5).font(semibold()),
                    text(banner_detail).size(10.5).style(muted_text),
                ]
                .spacing(2),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(banner_style),
        ]
        .spacing(5);
        let metrics = column![
            row![
                text(energy_label).size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(energy_value).size(12).font(Font::MONOSPACE),
            ],
            row![
                text(fmax_row_label).size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(fmax_display).size(12).font(Font::MONOSPACE),
            ],
        ]
        .spacing(5);
        if studio
            .neb_summary
            .as_ref()
            .is_none_or(|neb| !neb.energies_kcal.is_empty())
        {
            res_col = res_col.push(metrics);
        }

        // Keep the scrubber in place when stepping off the reference image.
        if max_frame > 0 {
            let displacement = if res.active_frame == 0 {
                "Reference".into()
            } else if let Some((rms, max)) = studio.frame_displacement(res) {
                format!("{rms:.3} Å (max {max:.2} Å)")
            } else {
                "—".into()
            };
            let metric = if is_periodic {
                "RMS shift (PBC)"
            } else if res.task == ComputeTask::Conformers {
                "All-atom RMSD vs #1"
            } else {
                "RMSD vs start"
            };
            res_col = res_col.push(reshiki::accessibility::static_text(
                "studio3d-frame-displacement",
                format!("{metric} · {displacement}"),
                row![
                    text(metric)
                        .size(11.5)
                        .style(muted_text)
                        .width(Length::Fill),
                    text(displacement).size(11.5).font(Font::MONOSPACE),
                ]
                .spacing(6),
            ));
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

        if let Some(target) = frame.target_temperature_k {
            res_col = res_col.push(row![
                text("Target temperature").size(11.5).style(muted_text),
                Space::new().width(Length::Fill),
                text(format!("{target:.0} K"))
                    .size(12)
                    .font(Font::MONOSPACE),
            ]);
        }

        if let Some(neb) = &studio.neb_summary {
            res_col = res_col.push(neb_results_block(studio, neb, res.active_frame));
        } else if let Some(ens) = &studio.conformer_ensemble {
            res_col = res_col.push(conformer_ensemble_block(studio, ens, res));
        } else if show_convergence_chart(res) {
            res_col = res_col.push(
                canvas(ConvergenceChart {
                    result: res,
                    source: (studio.image_owner, studio.compute_result_rev),
                })
                .width(Length::Fill)
                .height(106),
            );
        }
        if !res.modes.is_empty() {
            res_col = res_col.push(vibrational_modes(studio, res));
        }

        let has_forces = !studio.show_working && !frame.forces.is_empty();
        let forces_active = cfg.show_force_vectors && has_forces;
        if max_frame > 0 {
            let can_edit = !studio.compute_job.running() && !studio.mode_preview();
            let is_applied = res.applied_frame == Some(res.active_frame);
            let unit = if res.task == ComputeTask::Neb {
                "image"
            } else {
                "frame"
            };
            let position = res.frame_position();
            let scope = studio.viewport_scope();
            let scrubber = reshiki::accessibility::select(
                studio.result_control_id("position"),
                format!("Trajectory {unit} number"),
                (1..=res.frames.len()).collect(),
                (res.active_frame + 1).to_string(),
                move |number| {
                    Action::ResultInput(scope, Box::new(Action::ScrubTrajectory(number - 1)))
                },
                slider(0.0_f32..=(max_frame as f32), res.active_frame as f32, |v| {
                    Action::ScrubTrajectory(v.round() as usize)
                })
                .step(1.0_f32),
            );

            let apply = if is_applied { "Applied" } else { "Apply" };
            let mut action_row = row![
                text(position.clone()).size(11).font(Font::MONOSPACE),
                result_button(
                    studio,
                    "forces",
                    "Force vectors",
                    text("Forces").size(11),
                    has_forces.then_some(Action::ToggleForceVectors)
                )
                .checked(forces_active)
                .padding([4, 8])
                .style(toggle_button(forces_active)),
                result_button(
                    studio,
                    "apply",
                    format!("{apply} {unit}"),
                    text(apply).size(11).wrapping(text::Wrapping::None),
                    (can_edit && !is_applied).then_some(Action::ApplyTrajectoryFrame)
                )
                .value(position)
                .padding([4, 10])
                .style(if is_applied { secondary } else { primary }),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            let has_frozen = studio.structure.atoms.iter().any(|a| a.frozen);
            if !is_periodic && !has_frozen && res.active_frame > 0 {
                action_row = action_row.push(studio_hint(
                    result_button(
                        studio,
                        "align",
                        format!("Align {unit} to starting orientation"),
                        text("Align").size(11).wrapping(text::Wrapping::None),
                        can_edit.then_some(Action::AlignFrameToStart),
                    )
                    .padding([4, 8])
                    .style(secondary),
                    "Kabsch-align the current geometry and forces to the start",
                    tooltip::Position::Top,
                ));
            }
            if studio.pre_apply_structure.is_some() {
                action_row = action_row.push(
                    result_button(
                        studio,
                        "revert",
                        format!("Revert applied {unit}"),
                        text("Revert").size(11).wrapping(text::Wrapping::None),
                        can_edit.then_some(Action::RevertTrajectory),
                    )
                    .padding([4, 8])
                    .style(secondary),
                );
            }
            res_col = res_col.push(scrubber).push(action_row.wrap());
        } else if has_forces {
            res_col = res_col.push(
                row![
                    text("Force vectors").size(11).style(muted_text),
                    Space::new().width(Length::Fill),
                    result_button(
                        studio,
                        "forces",
                        "Force vectors",
                        text(if forces_active {
                            "Hide forces"
                        } else {
                            "Show forces"
                        })
                        .size(11),
                        Some(Action::ToggleForceVectors)
                    )
                    .checked(forces_active)
                    .padding([4, 10])
                    .style(toggle_button(forces_active)),
                ]
                .align_y(Alignment::Center),
            );
        }

        col = col.push(section_card(studio, "Calculation Results", res_col.into()));
    }

    col.into()
}

// Native activation reads the local action directly, bypassing Element::map.
pub(super) fn result_button(
    studio: &Studio,
    key: &str,
    name: impl Into<String>,
    content: impl Into<Element<'static, Action>>,
    action: Option<Action>,
) -> reshiki::accessibility::Button<'static, Action> {
    reshiki::accessibility::button(studio.result_control_id(key), name, content)
        .on_press_maybe(action.map(|a| Action::ResultInput(studio.viewport_scope(), Box::new(a))))
}

pub(super) fn show_convergence_chart(res: &ComputeResult) -> bool {
    res.task != ComputeTask::SinglePoint
        && res.frames.len() > 1
        && res.frames.iter().any(|f| {
            f.delta_e_ev.is_some()
                || res.frame_criterion(f).is_some()
                || f.temperature_k.is_some()
                || f.stress_max_gpa.is_some()
        })
}

fn vibrational_modes<'a>(studio: &Studio, result: &'a ComputeResult) -> Element<'a, Action> {
    let playable = result
        .modes
        .get(studio.active_mode)
        .is_some_and(|mode| !mode.displacements.is_empty());
    let mut modes = column![].spacing(2);
    for (i, label) in studio.mode_labels(result).iter().enumerate() {
        let entry = row![
            text(label.number.clone())
                .width(28)
                .size(11)
                .style(muted_text),
            text(label.frequency.clone())
                .width(Length::Fill)
                .size(11)
                .style(if label.imaginary {
                    error_text
                } else {
                    muted_text
                }),
            text(label.intensity.clone()).size(11),
        ]
        .align_y(Alignment::Center);
        modes = modes.push(
            result_button(
                studio,
                &format!("mode-{i}"),
                label.name.clone(),
                entry,
                Some(Action::SelectMode(i)),
            )
            .padding([4, 7])
            .width(Length::Fill)
            .checked(studio.active_mode == i)
            .style(control(studio.active_mode == i)),
        );
    }
    let play = if studio.mode_animating {
        "Pause"
    } else {
        "Play"
    };
    let mut content = column![
        row![
            result_button(
                studio,
                "play",
                format!("{play} vibration"),
                text(play).size(11),
                playable.then_some(Action::ToggleModeAnimation)
            )
            .padding([4, 10])
            .style(primary),
            text("Amplitude").size(11).style(muted_text),
            reshiki::accessibility::select(
                studio.result_control_id("amplitude"),
                "Vibration amplitude in angstroms",
                (0..=40).map(|i| i as f32 / 20.).collect(),
                ((studio.mode_amplitude * 20.).round() / 20.).to_string(),
                Action::SetModeAmplitude,
                slider(0.0..=2.0, studio.mode_amplitude, Action::SetModeAmplitude).step(0.05_f32),
            ),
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

fn conformer_ensemble_block<'a>(
    studio: &Studio,
    ens: &'a ConformerEnsemble,
    result: &ComputeResult,
) -> Element<'a, Action> {
    let active_frame = result.active_frame;
    let preview = result.is_local_preview();
    let heavy = studio.structure.conformer_heavy_fit();
    let kind = if heavy { "Heavy-atom" } else { "All-atom" };
    let header = row![
        text("#").width(31).size(10.0).style(muted_text),
        text("ΔE (kcal/mol)")
            .width(Length::Fill)
            .size(10.0)
            .style(muted_text),
        text(if preview { "Weight" } else { "Pop (%)" })
            .width(52)
            .size(10.0)
            .style(muted_text),
        text(if heavy { "Heavy RMSD" } else { "All RMSD" })
            .width(64)
            .size(10.0)
            .style(muted_text),
    ]
    .padding([0, 7]);

    let mut rows = column![].spacing(2);
    for entry in &ens.entries {
        let active = !studio.show_working && entry.frame_index == active_frame;
        let mark = if entry.converged { "" } else { "*" };
        let status = if entry.converged {
            ""
        } else {
            " · Step limit reached"
        };
        let line = row![
            text(format!("#{}{mark}", entry.rank))
                .width(31)
                .size(11.0)
                .font(semibold()),
            text(format!("{:+.2}", entry.rel_kcal))
                .width(Length::Fill)
                .size(11.0)
                .font(Font::MONOSPACE),
            text(format!("{:>4.1}%", entry.boltzmann_pct))
                .width(52)
                .size(11.0)
                .font(Font::MONOSPACE),
            text(format!("{:.2} Å", entry.rmsd_to_best_ang))
                .width(64)
                .size(10.5)
                .style(muted_text),
        ]
        .align_y(Alignment::Center);
        rows = rows.push(
            result_button(
                studio,
                &format!("conformer-{}", entry.rank),
                format!(
                    "Conformer {}{status} · ΔE {:+.2} kcal/mol · Weight {:.1}% · {kind} RMSD vs #1 {:.2} Å",
                    entry.rank, entry.rel_kcal, entry.boltzmann_pct, entry.rmsd_to_best_ang
                ),
                line,
                Some(Action::ScrubTrajectory(entry.frame_index)),
            )
            .padding([4, 7])
            .width(Length::Fill)
            .checked(active)
            .style(control(active)),
        );
    }

    let overlay = studio.conformer_overlay();
    let comparing = overlay.is_some();
    let mut details = format!(
        "{} rotatable bonds · {} starts · T = {} K",
        ens.rotatable_bonds, ens.generated_starts, ens.temperature_k
    );
    if preview {
        details.push_str("\nWeights use Local Preview strain energies.");
    }
    if !result.converged {
        details.push_str("\n* Step limit reached before convergence.");
    }
    let mut block = column![
        reshiki::accessibility::static_text(
            "studio3d-conformer-details",
            details.clone(),
            text(details).size(10.5).style(muted_text),
        ),
        header,
        scrollable(rows)
            .height((ens.entries.len() as f32 * 27.0).clamp(56.0, 154.0))
            .style(slim_scrollbar),
        row![
            compute_button(
                studio,
                "studio3d-compare-conformer",
                if comparing {
                    "Hide conformer 1 overlay"
                } else {
                    "Compare to conformer 1"
                },
                text(if comparing {
                    "Hide overlay"
                } else {
                    "Compare vs #1"
                })
                .size(11)
                .width(Length::Fill)
                .center(),
                (!studio.show_working && (comparing || active_frame != 0))
                    .then_some(Action::CompareConformerToBest)
            )
            .checked(comparing)
            .style(control(comparing))
            .width(Length::Fill)
            .padding([5, 8]),
            compute_button(
                studio,
                "studio3d-export-conformers",
                "Export conformers as multi-XYZ",
                text("Export multi-XYZ…")
                    .size(11)
                    .width(Length::Fill)
                    .center(),
                Some(Action::ExportConformersXyz)
            )
            .style(secondary)
            .width(Length::Fill)
            .padding([5, 8]),
        ]
        .spacing(6),
    ]
    .spacing(6);
    if let Some(comparison) = overlay {
        let label = match comparison {
            Ok(fit) => {
                let rmsd = if heavy {
                    fit.heavy_rmsd_ang.unwrap_or(fit.all_rmsd_ang)
                } else {
                    fit.all_rmsd_ang
                };
                format!("#{} vs #1 · {kind} RMSD {rmsd:.3} Å", active_frame + 1)
            }
            Err(error) => error,
        };
        block = block.push(reshiki::accessibility::static_text(
            "studio3d-conformer-comparison",
            label.clone(),
            text(label).size(11).style(muted_text),
        ));
    }
    block.into()
}

// Native activation reads the button's local action before Element::map.
// Keep the receiving Studio visit separate from any source tab in the action.
fn compute_button<'a>(
    studio: &Studio,
    id: impl Into<String>,
    name: impl Into<String>,
    content: impl Into<Element<'a, Action>>,
    action: Option<Action>,
) -> reshiki::accessibility::Button<'a, Action> {
    reshiki::accessibility::button(id, name, content)
        .owner(studio.image_owner)
        .on_press_maybe(
            action.map(|input| Action::CellInput(studio.viewport_scope(), Box::new(input))),
        )
}

pub(super) fn neb_source_picker(
    studio: &Studio,
    sources: Vec<super::super::NebSource>,
) -> Element<'static, Action> {
    use super::super::{NebEndpoint, NebSource};
    let mut choices = column![
        compute_button(
            studio,
            "studio3d-neb-sources-back",
            "Back to NEB",
            text("‹ Back to NEB").size(11),
            Some(Action::ToggleNebSources)
        )
        .style(secondary)
        .padding([5, 8]),
        text("From another tab").size(12).font(semibold()),
        text(if sources.is_empty() {
            "Open a Studio tab with at least two atoms or a drawing with a transition state result."
        } else {
            "Capture a whole Studio structure or open a saved 2D path in its own tab."
        })
        .size(11)
        .style(muted_text)
    ]
    .spacing(8);
    for source in sources {
        let (id, title) = match source {
            NebSource::Studio(id, title) => (id, title),
            NebSource::Drawing(id, row, title) => {
                choices = choices.push(
                    compute_button(
                        studio,
                        format!("studio3d-neb-path-{}-{row}", id.0),
                        format!("Open {title} in a new tab"),
                        row![
                            text(title).size(11).width(Length::Fill),
                            text("Open in new tab").size(10.5)
                        ]
                        .spacing(5)
                        .align_y(Alignment::Center),
                        Some(Action::Import2dTsResult(id, row)),
                    )
                    .width(Length::Fill)
                    .padding([5, 7])
                    .style(secondary),
                );
                continue;
            }
        };
        let use_as = |endpoint: NebEndpoint| {
            let name = endpoint.label();
            compute_button(
                studio,
                format!("studio3d-neb-{name}-{}", id.0),
                format!("Use {title} as {name}"),
                text(name).size(10.5),
                Some(Action::CaptureNebTab(id, endpoint)),
            )
            .padding([4, 7])
            .style(secondary)
        };
        choices = choices.push(
            row![
                text(title.clone()).size(11).width(Length::Fill),
                use_as(NebEndpoint::Reactant),
                use_as(NebEndpoint::Product),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        );
    }
    choices.into()
}

fn neb_controls<'a>(studio: &'a Studio, error: Option<&str>) -> Element<'a, Action> {
    let pair = studio.has_neb_endpoints();
    let any = studio.neb_reactant.is_some() || studio.neb_product.is_some();
    let caption = |title: &'static str, endpoint: Option<&super::super::Structure>| {
        let mut header = row![text(title).size(11.5).font(semibold())]
            .spacing(5)
            .align_y(Alignment::Center);
        if let Some(endpoint) = endpoint {
            header = header.push(
                text(format!("{} atoms", endpoint.atoms.len()))
                    .size(10.0)
                    .style(muted_text),
            );
        }
        header.width(Length::Fill)
    };
    let capture = |id: &'static str, role: &'static str, action| {
        compute_button(
            studio,
            id,
            format!("Use current structure as {role}"),
            text("Use current").size(11).width(Length::Fill).center(),
            (studio.structure.atoms.len() >= 2).then_some(action),
        )
        .width(Length::Fill)
        .padding([4, 5])
        .style(secondary)
    };
    let mut setup = column![
        row![
            caption("Reactant", studio.neb_reactant.as_ref()),
            caption("Product", studio.neb_product.as_ref())
        ]
        .spacing(8),
        super::super::viewport::neb_preview(
            studio.neb_reactant.as_ref(),
            studio.neb_product.as_ref(),
            studio.image_owner,
            studio.neb_revision
        ),
        row![
            capture("studio3d-neb-reactant", "reactant", Action::SetNebReactant),
            capture("studio3d-neb-product", "product", Action::SetNebProduct)
        ]
        .spacing(8),
    ]
    .spacing(5);

    if studio.neb_reactant.is_some() {
        let (id, label, action) = if pair {
            (
                "studio3d-neb-open-pair",
                "Open pair in a new tab",
                Action::OpenNebPair,
            )
        } else {
            (
                "studio3d-neb-copy",
                "Edit a copy in a new tab",
                Action::CreateNebProductTab,
            )
        };
        setup = setup.push(
            compute_button(
                studio,
                id,
                label,
                text(label).size(11).center().width(Length::Fill),
                Some(action),
            )
            .width(Length::Fill)
            .padding([4, 7])
            .style(secondary),
        );
    }
    let hint = "Match atom numbers, even for identical elements.\nSave excludes both endpoints.";
    setup = setup.push(reshiki::accessibility::static_text(
        "studio3d-neb-save-scope",
        hint,
        text(hint).size(10.5).style(muted_text),
    ));
    setup = setup.push(
        compute_button(
            studio,
            "studio3d-neb-sources",
            "Choose a Studio endpoint or a 2D path",
            row![
                text("From another tab or 2D path")
                    .size(11)
                    .width(Length::Fill),
                text("›").size(11)
            ],
            Some(Action::ToggleNebSources),
        )
        .width(Length::Fill)
        .padding([4, 7])
        .style(secondary),
    );
    setup = setup.push(
        row![
            compute_button(
                studio,
                "studio3d-neb-load-product",
                "Load product file",
                text("Load product…")
                    .size(10.5)
                    .center()
                    .width(Length::Fill),
                Some(Action::ImportNebProduct)
            )
            .width(Length::Fill)
            .padding([4, 4])
            .style(secondary),
            compute_button(
                studio,
                "studio3d-neb-swap",
                "Swap endpoints",
                text("Swap").size(10.5),
                pair.then_some(Action::SwapNebEndpoints)
            )
            .padding([4, 6])
            .style(secondary),
            compute_button(
                studio,
                "studio3d-neb-clear",
                "Clear endpoints",
                text("Clear").size(10.5),
                any.then_some(Action::ClearNebEndpoints)
            )
            .padding([4, 6])
            .style(secondary),
        ]
        .spacing(4),
    );
    if let Some(reason) = error {
        setup = setup.push(reshiki::accessibility::status(
            "studio3d-neb-blocked",
            reason,
            text(reason.to_owned())
                .size(11)
                .style(if pair { error_text } else { muted_text }),
        ));
    }
    let scope = studio.viewport_scope();
    let images: Element<'_, Action> = column![
        text("Images (5–19)").size(10.5).style(muted_text),
        reshiki::accessibility::text_input(
            "studio3d-neb-images",
            "Images (5–19)",
            "",
            &studio.neb_images_input
        )
        .owner(studio.image_owner)
        .on_input(Action::SetNebImages)
        .style(crate::appearance::input_style)
        .size(11.5)
        .padding(5),
    ]
    .spacing(3)
    .width(90)
    .into();
    setup = setup.push(
        row![
            images.map(move |input| Action::CellInput(scope, Box::new(input))),
            compute_button(
                studio,
                "studio3d-neb-preview",
                "Preview IDPP path without energies",
                text("Preview path · IDPP")
                    .size(11)
                    .center()
                    .width(Length::Fill),
                (error.is_none() && !studio.compute_job.running())
                    .then_some(Action::PreviewNebIdpp)
            )
            .width(Length::Fill)
            .padding([5, 6])
            .style(secondary),
        ]
        .spacing(6)
        .align_y(Alignment::End),
    );
    container(setup)
        .width(Length::Fill)
        .padding([8, 9])
        .style(notice_surface)
        .into()
}

fn neb_results_block(
    studio: &Studio,
    neb: &NebPathSummary,
    active_frame: usize,
) -> Element<'static, Action> {
    let mut col = column![].spacing(6);
    if !neb.energies_kcal.is_empty() {
        col = col.push(
            canvas(NebBarrierChart {
                summary: neb.clone(),
                active_frame,
            })
            .width(Length::Fill)
            .height(126),
        );
        let (caption, forward, reverse) = match neb.barriers_kcal() {
            Some((f, r)) => (
                "Barrier estimates and ΔE (kcal/mol)",
                format!("{f:.2}"),
                format!("{r:.2}"),
            ),
            None => (
                "Marked image is not above both endpoints. ΔE in kcal/mol.",
                "—".into(),
                "—".into(),
            ),
        };
        col = col.push(text(caption).size(11).style(muted_text));
        col = col.push(
            container(
                row![
                    column![
                        text("Forward").size(10.0).style(muted_text),
                        text(forward).size(11.5).font(semibold()),
                    ]
                    .width(Length::Fill),
                    column![
                        text("Reverse").size(10.0).style(muted_text),
                        text(reverse).size(11.5).font(semibold()),
                    ]
                    .width(Length::Fill),
                    column![
                        text("Reaction").size(10.0).style(muted_text),
                        text(format!("{:+.2}", neb.reaction_energy_kcal))
                            .size(11.5)
                            .font(semibold()),
                    ]
                    .width(Length::Fill),
                ]
                .spacing(6),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(notice_surface),
        );
    }
    let (jump, name) = if neb.is_idpp_only {
        ("Midpoint", "Midpoint")
    } else if neb.has_ts_guess() {
        ("TS candidate", "Jump to TS candidate")
    } else {
        ("Inspect image", "Jump to marked image")
    };
    let command = |key, label: &'static str, name: &'static str, action| {
        result_button(
            studio,
            key,
            name,
            text(label).size(11).width(Length::Fill).center(),
            action,
        )
        .width(Length::Fill)
        .padding([5, 8])
        .style(secondary)
    };
    col = col.push(
        row![
            command("jump", jump, name, Some(Action::JumpToNebTs))
                .value(format!("Image {}", neb.ts_image + 1)),
            command(
                "input",
                "QST2 / NEB Input",
                "QST2 / NEB Input",
                studio.has_neb_endpoints().then_some(Action::OpenNebInInput)
            ),
        ]
        .spacing(6),
    );
    col.into()
}

struct NebBarrierChart {
    summary: NebPathSummary,
    active_frame: usize,
}

impl<Message> iced::widget::canvas::Program<Message> for NebBarrierChart {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &iced::Renderer,
        theme: &iced::Theme,
        bounds: iced::Rectangle,
        _cursor: iced::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        use iced::widget::canvas::{Frame, Path, Stroke, Text};
        use iced::{Color, Point};

        let mut frame = Frame::new(renderer, bounds.size());
        let dark = crate::appearance::is_dark(theme);
        let palette = theme.palette();
        let bg = if dark {
            Color::from_rgb8(17, 20, 25)
        } else {
            Color::from_rgb8(245, 247, 250)
        };
        let grid = if dark {
            Color::from_rgba(1.0, 1.0, 1.0, 0.08)
        } else {
            Color::from_rgba(0.10, 0.14, 0.20, 0.09)
        };
        let teal = palette.primary;
        let amber = palette.warning;
        let muted = crate::appearance::muted(theme);

        frame.fill_rectangle(Point::ORIGIN, bounds.size(), bg);
        let pad_l = 44.0_f32;
        let pad_r = 12.0_f32;
        let pad_t = 22.0_f32;
        let pad_b = 18.0_f32;
        let pw = (bounds.width - pad_l - pad_r).max(20.0);
        let ph = (bounds.height - pad_t - pad_b).max(20.0);

        frame.fill_text(Text {
            content: "● ΔE (kcal/mol)".into(),
            position: Point::new(8.0, 4.0),
            color: teal,
            size: iced::Pixels(10.0),
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("• Image {}", self.summary.ts_image + 1),
            position: Point::new(bounds.width - 8.0, 4.0),
            color: amber,
            size: iced::Pixels(10.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });

        for g in 0..=2 {
            let y = pad_t + ph * (g as f32 / 2.0);
            frame.stroke(
                &Path::line(Point::new(pad_l, y), Point::new(pad_l + pw, y)),
                Stroke::default().with_width(1.0).with_color(grid),
            );
        }

        let ys = &self.summary.energies_kcal;
        let xs = &self.summary.arc_lengths_a;
        if ys.is_empty() {
            return vec![frame.into_geometry()];
        }
        let x_max = xs.last().copied().unwrap_or(1.0).max(1e-4);
        let lo = ys.iter().copied().fold(0.0_f64, f64::min);
        let hi = ys.iter().copied().fold(0.0_f64, f64::max);
        let span = (hi - lo).max(0.5);
        let y_top = hi + span * 0.10;
        let y_bot = lo - span * 0.08;
        let y_span = (y_top - y_bot).max(0.1);

        frame.fill_text(Text {
            content: format!("{y_top:+.1}"),
            position: Point::new(pad_l - 4.0, pad_t - 4.0),
            color: muted,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("{y_bot:+.1}"),
            position: Point::new(pad_l - 4.0, pad_t + ph - 6.0),
            color: muted,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });
        frame.fill_text(Text {
            content: format!("Reaction path (0..{x_max:.1} Å)"),
            position: Point::new(pad_l + pw, bounds.height - 13.0),
            color: muted,
            size: iced::Pixels(9.0),
            align_x: iced::widget::text::Alignment::Right,
            ..Text::default()
        });

        let pt = |i: usize| -> Point {
            let x_val = xs.get(i).copied().unwrap_or(i as f64);
            let y_val = ys.get(i).copied().unwrap_or(0.0);
            let tx = (x_val / x_max).clamp(0.0, 1.0) as f32;
            let ty = ((y_val - y_bot) / y_span).clamp(0.0, 1.0) as f32;
            Point::new(pad_l + pw * tx, pad_t + ph * (1.0 - ty))
        };

        let curve = Path::new(|b| {
            for i in 0..ys.len() {
                let p = pt(i);
                if i == 0 {
                    b.move_to(p);
                } else {
                    b.line_to(p);
                }
            }
        });
        frame.stroke(&curve, Stroke::default().with_width(2.0).with_color(teal));

        for i in 0..ys.len() {
            let p = pt(i);
            if i == self.summary.ts_image {
                let r = 4.6_f32;
                let diamond = Path::new(|b| {
                    b.move_to(Point::new(p.x, p.y - r));
                    b.line_to(Point::new(p.x + r, p.y));
                    b.line_to(Point::new(p.x, p.y + r));
                    b.line_to(Point::new(p.x - r, p.y));
                    b.close();
                });
                frame.fill(&diamond, amber);
            } else {
                frame.fill(&Path::circle(p, 2.6), teal);
            }
        }

        if self.active_frame < ys.len() {
            let p = pt(self.active_frame);
            frame.stroke(
                &Path::line(Point::new(p.x, pad_t), Point::new(p.x, pad_t + ph)),
                Stroke::default()
                    .with_width(1.1)
                    .with_color(Color { a: 0.45, ..amber }),
            );
            frame.stroke(
                &Path::circle(p, 5.5),
                Stroke::default().with_width(1.5).with_color(amber),
            );
        }

        vec![frame.into_geometry()]
    }
}
