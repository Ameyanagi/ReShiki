//! Machine learning potential management for Settings:
//! curated catalog downloader with SHA-256 verification and atomic install,
//! local `.safetensors` picker, ★ default model selection, hardware probe,
//! and electronic-properties fallback preferences.

use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use iced::Task;
#[cfg(not(target_arch = "wasm32"))]
use iced::widget::{Space, column, container, progress_bar, row, text, tooltip};
#[cfg(not(target_arch = "wasm32"))]
use iced::{Alignment, Border, Color, Element, Length};

use crate::appearance::{MlipDevicePref, MlipElectronicMethod, MlipLocalModel};
#[cfg(not(target_arch = "wasm32"))]
use crate::appearance::{outline, primary};

use super::settings_page::Section;
#[cfg(not(target_arch = "wasm32"))]
use super::settings_page::text_button;
#[cfg(not(target_arch = "wasm32"))]
use super::workspace::{control, error_text, horizontal_line, hover_hint, muted_text};
use super::{App, Message};
#[cfg(not(target_arch = "wasm32"))]
use reshiki::mlip_download::{PET, PET_OVERRIDE_WARNING, pet_override};

impl MlipLocalModel {
    pub(super) fn is_omat(&self) -> bool {
        // A local file can acquire a catalog ID by filename alone.
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.id == "orb-v3-conservative-20-omat"
                && self
                    .sha256
                    .as_deref()
                    .is_some_and(reshiki_mlip::catalog::is_omat_checkpoint)
        }
        #[cfg(target_arch = "wasm32")]
        false
    }

    pub(super) fn domain_label(&self) -> &'static str {
        if self.is_omat() {
            "neutral singlets and doublets · spin-independent energy"
        } else if self.charge_spin_aware {
            "charge & spin aware"
        } else {
            "neutral closed-shell only"
        }
    }

    pub(super) fn state_error(&self, state: (i32, u32), explicit: bool) -> Option<String> {
        if state == (0, 0) {
            return None;
        }
        if self.is_omat() {
            return match state {
                (0, 1) if explicit => None,
                (0, 1) => Some("Choose Orb-v3 OMat explicitly to use its spin-independent energy for this doublet.".into()),
                _ => Some("Orb-v3 OMat requires charge 0 and 0 or 1 unpaired electrons.".into()),
            };
        }
        (!self.charge_spin_aware)
            .then(|| format!("{} handles neutral closed shells only", self.name))
    }
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Debug, Clone)]
pub enum Action {
    Star(String),
    #[cfg(not(target_arch = "wasm32"))]
    SetPetEnabled(bool),
    Download(String),
    CancelDownload,
    DownloadProgress {
        id: String,
        received: u64,
        total: u64,
    },
    DownloadFinished {
        id: String,
        result: Result<MlipLocalModel, String>,
    },
    AddLocal,
    LocalPicked(Option<PathBuf>),
    LocalValidated(Result<MlipLocalModel, String>),
    RequestRemove(String),
    CancelRemove,
    Remove(String),
    Device(MlipDevicePref),
    LowMemory(bool),
    ElectronicProperties(bool),
    ElectronicMethod(MlipElectronicMethod),
    HardwareDetected(String),
}

pub(super) struct ActiveDownload {
    pub id: String,
    pub received: u64,
    pub total: u64,
    pub cancel: Arc<AtomicBool>,
    pub handle: Option<iced::task::Handle>,
}

impl Drop for ActiveDownload {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct State {
    pub download: Option<ActiveDownload>,
    pub validating_local: bool,
    pub confirm_remove: Option<String>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub hardware: Option<String>,
    pub probing_hardware: bool,
}

#[cfg(not(target_arch = "wasm32"))]
message_from!(Action, |action| Message::Settings(
    super::settings_page::Action::Mlip(action)
));

impl App {
    pub(super) fn mlip_probe_hardware_if_needed(&mut self) -> Task<Message> {
        if crate::branding::LITE {
            return Task::none();
        }
        #[cfg(target_arch = "wasm32")]
        {
            Task::none()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.settings.mlip.hardware.is_some() || self.settings.mlip.probing_hardware {
                return Task::none();
            }
            self.settings.mlip.probing_hardware = true;
            Task::perform(
                async {
                    reshiki::task::spawn_blocking(|| reshiki_mlip::detect_hardware().summary)
                        .await
                        .unwrap_or_else(|_| "CPU (faer)".to_owned())
                },
                |summary| Action::HardwareDetected(summary).into(),
            )
        }
    }

