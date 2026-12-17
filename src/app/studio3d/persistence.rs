//! Studio document ownership, recovery, coordinate imports and input file exports.
#[cfg(not(target_arch = "wasm32"))]
use super::Action;
use super::{
    App, Camera3d, ComputeResult, ComputeTask, InspectorPage, Message, Structure, Studio,
    StudioDocument, TabId, compute::TrajectoryFrame, is_studio3d_path, plural,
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
pub(super) fn prepare_import(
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
        let mut studio = Studio::new(None, doc.structure, None, None, doc.repeat);
        studio.copy_opacity = doc.copy_opacity;
        studio.show_cell = doc.show_cell;
        studio.show_polyhedra = doc.show_polyhedra;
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
        match result {
            Ok(Some(path)) => {
                let mut tab_clean = false;
                if let Some(studio) = self.studio3d_for_tab_mut(tab_id) {
                    studio.saved_path = Some(path.clone());
                    studio.saved_state_id = saved_state_id;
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
        let mut studio = Studio::new(None, doc.structure, None, None, doc.repeat);
        studio.copy_opacity = doc.copy_opacity;
        studio.show_cell = doc.show_cell;
        studio.show_polyhedra = doc.show_polyhedra;
        studio.saved_path = Some(path.clone());
        studio.mark_saved();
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

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn pick_studio3d_import(&mut self) -> Task<Message> {
        let tab_id = self.tab.id;
        if let Some(studio) = &mut self.tab.studio3d {
            studio.pending_imports = studio.pending_imports.saturating_add(1);
        }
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

    #[cfg(target_arch = "wasm32")]
    pub(super) fn pick_studio3d_import(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "File import dialog is desktop-only in this POC".into();
        }
        Task::none()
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
            studio.pending_imports = studio.pending_imports.saturating_sub(1);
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
        match studio.generated_input_files() {
            Ok(files) => {
                let idx = studio.input.active_file.min(files.len().saturating_sub(1));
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

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn save_studio3d_input(&mut self) -> Task<Message> {
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let Ok(files) = studio.generated_input_files() else {
            return Task::none();
        };
        let idx = studio.input.active_file.min(files.len().saturating_sub(1));
        let Some(active) = files.get(idx).cloned() else {
            return Task::none();
        };
        Task::perform(
            async move {
                let handle = rfd::AsyncFileDialog::new()
                    .set_title("Save Calculation Input")
                    .set_file_name(&active.name)
                    .save_file()
                    .await;
                let Some(file) = handle else {
                    return Ok(None);
                };
                let path = file.path().to_path_buf();
                reshiki::storage::write_saved(&path, active.text.as_bytes())?;
                Ok(Some(path))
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
    pub(super) fn save_studio3d_input(&mut self) -> Task<Message> {
        self.copy_studio3d_input()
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
        self.copy_studio3d_input()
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
        self.end_studio_gesture();
        let studio = self.tab.studio3d.as_ref()?;
        Some((
            self.tab.id,
            studio.state_id,
            StudioDocument::from_studio(studio).to_json_pretty(),
        ))
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn save_studio3d_document(&mut self, force_save_as: bool) -> Task<Message> {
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
        let other_paths: Vec<_> = self
            .tabs
            .background
            .iter()
            .filter_map(|tab| tab.studio3d.as_ref()?.saved_path().cloned())
            .collect();
        let default_name = Self::studio3d_default_filename(&studio.structure.name);
        self.file_io.saving = true;
        self.file_io.saving_tab = Some(tab_id);
        Task::perform(
            async move {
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
                        return Err("Use .rsk3d or .rsk3d.json for a 3D Studio document.".into());
                    }
                    path
                };
                if other_paths
                    .iter()
                    .any(|p| crate::session::same_file(p, &path))
                {
                    return Err(
                        "This file is open in another Studio tab. Choose a different name.".into(),
                    );
                }
                reshiki::storage::write_saved(&path, json.as_bytes())?;
                Ok(Some(path))
            },
            move |res| Message::Studio3d(Action::SavedStudioDoc(tab_id, saved_state_id, res)),
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn save_studio3d_document(&mut self, _force_save_as: bool) -> Task<Message> {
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
        let path = studio.saved_path.clone().unwrap_or_else(|| {
            PathBuf::from(Self::studio3d_default_filename(&studio.structure.name))
        });
        let res = crate::app::files::write(&path, json.as_bytes()).map(|()| Some(path));
        self.finish_studio3d_save(tab_id, saved_state_id, res)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn pick_reference_overlay_import(&mut self) -> Task<Message> {
        let tab_id = self.tab.id;
        if let Some(studio) = &mut self.tab.studio3d {
            studio.pending_imports = studio.pending_imports.saturating_add(1);
        }
        Task::perform(
            async move {
                let mut files = crate::app::files::pick(
                    "Open Reference Structure for Overlay",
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
                    Box::new(Message::Studio3d(Action::ImportedReferenceOverlay(
                        tab_id, res,
                    ))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn pick_reference_overlay_import(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "Reference file import is desktop-only".into();
        }
        Task::none()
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
                Ok(Some(StudioImport::Native(path, text))) => {
                    let label = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("reference.rsk3d")
                        .to_owned();
                    serde_json::from_str::<StudioDocument>(&text)
                        .map(|doc| (label, doc.structure))
                        .map_err(|e| format!("Invalid .rsk3d document: {e}"))
                }
                Ok(Some(StudioImport::Coordinates(coords))) => {
                    Ok((coords.structure.name.clone(), coords.structure))
                }
                Ok(Some(StudioImport::Cif(_))) => {
                    Err("Load a Cartesian structure (.xyz, .pdb, .vasp, .rsk3d) for overlay comparison.".into())
                }
                Ok(None) => return,
                Err(err) => Err(err),
            };
            match imported {
                Ok((label, structure)) => {
                    studio.set_reference_overlay(Some(super::analyze::ReferenceOverlay {
                        label: label.clone(),
                        structure,
                    }));
                    studio.show_reference_overlay = true;
                    studio.status = format!("Loaded reference overlay: {label}");
                }
                Err(err) => {
                    studio.status = format!("Reference overlay load failed: {err}");
                }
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
            &studio.structure,
            studio.compute_result.as_ref(),
            studio.active_mode_for_export(),
            studio.camera,
            studio.render_style,
            studio.look,
            studio.show_bond_orders,
            studio.show_hydrogens,
            studio.show_cell,
            studio.repeat,
            studio.copy_opacity,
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
                let frames = spec.frame_coords.len();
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
                    Box::new(Message::Studio3d(Action::ExportedAnimation(tab_id, res))),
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
            &studio.structure,
            studio.compute_result.as_ref(),
            studio.active_mode_for_export(),
            studio.camera,
            studio.render_style,
            studio.look,
            studio.show_bond_orders,
            studio.show_hydrogens,
            studio.show_cell,
            studio.repeat,
            studio.copy_opacity,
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
                    Box::new(Message::Studio3d(Action::ExportedAnimation(tab_id, res))),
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

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn pick_neb_product_import(&mut self) -> Task<Message> {
        let tab_id = self.tab.id;
        if let Some(studio) = &mut self.tab.studio3d {
            studio.pending_imports = studio.pending_imports.saturating_add(1);
        }
        Task::perform(
            async move {
                let mut files = crate::app::files::pick(
                    "Open Product Structure for NEB / TS Path",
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
                    Box::new(Message::Studio3d(Action::ImportedNebProduct(tab_id, res))),
                )
            },
        )
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn pick_neb_product_import(&mut self) -> Task<Message> {
        if let Some(studio) = &mut self.tab.studio3d {
            studio.status = "Product file import is desktop-only".into();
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
                Ok(Some(StudioImport::Native(_path, text))) => {
                    serde_json::from_str::<StudioDocument>(&text)
                        .map(|doc| doc.structure)
                        .map_err(|e| format!("Invalid .rsk3d document: {e}"))
                }
                Ok(Some(StudioImport::Coordinates(coords))) => Ok(coords.structure),
                Ok(Some(StudioImport::Cif(_))) => Err(
                    "Load a Cartesian structure (.xyz, .pdb, .vasp, .rsk3d) as NEB product.".into(),
                ),
                Ok(None) => return,
                Err(err) => Err(err),
            };
            match imported {
                Ok(structure) => {
                    let n = structure.atoms.len();
                    studio.neb_product = Some(structure);
                    studio.invalidate_neb_path();
                    studio.status = format!("Loaded NEB product ({n} atoms)");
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
                    Box::new(Message::Studio3d(Action::ExportedAnimation(tab_id, res))),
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
                    Box::new(Message::Studio3d(Action::ExportedAnimation(tab_id, res))),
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
        let Some(studio) = &self.tab.studio3d else {
            return Task::none();
        };
        let tab_id = self.tab.id;
        let hpc = studio.hpc.clone();
        let input = studio.input.clone();
        let compute = studio.compute.clone();
        if matches!(
            input.format,
            super::input::InputFormat::Vasp | super::input::InputFormat::QuantumEspresso
        ) {
            if let Some(st) = &mut self.tab.studio3d {
                st.status = "VASP/QE need POTCAR/UPF files — use Export project…".into();
            }
            return Task::none();
        }
        if studio.batch_queue.is_empty()
            && studio.neb_input_mode
            && !matches!(
                input.format,
                super::input::InputFormat::Gaussian | super::input::InputFormat::Orca
            )
        {
            if let Some(st) = &mut self.tab.studio3d {
                st.status = "TS / NEB SSH submit supports Gaussian or ORCA only.".into();
            }
            return Task::none();
        }
        let single_files = if studio.batch_queue.is_empty() {
            match studio.generated_input_files() {
                Ok(files) if !files.is_empty() => Some(files),
                Ok(_) => {
                    if let Some(st) = &mut self.tab.studio3d {
                        st.status = "No input files to submit".into();
                    }
                    return Task::none();
                }
                Err(err) => {
                    if let Some(st) = &mut self.tab.studio3d {
                        st.status = format!("Input error: {err}");
                    }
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
        if let Some(st) = &mut self.tab.studio3d {
            st.status = format!(
                "Submitting {} to {}…",
                super::plural(job_count, "job", "jobs"),
                hpc.ssh_host
            );
        }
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
                        let script =
                            super::hpc::generate_hpc_script(&hpc, &input, "reshiki_job", &[target]);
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
                    Box::new(Message::Studio3d(Action::HpcCommandFinished(tab_id, res))),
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
                    Box::new(Message::Studio3d(Action::HpcCommandFinished(tab_id, res))),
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
fn write_input_bundle(folder: &Path, files: &[super::input::GeneratedFile]) -> Result<(), String> {
    // A folder picker never asks permission to replace individual files.
    let conflict = |name: &str| format!("{name} exists. Choose another folder.");
    for file in files {
        match folder.join(&file.name).symlink_metadata() {
            Ok(_) => return Err(conflict(&file.name)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not check {}. {e}", file.name)),
        }
    }
    // A different NEB image count changes the final POSCAR's name. Don't mix
    // geometries from two runs, even if the old INCAR was already moved.
    if files.iter().any(|file| file.name == "INCAR") {
        for entry in std::fs::read_dir(folder).map_err(|e| e.to_string())? {
            let name = entry.map_err(|e| e.to_string())?.file_name();
            let name = name.to_string_lossy();
            if name == "POSCAR"
                || name.strip_suffix("_POSCAR").is_some_and(|index| {
                    index.len() == 2 && index.bytes().all(|b| b.is_ascii_digit())
                })
            {
                return Err(conflict(&name));
            }
        }
    }
    for file in files {
        reshiki::storage::write_saved(&folder.join(&file.name), file.text.as_bytes())?;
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
mod tests {
    use super::super::input::{
        GeneratedFile, InputConfig, InputFormat, generate_files, generate_neb_files,
    };
    use super::super::structure::{Preset, Structure};
    use super::write_input_bundle;
    use std::fs;

    fn neb_bundle() -> Vec<GeneratedFile> {
        let reactant = Structure::preset(Preset::Silicon);
        let mut product = reactant.clone();
        product.atoms[1].xyz[0] += 0.2;
        let input = InputConfig {
            format: InputFormat::Vasp,
            ..Default::default()
        };
        generate_neb_files(&reactant, &product, None, &input, 9).unwrap()
    }

    #[test]
    fn bundle_checks_every_destination_and_old_endpoints_before_writing() {
        let files = neb_bundle();
        for name in ["INCAR", "00_POSCAR", "08_POSCAR", "06_POSCAR", "POSCAR"] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join(name);
            if name == "08_POSCAR" {
                fs::create_dir(&path).unwrap();
            } else {
                fs::write(&path, "previous run").unwrap();
            }
            let err = write_input_bundle(folder.path(), &files).unwrap_err();
            assert!(err.contains(name), "{err}");
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
            if name == "08_POSCAR" {
                assert!(path.is_dir());
            } else {
                assert_eq!(fs::read_to_string(path).unwrap(), "previous run");
            }
        }
    }

    #[test]
    fn bundle_leaves_a_previous_kpoint_grid_or_orca_product_intact() {
        let silicon = Structure::preset(Preset::Silicon);
        let vasp = generate_files(
            &silicon,
            &InputConfig {
                format: InputFormat::Vasp,
                ..Default::default()
            },
            &Default::default(),
        )
        .unwrap();
        let ethanol = Structure::preset(Preset::Ethanol);
        let mut product = ethanol.clone();
        product.atoms[1].xyz[0] += 0.25;
        let orca = generate_neb_files(
            &ethanol,
            &product,
            None,
            &InputConfig {
                format: InputFormat::Orca,
                ..Default::default()
            },
            9,
        )
        .unwrap();
        for (files, suffix) in [(&vasp, "KPOINTS"), (&orca, "_product.xyz")] {
            let folder = tempfile::tempdir().unwrap();
            let name = &files
                .iter()
                .find(|file| file.name.ends_with(suffix))
                .unwrap()
                .name;
            let path = folder.path().join(name);
            fs::write(&path, "keep").unwrap();
            let err = write_input_bundle(folder.path(), files).unwrap_err();
            assert!(err.contains(name), "{err}");
            assert_eq!(fs::read_to_string(path).unwrap(), "keep");
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        }
    }

    #[test]
    fn bundle_writes_the_previewed_files_beside_an_existing_potcar() {
        let folder = tempfile::tempdir().unwrap();
        let potcar = folder.path().join("POTCAR");
        fs::write(&potcar, "keep").unwrap();
        let files = neb_bundle();
        write_input_bundle(folder.path(), &files).unwrap();
        assert_eq!(fs::read_to_string(potcar).unwrap(), "keep");
        for file in files {
            assert_eq!(
                fs::read_to_string(folder.path().join(file.name)).unwrap(),
                file.text
            );
        }
    }
}
