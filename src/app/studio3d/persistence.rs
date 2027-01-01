//! Studio document ownership, recovery, coordinate imports and input file exports.
use super::{
    Action, ComputeConfig, InputConfig,
    input::{GeneratedFile, safe_stem},
};
use super::{
    App, Camera3d, ComputeResult, ComputeTask, InspectorPage, Message, Structure, Studio,
    StudioDocument, TabId, compute::TrajectoryFrame, input::generate_files, is_studio3d_path,
    plural,
};
use iced::Task;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub(crate) enum StudioImport {
    Native(PathBuf, String),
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
            "{name} exceeds the {} MiB XYZ file limit",
            limit / (1024 * 1024)
        ));
    }
    let text = String::from_utf8(bytes).map_err(|e| format!("{name} is not UTF-8 text: {e}"))?;
    if is_studio3d_path(&path) {
        return Ok(StudioImport::Native(path, text));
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

/// Only the parameters used by input generation travel with a structure.
/// Worker commands, device choices and local paths belong to this machine.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct InputSetup {
    input: InputConfig,
    task: ComputeTask,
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
            task: compute.task,
            fmax: compute.fmax_input.clone(),
            steps: compute.step_count_input().into(),
            temperature: compute.temp_k_input.clone(),
            md_schedule: compute.md_schedule_input.clone(),
            md_timestep: compute.md_timestep_input.clone(),
        }
    }

    pub(super) fn matches(&self, input: &InputConfig, compute: &ComputeConfig) -> bool {
        &self.input == input
            && self.task == compute.task
            && self.fmax == compute.fmax_input
            && self.steps == compute.step_count_input()
            && self.temperature == compute.temp_k_input
            && self.md_schedule == compute.md_schedule_input
            && self.md_timestep == compute.md_timestep_input
    }
}

impl StudioDocument {
    fn into_studio(self) -> Studio {
        let mut studio = Studio::new(None, self.structure, None, None, self.repeat);
        studio.copy_opacity = self.copy_opacity;
        studio.show_cell = self.show_cell;
        studio.show_polyhedra = self.show_polyhedra;
        if let Some(setup) = self.setup {
            studio.input = setup.input;
            studio.compute.task = setup.task;
            studio.compute.fmax_input = setup.fmax;
            studio.compute.set_step_count(setup.steps);
            studio.compute.temp_k_input = setup.temperature;
            studio.compute.md_schedule_input = setup.md_schedule;
            studio.compute.md_timestep_input = setup.md_timestep;
            studio.mark_saved();
        }
        studio
    }
}