    pub(super) fn mlip_settings_action(&mut self, action: Action) -> Task<Message> {
        if crate::branding::LITE {
            return Task::none();
        }
        match action {
            #[cfg(not(target_arch = "wasm32"))]
            Action::SetPetEnabled(enabled) => {
                self.settings.mlip.confirm_remove = None;
                self.settings.mlip.error = None;
                self.settings.mlip.notice = Some(if enabled {
                    "PET-OAM-L enabled for new Studio calculations.".into()
                } else {
                    "PET-OAM-L disabled in Studio. Weights, running calculations and results are kept.".into()
                });
                self.appearance.mlip.pet_disabled = !enabled;
                self.save_preference(Section::Calculations, "PET-OAM-L in 3D Studio");
                Task::none()
            }
            Action::HardwareDetected(summary) => {
                self.settings.mlip.probing_hardware = false;
                self.settings.mlip.hardware = Some(summary);
                Task::none()
            }
            Action::Star(id) => {
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
                self.settings.mlip.confirm_remove = None;
                if self
                    .appearance
                    .mlip
                    .models
                    .iter()
                    .any(|m| m.id == id && std::path::Path::new(&m.path).is_file())
                {
                    self.appearance.mlip.default_model = Some(id);
                    self.save_preference(Section::Calculations, "default ML potential");
                }
                Task::none()
            }
            Action::Device(device) => {
                self.settings.mlip.notice = None;
                self.settings.mlip.confirm_remove = None;
                self.appearance.mlip.device = device;
                self.save_preference(Section::Calculations, "ML compute device");
                Task::none()
            }
            Action::LowMemory(low) => {
                self.settings.mlip.notice = None;
                self.settings.mlip.confirm_remove = None;
                self.appearance.mlip.low_memory = low;
                self.save_preference(Section::Calculations, "ML memory mode");
                Task::none()
            }
            Action::ElectronicProperties(enabled) => {
                self.settings.mlip.notice = None;
                self.settings.mlip.confirm_remove = None;
                self.appearance.mlip.electronic_properties = enabled;
                self.save_preference(Section::Calculations, "ML electronic properties");
                Task::none()
            }
            Action::ElectronicMethod(method) => {
                self.settings.mlip.notice = None;
                self.settings.mlip.confirm_remove = None;
                self.appearance.mlip.electronic_method = method;
                self.save_preference(Section::Calculations, "ML electronic properties method");
                Task::none()
            }
            Action::CancelDownload => {
                if let Some(mut active) = self.settings.mlip.download.take() {
                    active.cancel.store(true, Ordering::Relaxed);
                    if let Some(handle) = active.handle.take() {
                        handle.abort();
                    }
                    self.settings.mlip.notice = Some("Download canceled.".into());
                }
                Task::none()
            }
            Action::DownloadProgress {
                id,
                received,
                total,
            } => {
                if let Some(active) = &mut self.settings.mlip.download
                    && active.id == id
                {
                    active.received = received;
                    if total > 0 {
                        active.total = total;
                    }
                }
                Task::none()
            }
            Action::DownloadFinished { id, result } => {
                if self
                    .settings
                    .mlip
                    .download
                    .as_ref()
                    .is_some_and(|d| d.id == id)
                {
                    self.settings.mlip.download = None;
                }
                match result {
                    #[cfg(not(target_arch = "wasm32"))]
                    Ok(_) if id == PET.id => {
                        self.settings.mlip.error = None;
                        if self.appearance.mlip.pet_disabled {
                            self.appearance.mlip.pet_disabled = false;
                            self.save_preference(Section::Calculations, "PET-OAM-L in 3D Studio");
                        }
                        self.settings.mlip.notice = Some(if pet_override().is_some() {
                            PET_OVERRIDE_WARNING.into()
                        } else {
                            "PET-OAM-L is ready for periodic calculations in 3D Studio and the CLI."
                                .into()
                        });
                    }
                    Ok(model) => {
                        let name = model.name.clone();
                        let model_id = model.id.clone();
                        self.appearance.mlip.models.retain(|m| m.id != model_id);
                        self.appearance.mlip.models.push(model);
                        // Automatically activate and star the freshly downloaded model.
                        self.appearance.mlip.default_model = Some(model_id);
                        self.settings.mlip.error = None;
                        self.settings.mlip.notice = Some(format!(
                            "Downloaded {name} and set it as your ★ default ML potential."
                        ));
                        self.save_preference(Section::Calculations, "ML potential model");
                    }
                    Err(msg) => {
                        if !msg.eq_ignore_ascii_case("canceled") {
                            self.settings.mlip.error = Some(msg);
                        }
                    }
                }
                Task::none()
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::Download(id) => {
                if self.settings.mlip.download.is_some() {
                    return Task::none();
                }
                let Some(entry) = reshiki::mlip_download::find(&id) else {
                    self.settings.mlip.error = Some(format!("Unknown MLIP catalog entry `{id}`."));
                    return Task::none();
                };
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
                self.settings.mlip.confirm_remove = None;
                let cancel = Arc::new(AtomicBool::new(false));
                let stream = start_download(entry, Arc::clone(&cancel));
                let (task, handle) = Task::run(stream, Message::from).abortable();
                self.settings.mlip.download = Some(ActiveDownload {
                    id,
                    received: 0,
                    total: entry.size_bytes,
                    cancel,
                    handle: Some(handle),
                });
                task
            }
            #[cfg(target_arch = "wasm32")]
            Action::Download(_) => Task::none(),
            #[cfg(not(target_arch = "wasm32"))]
            Action::AddLocal => {
                if self.settings.mlip.validating_local {
                    return Task::none();
                }
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
                self.settings.mlip.confirm_remove = None;
                Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Choose OrbMol / Orb-v3 checkpoint (.safetensors)")
                            .add_filter("SafeTensors checkpoint", &["safetensors"])
                            .pick_file()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    |path| Action::LocalPicked(path).into(),
                )
            }
            #[cfg(target_arch = "wasm32")]
            Action::AddLocal => Task::none(),
            #[cfg(not(target_arch = "wasm32"))]
            Action::LocalPicked(Some(path)) => {
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
                self.settings.mlip.validating_local = true;
                Task::perform(
                    async move {
                        reshiki::task::spawn_blocking(move || validate_local_checkpoint(&path))
                            .await
                            .unwrap_or_else(|e| Err(format!("Checkpoint validation failed: {e}")))
                    },
                    |res| Action::LocalValidated(res).into(),
                )
            }
            Action::LocalPicked(None) => Task::none(),
            #[cfg(target_arch = "wasm32")]
            Action::LocalPicked(Some(_)) => Task::none(),
            Action::LocalValidated(result) => {
                self.settings.mlip.validating_local = false;
                match result {
                    Ok(model) => {
                        let name = model.name.clone();
                        let id = model.id.clone();
                        self.appearance
                            .mlip
                            .models
                            .retain(|m| m.path != model.path && m.id != id);
                        self.appearance.mlip.models.push(model);
                        if self.appearance.mlip.active_model(None).is_none()
                            || self.appearance.mlip.default_model.is_none()
                        {
                            self.appearance.mlip.default_model = Some(id);
                        }
                        self.settings.mlip.error = None;
                        self.settings.mlip.notice = None;
                        self.status = format!("Added {name} as ML potential");
                        self.save_preference(Section::Calculations, "local ML potential");
                    }
                    Err(msg) => {
                        self.settings.mlip.notice = None;
                        self.settings.mlip.error = Some(msg);
                    }
                }
                Task::none()
            }
            Action::RequestRemove(id) => {
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
                #[cfg(not(target_arch = "wasm32"))]
                if id == PET.id {
                    self.settings.mlip.confirm_remove = Some(id);
                    return Task::none();
                }
                let needs_confirm = self
                    .appearance
                    .mlip
                    .models
                    .iter()
                    .find(|m| m.id == id)
                    .is_some_and(|m| {
                        let is_default =
                            self.appearance.mlip.default_model.as_deref() == Some(id.as_str());
                        let exists = std::path::Path::new(&m.path).is_file();
                        exists && (is_default || m.from_catalog)
                    });
                if needs_confirm {
                    self.settings.mlip.confirm_remove = Some(id);
                    Task::none()
                } else {
                    self.mlip_settings_action(Action::Remove(id))
                }
            }
            Action::CancelRemove => {
                self.settings.mlip.confirm_remove = None;
                Task::none()
            }
            Action::Remove(id) => {
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
                self.settings.mlip.confirm_remove = None;
                #[cfg(target_arch = "wasm32")]
                let _ = id;
                #[cfg(not(target_arch = "wasm32"))]
                if id == PET.id {
                    // Never remove an arbitrary RESHIKI_PET_MODEL override.
                    if let Some(path) = PET.installed_path()
                        && path.is_file()
                        && let Err(err) = std::fs::remove_file(&path)
                    {
                        self.settings.mlip.error =
                            Some(format!("Could not delete PET checkpoint: {err}"));
                    }
                    return Task::none();
                }
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(pos) = self.appearance.mlip.models.iter().position(|m| m.id == id) {
                    if let Some(target) = self.appearance.mlip.models.get(pos)
                        && target.from_catalog
                        && std::path::Path::new(&target.path).exists()
                        && let Err(err) = std::fs::remove_file(&target.path)
                    {
                        self.settings.mlip.error = Some(format!(
                            "Could not delete model file (close active jobs and retry): {err}"
                        ));
                        return Task::none();
                    }
                    self.appearance.mlip.models.remove(pos);
                    if self.xtb.settings.mlip_model.as_deref() == Some(id.as_str()) {
                        self.xtb.settings.mlip_model = None;
                    }
                }
                self.appearance.mlip.reconcile_default();
                self.save_preference(Section::Calculations, "ML potential list");
                Task::none()
            }
        }
    }

