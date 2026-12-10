//! Machine Learning Potential (OrbMol / Orb-v3) management for Settings:
//! curated catalog downloader with SHA-256 verification and atomic install,
//! local `.safetensors` picker, ★ default model selection, hardware probe,
//! and electronic-properties fallback preferences.

use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use iced::widget::{Space, column, container, progress_bar, row, text};
use iced::{Alignment, Element, Length, Task};

use crate::appearance::{MlipDevicePref, MlipElectronicMethod, MlipLocalModel};

use super::settings_page::Section;
use super::workspace::{accessible_checkbox, control, muted_text};
use super::{App, Message};

#[derive(Debug, Clone)]
pub enum Action {
    Star(String),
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
    pub notice: Option<String>,
    pub error: Option<String>,
    pub hardware: Option<String>,
    pub probing_hardware: bool,
}

fn send(action: Action) -> Message {
    Message::Settings(super::settings_page::Action::Mlip(action))
}

impl App {
    pub(super) fn mlip_probe_hardware_if_needed(&mut self) -> Task<Message> {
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
                |summary| send(Action::HardwareDetected(summary)),
            )
        }
    }

    pub(super) fn mlip_settings_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::HardwareDetected(summary) => {
                self.settings.mlip.probing_hardware = false;
                self.settings.mlip.hardware = Some(summary);
                Task::none()
            }
            Action::Star(id) => {
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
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
                self.appearance.mlip.device = device;
                self.save_preference(Section::Calculations, "ML compute device");
                Task::none()
            }
            Action::LowMemory(low) => {
                self.appearance.mlip.low_memory = low;
                self.save_preference(Section::Calculations, "ML memory mode");
                Task::none()
            }
            Action::ElectronicProperties(enabled) => {
                self.appearance.mlip.electronic_properties = enabled;
                self.save_preference(Section::Calculations, "ML electronic properties");
                Task::none()
            }
            Action::ElectronicMethod(method) => {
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
                let Some(entry) = reshiki_mlip::find_catalog(&id) else {
                    self.settings.mlip.error = Some(format!("Unknown MLIP catalog entry `{id}`."));
                    return Task::none();
                };
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
                let cancel = Arc::new(AtomicBool::new(false));
                let stream = start_download(entry, Arc::clone(&cancel));
                let (task, handle) = Task::run(stream, send).abortable();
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
                self.settings.mlip.error = None;
                Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Choose OrbMol / Orb-v3 checkpoint (.safetensors)")
                            .add_filter("SafeTensors checkpoint", &["safetensors"])
                            .pick_file()
                            .await
                            .map(|h| h.path().to_path_buf())
                    },
                    |path| send(Action::LocalPicked(path)),
                )
            }
            #[cfg(target_arch = "wasm32")]
            Action::AddLocal => Task::none(),
            #[cfg(not(target_arch = "wasm32"))]
            Action::LocalPicked(Some(path)) => {
                self.settings.mlip.error = None;
                self.settings.mlip.notice = Some("Validating and hashing checkpoint…".into());
                Task::perform(
                    async move {
                        reshiki::task::spawn_blocking(move || validate_local_checkpoint(&path))
                            .await
                            .unwrap_or_else(|e| Err(format!("Checkpoint validation failed: {e}")))
                    },
                    |res| send(Action::LocalValidated(res)),
                )
            }
            Action::LocalPicked(None) => Task::none(),
            #[cfg(target_arch = "wasm32")]
            Action::LocalPicked(Some(_)) => Task::none(),
            Action::LocalValidated(result) => {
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
                        self.settings.mlip.notice = Some(format!("Added local checkpoint {name}."));
                        self.save_preference(Section::Calculations, "local ML potential");
                    }
                    Err(msg) => {
                        self.settings.mlip.notice = None;
                        self.settings.mlip.error = Some(msg);
                    }
                }
                Task::none()
            }
            Action::Remove(id) => {
                self.settings.mlip.error = None;
                self.settings.mlip.notice = None;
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
                }
                self.appearance.mlip.reconcile_default();
                self.save_preference(Section::Calculations, "ML potential list");
                Task::none()
            }
        }
    }

    /// Render the Machine Learning Potentials panel inside Settings → Calculations.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn mlip_settings_panel(&self) -> Element<'_, Message> {
        let prefs = &self.appearance.mlip;
        let state = &self.settings.mlip;
        let active_default = prefs.active_model(None);
        let subtitle = match active_default {
            Some(m) => format!(
                "Default: {} ★ — used by Calculate, TS search and energy profiles.",
                m.name
            ),
            None => "Not set up yet — download a model or pick a local .safetensors file.".into(),
        };

        let mut rows = column![text(subtitle).size(12).style(muted_text)].spacing(8);

        // Curated catalog models
        for entry in reshiki_mlip::CATALOG {
            let installed = prefs
                .models
                .iter()
                .find(|m| m.id == entry.id && std::path::Path::new(&m.path).is_file());
            let is_star = installed.is_some() && prefs.default_model.as_deref() == Some(entry.id);
            let downloading = state.download.as_ref().filter(|d| d.id == entry.id);

            let star_label = if is_star { "★" } else { "☆" };
            let star_btn = reshiki::accessibility::button(
                format!("settings-mlip-star-{}", entry.id),
                if is_star {
                    format!("{} is the default ML potential", entry.short_label)
                } else {
                    format!("Set {} as default ML potential", entry.short_label)
                },
                text(star_label).size(15).center(),
            )
            .width(30)
            .height(30)
            .padding(0)
            .style(control(is_star))
            .on_press_maybe(installed.map(|_| send(Action::Star(entry.id.to_owned()))));

            let title = format!("{} · {}", entry.name, entry.variant);
            let mut info = column![
                text(title).size(12.5),
                text(entry.domain_note).size(11).style(muted_text),
            ]
            .spacing(2)
            .width(Length::Fill);

            let action_el: Element<'_, Message> = if let Some(dl) = downloading {
                let frac = if dl.total > 0 {
                    (dl.received as f32 / dl.total as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let mb_done = dl.received as f64 / 1_000_000.0;
                let mb_tot = dl.total.max(1) as f64 / 1_000_000.0;
                info = info.push(
                    row![
                        progress_bar(0.0..=1.0, frac).length(150).girth(5),
                        text(format!("{mb_done:.1} / {mb_tot:.0} MB"))
                            .size(11)
                            .style(muted_text),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
                reshiki::accessibility::button(
                    format!("settings-mlip-cancel-{}", entry.id),
                    format!("Cancel {} download", entry.short_label),
                    text("Cancel").size(12),
                )
                .padding([5, 10])
                .style(control(false))
                .on_press(send(Action::CancelDownload))
                .into()
            } else if let Some(inst) = installed {
                let sha_short = inst
                    .sha256
                    .as_deref()
                    .map(|s| {
                        let head = s.get(..8).unwrap_or(s);
                        format!(" · sha256 {head}…")
                    })
                    .unwrap_or_default();
                let verified_tag = if entry.sha256.is_some() {
                    "Ready"
                } else {
                    "Ready (unverified)"
                };
                let status = format!(
                    "{verified_tag} · {} MB{sha_short}{}",
                    inst.file_bytes.div_ceil(1_000_000),
                    if is_star { " · Default" } else { "" }
                );
                info = info.push(text(status).size(11).style(muted_text));
                reshiki::accessibility::button(
                    format!("settings-mlip-remove-{}", entry.id),
                    format!("Remove {}", entry.short_label),
                    text("Remove").size(12),
                )
                .padding([5, 10])
                .style(control(false))
                .on_press(send(Action::Remove(entry.id.to_owned())))
                .into()
            } else {
                info = info.push(
                    text(format!("Not downloaded · {} MB", entry.size_mb()))
                        .size(11)
                        .style(muted_text),
                );
                reshiki::accessibility::button(
                    format!("settings-mlip-download-{}", entry.id),
                    format!("Download {}", entry.short_label),
                    text("Download").size(12),
                )
                .padding([5, 10])
                .style(control(entry.recommended && active_default.is_none()))
                .on_press_maybe(
                    state
                        .download
                        .is_none()
                        .then(|| send(Action::Download(entry.id.to_owned()))),
                )
                .into()
            };

            rows = rows.push(
                container(
                    row![star_btn, info, action_el]
                        .spacing(10)
                        .align_y(Alignment::Center),
                )
                .padding([8, 10])
                .width(Length::Fill),
            );
        }

        // User-added local `.safetensors` models
        for local in prefs.models.iter().filter(|m| !m.from_catalog) {
            let exists = std::path::Path::new(&local.path).is_file();
            let is_star = exists && prefs.default_model.as_deref() == Some(local.id.as_str());
            let star_btn = reshiki::accessibility::button(
                format!("settings-mlip-star-{}", local.id),
                format!("Set {} as default ML potential", local.name),
                text(if is_star { "★" } else { "☆" }).size(15).center(),
            )
            .width(30)
            .height(30)
            .padding(0)
            .style(control(is_star))
            .on_press_maybe(exists.then(|| send(Action::Star(local.id.clone()))));

            let domain = if local.charge_spin_aware {
                "Charge & spin aware · Ready · Local"
            } else {
                "Neutral closed-shell · Ready · Local"
            };
            let status = if exists {
                format!(
                    "{domain} · {} MB · {}",
                    local.file_bytes.div_ceil(1_000_000),
                    local.path
                )
            } else {
                format!("Missing file: {}", local.path)
            };
            let info = column![
                text(&local.name).size(12.5),
                text(status).size(11).style(muted_text),
            ]
            .spacing(2)
            .width(Length::Fill);

            let remove = reshiki::accessibility::button(
                format!("settings-mlip-remove-{}", local.id),
                format!("Remove {}", local.name),
                text("Remove").size(12),
            )
            .padding([5, 10])
            .style(control(false))
            .on_press(send(Action::Remove(local.id.clone())));

            rows = rows.push(
                container(
                    row![star_btn, info, remove]
                        .spacing(10)
                        .align_y(Alignment::Center),
                )
                .padding([8, 10])
                .width(Length::Fill),
            );
        }

        // Add local `.safetensors` button
        rows = rows.push(
            row![
                reshiki::accessibility::button(
                    "settings-mlip-add-local",
                    "Add local safetensors weights file",
                    text("+ Add local .safetensors…").size(12),
                )
                .padding([6, 12])
                .style(control(false))
                .on_press(send(Action::AddLocal)),
                text("Load any conservative OrbMol / Orb-v3 checkpoint from disk.")
                    .size(11)
                    .style(muted_text),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        );

        if let Some(notice) = &state.notice {
            rows = rows.push(text(notice).size(12).style(muted_text));
        }
        if let Some(err) = &state.error {
            rows = rows.push(text(err).size(12));
        }

        // Compute device selector + detected hardware caption
        let device_row = row(MlipDevicePref::ALL.map(|dev| {
            let active = prefs.device == dev;
            reshiki::accessibility::button(
                format!("settings-mlip-device-{dev:?}").to_lowercase(),
                format!("ML compute device {}", dev.label()),
                text(dev.label()).size(12),
            )
            .padding([5, 12])
            .checked(active)
            .style(control(active))
            .on_press(send(Action::Device(dev)))
            .into()
        }))
        .spacing(4);

        let hw_line = state
            .hardware
            .as_deref()
            .unwrap_or("Detecting GPU / CPU hardware…");
        rows = rows.push(Space::new().height(4));
        rows = rows.push(
            column![
                row![
                    text("Compute device").size(12.5).width(Length::Fill),
                    device_row,
                ]
                .align_y(Alignment::Center),
                text(format!(
                    "Detected: {hw_line}. Compute precision is always FP32."
                ))
                .size(11)
                .style(muted_text),
            ]
            .spacing(4),
        );

        // Low-memory checkpointing toggle
        rows = rows.push(accessible_checkbox(
            "settings-mlip-low-memory",
            "Always use low-memory gradient checkpointing (otherwise auto above 6,000 edges)",
            prefs.low_memory,
            Some(send(Action::LowMemory(!prefs.low_memory))),
        ));

        // Hybrid xTB electronic properties fallback
        let ep_check = accessible_checkbox(
            "settings-mlip-electronic-props",
            "Compute orbitals, ESP & bond orders with xTB (keep MLIP energy)",
            prefs.electronic_properties,
            Some(send(Action::ElectronicProperties(
                !prefs.electronic_properties,
            ))),
        );
        let ep_methods = row(MlipElectronicMethod::ALL.map(|m| {
            let active = prefs.electronic_method == m;
            reshiki::accessibility::button(
                format!("settings-mlip-ep-method-{m:?}").to_lowercase(),
                format!("Electronic properties via {}", m.label()),
                text(m.label()).size(12),
            )
            .padding([4, 10])
            .checked(active)
            .style(control(active))
            .on_press_maybe(
                prefs
                    .electronic_properties
                    .then(|| send(Action::ElectronicMethod(m))),
            )
            .into()
        }))
        .spacing(4);

        rows = rows.push(
            column![
                ep_check,
                row![Space::new().width(22), ep_methods].align_y(Alignment::Center),
                text(
                    "Runs one single-point xTB pass at the final MLIP geometry. Energies, forces, frequencies and barriers remain strictly from the MLIP."
                )
                .size(11)
                .style(muted_text),
            ]
            .spacing(5),
        );

        rows.into()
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
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Local MLIP")
        .to_owned();
    let id = format!(
        "local-{}",
        sha256
            .as_deref()
            .and_then(|s| s.get(..12))
            .unwrap_or("custom")
    );
    Ok(MlipLocalModel {
        id,
        name: stem,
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
    mut on_progress: impl FnMut(u64, u64),
) -> Result<MlipLocalModel, String> {
    use sha2::{Digest, Sha256};
    use std::io::Write as _;

    let dest = entry.installed_path().ok_or_else(|| {
        "Could not determine application data directory for MLIP models.".to_owned()
    })?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create model directory: {e}"))?;
    }
    static PART_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = PART_SEQ.fetch_add(1, Ordering::Relaxed);
    let part = dest.with_extension(format!("safetensors.part.{}.{seq}", std::process::id()));
    let url = entry.download_url();
    let parsed_url =
        reqwest::Url::parse(&url).map_err(|e| format!("Invalid MLIP catalog URL `{url}`: {e}"))?;
    let is_loopback = matches!(
        parsed_url.host_str(),
        Some("localhost" | "127.0.0.1" | "::1")
    );

    let _ = rustls::crypto::ring::default_provider().install_default();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Failed to start download runtime: {e}"))?;

    let sha256_hex = match rt.block_on(async {
        let client = reqwest::Client::builder()
            .https_only(!is_loopback)
            .connect_timeout(std::time::Duration::from_secs(20))
            .read_timeout(std::time::Duration::from_secs(60))
            .user_agent(concat!("ReShiki/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|e| format!("Could not initialize HTTPS client: {e}"))?;

        let mut resp = client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("Download failed for {url}: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "Download failed ({}): {} — you can also add a local .safetensors file.",
                resp.status(),
                url
            ));
        }

        let total = resp.content_length().unwrap_or(entry.size_bytes);
        let mut file = std::fs::File::create(&part)
            .map_err(|e| format!("Could not create temporary download file: {e}"))?;
        let mut hasher = Sha256::new();
        let mut received = 0u64;
        let mut last_reported = 0u64;

        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("Network error during download: {e}"))?
        {
            if cancel.load(Ordering::Relaxed) {
                return Err("canceled".to_owned());
            }
            file.write_all(&chunk)
                .map_err(|e| format!("Disk write error: {e}"))?;
            hasher.update(&chunk);
            received = received.saturating_add(chunk.len() as u64);
            if received.saturating_sub(last_reported) >= 256 * 1024 || received >= total {
                last_reported = received;
                on_progress(received, total);
            }
        }
        file.sync_all()
            .map_err(|e| format!("Disk flush error: {e}"))?;
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(64);
        for byte in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{byte:02x}");
        }
        Ok::<String, String>(hex)
    }) {
        Ok(hex) => hex,
        Err(err) => {
            let _ = std::fs::remove_file(&part);
            return Err(err);
        }
    };

    if let Some(expected) = entry.sha256
        && !sha256_hex.eq_ignore_ascii_case(expected)
    {
        let _ = std::fs::remove_file(&part);
        return Err(format!(
            "SHA-256 verification failed for {} (expected {expected}, got {sha256_hex}).",
            entry.filename
        ));
    }

    let summary = reshiki_mlip::inspect_safetensors(&part).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        format!("Downloaded checkpoint is invalid: {e}")
    })?;
    if !summary.config.conservative {
        let _ = std::fs::remove_file(&part);
        return Err("Downloaded checkpoint is not a conservative potential.".into());
    }

    if cancel.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&part);
        return Err("canceled".to_owned());
    }

    // Atomic rename into final path so readers never observe partial writes.
    #[cfg(target_os = "windows")]
    if dest.exists()
        && let Err(e) = std::fs::remove_file(&dest)
    {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Could not replace existing model file: {e}"));
    }
    if let Err(e) = std::fs::rename(&part, &dest) {
        let _ = std::fs::remove_file(&part);
        return Err(format!("Could not finalize downloaded model file: {e}"));
    }

    Ok(MlipLocalModel {
        id: entry.id.to_owned(),
        name: entry.short_label.to_owned(),
        path: dest.to_string_lossy().into_owned(),
        from_catalog: true,
        sha256: Some(sha256_hex),
        charge_spin_aware: summary.config.has_charge_spin_cond,
        compact_fp16: summary.compact_fp16,
        file_bytes: summary.file_bytes,
    })
}