impl App {
    /// Restore a 3D Studio tab from an autosaved recovery snapshot.
    pub(in crate::app) fn restore_studio3d_candidate(
        &mut self,
        json: &str,
        source: Option<&std::path::Path>,
        original: reshiki::recovery::Source,
    ) -> bool {
        let Ok(doc) = StudioDocument::from_json(json) else {
            return false;
        };
        let mut studio = doc.into_studio();
        // Recovered unsaved work must remain dirty until explicitly saved.
        studio.saved_state_id = 0;
        let base_name = source
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| studio.title_name().to_owned());
        studio.status = format!("Recovered {base_name}");
        self.target_tab();
        self.tab.path = None;
        self.tab.untitled_name = Some(format!("{base_name} (recovered)"));
        self.tab.studio3d = Some(Box::new(studio));
        self.begin_file_epoch();
        self.tab.revision = self.tab.revision.wrapping_add(1);
        self.recover_candidate(original);
        self.tab.forget_unsaved();
        true
    }

    pub(in crate::app) fn finish_studio3d_save(
        &mut self,
        tab_id: TabId,
        saved_state_id: u64,
        result: Result<Option<PathBuf>, String>,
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
                let mut tab_clean = false;
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    studio.saved_path = Some(path.clone());
                    studio.saved_state_id = saved_state_id;
                    if let Some(setup) = setup {
                        studio.saved_setup = setup;
                    }
                    studio.status = format!("Saved {}", path.display());
                    tab_clean = !studio.is_dirty();
                }
                self.in_tab(tab_id, |app| {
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
    pub(in crate::app) fn open_studio3d_from_file(&mut self, path: PathBuf, text: String) {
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
            return;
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
                return;
            }
        };
        let mut studio = doc.into_studio();
        studio.saved_path = Some(path.clone());
        studio.status = format!("Opened {}", path.display());
        self.add_imported_studio(studio);
    }

    pub(super) fn add_imported_studio(&mut self, studio: Studio) {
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
        }
    }

    pub(super) fn pick_studio3d_import(&self) -> Task<Message> {
        let tab_id = self.tab.id;
        Task::perform(
            async move {
                let mut files = crate::app::files::pick(
                    "Open 3D or Crystal Structure",
                    Some((
                        "3D Structures",
                        &[
                            "rsk3d", "json", "cif", "xyz", "extxyz", "vasp", "poscar", "contcar",
                            "pdb", "ent",
                        ],
                    )),
                    false,
                    import_limit,
                )
                .await?;
                let Some(file) = files.pop() else {
                    return Ok(None);
                };
                reshiki::task::spawn_blocking(move || prepare_import(file.path, file.contents))
                    .await
                    .map_err(|e| e.to_string())?
                    .map(Some)
            },
            move |res| {
                Message::Tab(
                    tab_id,
                    Box::new(Message::Studio3d(Action::ImportedFile(tab_id, res))),
                )
            },
        )
    }

    pub(super) fn handle_studio3d_import(
        &mut self,
        tab_id: TabId,
        result: Result<Option<StudioImport>, String>,
    ) {
        self.in_tab(tab_id, |app| {
            let Some(studio) = &mut app.tab.studio3d else {
                return;
            };
            let ImportedCoordinates { structure, frames } = match result {
                Ok(Some(StudioImport::Cif(file))) => {
                    let _ = app.choose_cif(file, None);
                    return;
                }
                Ok(Some(StudioImport::Native(path, text))) => {
                    app.open_studio3d_from_file(path, text);
                    return;
                }
                Ok(Some(StudioImport::Coordinates(coordinates))) => *coordinates,
                Ok(None) => return,
                Err(err) => {
                    studio.status = format!("Import failed: {err}");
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
                studio.push_undo();
                studio.structure = structure;
                studio.active_preset = None;
                studio.selection.clear();
                studio.repeat = [1; 3];
                studio.show_polyhedra = studio.structure.has_polyhedra();
                studio.atom_table_fractional = studio.structure.cell.is_some();
                studio.sync_cell_inputs();
                studio.input.sync_from_structure(&studio.structure);
                studio.compute.sync_for_structure(&studio.structure);
                studio.camera = Camera3d::for_structure(&studio.structure);
                studio
                    .camera
                    .fit(&studio.structure, studio.repeat, studio.viewport_size);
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
    }

    pub(super) fn copy_studio3d_input(&mut self) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        match generate_files(&studio.structure, &studio.input, &studio.compute) {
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
            let mut files = match generate_files(&studio.structure, &studio.input, &studio.compute)
            {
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

    pub(super) fn save_studio3d_bundle(&mut self) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        let tab = self.tab.id;
        let files = match generate_files(&studio.structure, &studio.input, &studio.compute) {
            Ok(files) => files,
            Err(error) => {
                studio.status = error;
                return Task::none();
            }
        };
        let stem = safe_stem(&studio.structure.name);
        Task::perform(
            async move {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let Some(parent) = rfd::AsyncFileDialog::new()
                        .set_title("Choose a parent folder for a new calculation folder")
                        .pick_folder()
                        .await
                    else {
                        return Ok(None);
                    };
                    write_bundle(parent.path(), &stem, &files).map(Some)
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let path = PathBuf::from(format!("{stem}-inputs.zip"));
                    crate::app::files::write(
                        &path,
                        &bundle_zip(&files).map_err(|e| e.to_string())?,
                    )?;
                    Ok(Some(path))
                }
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
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let saved_state_id = studio.state_id;
        let doc = StudioDocument::from_studio(studio);
        let json = match doc.to_json_pretty() {
            Ok(json) => json,
            Err(err) => {
                return self.finish_studio3d_save(tab_id, saved_state_id, Err(err));
            }
        };
        studio.saving_setup = doc.setup;
        let existing_path = (!force_save_as)
            .then(|| studio.saved_path.clone())
            .flatten();
        let default_name = suggested_name
            .unwrap_or_else(|| super::native_studio_name(&safe_stem(&studio.structure.name)));
        let other_paths = self.open_file_paths();
        self.file_io.saving = true;
        self.file_io.saving_tab = Some(tab_id);
        Task::perform(
            async move {
                let path = if let Some(p) = existing_path {
                    p
                } else {
                    let handle = rfd::AsyncFileDialog::new()
                        .set_title("Save 3D structure and input setup")
                        .set_file_name(&default_name)
                        .add_filter("ReShiki 3D Studio", &["rsk3d"])
                        .save_file()
                        .await;
                    let Some(file) = handle else {
                        return Action::SavedStudioDoc(tab_id, saved_state_id, Ok(None));
                    };
                    file.path().to_path_buf()
                };
                if let Some((owner, _)) = other_paths
                    .into_iter()
                    .find(|(id, p)| *id != tab_id && crate::session::same_file(p, &path))
                {
                    return Action::StudioSaveConflict(tab_id, owner);
                }
                let saved =
                    reshiki::storage::write_saved(&path, json.as_bytes()).map(|()| Some(path));
                Action::SavedStudioDoc(tab_id, saved_state_id, saved)
            },
            Message::Studio3d,
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(in crate::app) fn save_studio3d_document(
        &mut self,
        force_save_as: bool,
        suggested_name: Option<String>,
    ) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let saved_state_id = studio.state_id;
        let doc = StudioDocument::from_studio(studio);
        let json = match doc.to_json_pretty() {
            Ok(json) => json,
            Err(err) => {
                return self.finish_studio3d_save(tab_id, saved_state_id, Err(err));
            }
        };
        studio.saving_setup = doc.setup;
        let path = (!force_save_as)
            .then(|| studio.saved_path.clone())
            .flatten()
            .unwrap_or_else(|| {
                PathBuf::from(suggested_name.unwrap_or_else(|| {
                    super::native_studio_name(&safe_stem(&studio.structure.name))
                }))
            });
        let res = crate::app::files::write(&path, json.as_bytes()).map(|()| Some(path));
        self.finish_studio3d_save(tab_id, saved_state_id, res)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn write_bundle(parent: &Path, stem: &str, files: &[GeneratedFile]) -> Result<PathBuf, String> {
    // A fresh directory protects prior jobs. TempDir cleans up partial writes.
    let job = tempfile::Builder::new()
        .prefix(&format!("{stem}-inputs-"))
        .tempdir_in(parent)
        .map_err(|e| format!("Could not create calculation folder: {e}"))?;
    for file in files {
        reshiki::storage::write_saved(&job.path().join(&file.name), file.text.as_bytes())?;
    }
    Ok(job.keep())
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
        legacy.as_object_mut().unwrap().remove("setup");
        let opened = StudioDocument::from_json(&legacy.to_string())
            .unwrap()
            .into_studio();
        assert_eq!(opened.input, InputConfig::default());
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
        let _ = app.finish_studio3d_save(tab, id, Ok(Some("delayed.rsk3d".into())));
        assert!(app.dirty());
        let _ = app.studio3d_action(Action::SetInputFormat(InputFormat::Orca));
        assert!(!app.dirty());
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
    fn vasp_bundle_preserves_prior_jobs_and_downloads_all_files() {
        use std::io::{Cursor, Read};
        let input = InputConfig {
            format: InputFormat::Vasp,
            ..InputConfig::default()
        };
        let mut files = generate_files(
            &Structure::preset(Preset::NaCl),
            &input,
            &ComputeConfig::default(),
        )
        .unwrap();
        let parent = tempfile::tempdir().unwrap();
        let old = parent.path().join("POSCAR");
        std::fs::write(&old, "prior job").unwrap();
        let first = write_bundle(parent.path(), "salt", &files).unwrap();
        let second = write_bundle(parent.path(), "salt", &files).unwrap();
        assert_ne!(first, second);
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
            assert_eq!(
                std::fs::read_to_string(first.join(&file.name)).unwrap(),
                text
            );
        }
        files[1].name = "missing/INCAR".into();
        assert!(write_bundle(parent.path(), "salt", &files).is_err());
        assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 3);
        assert_eq!(std::fs::read_to_string(old).unwrap(), "prior job");
    }
}