    /// Hardware summary line shown under Settings → Calculations → Compute device.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn mlip_hardware_detail(&self) -> String {
        let hw = self
            .settings
            .mlip
            .hardware
            .as_deref()
            .unwrap_or("Detecting GPU / CPU hardware…");
        format!("Detected: {hw}. Compute precision is always FP32.")
    }

    /// Render the MLIP model catalog and local checkpoints inside
    /// Settings → Calculations → ML potentials · Models.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn mlip_model_list(&self) -> Element<'_, Message> {
        let prefs = &self.appearance.mlip;
        let state = &self.settings.mlip;
        let active_default = prefs.active_model(None);
        let any_installed = active_default.is_some();
        let any_downloading = state.download.is_some();

        let mut rows = column![].spacing(0);
        if active_default.is_none() {
            rows = rows.push(
                container(
                    text("Choose an Orb model for molecular jobs.")
                        .size(11.5)
                        .style(muted_text),
                )
                .padding(iced::Padding {
                    bottom: 8.,
                    ..Default::default()
                }),
            );
        }

        let catalog_ids: Vec<&str> = reshiki_mlip::CATALOG.iter().map(|e| e.id).collect();
        let mut row_count = 0usize;

        // Curated catalog models (including any local checkpoint matched to a catalog entry).
        for entry in reshiki_mlip::CATALOG
            .iter()
            .chain(reshiki::mlip_download::find(PET.id))
        {
            if row_count > 0 {
                rows = rows.push(horizontal_line());
            }
            row_count += 1;

            let pet = entry.id == PET.id;
            let checkpoint = pet
                .then(|| PET.installed_path())
                .flatten()
                .filter(|path| path.is_file());
            let installed = prefs
                .models
                .iter()
                .find(|m| m.id == entry.id && std::path::Path::new(&m.path).is_file());
            let is_star = installed.is_some() && prefs.default_model.as_deref() == Some(entry.id);
            let downloading = state.download.as_ref().filter(|d| d.id == entry.id);
            let confirming = state.confirm_remove.as_deref() == Some(entry.id);

            let leading: Option<Element<'_, Message>> = if installed.is_some() {
                Some(star_button(entry.id, entry.short_label, is_star))
            } else if any_installed {
                Some(Space::new().width(30).into())
            } else {
                None
            };

