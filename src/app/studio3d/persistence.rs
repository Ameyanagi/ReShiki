//! Studio document ownership, recovery, coordinate imports and input file exports.
use super::{
    Action, ComputeConfig, InputConfig,
    input::{GeneratedFile, safe_stem},
};
use super::{
    App, ComputeResult, ComputeTask, InspectorPage, Message, Structure, Studio, StudioDocument,
    TabId,
    compute::{SavedComputeMethod, TrajectoryFrame},
    is_studio3d_path, plural,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::app::files::watch;
use iced::Task;
use std::path::{Path, PathBuf};

#[cfg(all(test, not(target_arch = "wasm32")))]
mod bundle_tests;

#[derive(Clone, Copy)]
pub(super) enum ImportTarget {
    Document,
    Reference,
    NebProduct,
}

#[derive(Debug, Clone)]
pub(crate) enum StudioImport {
    Native {
        path: PathBuf,
        text: String,
        #[cfg(target_arch = "wasm32")]
        browser: Option<crate::app::files::BrowserFile>,
    },
    Phase(std::sync::Arc<super::Diagram>),
    Cif(super::cif::File),
    Coordinates(Box<ImportedCoordinates>),
}

#[derive(Debug, Clone)]
pub(crate) struct ImportedCoordinates {
    structure: Structure,
    frames: Option<Vec<TrajectoryFrame>>,
}

// The picker also treats unrecognized coordinate file names as XYZ.
fn import_limit(path: &Path) -> u64 {
    if !is_studio3d_path(path)
        && matches!(
            reshiki::crystal::format_of(&crate::app::import::name(path)),
            Some("xyz") | None
        )
    {
        reshiki::qcread::MAX_FILE_BYTES as u64
    } else {
        u64::MAX
    }
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(in crate::app) fn prepare_import(
    path: PathBuf,
    contents: impl Into<Vec<u8>>,
) -> Result<StudioImport, String> {
    let name = crate::app::import::name(&path);
    let bytes = contents.into();
    let limit = import_limit(&path);
    if bytes.len() as u64 > limit {
        return Err(format!(
            "{name} exceeds the {} MiB Studio file limit",
            limit / (1024 * 1024)
        ));
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8 text: {e}"))?;
    if is_studio3d_path(&path) {
        return Ok(StudioImport::Native {
            path,
            text,
            #[cfg(target_arch = "wasm32")]
            browser: None,
        });
    }
    if name.to_ascii_lowercase().ends_with(".json") && text.trim_start().starts_with('{') {
        return super::Diagram::parse(&text).map(|diagram| StudioImport::Phase(diagram.into()));
    }
    let format = reshiki::crystal::format_of(&name).unwrap_or("xyz");
    if format == "cif" {
        return super::cif::File::parse(path, &text).map(StudioImport::Cif);
    }
    if format == "xyz"
        && let Some((structure, frames)) = Structure::parse_multiframe_xyz(&name, &text)
            .map_err(|err| format!("Could not parse {name}: {err}"))?
    {
        return Ok(StudioImport::Coordinates(Box::new(ImportedCoordinates {
            structure,
            frames: (frames.len() > 1).then_some(frames),
        })));
    }
    let (doc, _) = reshiki::crystal::read(format, &text)
        .map_err(|err| format!("Could not parse {name}: {err}"))?;
    let mut structure = Structure::from_document_model(&doc, 0)
        .ok_or_else(|| format!("Could not read 3D atoms from {name}"))?;
    structure.restore_imported_metal_contacts();
    structure.name = name;
    Ok(StudioImport::Coordinates(Box::new(ImportedCoordinates {
        structure,
        frames: None,
    })))
}

/// Calculation and input-generation settings that travel with a `.rsk3d` file.
/// Worker commands, device choices and local paths belong to this machine.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct InputSetup {
    input: InputConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    compute_method: Option<SavedComputeMethod>,
    task: ComputeTask,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    native_tight: bool,
    fmax: String,
    steps: String,
    temperature: String,
    #[serde(default)]
    md_schedule: String,
    #[serde(default = "default_md_timestep")]
    md_timestep: String,
}

fn default_md_timestep() -> String {
    "1".into()
}

impl InputSetup {
    pub(super) fn capture(input: &InputConfig, compute: &ComputeConfig) -> Self {
        Self {
            input: input.clone(),
            compute_method: (!compute.legacy_method_unset).then(|| compute.saved_method()),
            task: compute.task,
            native_tight: compute.native_tight,
            fmax: compute.fmax_input.clone(),
            steps: compute.step_count_input().into(),
            temperature: compute.temp_k_input.clone(),
            md_schedule: compute.md_schedule_input.clone(),
            md_timestep: compute.md_timestep_input.clone(),
        }
    }

    pub(super) fn matches(&self, input: &InputConfig, compute: &ComputeConfig) -> bool {
        let method = (!compute.legacy_method_unset).then(|| compute.saved_method());
        &self.input == input
            && self.compute_method == method
            && self.task == compute.task
            && self.native_tight == compute.native_tight
            && self.fmax == compute.fmax_input
            && self.steps == compute.step_count_input()
            && self.temperature == compute.temp_k_input
            && self.md_schedule == compute.md_schedule_input
            && self.md_timestep == compute.md_timestep_input
    }
}

impl Studio {
    pub(super) fn load_reference_overlay(
        &mut self,
        label: String,
        structure: Structure,
    ) -> Result<(), String> {
        if structure.atoms.is_empty() {
            return Err("Choose a reference with at least one atom.".into());
        }
        // Use the same alignment as the ghost and the RMSD card. Keep the
        // previous comparison if the chosen file has different sites.
        let previous = self.reference_overlay.take();
        self.set_reference_overlay(Some(super::analyze::ReferenceOverlay {
            label: label.clone(),
            structure,
        }));
        if !self.structure.atoms.is_empty()
            && let Some(Err(error)) = self.overlay_alignment_result()
        {
            self.set_reference_overlay(previous);
            return Err(error);
        }
        self.show_reference_overlay = true;
        self.status = format!("Loaded reference overlay: {label}");
        Ok(())
    }
}

impl StudioDocument {
    fn into_studio(self) -> Studio {
        let mut studio = Studio::new(None, self.structure, None, None, self.repeat);
        studio.copy_opacity = self.copy_opacity;
        studio.render_style = self.render_style;
        studio.look = self.look;
        studio.show_cell = self.show_cell;
        studio.show_polyhedra = self.show_polyhedra;
        let periodic = studio.structure.cell.is_some();
        let mut has_saved_method = false;
        if let Some(setup) = self.setup {
            studio.input = setup.input;
            if let Some(method) = setup.compute_method {
                studio.compute.apply_saved_method(method, periodic);
                has_saved_method = true;
            }
            studio.compute.task = setup.task;
            studio.compute.native_tight = setup.native_tight;
            studio.compute.fmax_input = setup.fmax;
            studio.compute.set_step_count(setup.steps);
            studio.compute.temp_k_input = setup.temperature;
            studio.compute.md_schedule_input = setup.md_schedule;
            studio.compute.md_timestep_input = setup.md_timestep;
        }
        studio.compute.legacy_method_unset = !has_saved_method;
        studio.mark_saved();
        studio
    }
}

impl Studio {
    pub(super) fn suggested_filename(&self) -> String {
        self.saved_path
            .as_deref()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .or(self.recovered_name.as_deref())
            .filter(|name| is_studio3d_path(Path::new(name)))
            .map_or_else(
                || App::studio3d_default_filename(&self.structure.name),
                str::to_owned,
            )
    }
}

impl App {
    /// Restore a 3D Studio tab from an autosaved recovery snapshot.
    pub(in crate::app) fn restore_studio3d_candidate(
        &mut self,
        doc: StudioDocument,
        source: Option<&std::path::Path>,
        original: reshiki::recovery::Source,
    ) {
        let stripped_blank_recovery = source.is_none()
            && doc.setup.is_none()
            && doc.structure.atoms.is_empty()
            && doc.structure.cell.is_none();
        let mut studio = doc.into_studio();
        if stripped_blank_recovery {
            studio.compute.legacy_method_unset = false;
            studio.mark_saved();
        }
        // Recovered unsaved work must remain dirty until explicitly saved.
        studio.saved_state_id = 0;
        studio.recovered_name = source
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned());
        let base_name = studio
            .recovered_name
            .as_deref()
            .unwrap_or_else(|| studio.title_name())
            .to_owned();
        studio.status = format!("Recovered {base_name}");
        self.target_tab();
        self.tab.path = None;
        self.tab.untitled_name = Some(format!("{base_name} (recovered)"));
        self.tab.studio3d = Some(Box::new(studio));
        self.begin_file_epoch();
        self.tab.revision = self.tab.revision.wrapping_add(1);
        self.recover_candidate(original);
        self.tab.forget_unsaved();
    }

    pub(in crate::app) fn finish_studio3d_save(
        &mut self,
        tab_id: TabId,
        saved_state_id: u64,
        result: Result<Option<super::StudioSave>, String>,
    ) -> Task<Message> {
        self.file_io.saving = false;
        self.file_io.saving_tab = None;
        let matches_pending_tab = matches!(
            self.pending,
            Some(crate::app::Pending::CloseTab(asked) | crate::app::Pending::CloseWindow(_, asked, _))
                if asked == tab_id
        );
        let tab_is_front = self.tab.id == tab_id;
        let setup = self
            .studio3d_for_tab_mut(tab_id)
            .and_then(|s| s.saving_setup.take());
        match result {
            Ok(Some(path)) => {
                #[cfg(target_arch = "wasm32")]
                let (path, handle) = path;
                #[cfg(not(target_arch = "wasm32"))]
                let (path, fingerprint) = path;
                let mut tab_clean = false;
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    studio.saved_path = Some(path.clone());
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        studio.saved_fingerprint = Some(fingerprint);
                    }
                    studio.saved_state_id = saved_state_id;
                    if let Some(setup) = setup {
                        studio.saved_setup = setup;
                    }
                    studio.status = format!("Saved {}", path.display());
                    tab_clean = !studio.is_dirty();
                }
                self.in_tab(tab_id, |app| {
                    #[cfg(target_arch = "wasm32")]
                    {
                        app.tab.file_handle = Some(handle);
                    }
                    app.tab.forget_unsaved();
                    if tab_clean {
                        app.clear_recovery();
                    }
                });
                if !self.exit.frozen()
                    && (matches_pending_tab || (tab_is_front && self.pending.is_some()))
                {
                    if matches_pending_tab {
                        self.front_pending();
                    }
                    if !self.dirty() {
                        if let Some(action) = self.pending.take() {
                            return self.perform(action);
                        }
                    } else if self.pending.is_some() {
                        #[cfg(target_arch = "wasm32")]
                        {
                            self.prompt =
                                Some(crate::app::prompt::Prompt::Save(self.document_name()));
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        return crate::app::files::ask_to_save(self.document_name());
                    }
                }
            }
            Ok(None) => {
                if matches_pending_tab || tab_is_front {
                    self.pending = None;
                }
            }
            Err(err) => {
                if matches_pending_tab || tab_is_front {
                    self.pending = None;
                }
                self.cancel_close();
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    studio.status = format!("Save failed: {err}");
                }
                self.status = format!("Save failed: {err}");
                self.error = true;
            }
        }
        Task::none()
    }

    /// A native document owns its save path, draft and history, including
    /// when opened through the Studio import picker.
    pub(in crate::app) fn open_studio3d_from_file(
        &mut self,
        path: PathBuf,
        text: String,
    ) -> Option<&mut super::DocumentTab> {
        if crate::branding::LITE {
            return None;
        }
        // Browser filenames alone cannot establish file identity.
        #[cfg(not(target_arch = "wasm32"))]
        let open = self.strip().position(|tab| {
            tab.studio3d
                .as_ref()
                .and_then(|s| s.saved_path())
                .is_some_and(|p| crate::session::same_file(p, &path))
        });
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(index) = open {
            if self.tabs.temporary_depth == 0 {
                self.select_tab(index);
                self.clear_file_open_error();
            }
            self.error = false;
            self.status = format!("{} is already open", path.display());
            if let Some(studio) = &mut self.tab.studio3d {
                studio.status.clone_from(&self.status);
            }
            return None;
        }
        let doc = match StudioDocument::from_json(&text) {
            Ok(doc) => doc,
            Err(err) => {
                self.status = format!(
                    "Could not read 3D Studio document {}: {err}",
                    path.display()
                );
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.status.clone_from(&self.status);
                }
                self.error = true;
                return None;
            }
        };
        let mut studio = doc.into_studio();
        studio.saved_path = Some(path.clone());
        #[cfg(not(target_arch = "wasm32"))]
        {
            studio.saved_fingerprint = Some(watch::Fingerprint::exact(text.as_bytes()));
        }
        studio.mark_saved();
        studio.status = format!("Opened {}", path.display());
        self.add_imported_studio(studio)
    }

    pub(super) fn add_imported_studio(
        &mut self,
        studio: Studio,
    ) -> Option<&mut super::DocumentTab> {
        if crate::branding::LITE {
            return None;
        }
        let mut tab = self.fresh_tab();
        tab.studio3d = Some(Box::new(studio));
        tab.edited = tab.dirty();
        tab.forget_unsaved();
        self.tabs.background.push(tab);
        // A picker completion routed through in_tab must not switch the
        // foreground tab while the originating tab is temporarily active.
        if self.tabs.temporary_depth == 0 {
            self.select_tab(self.tabs.background.len());
            self.clear_file_open_error();
            self.error = false;
            Some(&mut self.tab)
        } else {
            self.tabs.background.last_mut()
        }
    }

    pub(super) fn pick_studio3d_import(&mut self, target: ImportTarget) -> Task<Message> {
        let title = match target {
            ImportTarget::Document => "Open Structure or Ternary Search JSON",
            ImportTarget::Reference => "Open Reference Structure for Overlay",
            ImportTarget::NebProduct => "Open Product Structure for NEB / TS Path",
        };
        let mut extensions = vec![
            "rsk3d", "json", "xyz", "extxyz", "vasp", "poscar", "contcar", "pdb", "ent",
        ];
        if !matches!(target, ImportTarget::NebProduct) {
            extensions.push("cif");
        }
        let tab_id = self.tab.id;
        #[cfg(target_arch = "wasm32")]
        // Only opening a document can make the chosen file a save destination.
        let handles = matches!(target, ImportTarget::Document).then(|| self.browser_file_handles());
        if let Some(studio) = &mut self.tab.studio3d {
            studio.begin_import();
        }
        Task::perform(
            async move {
                let mut files = crate::app::files::pick(
                    title,
                    Some(("3D Structures", &extensions)),
                    false,
                    import_limit,
                )
                .await?;
                let Some(file) = files.pop() else {
                    return Ok(None);
                };
                let imported =
                    reshiki::task::spawn_blocking(move || prepare_import(file.path, file.contents))
                        .await
                        .map_err(|e| e.to_string())??;
                #[cfg(target_arch = "wasm32")]
                if let (Some(handle), Some(handles)) = (file.handle, handles)
                    && let StudioImport::Native { path, text, .. } = imported
                {
                    let file = crate::app::files::BrowserFile::check(handle, handles).await?;
                    return Ok(Some(StudioImport::Native {
                        path,
                        text,
                        browser: Some(file),
                    }));
                }
                Ok(Some(imported))
            },
            move |res| {
                let action = match target {
                    ImportTarget::Document => Action::ImportedFile(tab_id, res),
                    ImportTarget::Reference => Action::ImportedReferenceOverlay(tab_id, res),
                    ImportTarget::NebProduct => Action::ImportedNebProduct(tab_id, res),
                };
                Message::Tab(tab_id, Box::new(Message::Studio3d(action)))
            },
        )
    }

    pub(super) fn handle_studio3d_import(
        &mut self,
        tab_id: TabId,
        result: Result<Option<StudioImport>, String>,
    ) -> Task<Message> {
        // Keep the import pending and routed to its original tab during a retry.
        #[cfg(target_arch = "wasm32")]
        if let Ok(Some(StudioImport::Native {
            browser: Some(file),
            ..
        })) = &result
            && let Some(check) = file.recheck(self.browser_file_handles())
        {
            return Task::perform(
                async move {
                    let mut imported = result?;
                    if let Some(StudioImport::Native { browser, .. }) = &mut imported {
                        *browser = Some(check.await?);
                    }
                    Ok(imported)
                },
                move |res| {
                    Message::Tab(
                        tab_id,
                        Box::new(Message::Studio3d(Action::ImportedFile(tab_id, res))),
                    )
                },
            );
        }
        self.in_tab(tab_id, |app| {
            let Some(studio) = &mut app.tab.studio3d else {
                return;
            };
            studio.pending_imports = studio.pending_imports.saturating_sub(1);
            let ImportedCoordinates { structure, frames } = match result {
                Ok(Some(StudioImport::Phase(diagram))) => {
                    app.open_phase_diagram(diagram);
                    return;
                }
                Ok(Some(StudioImport::Cif(file))) => {
                    let _ = app.choose_cif(file, None);
                    return;
                }
                Ok(Some(StudioImport::Native {
                    path,
                    text,
                    #[cfg(target_arch = "wasm32")]
                    browser,
                })) => {
                    #[cfg(target_arch = "wasm32")]
                    if let Some(file) = browser {
                        use crate::app::files::Prepared;
                        let _ = app.file_prepared(Some((
                            path,
                            Ok(Prepared::Browser {
                                file,
                                prepared: Box::new(Prepared::Studio3d(text)),
                            }),
                        )));
                        return;
                    }
                    app.open_studio3d_from_file(path, text);
                    return;
                }
                Ok(Some(StudioImport::Coordinates(coordinates))) => *coordinates,
                Ok(None) => return,
                Err(err) => {
                    studio.import_failed(&err);
                    return;
                }
            };
            let name = structure.name.clone();

            let mut fresh = None;
            let studio = if studio.has_destination() {
                let imported = fresh.insert(Studio::new(None, structure, None, None, [1; 3]));
                imported.saved_state_id = 0;
                imported
            } else {
                // An asynchronous import can finish while the pointer is down.
                // Commit that move as its own edit before replacing the atoms.
                app.end_studio_gesture();
                let Some(studio) = &mut app.tab.studio3d else {
                    return;
                };
                studio.replace_structure(structure);
                studio
            };
            if let Some(frames) = frames {
                let frame_count = frames.len();
                studio.compute_result = Some(ComputeResult {
                    executed_backend: format!("Imported trajectory ({name})"),
                    target_engine: name.clone(),
                    task: ComputeTask::MolecularDynamics,
                    fmax_target: 0.05,
                    smax_target_gpa: None,
                    fmax_is_component: false,
                    converged: true,
                    frames,
                    active_frame: 0,
                    applied_frame: None,
                    modes: Vec::new(),
                    zpe_ev: None,
                    enthalpy_correction_ev: None,
                    gibbs_correction_ev: None,
                });
                studio.compute_source_state_id = Some(studio.geometry_state_id);
                studio.bump_compute_rev();
                studio.page = InspectorPage::Compute;
                studio.status = format!("Imported {frame_count} trajectory frames");
            } else {
                studio.status = format!(
                    "Imported {name} ({})",
                    plural(studio.structure.atoms.len(), "atom", "atoms")
                );
            }
            if let Some(imported) = fresh {
                app.add_imported_studio(imported);
                return;
            }
            if app.tabs.temporary_depth == 0 {
                app.clear_file_open_error();
                app.error = false;
            }
            app.tab.untitled_name = None;
            app.tab.revision = app.tab.revision.wrapping_add(1);
            app.tab.forget_unsaved();
        });
        Task::none()
    }

    pub(super) fn copy_studio3d_input(&mut self) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        match studio.generated_input_files() {
            Ok(files) => {
                let idx = studio.active_input_file.min(files.len().saturating_sub(1));
                if let Some(file) = files.get(idx) {
                    studio.status = format!("Copied {} to clipboard", file.name);
                    return iced::clipboard::write(file.text.clone());
                }
            }
            Err(err) => {
                studio.status = err;
            }
        }
        Task::none()
    }

    pub(super) fn save_studio3d_input(&mut self, trajectory: bool) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        let file = if trajectory {
            let Some(result) = &studio.compute_result else {
                return Task::none();
            };
            GeneratedFile {
                name: format!("{}-trajectory.xyz", safe_stem(&studio.structure.name)),
                text: super::input::trajectory_xyz(&studio.structure, &result.frames),
                warnings: vec![],
            }
        } else {
            let mut files = match studio.generated_input_files() {
                Ok(files) => files,
                Err(error) => {
                    studio.status = error;
                    return Task::none();
                }
            };
            files.remove(studio.active_input_file.min(files.len() - 1))
        };
        let tab = self.tab.id;
        Task::perform(
            async move {
                #[cfg(not(target_arch = "wasm32"))]
                let path = {
                    let Some(handle) = rfd::AsyncFileDialog::new()
                        .set_title(if trajectory {
                            "Export trajectory"
                        } else {
                            "Save Calculation Input"
                        })
                        .set_file_name(&file.name)
                        .save_file()
                        .await
                    else {
                        return Ok(None);
                    };
                    handle.path().to_path_buf()
                };
                #[cfg(target_arch = "wasm32")]
                let path = PathBuf::from(file.name);
                crate::app::files::write(&path, file.text.as_bytes())?;
                Ok(Some(path))
            },
            move |res| {
                Message::Tab(
                    tab,
                    Box::new(Message::Studio3d(Action::SavedInput(tab, res))),
                )
            },
        )
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn save_studio3d_bundle(&mut self) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let Ok(files) = studio.generated_input_files() else {
            return Task::none();
        };
        Task::perform(
            async move {
                let handle = rfd::AsyncFileDialog::new()
                    .set_title("Choose Folder for Calculation Bundle")
                    .pick_folder()
                    .await;
                let Some(dir) = handle else {
                    return Ok(None);
                };
                let folder = dir.path().to_path_buf();
                write_input_bundle(&folder, &files)?;
                Ok(Some(folder))
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::SavedInput(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn save_studio3d_bundle(&mut self) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        let path = PathBuf::from(format!("{}-inputs.zip", safe_stem(&studio.structure.name)));
        let result = studio
            .generated_input_files()
            .and_then(|files| bundle_zip(&files).map_err(|e| e.to_string()))
            .and_then(|bytes| crate::app::files::write(&path, &bytes));
        studio.status = match result {
            Ok(()) => format!("Downloaded {}", path.display()),
            Err(err) => format!("Export failed: {err}"),
        };
        Task::none()
    }

    pub(super) fn studio3d_default_filename(name: &str) -> String {
        let stem: String = name
            .chars()
            .map(|c| match c {
                '₀'..='₉' => char::from(b'0' + (c as u32 - '₀' as u32) as u8),
                _ if c.is_ascii_alphanumeric() => c,
                _ => '_',
            })
            .collect();
        let stem = stem.trim_matches('_');
        let stem = if stem.is_empty() { "structure" } else { stem };
        if cfg!(target_arch = "wasm32") {
            format!("{stem}.rsk3d.json")
        } else {
            format!("{stem}.rsk3d")
        }
    }

    fn prepare_studio3d_save(
        &mut self,
    ) -> Option<(
        super::super::document_tab::TabId,
        u64,
        Result<String, String>,
    )> {
        // Save the same revision that a later Undo or Redo will restore.
        self.finish_studio_drag();
        let studio = self.tab.studio3d.as_mut()?;
        let doc = StudioDocument::from_studio(studio);
        let json = doc.to_json_pretty();
        studio.saving_setup = doc.setup;
        Some((self.tab.id, studio.state_id, json))
    }

    pub(in crate::app) fn save_studio3d_document(
        &mut self,
        force_save_as: bool,
        suggested_name: Option<String>,
    ) -> Task<Message> {
        if self.file_io.saving {
            // Only this tab's own save can go on with the dialog's action.
            if self.file_io.saving_tab != Some(self.tab.id) {
                self.pending = None;
            }
            let msg = "A document save is already in progress";
            if let Some(studio) = &mut self.tab.studio3d {
                studio.status = msg.into();
            }
            self.status = msg.into();
            return Task::none();
        }
        #[cfg(target_arch = "wasm32")]
        if suggested_name.is_none()
            && (force_save_as || crate::web::save_hook().is_none())
            && (force_save_as || self.tab.file_handle.is_none())
            && !self.can_pick_save_target()
            && let Some(studio) = &self.tab.studio3d
        {
            use crate::app::prompt::{Download, Prompt};
            self.prompt = Some(Prompt::Download {
                name: studio.suggested_filename(),
                action: Download::Studio,
            });
            return self.focus_download_name();
        }
        let Some((tab_id, saved_state_id, json)) = self.prepare_studio3d_save() else {
            return Task::none();
        };
        let json = match json {
            Ok(json) => json,
            Err(err) => {
                return self.finish_studio3d_save(tab_id, saved_state_id, Err(err));
            }
        };
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let existing_path = (!force_save_as)
            .then(|| studio.saved_path.clone())
            .flatten();
        #[cfg(not(target_arch = "wasm32"))]
        let baseline = existing_path.clone().zip(studio.saved_fingerprint);
        #[cfg(not(target_arch = "wasm32"))]
        let other_paths: Vec<_> = self
            .tabs
            .background
            .iter()
            .filter_map(|tab| tab.studio3d.as_ref()?.saved_path().cloned())
            .collect();
        let default_name = suggested_name.unwrap_or_else(|| studio.suggested_filename());
        #[cfg(target_arch = "wasm32")]
        let (handle, handles) = {
            if !force_save_as && crate::web::save_hook().is_some() {
                return self.finish_studio3d_save(
                    tab_id,
                    saved_state_id,
                    Err("This page saves drawings only. Use Save As for a Studio copy.".into()),
                );
            }
            let handle = existing_path.as_ref().and(self.tab.file_handle.clone());
            if handle.is_none() && !self.can_pick_save_target() {
                // A download cannot tell us whether the user kept the file.
                // Keep the original binding, dirty state and recovery copy.
                let path = existing_path.unwrap_or_else(|| PathBuf::from(default_name));
                let result = crate::app::files::write(&path, json.as_bytes());
                if result.is_ok() {
                    self.status = format!(
                        "Downloaded a copy of {}. The tab stays open.",
                        path.display()
                    );
                    if let Some(studio) = &mut self.tab.studio3d {
                        studio.status.clone_from(&self.status);
                    }
                }
                return self.finish_studio3d_save(tab_id, saved_state_id, result.map(|()| None));
            }
            let mut handles = self.browser_file_handles();
            handles.retain(|(id, _)| *id != tab_id);
            (handle, handles)
        };
        self.file_io.saving = true;
        self.file_io.saving_tab = Some(tab_id);
        Task::perform(
            async move {
                #[cfg(target_arch = "wasm32")]
                {
                    let handle = if let Some(handle) = handle {
                        handle
                    } else {
                        let Some(handle) = crate::web::save_file_picker(
                            &default_name,
                            "ReShiki 3D Studio document",
                            &["rsk3d", "rsk3d.json"],
                        )
                        .await?
                        else {
                            return Ok(None);
                        };
                        handle
                    };
                    let name = js_sys::Reflect::get(&handle, &"name".into())
                        .ok()
                        .and_then(|value| value.as_string())
                        .ok_or("The save file has no name")?;
                    let path = PathBuf::from(name);
                    if !is_studio3d_path(&path) {
                        return Err("Use .rsk3d or .rsk3d.json for a 3D Studio document.".into());
                    }
                    crate::web::request_write_permission(&handle).await?;
                    if crate::app::files::browser_owner(&handle, handles, crate::web::same_entry)
                        .await?
                        .is_some()
                    {
                        return Err(
                            "This file is open in another tab. Choose a different name.".into()
                        );
                    }
                    crate::web::write_file(&handle, json.as_bytes()).await?;
                    Ok(Some((path, handle)))
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let path = if let Some(p) = existing_path {
                        p
                    } else {
                        let Some(path) = crate::app::files::save_path(
                            "Save 3D Studio Document",
                            &default_name,
                            "rsk3d",
                        )
                        .await
                        else {
                            return Ok(None);
                        };
                        if !is_studio3d_path(&path) {
                            return Err(
                                "Use .rsk3d or .rsk3d.json for a 3D Studio document.".into()
                            );
                        }
                        path
                    };
                    if other_paths
                        .iter()
                        .any(|p| crate::session::same_file(p, &path))
                    {
                        return Err(
                            "This file is open in another Studio tab. Choose a different name."
                                .into(),
                        );
                    }
                    watch::before_save(&path, baseline)?;
                    reshiki::storage::write_saved(&path, json.as_bytes())?;
                    Ok(Some((path, watch::Fingerprint::exact(json.as_bytes()))))
                }
            },
            move |res| Message::Studio3d(Action::SavedStudioDoc(tab_id, saved_state_id, res)),
        )
    }

    pub(super) fn handle_reference_overlay_import(
        &mut self,
        tab_id: TabId,
        result: Result<Option<StudioImport>, String>,
    ) {
        self.in_tab(tab_id, |app| {
            let Some(studio) = &mut app.tab.studio3d else {
                return;
            };
            studio.pending_imports = studio.pending_imports.saturating_sub(1);
            let imported = match result {
                Ok(Some(StudioImport::Phase(_))) => {
                    Err("Open a crystal from the ternary diagram first.".into())
                }
                Ok(Some(StudioImport::Native { path, text, .. })) => {
                    let label = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("reference.rsk3d")
                        .to_owned();
                    StudioDocument::from_json(&text)
                        .map(|doc| (label, doc.structure))
                        .map_err(|e| format!("Invalid .rsk3d document: {e}"))
                }
                Ok(Some(StudioImport::Coordinates(coords))) => {
                    Ok((coords.structure.name.clone(), coords.structure))
                }
                Ok(Some(StudioImport::Cif(file))) => {
                    let target = super::cif::Target::Reference {
                        tab: tab_id,
                        periodic: studio.structure.cell.is_some(),
                    };
                    app.cif_imports
                        .push_back(super::cif::Dialog::new(file, target));
                    return;
                }
                Ok(None) => return,
                Err(err) => Err(err),
            };
            if let Err(err) = imported
                .and_then(|(label, structure)| studio.load_reference_overlay(label, structure))
            {
                studio.status = format!("Reference overlay load failed: {err}");
            }
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn export_studio3d_animation_gif(&mut self) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let stem = sanitize_stem(&studio.structure.name);
        let spec = match super::analyze::AnimationExportSpec::from_studio(
            studio,
            self.tab.doc.canvas_theme,
            self.tab.doc.color_theme,
        ) {
            Ok(spec) => spec,
            Err(err) => {
                if let Some(st) = &mut self.tab.studio3d {
                    st.status = err;
                }
                return Task::none();
            }
        };
        Task::perform(
            async move {
                let handle = rfd::AsyncFileDialog::new()
                    .set_title("Export Studio Animation (GIF)")
                    .set_file_name(format!("{stem}.gif"))
                    .add_filter("Animated GIF", &["gif"])
                    .save_file()
                    .await;
                let Some(file) = handle else {
                    return Ok(None);
                };
                let path = file.path().to_path_buf();
                let frames = spec.frame_count();
                let bytes = reshiki::task::spawn_blocking(move || {
                    super::analyze::encode_animation_gif(&spec)
                })
                .await
                .map_err(|e| e.to_string())??;
                reshiki::storage::write_saved(&path, &bytes)?;
                Ok(Some(format!(
                    "Exported {frames}-frame GIF to {}",
                    path.display()
                )))
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::ExportFinished(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn export_studio3d_animation_gif(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "GIF export is desktop-only".into();
        }
        Task::none()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn export_studio3d_animation_pngs(&mut self) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let stem = sanitize_stem(&studio.structure.name);
        let spec = match super::analyze::AnimationExportSpec::from_studio(
            studio,
            self.tab.doc.canvas_theme,
            self.tab.doc.color_theme,
        ) {
            Ok(spec) => spec,
            Err(err) => {
                if let Some(st) = &mut self.tab.studio3d {
                    st.status = err;
                }
                return Task::none();
            }
        };
        Task::perform(
            async move {
                let handle = rfd::AsyncFileDialog::new()
                    .set_title("Choose Folder for PNG Frame Sequence")
                    .pick_folder()
                    .await;
                let Some(dir) = handle else {
                    return Ok(None);
                };
                let folder = dir.path().to_path_buf();
                let folder_clone = folder.clone();
                let (count, out_dir) = reshiki::task::spawn_blocking(move || {
                    super::analyze::write_animation_png_sequence(&spec, &folder_clone, &stem)
                })
                .await
                .map_err(|e| e.to_string())??;
                Ok(Some(format!(
                    "Exported {count} PNG frames to {}",
                    out_dir.display()
                )))
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::ExportFinished(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn export_studio3d_animation_pngs(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "PNG sequence export is desktop-only".into();
        }
        Task::none()
    }

    pub(super) fn handle_neb_product_import(
        &mut self,
        tab_id: TabId,
        result: Result<Option<StudioImport>, String>,
    ) {
        self.in_tab(tab_id, |app| {
            let Some(studio) = &mut app.tab.studio3d else {
                return;
            };
            studio.pending_imports = studio.pending_imports.saturating_sub(1);
            let imported = match result {
                Ok(Some(StudioImport::Phase(_))) => {
                    Err("Open a crystal from the ternary diagram first.".into())
                }
                Ok(Some(StudioImport::Native { text, .. })) => StudioDocument::from_json(&text)
                    .map(|doc| doc.structure)
                    .map_err(|e| format!("Invalid .rsk3d document: {e}")),
                Ok(Some(StudioImport::Coordinates(coords))) => Ok(coords.structure),
                Ok(Some(StudioImport::Cif(_))) => Err(
                    "Load a Cartesian structure (.xyz, .pdb, .vasp, .rsk3d) as NEB product.".into(),
                ),
                Ok(None) => return,
                Err(err) => Err(err),
            };
            match imported {
                Ok(structure) => {
                    studio.capture_neb_endpoint(super::NebEndpoint::Product, structure)
                }
                Err(err) => {
                    studio.status = format!("NEB product load failed: {err}");
                }
            }
        });
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn export_conformers_multixyz(&mut self) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let (Some(res), Some(ens)) = (
            studio.compute_result.as_ref(),
            studio.conformer_ensemble.as_ref(),
        ) else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let stem = sanitize_stem(&studio.structure.name);
        let text = super::ensemble::format_conformer_multixyz(&studio.structure, res, ens);
        let count = ens.entries.len();
        Task::perform(
            async move {
                let handle = rfd::AsyncFileDialog::new()
                    .set_title("Export Conformer Ensemble (Multi-XYZ)")
                    .set_file_name(format!("{stem}_conformers.xyz"))
                    .add_filter("XYZ Trajectory", &["xyz"])
                    .save_file()
                    .await;
                let Some(file) = handle else {
                    return Ok(None);
                };
                let path = file.path().to_path_buf();
                reshiki::storage::write_saved(&path, text.as_bytes())?;
                Ok(Some(format!(
                    "Exported {count} conformers to {}",
                    path.display()
                )))
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::ExportFinished(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn export_conformers_multixyz(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "Multi-XYZ export is desktop-only".into();
        }
        Task::none()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn export_studio3d_batch_project(&mut self) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let entries = studio.batch_queue.clone();
        let input = studio.input.clone();
        let compute = studio.compute.clone();
        let hpc = studio.hpc.clone();
        if entries.is_empty() {
            if let Some(st) = &mut self.tab.studio3d {
                st.status = "Add at least one structure to the batch queue first.".into();
            }
            return Task::none();
        }
        Task::perform(
            async move {
                let handle = rfd::AsyncFileDialog::new()
                    .set_title("Choose Folder for Batch Project")
                    .pick_folder()
                    .await;
                let Some(dir) = handle else {
                    return Ok(None);
                };
                let folder = dir.path().to_path_buf();
                let folder_clone = folder.clone();
                let count = reshiki::task::spawn_blocking(move || {
                    super::hpc::export_batch_project(
                        &folder_clone,
                        &entries,
                        &input,
                        &compute,
                        &hpc,
                    )
                })
                .await
                .map_err(|e| e.to_string())??;
                Ok(Some(format!(
                    "Exported {count}-job project + submit_batch.sh to {}",
                    folder.display()
                )))
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::ExportFinished(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn export_studio3d_batch_project(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "Batch project export is desktop-only".into();
        }
        Task::none()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn submit_studio3d_hpc_remote(&mut self) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if studio.hpc_submitting || studio.hpc.ssh_host.trim().is_empty() {
            return Task::none();
        }
        let tab_id = self.tab.id;
        let hpc = studio.hpc.clone();
        let input = studio.input.clone();
        let compute = studio.compute.clone();
        if matches!(
            input.format,
            super::input::InputFormat::Vasp | super::input::InputFormat::QuantumEspresso
        ) {
            studio.status = "Save inputs and add POTCAR or UPF files before submitting.".into();
            return Task::none();
        }
        if studio.batch_queue.is_empty()
            && studio.neb_input_mode
            && !matches!(
                input.format,
                super::input::InputFormat::Gaussian | super::input::InputFormat::Orca
            )
        {
            studio.status = "TS / NEB SSH submit supports Gaussian or ORCA only.".into();
            return Task::none();
        }
        let single_files = if studio.batch_queue.is_empty() {
            match studio.generated_input_files() {
                Ok(files) if !files.is_empty() => Some(files),
                Ok(_) => {
                    studio.status = "No input files to submit".into();
                    return Task::none();
                }
                Err(err) => {
                    studio.status = format!("Input error: {err}");
                    return Task::none();
                }
            }
        } else {
            None
        };
        let entries = if single_files.is_some() {
            Vec::new()
        } else {
            studio.batch_queue.clone()
        };
        let job_count = if single_files.is_some() {
            1
        } else {
            entries.len()
        };
        studio.hpc_submitting = true;
        studio.status = format!(
            "Submitting {} to {}…",
            super::plural(job_count, "job", "jobs"),
            hpc.ssh_host
        );
        Task::perform(
            async move {
                reshiki::task::spawn_blocking(move || {
                    let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_millis());
                    let unique_name =
                        format!("reshiki_job_{stamp}_{:04x}", std::process::id() & 0xffff);
                    let job_dir = tmp.path().join(unique_name);
                    if let Some(files) = single_files {
                        std::fs::create_dir_all(&job_dir)
                            .map_err(|e| format!("Failed to create staging dir: {e}"))?;
                        for file in &files {
                            std::fs::write(job_dir.join(&file.name), &file.text)
                                .map_err(|e| format!("Failed to write {}: {e}", file.name))?;
                        }
                        let primary_file = files
                            .first()
                            .map(|f| f.name.clone())
                            .ok_or_else(|| "No input files to submit".to_owned())?;
                        let target = super::hpc::HpcJobTarget {
                            dir: None,
                            primary_file,
                        };
                        let script = super::hpc::generate_hpc_script(
                            &hpc,
                            &input,
                            "reshiki_job",
                            &[target],
                            false,
                        );
                        std::fs::write(job_dir.join("submit_batch.sh"), script)
                            .map_err(|e| format!("Failed to write submit script: {e}"))?;
                    } else {
                        super::hpc::export_batch_project(
                            &job_dir, &entries, &input, &compute, &hpc,
                        )?;
                    }
                    super::hpc::ssh_submit_directory(&job_dir, &hpc, "submit_batch.sh")
                })
                .await
                .map_err(|e| e.to_string())?
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::HpcSubmitted(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn submit_studio3d_hpc_remote(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "Remote SSH submission is desktop-only".into();
        }
        Task::none()
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn poll_studio3d_hpc_queue(&mut self) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let hpc = studio.hpc.clone();
        Task::perform(
            async move {
                reshiki::task::spawn_blocking(move || super::hpc::ssh_poll_queue(&hpc))
                    .await
                    .map_err(|e| e.to_string())?
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::HpcQueuePolled(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn poll_studio3d_hpc_queue(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "Remote HPC polling is desktop-only".into();
        }
        Task::none()
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn bundle_conflict(name: &str) -> String {
    format!("{name} exists. Choose another folder.")
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn check_input_destination(folder: &Path, name: &str) -> Result<(), String> {
    match folder.join(name).symlink_metadata() {
        Ok(_) => Err(bundle_conflict(name)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not check {name}. {e}")),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_input_bundle(folder: &Path, files: &[GeneratedFile]) -> Result<(), String> {
    // A folder picker never asks permission to replace individual files.
    for file in files {
        check_input_destination(folder, &file.name)?;
    }
    // A different NEB image count changes the final POSCAR's name. Don't mix
    // geometries from two runs, even if the old INCAR was already moved.
    if files.iter().any(|file| file.name == "INCAR") {
        for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
            let name = entry.map_err(|e| e.to_string())?.file_name();
            let name = name.to_string_lossy();
            if name.eq_ignore_ascii_case("POSCAR")
                || name.split_once('_').is_some_and(|(index, file)| {
                    index.len() == 2
                        && index.bytes().all(|b| b.is_ascii_digit())
                        && file.eq_ignore_ascii_case("POSCAR")
                })
            {
                return Err(bundle_conflict(&name));
            }
        }
    }
    publish_input_files(folder, files)
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn publish_input_files(folder: &Path, files: &[GeneratedFile]) -> Result<(), String> {
    use std::io::{ErrorKind, Write};

    // Single-structure and NEB previews list different files first. Claim
    // their shared INCAR first so only one VASP export can publish geometry.
    let first = files.iter().filter(|file| file.name == "INCAR");
    let rest = files.iter().filter(|file| file.name != "INCAR");
    for file in first.chain(rest) {
        let publish = || -> std::io::Result<()> {
            let mut staged = reshiki::storage::temporary_in(folder, 0o666)?;
            staged.write_all(file.text.as_bytes())?;
            staged.as_file().sync_all()?;
            // Another writer may have claimed this name since the folder check.
            staged.persist_noclobber(folder.join(&file.name))?;
            #[cfg(unix)]
            std::fs::File::open(folder)?.sync_all()?;
            Ok(())
        };
        publish().map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => bundle_conflict(&file.name),
            _ => format!("Could not save {}. {e}", file.name),
        })?;
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn sanitize_stem(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let trimmed = clean.trim_matches('_');
    if trimmed.is_empty() {
        "studio_frame".into()
    } else {
        trimmed.chars().take(48).collect()
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn loading_an_unsupported_studio_format_keeps_the_reference_and_neb_product() {
    let (mut app, _) = App::new();
    let _ = app.studio3d_action(Action::OpenNewTab);
    let studio = app.tab.studio3d.as_mut().unwrap();
    let original = Structure::preset(super::structure::Preset::Ethanol);
    studio.neb_product = Some(original.clone());
    let mut doc = StudioDocument::from_studio(studio);
    doc.format = "unsupported".into();
    let file = prepare_import("product.rsk3d".into(), doc.to_json_pretty().unwrap()).unwrap();
    studio.set_reference_overlay(Some(super::analyze::ReferenceOverlay {
        label: "Original".into(),
        structure: original.clone(),
    }));
    studio.begin_import();
    let tab = app.tab.id;
    app.handle_reference_overlay_import(tab, Ok(Some(file.clone())));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert!(
        studio
            .status
            .contains("Unsupported 3D Studio document format"),
        "{}",
        studio.status
    );
    assert_eq!(
        studio.reference_overlay.as_ref().unwrap().structure,
        original
    );
    assert_eq!(studio.pending_imports, 0);
    app.handle_neb_product_import(tab, Ok(Some(file)));
    let studio = app.tab.studio3d.as_ref().unwrap();
    assert_eq!(studio.neb_product.as_ref(), Some(&original));
    assert!(
        studio
            .status
            .contains("Unsupported 3D Studio document format")
    );
}

#[cfg(any(test, target_arch = "wasm32"))]
fn bundle_zip(files: &[GeneratedFile]) -> zip::result::ZipResult<Vec<u8>> {
    use std::io::{Cursor, Write};
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for file in files {
        archive.start_file(&file.name, zip::write::SimpleFileOptions::default())?;
        archive.write_all(file.text.as_bytes())?;
    }
    Ok(archive.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::super::{input::InputFormat, structure::Preset};
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn md_schedule_survives_reopening_and_leaves_fixed_settings_intact() {
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Polyethylene),
            None,
            None,
            [1; 3],
        );
        super::super::handle_studio_local_action(
            &mut studio,
            Action::SetBackendFamily(super::super::BackendFamily::ForceField),
        );
        studio.compute.task = ComputeTask::MolecularDynamics;
        studio.compute.set_step_count("120".into());
        super::super::handle_studio_local_action(&mut studio, Action::UseHeatCoolExample);
        assert_eq!(studio.compute.max_steps(), 2400);
        assert_eq!(studio.compute.md_timestep_fs(), Ok(0.5));
        let json = StudioDocument::from_studio(&studio)
            .to_json_pretty()
            .unwrap();
        let mut reopened = StudioDocument::from_json(&json).unwrap().into_studio();
        assert!(!reopened.is_dirty());
        assert_eq!(reopened.compute.saved_method(), SavedComputeMethod::Polymer);
        assert_eq!(
            reopened
                .compute
                .unavailability_for_structure(&reopened.structure, false),
            None
        );
        assert_eq!(reopened.compute.max_steps(), 2400);
        assert_eq!(reopened.compute.md_timestep_fs(), Ok(0.5));
        reopened.compute.md_schedule_input.clear();
        assert_eq!(reopened.compute.max_steps(), 120);
        assert!(reopened.is_dirty());
    }

    #[test]
    fn md_setup_reopens_with_its_saved_duration_and_separate_optimizer_limit() {
        let mut studio = Studio::new(None, Structure::preset(Preset::Silicon), None, None, [1; 3]);
        studio.compute.task = ComputeTask::MolecularDynamics;
        studio.compute.set_step_count("10000".into());
        let json = StudioDocument::from_studio(&studio)
            .to_json_pretty()
            .unwrap();
        let mut reopened = StudioDocument::from_json(&json).unwrap().into_studio();
        assert!(!reopened.is_dirty());
        assert_eq!(reopened.compute.max_steps(), 10_000);
        reopened.compute.task = ComputeTask::GeometryOpt;
        assert_eq!(reopened.compute.max_steps(), 40);
    }

    #[test]
    fn studio_setup_round_trips_without_worker_paths_and_reads_legacy_files() {
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        studio.compute.worker_cmd = "/private/worker".into();
        assert!(!studio.is_dirty());
        studio.input.format = InputFormat::Orca;
        studio.input.method = "PBE0".into();
        studio.compute.steps_input = "92".into();
        assert!(studio.is_dirty());
        let json = StudioDocument::from_studio(&studio)
            .to_json_pretty()
            .unwrap();
        assert!(!json.contains("/private/worker"));
        let opened = StudioDocument::from_json(&json).unwrap().into_studio();
        assert_eq!(opened.input, studio.input);
        assert_eq!(opened.compute.steps_input, "92");
        assert!(!opened.is_dirty());
        let mut legacy: serde_json::Value = serde_json::from_str(&json).unwrap();
        for key in ["setup", "look", "render_style"] {
            legacy.as_object_mut().unwrap().remove(key);
        }
        let opened = StudioDocument::from_json(&legacy.to_string())
            .unwrap()
            .into_studio();
        assert_eq!(opened.input, InputConfig::default());
        assert_eq!(opened.render_style, super::super::RenderStyle::BallAndStick);
        assert_eq!(opened.look, super::super::Look::Flat);
        assert!(!opened.is_dirty());
        assert_eq!(safe_stem("C₆H₁₂O"), "c6h12o");
        assert_eq!(safe_stem("C₇H₁₄O"), "c7h14o");
    }

    #[test]
    fn save_in_progress_keeps_subsequent_setup_edits_dirty() {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        let _ = app.studio3d_action(Action::SetInputFormat(InputFormat::Orca));
        let tab = app.tab.id;
        let id = app.tab.studio3d.as_ref().unwrap().state_id;
        let _ = app.save_studio3d_document(true, None);
        let _ = app.studio3d_action(Action::SetInputFormat(InputFormat::Xyz));
        let _ = app.finish_studio3d_save(
            tab,
            id,
            Ok(Some((
                "delayed.rsk3d".into(),
                watch::Fingerprint::exact(b"saved"),
            ))),
        );
        assert!(app.dirty());
        let _ = app.studio3d_action(Action::SetInputFormat(InputFormat::Orca));
        assert!(!app.dirty());
    }

    #[test]
    fn background_studio_open_returns_only_the_new_owner_and_keeps_focus() {
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let source = app.tab.id;
        let text = app
            .tab
            .studio3d
            .as_ref()
            .unwrap()
            .to_recovery_json()
            .unwrap();
        app.add_tab();
        let front = app.tab.id;
        let count = app.strip().count();
        let owner = app
            .in_tab(source, |app| {
                assert!(
                    app.open_studio3d_from_file("bad.rsk3d".into(), "bad".into())
                        .is_none()
                );
                let opened = app
                    .open_studio3d_from_file("new.rsk3d".into(), text)
                    .unwrap()
                    .id;
                assert!(app.open_browser_duplicate(Some(opened)));
                assert_eq!(app.tab.id, source);
                opened
            })
            .unwrap();
        assert_eq!(app.tab.id, front);
        assert_eq!(app.strip().count(), count + 1);
        assert_eq!(app.strip().last().unwrap().id, owner);
        assert!(app.open_browser_duplicate(Some(owner)));
        assert_eq!(app.tab.id, owner);
        assert_eq!(app.tab.display_path(), Some(Path::new("new.rsk3d")));
    }

    #[test]
    fn recovery_keeps_display_edits_on_an_empty_studio_canvas() {
        use super::super::RenderStyle;
        use crate::app::recovery_manager::test_draft;
        for action in [
            Action::ToggleLook,
            Action::SetRenderStyle(RenderStyle::Wireframe),
        ] {
            let (mut app, _) = App::new();
            let _ = app.studio3d_action(Action::OpenNewTab);
            let _ = app.studio3d_action(action);
            assert!(app.dirty());
            let studio = app.tab.studio3d.as_ref().unwrap();
            let (_dir, offer) = test_draft(reshiki::recovery::Snapshot {
                document: app.tab.doc.clone(),
                source: None,
                saved_at: 300,
                studio3d_json: studio.to_recovery_json(),
            });
            assert!(
                !offer.blank,
                "An edited Studio appearance must survive discovery"
            );
            let (mut reopened, _) = App::new();
            crate::app::recovery_manager::restore_test_draft(&mut reopened, offer);
            let recovered = reopened.tab.studio3d.as_ref().unwrap();
            assert_eq!(recovered.look, studio.look);
            assert_eq!(recovered.render_style, studio.render_style);
            assert!(reopened.dirty());
        }
    }

    #[test]
    fn recovery_keeps_setup_only_edits_but_filters_an_empty_canvas() {
        use crate::app::recovery_manager::test_draft;
        let draft = |studio: &Studio| {
            test_draft(reshiki::recovery::Snapshot {
                document: Default::default(),
                source: None,
                saved_at: 300,
                studio3d_json: studio.to_recovery_json(),
            })
        };
        let mut studio = Studio::new(None, Structure::empty(), None, None, [1; 3]);
        assert!(draft(&studio).1.blank);
        studio.input.extra = "SCF=Tight".into();
        assert!(studio.is_dirty());
        let (_dir, offer) = draft(&studio);
        assert!(!offer.blank);
        let (mut app, _) = App::new();
        crate::app::recovery_manager::restore_test_draft(&mut app, offer);
        assert_eq!(app.tab.studio3d.as_ref().unwrap().input, studio.input);
        assert!(app.dirty());
        studio.input.extra.clear();
        studio.compute.steps_input = "92".into();
        assert!(!draft(&studio).1.blank);
    }

    #[test]
    fn periodic_history_restores_exportable_programs_after_a_preset_change() {
        use super::super::{handle_studio_local_action as act, input};
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let gaussian = studio.input.clone();
        act(&mut studio, Action::SetPeriodic(true));
        act(&mut studio, Action::SetInputFormat(InputFormat::Orca));
        let preset = input::templates_for(InputFormat::Orca, &[]).remove(0).0;
        act(&mut studio, Action::ApplyQcTemplate(preset));
        let orca = studio.input.clone();
        assert_eq!(orca.method, "r2SCAN-3c");
        for (action, expected) in [(Action::Undo, gaussian), (Action::Redo, orca)] {
            act(&mut studio, action);
            input::generate_files(&studio.structure, &studio.input, &studio.compute).unwrap();
            assert_eq!(studio.input, expected);
        }
        act(&mut studio, Action::SetInputFormat(InputFormat::Vasp));
        act(&mut studio, Action::SetPeriodic(false));
        assert_eq!(studio.input.format, InputFormat::Orca);
        input::generate_files(&studio.structure, &studio.input, &studio.compute).unwrap();
    }

    #[test]
    fn switching_periodicity_preserves_input_programs_and_unrelated_edits() {
        use super::super::InputField;
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        let _ = app.studio3d_action(Action::SetInputFormat(InputFormat::Orca));
        app.tab.studio3d.as_mut().unwrap().mark_saved();
        let _ = app.studio3d_action(Action::SetPeriodic(true));
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().input.format,
            InputFormat::Vasp
        );
        let _ = app.studio3d_action(Action::Undo);
        let molecule = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(molecule.input.format, InputFormat::Orca);
        assert!(!molecule.is_dirty());
        let _ = app.studio3d_action(Action::Redo);
        let _ = app.studio3d_action(Action::SetInputFormat(InputFormat::QuantumEspresso));
        app.tab.studio3d.as_mut().unwrap().mark_saved();
        let _ = app.studio3d_action(Action::SetPeriodic(false));
        let molecule = app.tab.studio3d.as_ref().unwrap();
        assert!(molecule.structure.cell.is_none());
        assert_eq!(molecule.input.format, InputFormat::Orca);
        let _ = app.studio3d_action(Action::Undo);
        let crystal = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(crystal.input.format, InputFormat::QuantumEspresso);
        assert!(!crystal.is_dirty());
        let _ = app.studio3d_action(Action::Redo);
        let _ = app.studio3d_action(Action::SetPeriodic(true));
        assert_eq!(
            app.tab.studio3d.as_ref().unwrap().input.format,
            InputFormat::QuantumEspresso
        );
        let _ = app.studio3d_action(Action::InputField(InputField::Encut, "650".into()));
        let _ = app.studio3d_action(Action::Undo);
        let molecule = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(molecule.input.format, InputFormat::Orca);
        assert_eq!(molecule.input.encut_ev, "650");
    }

    #[test]
    fn undo_restores_a_cluster_program_and_fractional_view_on_a_crystal() {
        let (mut app, _) = App::new();
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(Preset::Ethanol),
            Action::SetPeriodic(true),
            Action::SetAtomTableFractional(true),
            Action::SetInputFormat(InputFormat::Orca),
        ] {
            let _ = app.studio3d_action(action);
        }
        let crystal = app.tab.studio3d.as_mut().unwrap();
        crystal.mark_saved();
        let view = crystal.camera;
        let _ = app.studio3d_action(Action::SetPeriodic(false));
        assert!(app.tab.studio3d.as_ref().unwrap().structure.cell.is_none());
        let _ = app.studio3d_action(Action::Undo);
        let crystal = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(crystal.input.format, InputFormat::Orca);
        assert_eq!(crystal.camera, view);
        assert!(crystal.atom_table_fractional);
        assert!(!crystal.is_dirty());
    }

    #[test]
    fn undo_and_redo_restore_the_view_of_each_imported_structure() {
        use super::super::ViewportEvent;
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Silicon));
        let _ = app.studio3d_action(Action::Viewport(ViewportEvent::Orbit(35., 20., false)));
        let _ = app.studio3d_action(Action::Viewport(ViewportEvent::Pan(80., -60.)));
        let original = app.tab.studio3d.as_ref().unwrap().camera;
        let xyz = prepare_import("hydrogen.xyz".into(), b"2\nH2\nH 0 0 0\nH 0.74 0 0\n").unwrap();
        let _ = app.studio3d_action(Action::ImportedFile(app.tab.id, Ok(Some(xyz))));
        let _ = app.studio3d_action(Action::Viewport(ViewportEvent::Pan(-15., 25.)));
        let imported = app.tab.studio3d.as_ref().unwrap().camera;
        assert_ne!(original, imported);
        let _ = app.studio3d_action(Action::Undo);
        let crystal = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(crystal.camera, original);
        assert!(crystal.atom_table_fractional);
        let _ = app.studio3d_action(Action::Redo);
        let molecule = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(molecule.camera, imported);
        assert!(!molecule.atom_table_fractional);
    }

    #[test]
    fn replacing_a_structure_drops_old_summaries_and_undo_recovers_the_electronic_state() {
        use super::super::{
            InputField,
            ensemble::{ConformerEnsemble, NebPathSummary},
        };

        let (mut app, _) = App::new();
        for action in [
            Action::OpenNewTab,
            Action::LoadPreset(Preset::Ethanol),
            Action::SetInputFormat(InputFormat::Orca),
            Action::InputField(InputField::Charge, "2".into()),
            Action::InputField(InputField::Multiplicity, "5".into()),
        ] {
            let _ = app.studio3d_action(action);
        }
        let studio = app.tab.studio3d.as_mut().unwrap();
        studio.conformer_ensemble = Some(ConformerEnsemble {
            backend_label: "Old molecule".into(),
            temperature_k: 300.,
            rotatable_bonds: 1,
            generated_starts: 2,
            entries: vec![],
        });
        studio.neb_summary = Some(NebPathSummary {
            backend_label: "Old path".into(),
            ts_image: 1,
            mode_saddle: None,
            saved_ts_guess: false,
            reaction_energy_kcal: 0.,
            energies_kcal: vec![0., 4., 0.],
            arc_lengths_a: vec![0., 1., 2.],
            is_idpp_only: false,
        });
        let xyz = "1\nLattice=\"4 0 0 0 4 0 0 0 4\"\nC 0 0 0\n1\nLattice=\"4 0 0 0 4 0 0 0 4\"\nC 0.1 0 0\n";
        let imported = prepare_import("new.xyz".into(), xyz.as_bytes()).unwrap();
        let _ = app.studio3d_action(Action::ImportedFile(app.tab.id, Ok(Some(imported))));
        for action in [None, Some(Action::Redo)] {
            if let Some(action) = action {
                let _ = app.studio3d_action(action);
            }
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(studio.conformer_ensemble.is_none() && studio.neb_summary.is_none());
            assert_eq!(studio.compute_result.as_ref().unwrap().frames.len(), 2);
            assert_eq!(studio.input.format, InputFormat::Vasp);
            assert!(studio.input.charge.is_empty() && studio.input.multiplicity.is_empty());
            let _ = app.studio3d_action(Action::Undo);
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(studio.input.format, InputFormat::Orca);
            assert!(
                studio.generated_input_files().unwrap()[0]
                    .text
                    .contains("* xyz 2 5")
            );
        }
        // Dirty tabs keep the original and open a new tab for presets.
        // Exercise the in-place route with an unlinked, clean tab.
        app.tab.studio3d.as_mut().unwrap().mark_saved();
        let original_tab = app.tab.id;
        let _ = app.studio3d_action(Action::LoadPreset(Preset::NaCl));
        assert_eq!(app.tab.id, original_tab);
        assert!(
            app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .input
                .multiplicity
                .is_empty()
        );
        let _ = app.studio3d_action(Action::Undo);
        assert_eq!(app.tab.studio3d.as_ref().unwrap().input.multiplicity, "5");
    }

    #[test]
    fn exported_trajectory_keeps_cells_energy_forces_positions_and_isotopes() {
        let text = r#"1
Lattice="4 0 0 0 4 0 0 0 4" Properties=species:S:1:pos:R:3:forces:R:3 energy=-13.5 step=5 time_fs=2.5 temperature_k=285.4 target_temperature_k=350
13C 0.2 0.123456789 0 0 0 0.5
1
Lattice="5 0 0 0 5 0 0 0 5"
13C 1.5 0 0
"#;
        let (s, frames) = Structure::parse_multiframe_xyz("a.xyz", text)
            .unwrap()
            .unwrap();
        let xyz = super::super::input::trajectory_xyz(&s, &frames);
        let (s2, reopened) = Structure::parse_multiframe_xyz("b.xyz", &xyz)
            .unwrap()
            .unwrap();
        assert_eq!(s2.atoms[0].isotope, Some(13));
        assert_eq!(reopened[0].md_step, Some(5));
        assert_eq!(reopened[0].time_fs, Some(2.5));
        assert_eq!(reopened[0].temperature_k, Some(285.4));
        assert_eq!(reopened[0].target_temperature_k, Some(350.));
        assert_eq!(reopened.len(), 2);
        for (a, b) in frames.iter().zip(reopened) {
            assert_eq!(a.coords, b.coords);
            assert_eq!(a.forces, b.forces);
            assert_eq!(a.cell, b.cell);
            assert_eq!(a.energy_ev, b.energy_ev);
        }
    }

    #[test]
    fn vasp_download_contains_every_generated_file() {
        use std::io::{Cursor, Read};
        let input = InputConfig {
            format: InputFormat::Vasp,
            ..InputConfig::default()
        };
        let files = super::super::input::generate_files(
            &Structure::preset(Preset::NaCl),
            &input,
            &ComputeConfig::default(),
        )
        .unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(bundle_zip(&files).unwrap())).unwrap();
        assert_eq!(archive.len(), files.len());
        assert!(files.len() >= 3);
        for file in &files {
            let mut text = String::new();
            archive
                .by_name(&file.name)
                .unwrap()
                .read_to_string(&mut text)
                .unwrap();
            assert_eq!(text, file.text);
        }
    }

    #[test]
    fn ferrocene_xtb_methods_mark_dirty_save_distinct_files_and_reopen_without_running() {
        use super::super::compute::{BackendFamily, XtbMethod};

        let ferrocene = include_bytes!("../../../tests/fixtures/xtb/ferrocene.xyz");
        let imported = prepare_import("ferrocene.xyz".into(), ferrocene.as_slice()).unwrap();
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let tab = app.tab.id;
        let _ = app.studio3d_action(Action::ImportedFile(tab, Ok(Some(imported))));

        // Select Compute → xTB → GFN2-xTB single point and save.
        let _ = app.studio3d_action(Action::SelectPage(InspectorPage::Compute));
        let _ = app.studio3d_action(Action::SetBackendFamily(BackendFamily::Xtb));
        let _ = app.studio3d_action(Action::SetXtbMethod(XtbMethod::Gfn2Xtb));
        let _ = app.studio3d_action(Action::SetComputeTask(ComputeTask::SinglePoint));
        assert!(app.dirty());
        assert!(app.tab.shown_dirty());

        let gfn2_json = {
            let studio = app.tab.studio3d.as_ref().unwrap();
            StudioDocument::from_studio(studio)
                .to_json_pretty()
                .unwrap()
        };
        let state_id = app.tab.studio3d.as_ref().unwrap().state_id;
        let _ = app.prepare_studio3d_save();
        #[cfg(not(target_arch = "wasm32"))]
        let save_result = Ok(Some((
            PathBuf::from("ferrocene-gfn2.rsk3d"),
            watch::Fingerprint::exact(gfn2_json.as_bytes()),
        )));
        #[cfg(target_arch = "wasm32")]
        let save_result = Ok(None);
        let _ = app.finish_studio3d_save(tab, state_id, save_result);
        #[cfg(not(target_arch = "wasm32"))]
        {
            assert!(!app.dirty());
            assert!(!app.tab.shown_dirty());
        }
        #[cfg(target_arch = "wasm32")]
        app.tab.studio3d.as_mut().unwrap().mark_saved();

        // Change only from GFN2-xTB to g-xTB and Save As.
        let revision = app.tab.revision;
        let _ = app.studio3d_action(Action::SetXtbMethod(XtbMethod::GXtb));
        assert!(app.dirty(), "changing only the xTB method must mark dirty");
        assert!(app.tab.shown_dirty());
        assert_ne!(app.tab.revision, revision);

        let gxtb_json = {
            let studio = app.tab.studio3d.as_ref().unwrap();
            StudioDocument::from_studio(studio)
                .to_json_pretty()
                .unwrap()
        };
        assert_ne!(gfn2_json, gxtb_json);
        let gfn2_value: serde_json::Value = serde_json::from_str(&gfn2_json).unwrap();
        let gxtb_value: serde_json::Value = serde_json::from_str(&gxtb_json).unwrap();
        assert_eq!(gfn2_value["setup"]["compute_method"], "gfn2-xtb");
        assert_eq!(gxtb_value["setup"]["compute_method"], "g-xtb");
        assert_eq!(gfn2_value["setup"]["task"], "SinglePoint");
        assert_eq!(gxtb_value["setup"]["task"], "SinglePoint");
        // Input generator method remains separate and untouched.
        assert_eq!(
            gfn2_value["setup"]["input"]["method"],
            gxtb_value["setup"]["input"]["method"]
        );

        // Reverting back to GFN2-xTB restores clean state before saving the g-xTB copy.
        let _ = app.studio3d_action(Action::SetXtbMethod(XtbMethod::Gfn2Xtb));
        assert!(!app.dirty());
        assert!(!app.tab.shown_dirty());

        // Reopen both saved files and verify exact method restoration with no auto-calculation.
        for (name, json, expected) in [
            ("ferrocene-gfn2.rsk3d", gfn2_json, XtbMethod::Gfn2Xtb),
            ("ferrocene-gxtb.rsk3d", gxtb_json, XtbMethod::GXtb),
        ] {
            let (mut reopened, _) = App::new();
            assert!(
                reopened
                    .open_studio3d_from_file(PathBuf::from(name), json)
                    .is_some()
            );
            let studio = reopened.tab.studio3d.as_ref().unwrap();
            assert_eq!(studio.compute.family, BackendFamily::Xtb);
            assert_eq!(studio.compute.xtb_method, expected);
            assert_eq!(studio.compute.task, ComputeTask::SinglePoint);
            assert!(!studio.compute.legacy_method_unset);
            assert!(studio.compute.unavailable_saved_method.is_none());
            assert!(!reopened.dirty());
            assert!(!studio.compute_job.running());
            assert!(studio.compute_result.is_none());
        }
    }

    #[test]
    fn builtin_compute_methods_round_trip_without_machine_settings_and_track_dirty() {
        use super::super::compute::{BackendFamily, Device, ForceFieldKind, MlipModel, XtbMethod};
        use crate::appearance::MlipDevicePref;

        let cases = [
            SavedComputeMethod::Mlip(MlipModel::LocalDemo),
            SavedComputeMethod::Mlip(MlipModel::OrbMolV2Fp16),
            SavedComputeMethod::Mlip(MlipModel::OrbMolV2Fp32),
            SavedComputeMethod::Mlip(MlipModel::MaceMetal),
            SavedComputeMethod::Mlip(MlipModel::PetOamL),
            SavedComputeMethod::Mlip(MlipModel::OrbV3Omat),
            SavedComputeMethod::ForceField(ForceFieldKind::Mmff94s),
            SavedComputeMethod::ForceField(ForceFieldKind::Uff),
            SavedComputeMethod::Xtb(XtbMethod::Gfn2Xtb),
            SavedComputeMethod::Xtb(XtbMethod::GfnFf),
            SavedComputeMethod::Xtb(XtbMethod::GXtb),
        ];
        for method in cases {
            let mut studio =
                Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
            studio.input.format = InputFormat::Orca;
            studio.input.method = "PBE0".into();
            studio.compute.apply_saved_method(method.clone(), false);
            studio.compute.native_tight = true;
            studio.compute.device = Device::Metal;
            studio.compute.native_device = MlipDevicePref::Gpu;
            studio.compute.worker_cmd = "/private/machine/worker --gpu".into();
            studio
                .compute
                .worker_commands
                .insert(MlipModel::UmaS1p1, "/private/uma/path".into());

            let json = StudioDocument::from_studio(&studio)
                .to_json_pretty()
                .unwrap();
            for forbidden in [
                "/private/machine/worker",
                "/private/uma/path",
                "\"Metal\"",
                "\"Gpu\"",
                "worker_cmd",
                "native_device",
            ] {
                assert!(
                    !json.contains(forbidden),
                    "saved file leaked machine setting {forbidden}: {json}"
                );
            }

            let opened = StudioDocument::from_json(&json).unwrap().into_studio();
            assert_eq!(opened.compute.saved_method(), method);
            assert!(opened.compute.native_tight);
            assert_eq!(opened.input.format, InputFormat::Orca);
            assert_eq!(opened.input.method, "PBE0");
            assert_eq!(opened.compute.device, Device::Auto);
            assert_eq!(opened.compute.native_device, MlipDevicePref::Auto);
            assert!(!opened.compute.worker_cmd.contains("/private"));
            assert!(opened.compute.worker_commands.is_empty());
            assert!(!opened.compute.legacy_method_unset);
            assert!(!opened.is_dirty());
        }

        // Verify dirty/clean behavior for method vs machine-local actions.
        let (mut app, _) = App::new();
        let _ = app.studio3d_action(Action::OpenNewTab);
        let _ = app.studio3d_action(Action::LoadPreset(Preset::Ethanol));
        let _ = app.studio3d_action(Action::SetBackendFamily(BackendFamily::ForceField));
        let _ = app.studio3d_action(Action::SetForceField(ForceFieldKind::Mmff94s));
        app.tab.studio3d.as_mut().unwrap().mark_saved();
        app.tab.forget_unsaved();
        assert!(!app.dirty());

        // Machine-local settings never mark the document dirty.
        for local_action in [
            Action::SetDevice(Device::Cuda),
            Action::SetNativeDevice(MlipDevicePref::Cpu),
            Action::SetWorkerCmd("/private/worker".into()),
        ] {
            let _ = app.studio3d_action(local_action);
            assert!(!app.dirty());
        }

        // Compute method & tolerance edits mark dirty and revert cleanly.
        for (edit, revert) in [
            (
                Action::SetForceField(ForceFieldKind::Uff),
                Action::SetForceField(ForceFieldKind::Mmff94s),
            ),
            (Action::SetNativeTight(true), Action::SetNativeTight(false)),
            (
                Action::SetBackendFamily(BackendFamily::Xtb),
                Action::SetBackendFamily(BackendFamily::ForceField),
            ),
            (
                Action::SetupMlipWorker(MlipModel::CustomStdio),
                Action::SetBackendFamily(BackendFamily::ForceField),
            ),
        ] {
            let rev = app.tab.revision;
            let _ = app.studio3d_action(edit);
            assert!(app.dirty());
            assert!(app.tab.shown_dirty());
            assert_ne!(app.tab.revision, rev);
            let _ = app.studio3d_action(revert);
            assert!(!app.dirty());
            assert!(!app.tab.shown_dirty());
        }
    }

    #[test]
    fn older_studio_documents_open_clean_without_inferring_compute_method_from_input() {
        use super::super::compute::{BackendFamily, XtbMethod};

        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        studio.input.format = InputFormat::Orca;
        studio.input.method = "r2SCAN-3c".into();
        studio.compute.task = ComputeTask::SinglePoint;
        studio.compute.steps_input = "77".into();
        let json = StudioDocument::from_studio(&studio)
            .to_json_pretty()
            .unwrap();

        // Older v1 file with `setup`, but before `compute_method` existed.
        let mut old_with_setup: serde_json::Value = serde_json::from_str(&json).unwrap();
        old_with_setup["setup"]
            .as_object_mut()
            .unwrap()
            .remove("compute_method");
        let default_compute = ComputeConfig::default();

        let (mut app, _) = App::new();
        assert!(
            app.open_studio3d_from_file(
                PathBuf::from("legacy-setup.rsk3d"),
                old_with_setup.to_string(),
            )
            .is_some()
        );
        {
            let opened = app.tab.studio3d.as_ref().unwrap();
            assert!(!app.dirty());
            assert_eq!(opened.input.format, InputFormat::Orca);
            assert_eq!(opened.input.method, "r2SCAN-3c");
            assert_eq!(opened.compute.task, ComputeTask::SinglePoint);
            assert_eq!(opened.compute.steps_input, "77");
            assert_eq!(opened.compute.family, default_compute.family);
            assert_eq!(opened.compute.mlip_model, default_compute.mlip_model);
            assert!(opened.compute.legacy_method_unset);
            assert!(opened.compute.unavailable_saved_method.is_none());
            assert!(!opened.compute_job.running());
        }

        // Explicitly choosing a method clears the legacy notice and marks dirty.
        let _ = app.studio3d_action(Action::SetMlipModel(default_compute.mlip_model));
        assert!(app.dirty());
        assert!(
            !app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .compute
                .legacy_method_unset
        );
        let saved = StudioDocument::from_studio(app.tab.studio3d.as_ref().unwrap())
            .to_json_pretty()
            .unwrap();
        assert!(saved.contains("\"compute_method\""));

        // Older v1 files without `setup` (populated or empty) still show the legacy notice
        // and omit `compute_method` on resave, while new empty tabs stay unaffected.
        for structure in [Structure::preset(Preset::Ethanol), Structure::empty()] {
            let base = Studio::new(None, structure, None, None, [1; 3]);
            let mut old: serde_json::Value =
                serde_json::from_str(&StudioDocument::from_studio(&base).to_json_pretty().unwrap())
                    .unwrap();
            old.as_object_mut().unwrap().remove("setup");
            let opened = StudioDocument::from_json(&old.to_string())
                .unwrap()
                .into_studio();
            assert!(!opened.is_dirty() && opened.compute.legacy_method_unset);
            assert_eq!(opened.compute.family, default_compute.family);
            assert_eq!(opened.compute.mlip_model, default_compute.mlip_model);
            let resaved = StudioDocument::from_studio(&opened)
                .to_json_pretty()
                .unwrap();
            assert!(!resaved.contains("\"compute_method\""));
        }
        assert!(
            !Studio::new(None, Structure::empty(), None, None, [1; 3])
                .compute
                .legacy_method_unset
        );

        // Switching to xTB on a legacy file clears the legacy notice and marks dirty.
        let (mut app2, _) = App::new();
        let _ = app2.open_studio3d_from_file(
            PathBuf::from("legacy-xtb.rsk3d"),
            old_with_setup.to_string(),
        );
        let _ = app2.studio3d_action(Action::SetBackendFamily(BackendFamily::Xtb));
        let _ = app2.studio3d_action(Action::SetXtbMethod(XtbMethod::GXtb));
        assert!(app2.dirty());
        assert!(
            !app2
                .tab
                .studio3d
                .as_ref()
                .unwrap()
                .compute
                .legacy_method_unset
        );
    }

    #[test]
    fn unavailable_saved_compute_methods_stay_selected_block_run_and_require_explicit_choice() {
        use super::super::compute::{BackendFamily, Device, ForceFieldKind, MlipModel, XtbMethod};

        let base = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let base_json = StudioDocument::from_studio(&base).to_json_pretty().unwrap();

        // 1. Unknown method identifier from another build/version.
        let mut unknown: serde_json::Value = serde_json::from_str(&base_json).unwrap();
        unknown["setup"]["compute_method"] = serde_json::json!("future-xtb-v9");
        let (mut app, _) = App::new();
        assert!(
            app.open_studio3d_from_file(PathBuf::from("future.rsk3d"), unknown.to_string())
                .is_some()
        );
        {
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(!app.dirty() && !studio.compute.legacy_method_unset);
            assert_eq!(
                studio.compute.unavailable_saved_method.as_deref(),
                Some("future-xtb-v9")
            );
            assert!(
                studio
                    .compute
                    .browser_unavailability(&studio.structure, false)
                    .is_some()
            );
        }
        for run_action in [Action::RunCompute, Action::RunLocalPreview] {
            let _ = app.studio3d_action(run_action);
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(!studio.compute_job.running());
            assert!(studio.status.contains("unavailable"), "{}", studio.status);
        }
        let _ = app.studio3d_action(Action::SetMlipModel(MlipModel::LocalDemo));
        {
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert!(app.dirty() && studio.compute.unavailable_saved_method.is_none());
            assert!(
                studio
                    .compute
                    .unavailability_for_structure(&studio.structure, false)
                    .is_none()
            );
        }

        // 2. External worker keeps model identity without leaking commands/devices and blocks Run.
        let mut custom = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        custom
            .compute
            .set_mlip_model_for(MlipModel::CustomStdio, false);
        custom.compute.worker_cmd = "/private/custom-worker --flag".into();
        custom.compute.device = Device::Cuda;
        let custom_json = StudioDocument::from_studio(&custom)
            .to_json_pretty()
            .unwrap();
        assert!(
            !custom_json.contains("/private/custom-worker") && !custom_json.contains("\"Cuda\"")
        );
        let (mut app, _) = App::new();
        app.open_studio3d_from_file(PathBuf::from("custom.rsk3d"), custom_json);
        let _ = app.studio3d_action(Action::RunCompute);
        {
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(studio.compute.family, BackendFamily::Mlip);
            assert_eq!(studio.compute.mlip_model, MlipModel::CustomStdio);
            assert!(studio.compute.worker_cmd.is_empty() && studio.compute.device == Device::Auto);
            assert!(!studio.compute_job.running());
        }

        // 3. Incompatible built-in engines on a periodic document stay selected across
        // sync edits (PackSolvent) and Undo, without silently switching to Local Preview.
        let mut boxed = Structure::preset(Preset::Ethanol);
        boxed.enable_default_cell();
        for (method, family) in [
            (SavedComputeMethod::Xtb(XtbMethod::GXtb), BackendFamily::Xtb),
            (
                SavedComputeMethod::ForceField(ForceFieldKind::Mmff94s),
                BackendFamily::ForceField,
            ),
            (
                SavedComputeMethod::Mlip(MlipModel::OrbMolV2Fp16),
                BackendFamily::Mlip,
            ),
        ] {
            let mut periodic = Studio::new(None, boxed.clone(), None, None, [1; 3]);
            periodic.compute.apply_saved_method(method.clone(), true);
            periodic.compute.task = ComputeTask::SinglePoint;
            let json = StudioDocument::from_studio(&periodic)
                .to_json_pretty()
                .unwrap();
            let (mut app, _) = App::new();
            app.open_studio3d_from_file(PathBuf::from("periodic.rsk3d"), json);
            let initial_atoms = app.tab.studio3d.as_ref().unwrap().structure.atoms.len();
            let _ = app.studio3d_action(Action::RunCompute);
            assert!(!app.tab.studio3d.as_ref().unwrap().compute_job.running());
            if family == BackendFamily::Mlip {
                // Reselecting ML Potential (directly or after switching away and back)
                // without choosing another model must still preserve the saved selection.
                let _ = app.studio3d_action(Action::SetBackendFamily(BackendFamily::Mlip));
                let _ = app.studio3d_action(Action::SetBackendFamily(BackendFamily::ForceField));
                let _ = app.studio3d_action(Action::SetBackendFamily(BackendFamily::Mlip));
            }
            let _ = app.studio3d_action(Action::SetSolventCount("1".into()));
            let _ = app.studio3d_action(Action::PackSolvent);
            {
                let studio = app.tab.studio3d.as_ref().unwrap();
                assert!(
                    studio.structure.atoms.len() > initial_atoms,
                    "{}",
                    studio.status
                );
                assert_eq!(studio.compute.family, family);
                assert_eq!(studio.compute.saved_method(), method);
            }
            let _ = app.studio3d_action(Action::Undo);
            let studio = app.tab.studio3d.as_ref().unwrap();
            assert_eq!(studio.structure.atoms.len(), initial_atoms);
            assert_eq!(studio.compute.family, family);
            assert_eq!(studio.compute.saved_method(), method);
            assert!(!app.dirty());
            let _ = app.studio3d_action(Action::RunCompute);
            assert!(!app.tab.studio3d.as_ref().unwrap().compute_job.running());
        }

        // 4. Charged molecule with Orb-v3 OMat and browser unavailability checks.
        let mut charged = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        charged.structure.atoms[0].charge = 1;
        charged
            .compute
            .apply_saved_method(SavedComputeMethod::Mlip(MlipModel::OrbV3Omat), false);
        charged.compute.task = ComputeTask::SinglePoint;
        let charged_json = StudioDocument::from_studio(&charged)
            .to_json_pretty()
            .unwrap();
        let (mut app, _) = App::new();
        app.open_studio3d_from_file(PathBuf::from("charged-omat.rsk3d"), charged_json);
        let _ = app.studio3d_action(Action::RunCompute);
        let studio = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(studio.compute.mlip_model, MlipModel::OrbV3Omat);
        assert!(!studio.compute_job.running());

        for method in [
            SavedComputeMethod::Xtb(XtbMethod::GXtb),
            SavedComputeMethod::ForceField(ForceFieldKind::Uff),
            SavedComputeMethod::Mlip(MlipModel::OrbMolV2Fp16),
        ] {
            let mut s = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
            s.compute.apply_saved_method(method, false);
            assert!(
                s.compute
                    .browser_unavailability(&s.structure, false)
                    .is_some()
            );
        }
    }

    #[test]
    fn recovery_preserves_compute_method_edits_on_an_empty_canvas() {
        use super::super::compute::{BackendFamily, XtbMethod};
        use crate::app::recovery_manager::test_draft;

        let mut studio = Studio::new(None, Structure::empty(), None, None, [1; 3]);
        studio
            .compute
            .apply_saved_method(SavedComputeMethod::Xtb(XtbMethod::GXtb), false);
        assert!(studio.is_dirty());
        let (_dir, offer) = test_draft(reshiki::recovery::Snapshot {
            document: Default::default(),
            source: None,
            saved_at: 300,
            studio3d_json: studio.to_recovery_json(),
        });
        assert!(!offer.blank);
        let (mut app, _) = App::new();
        crate::app::recovery_manager::restore_test_draft(&mut app, offer);
        let recovered = app.tab.studio3d.as_ref().unwrap();
        assert_eq!(recovered.compute.family, BackendFamily::Xtb);
        assert_eq!(recovered.compute.xtb_method, XtbMethod::GXtb);
        assert!(app.dirty());
    }

    #[test]
    fn cleared_modern_recovery_keeps_compute_method_while_blank_untitled_filters() {
        use crate::app::recovery_manager::test_draft;

        // 1. Saved modern file whose atoms are all deleted before a crash is offered
        // by recovery (source.is_some()) and must not turn into a legacy document.
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        studio.saved_path = Some(PathBuf::from("modern.rsk3d"));
        studio.structure.atoms.clear();
        studio.structure.bonds.clear();
        let (_dir, offer) = test_draft(reshiki::recovery::Snapshot {
            document: Default::default(),
            source: Some(PathBuf::from("modern.rsk3d")),
            saved_at: 300,
            studio3d_json: studio.to_recovery_json(),
        });
        assert!(!offer.blank);
        let (mut app, _) = App::new();
        crate::app::recovery_manager::restore_test_draft(&mut app, offer);
        let recovered = app.tab.studio3d.as_ref().unwrap();
        assert!(app.dirty() && !recovered.compute.legacy_method_unset);
        let resaved = StudioDocument::from_studio(recovered)
            .to_json_pretty()
            .unwrap();
        assert!(resaved.contains("\"compute_method\""));

        // 2. Blank untitled canvas still omits `setup` so discovery filters it as blank,
        // and even if restored directly does not claim to be a legacy file.
        let blank_untitled = Studio::new(None, Structure::empty(), None, None, [1; 3]);
        let (_dir, offer) = test_draft(reshiki::recovery::Snapshot {
            document: Default::default(),
            source: None,
            saved_at: 300,
            studio3d_json: blank_untitled.to_recovery_json(),
        });
        assert!(offer.blank);
        let (mut app, _) = App::new();
        crate::app::recovery_manager::restore_test_draft(&mut app, offer);
        let recovered = app.tab.studio3d.as_ref().unwrap();
        assert!(app.dirty() && !recovered.compute.legacy_method_unset);
        let resaved = StudioDocument::from_studio(recovered)
            .to_json_pretty()
            .unwrap();
        assert!(resaved.contains("\"compute_method\""));

        // 3. True setup-less legacy draft with content still reports legacy_method_unset.
        let populated = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let mut legacy: serde_json::Value = serde_json::from_str(
            &StudioDocument::from_studio(&populated)
                .to_json_pretty()
                .unwrap(),
        )
        .unwrap();
        legacy.as_object_mut().unwrap().remove("setup");
        let (_dir, offer) = test_draft(reshiki::recovery::Snapshot {
            document: Default::default(),
            source: None,
            saved_at: 300,
            studio3d_json: Some(legacy.to_string()),
        });
        assert!(!offer.blank);
        let (mut app, _) = App::new();
        crate::app::recovery_manager::restore_test_draft(&mut app, offer);
        assert!(
            app.tab
                .studio3d
                .as_ref()
                .unwrap()
                .compute
                .legacy_method_unset
        );
    }
}