            let mut title_row = row![text(format!("{} · {}", entry.name, entry.variant)).size(13)]
                .spacing(6)
                .align_y(Alignment::Center);
            if is_star {
                title_row = title_row.push(chip("Default", true));
            } else if entry.recommended {
                title_row = title_row.push(chip("Recommended", true));
            }
            if installed.is_some_and(|m| !m.from_catalog) {
                title_row = title_row.push(chip("Local file", false));
            }

            let domain_clean = match installed {
                Some(model) if !model.from_catalog && !entry.charge_spin_aware => {
                    model.domain_label()
                }
                _ => entry.domain_note.trim_end_matches(" · FP32 compute"),
            };
            let mut info = column![title_row, text(domain_clean).size(11).style(muted_text)]
                .spacing(2)
                .width(Length::Fill);

            let custom = if pet { pet_override() } else { None };
            if custom
                .as_ref()
                .or(checkpoint.as_ref())
                .is_some_and(|p| p.is_file())
            {
                let label = if prefs.pet_disabled {
                    "Enable in Studio"
                } else {
                    "Disable in Studio"
                };
                info = info.push(
                    reshiki::accessibility::button(
                        "settings-mlip-pet-enabled",
                        format!("{label} · PET-OAM-L"),
                        text(label).size(11),
                    )
                    .padding([4, 8])
                    .style(if prefs.pet_disabled { primary } else { outline })
                    .on_press(Action::SetPetEnabled(prefs.pet_disabled).into()),
                );
            }
            let action_el: Element<'_, Message> = if let Some(path) = custom {
                let exists = path.is_file();
                let status = if exists {
                    "Using RESHIKI_PET_MODEL. Unset it and restart to manage the app download."
                } else {
                    "RESHIKI_PET_MODEL is missing. Correct it or unset it and restart to use the app download."
                };
                info = info.push(hover_hint(
                    text(status)
                        .size(11)
                        .style(if exists { muted_text } else { error_text }),
                    path.to_string_lossy().into_owned(),
                    tooltip::Position::Bottom,
                ));
                text(if exists { "Custom path" } else { "Check path" })
                    .size(12)
                    .into()
            } else if let Some(dl) = downloading {
                if dl.total == 0 {
                    info = info.push(text("Connecting…").size(11).style(muted_text));
                } else {
                    let frac = (dl.received as f32 / dl.total as f32).clamp(0.0, 1.0);
                    let pct = (frac * 100.0).round() as u32;
                    let mb_done = dl.received as f64 / 1_000_000.0;
                    let mb_tot = dl.total as f64 / 1_000_000.0;
                    info = info.push(
                        row![
                            progress_bar(0.0..=1.0, frac).length(Length::Fill).girth(5),
                            text(format!("{pct}% · {mb_done:.1} / {mb_tot:.0} MB"))
                                .size(11)
                                .style(muted_text),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                reshiki::accessibility::button(
                    format!("settings-mlip-cancel-{}", entry.id),
                    format!("Cancel {} download", entry.short_label),
                    text("Cancel").size(12),
                )
                .padding([5, 11])
                .style(outline)
                .on_press(Action::CancelDownload.into())
                .into()
            } else if let Some(path) = checkpoint {
                info = info.push(hover_hint(
                    text(format!(
                        "Installed · {} MB · {}",
                        entry.size_mb(),
                        entry.license
                    ))
                    .size(11)
                    .style(muted_text),
                    path.to_string_lossy().into_owned(),
                    tooltip::Position::Bottom,
                ));
                remove_control(entry.id, entry.short_label, confirming)
            } else if let Some(inst) = installed {
                let mb = round_mb(inst.file_bytes);
                if inst.from_catalog {
                    let sha_short = inst
                        .sha256
                        .as_deref()
                        .map(|s| format!(" · sha256 {}…", s.get(..8).unwrap_or(s)))
                        .unwrap_or_default();
                    info = info.push(
                        text(format!("Ready · {mb} MB · {}{sha_short}", entry.license))
                            .size(11)
                            .style(muted_text),
                    );
                } else {
                    let short_path = abbreviate_path(&inst.path);
                    info = info.push(hover_hint(
                        text(format!(
                            "Ready · {mb} MB · {} · {short_path}",
                            entry.license
                        ))
                        .size(11)
                        .style(muted_text),
                        &inst.path,
                        tooltip::Position::Bottom,
                    ));
                }
                remove_control(entry.id, entry.short_label, confirming)
            } else {
                let status_text = if any_downloading {
                    format!(
                        "Not downloaded · {} MB · {} · One download at a time",
                        entry.size_mb(),
                        entry.license
                    )
                } else {
                    format!(
                        "Not downloaded · {} MB · {}",
                        entry.size_mb(),
                        entry.license
                    )
                };
                info = info.push(text(status_text).size(11).style(muted_text));
                let emphasize = entry.recommended && active_default.is_none();
                reshiki::accessibility::button(
                    format!("settings-mlip-download-{}", entry.id),
                    format!("Download {}", entry.short_label),
                    text("Download").size(12),
                )
                .padding([5, 12])
                .style(if emphasize { primary } else { outline })
                .on_press_maybe(
                    (!any_downloading).then(|| Action::Download(entry.id.to_owned()).into()),
                )
                .into()
            };

            let mut row_content = row![].spacing(10).align_y(Alignment::Center);
            if let Some(lead) = leading {
                row_content = row_content.push(lead);
            }
            row_content = row_content.push(info).push(action_el);
            rows = rows.push(container(row_content).padding([10, 2]).width(Length::Fill));
        }

        // Custom local `.safetensors` models that don't correspond to a catalog row.
        for local in prefs
            .models
            .iter()
            .filter(|m| !catalog_ids.contains(&m.id.as_str()))
        {
            if row_count > 0 {
                rows = rows.push(horizontal_line());
            }
            row_count += 1;

            let exists = std::path::Path::new(&local.path).is_file();
            let is_star = exists && prefs.default_model.as_deref() == Some(local.id.as_str());
            let confirming = state.confirm_remove.as_deref() == Some(local.id.as_str());

            let leading: Option<Element<'_, Message>> = if exists {
                Some(star_button(&local.id, &local.name, is_star))
            } else if any_installed {
                Some(Space::new().width(30).into())
            } else {
                None
            };

            let mut title_row = row![text(&local.name).size(13)]
                .spacing(6)
                .align_y(Alignment::Center);
            if is_star {
                title_row = title_row.push(chip("Default", true));
            }
            title_row = title_row.push(chip("Local file", false));

            let domain = local.domain_label();
            let short_path = abbreviate_path(&local.path);
            let status_el: Element<'_, Message> = if exists {
                let mb = round_mb(local.file_bytes);
                hover_hint(
                    text(format!("Ready · {mb} MB · {short_path}"))
                        .size(11)
                        .style(muted_text),
                    &local.path,
                    tooltip::Position::Bottom,
                )
                .into()
            } else {
                hover_hint(
                    text(format!("Missing file · {short_path}"))
                        .size(11)
                        .style(error_text),
                    &local.path,
                    tooltip::Position::Bottom,
                )
                .into()
            };

            let info = column![
                title_row,
                text(domain).size(11).style(muted_text),
                status_el
            ]
            .spacing(2)
            .width(Length::Fill);

            let action_el: Element<'_, Message> = if exists {
                remove_control(&local.id, &local.name, confirming)
            } else {
                row![
                    text_button(
                        format!("settings-mlip-locate-{}", local.id),
                        format!("Locate {}", local.name),
                        "Locate…",
                        (!state.validating_local).then(|| Action::AddLocal.into()),
                    ),
                    text_button(
                        format!("settings-mlip-remove-{}", local.id),
                        format!("Remove {}", local.name),
                        "Remove",
                        Some(Action::Remove(local.id.clone()).into()),
                    ),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .into()
            };

            let mut row_content = row![].spacing(10).align_y(Alignment::Center);
            if let Some(lead) = leading {
                row_content = row_content.push(lead);
            }
            row_content = row_content.push(info).push(action_el);
            rows = rows.push(container(row_content).padding([10, 2]).width(Length::Fill));
        }

        // Add local `.safetensors` footer
        rows = rows.push(horizontal_line());
        let mut add_row = row![
            reshiki::accessibility::button(
                "settings-mlip-add-local",
                "Add local safetensors weights file",
                text("+ Add local .safetensors…").size(12),
            )
            .padding([5, 12])
            .style(outline)
            .on_press_maybe((!state.validating_local).then(|| Action::AddLocal.into())),
        ]
        .spacing(10)
        .align_y(Alignment::Center);
        if state.validating_local {
            add_row = add_row.push(
                text("Validating and hashing checkpoint…")
                    .size(11)
                    .style(muted_text),
            );
        }
        rows = rows.push(
            container(
                column![
                    add_row,
                    text("Load any conservative OrbMol or Orb-v3 checkpoint from disk.")
                        .size(11)
                        .style(muted_text),
                    text(
                        "Curated OrbMol and Orb-v3 weights © Orbital Materials, Inc. (Apache-2.0)."
                    )
                    .size(11)
                    .style(muted_text),
                ]
                .spacing(4),
            )
            .padding(iced::Padding {
                top: 10.,
                ..Default::default()
            }),
        );

        if let Some(notice) = &state.notice {
            rows = rows.push(container(text(notice).size(12).style(muted_text)).padding(
                iced::Padding {
                    top: 6.,
                    ..Default::default()
                },
            ));
        }
        if let Some(err) = &state.error {
            rows = rows.push(container(text(err).size(12).style(error_text)).padding(
                iced::Padding {
                    top: 6.,
                    ..Default::default()
                },
            ));
        }

        rows.into()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn star_button<'a>(id: &str, name: &str, is_star: bool) -> Element<'a, Message> {
    let label = if is_star { "★" } else { "☆" };
    let accessible = if is_star {
        format!("{name} is the default ML potential")
    } else {
        format!("Set {name} as default ML potential")
    };
    reshiki::accessibility::button(
        format!("settings-mlip-star-{id}"),
        accessible,
        text(label).size(15).center(),
    )
    .width(30)
    .height(30)
    .padding(0)
    .checked(is_star)
    .style(control(is_star))
    .on_press(Action::Star(id.to_owned()).into())
    .into()
}

#[cfg(not(target_arch = "wasm32"))]
fn chip<'a>(label: &'static str, accent: bool) -> Element<'a, Message> {
    container(text(label).size(10))
        .padding([1, 6])
        .style(move |theme: &iced::Theme| {
            let dark = theme.extended_palette().is_dark;
            if dark {
                let palette = theme.palette();
                let (bg, border) = if accent {
                    (
                        palette.primary.scale_alpha(0.22),
                        palette.primary.scale_alpha(0.45),
                    )
                } else {
                    (
                        palette.text.scale_alpha(0.10),
                        palette.text.scale_alpha(0.22),
                    )
                };
                return container::Style {
                    background: Some(bg.into()),
                    border: Border {
                        color: border,
                        width: 1.,
                        radius: 4.into(),
                    },
                    ..Default::default()
                };
            }
            let bg = if accent {
                Color::from_rgb8(222, 240, 234)
            } else {
                Color::from_rgb8(240, 242, 245)
            };
            container::Style {
                background: Some(bg.into()),
                border: Border {
                    radius: 4.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        })
        .into()
}

#[cfg(not(target_arch = "wasm32"))]
fn round_mb(bytes: u64) -> u64 {
    bytes.saturating_add(500_000) / 1_000_000
}

#[cfg(not(target_arch = "wasm32"))]
fn remove_control<'a>(id: &str, name: &str, confirming: bool) -> Element<'a, Message> {
    if confirming {
        row![
            text_button(
                format!("settings-mlip-confirm-remove-{id}"),
                format!("Confirm removing {name}"),
                "Confirm",
                Some(Action::Remove(id.to_owned()).into()),
            ),
            text_button(
                format!("settings-mlip-cancel-remove-{id}"),
                "Cancel removal",
                "Cancel",
                Some(Action::CancelRemove.into()),
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
    } else {
        text_button(
            format!("settings-mlip-remove-{id}"),
            format!("Remove {name}"),
            "Remove",
            Some(Action::RequestRemove(id.to_owned()).into()),
        )
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn abbreviate_path(path: &str) -> String {
    let p = std::path::Path::new(path);
    let file = p.file_name().and_then(|s| s.to_str());
    let parent = p
        .parent()
        .and_then(|d| d.file_name())
        .and_then(|s| s.to_str());
    match (parent, file) {
        (Some(dir), Some(name)) => format!("…/{dir}/{name}"),
        (None, Some(name)) => name.to_owned(),
        _ => path.to_owned(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn validate_local_checkpoint(path: &std::path::Path) -> Result<MlipLocalModel, String> {
    let summary = reshiki_mlip::inspect_safetensors(path)
        .map_err(|e| format!("Invalid Orb safetensors checkpoint: {e}"))?;
    if !summary.config.conservative {
        return Err(
            "Direct (non-conservative) checkpoints cannot be used for ReShiki optimization or TS calculations."
                .into(),
        );
    }
    let sha256 = reshiki_mlip::file_sha256(path).ok();
    let filename = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Local MLIP")
        .to_owned();

    // If this local file matches a curated catalog entry (by SHA-256 or filename),
    // attach it directly to that catalog row while keeping `from_catalog = false`
    // so removing it from Settings never deletes the user's file on disk.
    let matched_catalog = reshiki_mlip::CATALOG.iter().find(|entry| {
        let sha_match = sha256
            .as_deref()
            .is_some_and(|b| entry.sha256.eq_ignore_ascii_case(b));
        let name_match =
            filename.eq_ignore_ascii_case(entry.filename) || stem.eq_ignore_ascii_case(entry.id);
        sha_match || name_match
    });
    let (id, name) = if let Some(entry) = matched_catalog {
        (entry.id.to_owned(), entry.short_label.to_owned())
    } else {
        let id = format!(
            "local-{}",
            sha256
                .as_deref()
                .and_then(|s| s.get(..12))
                .unwrap_or("custom")
        );
        (id, stem)
    };
    Ok(MlipLocalModel {
        id,
        name,
        path: path.to_string_lossy().into_owned(),
        from_catalog: false,
        sha256,
        charge_spin_aware: summary.config.has_charge_spin_cond,
        compact_fp16: summary.compact_fp16,
        file_bytes: summary.file_bytes,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn start_download(
    entry: &'static reshiki_mlip::CatalogEntry,
    cancel: Arc<AtomicBool>,
) -> impl iced::futures::Stream<Item = Action> + Send + 'static {
    use iced::futures::channel::mpsc;

    let (tx, rx) = mpsc::unbounded();
    let id = entry.id.to_owned();
    std::thread::Builder::new()
        .name("mlip-download".into())
        .spawn(move || {
            let result = download_blocking(entry, &cancel, |received, total| {
                let _ = tx.unbounded_send(Action::DownloadProgress {
                    id: id.clone(),
                    received,
                    total,
                });
            });
            let _ = tx.unbounded_send(Action::DownloadFinished { id, result });
            tx.close_channel();
        })
        .ok();
    rx
}

#[cfg(not(target_arch = "wasm32"))]
fn download_blocking(
    entry: &'static reshiki_mlip::CatalogEntry,
    cancel: &AtomicBool,
    on_progress: impl FnMut(u64, u64),
) -> Result<MlipLocalModel, String> {
    let installed = reshiki::mlip_download::download(entry.id, cancel, on_progress)?;
    Ok(MlipLocalModel {
        id: entry.id.to_owned(),
        name: entry.short_label.to_owned(),
        path: installed.to_string_lossy().into_owned(),
        from_catalog: true,
        sha256: Some(entry.sha256.to_owned()),
        charge_spin_aware: entry.charge_spin_aware,
        compact_fp16: entry.compact_fp16,
        file_bytes: entry.size_bytes,
    })
}
