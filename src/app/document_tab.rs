//! Per-document state. `App` keeps the active tab inline as `App::tab`; everything
//! else on `App` is app-wide (tool, settings, libraries, chrome, dialogs).
use super::{
    arcs, arrows, atom_labels, atom_text, autosave, document_styles, graphics, inline_text,
    inspector, joining, key_object, label_refresh, molecule_shortcuts, naming, numeric_transforms,
    pages, pictures, reaction_mapping, reactions, typography,
};
use crate::canvas::Camera;
use crate::session::Binding;
use reshiki::{
    document::{Document, History, Point, TextboxBackground},
    engine::Analysis,
    graphics::{BracketSides, GraphicStyle},
    recovery::Recovery,
};
use std::path::PathBuf;

/// Names a tab for the lifetime of the window; results of work started in a
/// tab carry it, so they can never land in another tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub(super) u64);

pub(super) struct DocumentTab {
    pub(super) id: TabId,
    /// Whether this tab had unsaved changes when it last left the front.
    pub(super) edited: bool,
    /// Parked status; the current tab uses `App::status` and `App::error`.
    pub(super) status: String,
    pub(super) error: bool,
    // Document, history and file identity.
    pub(super) doc: Document,
    pub(super) saved: Document,
    /// [`Self::dirty`] as views showed it, at this revision and file epoch.
    /// Retain across pointer and camera motion. Previews and background
    /// labels can change the drawing without changing the revision.
    unsaved: std::cell::Cell<Option<((u64, u64), bool)>>,
    pub(super) history: History,
    pub(super) revision: u64,
    pub(super) file_epoch: u64,
    pub(super) recent_molecules: molecule_shortcuts::Recent,
    pub(super) path: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) disk: Option<super::files::watch::State>,
    /// Save keeps a ChemDraw or MOL file's format: the answer to the question
    /// the first Save asks, or a Save as in that format.
    pub(super) keep_format: bool,
    /// What a save in ChemDraw format loses from the ChemDraw file this tab
    /// opened; the first Save says so.
    pub(super) chemdraw_loss: reshiki::formats::ChemdrawLoss,
    /// Browser file identity; imports keep it too, but only native drawings
    /// with a path can save back through it.
    #[cfg(target_arch = "wasm32")]
    pub(super) file_handle: Option<wasm_bindgen::JsValue>,
    pub(super) office: Option<Binding>,
    /// Display name for an unsaved drawing, never a save destination.
    pub(super) untitled_name: Option<String>,
    /// Name on the other side of the first Studio placement's undo or redo.
    pub(super) studio_placement_name: Option<(reshiki::document::SnapshotId, Option<String>)>,
    // Selection and view.
    pub(super) selected: Vec<u64>,
    /// A pointer-picked bond and file epoch; endpoints still move and style.
    pub(super) selected_bond: Option<((u64, u64), u64)>,
    /// A separately selected Both-mode frame, identified by a linked atom and
    /// this file epoch. `selected` keeps its source scope for model/results UI.
    pub(super) selected_model_view: Option<(u64, u64)>,
    /// The transient "align to key object" designation; never persisted and
    /// never its own undo step.
    pub(super) key_object: key_object::State,
    pub(super) hover: Option<(Point, u64)>,
    pub(super) keyboard_drawing: reshiki::keyboard_drawing::State,
    /// Keyboard Connect for equipment, in progress in this drawing.
    pub(super) connect: Option<super::equipment::Connect>,
    pub(super) camera: Camera,
    pub(super) fit_to_view: bool,
    pub(super) pages: pages::State,
    // In-progress edits and previews.
    pub(super) inline_text: Option<inline_text::State>,
    pub(super) atom_text: Option<atom_text::State>,
    pub(super) joining: Option<joining::State>,
    pub(super) equipment_authoring: Option<super::equipment_authoring::State>,
    pub(super) tube_bend: Option<super::equipment::bend::State>,
    pub(super) tube_bend_serial: u64,
    /// The revision, piece and parameter an equipment slider drag has
    /// reached, and what it let go of; the drag is one Undo step until
    /// release or any other commit.
    pub(super) piece_sliding: Option<(u64, u64, String, String)>,
    pub(super) piece_lengths: Vec<super::equipment::CutLengthDraft>,
    pub(super) erase_stroke: bool,
    pub(super) erase_committed: bool,
    pub(super) cleanup_serial: u64,
    pub(super) optimization: Option<super::optimization::Session>,
    pub(super) optimization_serial: u64,
    pub(super) model_job: Option<super::models3d::Job>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) seeded_model_job: Option<super::models3d::refine::SeededJob>,
    pub(super) model_failure: Option<super::models3d::ModelFailure>,
    pub(super) model_serial: u64,
    /// Only expose the memoized selection during the immutable view pass.
    pub(super) view_selection: std::cell::RefCell<Option<Box<super::models3d::ViewSelection>>>,
    pub(super) last_selection: std::cell::Cell<Option<Box<super::models3d::ViewSelection>>>,
    pub(super) model_stale: std::cell::RefCell<super::models3d::StaleCache>,
    pub(super) export_source: std::cell::RefCell<Option<super::figure_export::SourceHint>>,
    /// The revision, model and slider a 3D-model slider drag has reached;
    /// the drag is one Undo step until release, another slider or any other
    /// commit.
    pub(super) model_sliding:
        Option<(u64, usize, std::mem::Discriminant<super::models3d::Setting>)>,
    /// The model (by an atom) whose 2D → 3D morph is playing, and its start,
    /// for the drawing state it started in.
    pub(super) model_morph: Option<(super::models3d::Key, u64, iced::time::Instant)>,
    // Derived chemistry and in-flight work.
    pub(super) analysis: Option<Analysis>,
    pub(super) busy: bool,
    pub(super) engine_job: Option<super::engine_jobs::Pending>,
    pub(super) engine_serial: u64,
    pub(super) clipboard_busy: bool,
    /// Files being chosen or read to import into this drawing, before the
    /// import itself makes it `busy`; see `App::begin_read`.
    pub(super) reading_files: usize,
    pub(super) labels_dirty: bool,
    pub(super) label_refresh: label_refresh::State,
    /// Counts computed-label writes that need not bump revision; keys the
    /// mapping thumbnail and an agent edit's snapshot.
    pub(super) label_generation: u64,
    /// Receipts of agent edits to this drawing, for retries.
    #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
    pub(super) agent_receipts: super::agent::Receipts,
    pub(super) chemistry_notice: Option<String>,
    pub(super) stereo_notes: Vec<reshiki::chemistry::stereo_lint::Note>,
    /// A finding's atoms pulsing on the canvas, and when the pulse began.
    pub(super) pulse: Option<(Vec<u64>, iced::time::Instant)>,
    pub(super) reactions: reactions::State,
    pub(super) naming: naming::State,
    pub(super) mapping: reaction_mapping::State,
    // Current styles and inputs: follow the selection and the document's drawing style.
    pub(super) bond_drawing: reshiki::chains::BondDrawing,
    pub(super) chain_drawing: reshiki::chains::ChainDrawing,
    pub(super) drawing_length_input: String,
    pub(super) rear_opacity_draft: Option<super::depth_appearance::Draft>,
    pub(super) chain_atoms_input: String,
    pub(super) chain_angle_input: String,
    pub(super) arc_editor: arcs::Editor,
    pub(super) graphic_style: GraphicStyle,
    pub(super) tlc: super::tlc::State,
    pub(super) ir_figure: super::ir_figure::State,
    pub(super) path_point: Option<(u64, usize)>,
    pub(super) orbital_phase: reshiki::scientific::Phase,
    pub(super) phase_flipped: bool,
    pub(super) attach_symbols: bool,
    pub(super) snap_orbitals: bool,
    pub(super) graphic_width_input: String,
    pub(super) graphic_corner_input: String,
    pub(super) graphic_opacity_input: String,
    pub(super) graphic_gradient_input: String,
    pub(super) graphic_angle_input: String,
    pub(super) path_head_inputs: [String; 3],
    pub(super) graphic_stroke_input: String,
    pub(super) graphic_fill_input: String,
    pub(super) graphic_color_errors: super::graphics::ColorErrors,
    /// The armed style-panel eyedropper: the pane and the stroke, fill, or
    /// stroke-settings target waiting for the next click on the drawing to
    /// sample from it.
    pub(super) color_pick: Option<super::color_pick::Pick>,
    pub(super) bracket_sides: BracketSides,
    pub(super) bracket_superscript: graphics::Superscript,
    pub(super) bracket_superscript_input: String,
    pub(super) panel_titles: Vec<String>,
    pub(super) panel_dividers: Vec<String>,
    pub(super) layout_gutter: String,
    pub(super) layout_columns: String,
    pub(super) cycle_inputs: super::cycles::Inputs,
    pub(super) table_inputs: super::tables::Inputs,
    pub(super) arrow_style: reshiki::arrows::Preset,
    pub(super) arrows: arrows::State,
    pub(super) caption: String,
    pub(super) caption_editor: iced::widget::text_editor::Content,
    pub(super) caption_format: reshiki::typography::TextFormat,
    pub(super) caption_target: Option<u64>,
    pub(super) font_size_input: String,
    pub(super) text_color_input: String,
    pub(super) color_scope: typography::ColorScope,
    pub(super) text_width_input: String,
    // The text panel's background box: the first selected caption's current
    // background, with the controls' typed drafts beside it.
    pub(super) text_background: TextboxBackground,
    pub(super) text_background_width_input: String,
    pub(super) text_background_stroke_input: String,
    pub(super) text_background_fill_input: String,
    pub(super) text_background_padding_input: String,
    pub(super) text_background_opacity_input: String,
    pub(super) text_background_gradient_input: String,
    pub(super) text_background_angle_input: String,
    pub(super) text_background_corner_input: String,
    pub(super) text_background_color_errors: graphics::ColorErrors,
    pub(super) arrow_label_gap_input: String,
    pub(super) arrow_label_gap_edited: bool,
    pub(super) bond_color_input: String,
    pub(super) isotope: String,
    pub(super) labels: atom_labels::State,
    pub(super) pictures: pictures::State,
    pub(super) numeric_transforms: numeric_transforms::State,
    pub(super) nmr: super::nmr::State,
    pub(super) xtb: super::xtb::State,
    pub(super) styles: document_styles::State,
    pub(super) inspector_ui: inspector::State,
    // This document's recovery draft.
    pub(super) recovery: Option<Recovery>,
    pub(super) autosave: autosave::State,
    pub(super) autosaved_revision: Option<u64>,
    pub(super) autosave_status: String,
    /// When set, this tab is an independent ReShiki 3D Studio tab.
    pub(super) studio3d: Option<Box<super::studio3d::Studio>>,
}

impl DocumentTab {
    pub(super) fn detach_office(&mut self) {
        if let Some(binding) = self.office.take() {
            binding.finish();
        }
    }

    /// The pointer-picked bond while it is still the whole selection and
    /// still in this drawing.
    pub(super) fn picked_bond(&self) -> Option<(u64, u64)> {
        self.selected_bond.and_then(|((a, b), epoch)| {
            (epoch == self.file_epoch
                && matches!(self.selected.as_slice(), [x, y] if (*x == a && *y == b) || (*x == b && *y == a))
                && self.doc.bond_between(a, b).is_some())
            .then_some((a, b))
        })
    }

    pub(super) fn drawing_edit_active(&self) -> bool {
        self.equipment_authoring.is_some()
            || self.joining.is_some()
            || self.optimization.is_some()
            || self.inline_text.is_some()
            || self.atom_text.is_some()
    }

    pub(super) fn new(
        recovery: Option<Recovery>,
        canvas_theme: reshiki::canvas_theme::CanvasTheme,
    ) -> Self {
        let doc = Document {
            canvas_theme,
            ..Default::default()
        };
        Self {
            id: TabId(0),
            edited: false,
            status: super::READY.into(),
            error: false,
            saved: doc.clone(),
            doc,
            unsaved: Default::default(),
            history: History::default(),
            revision: 0,
            file_epoch: 0,
            #[cfg(not(target_arch = "wasm32"))]
            disk: None,
            recent_molecules: Default::default(),
            path: None,
            keep_format: false,
            chemdraw_loss: Default::default(),
            #[cfg(target_arch = "wasm32")]
            file_handle: None,
            office: None,
            untitled_name: None,
            studio_placement_name: None,
            selected: vec![],
            selected_bond: None,
            selected_model_view: None,
            key_object: Default::default(),
            hover: None,
            keyboard_drawing: Default::default(),
            connect: None,
            camera: Camera::default(),
            fit_to_view: false,
            pages: pages::State::default(),
            inline_text: None,
            atom_text: None,
            joining: None,
            equipment_authoring: None,
            tube_bend: None,
            tube_bend_serial: 0,
            piece_sliding: None,
            piece_lengths: Vec::new(),
            erase_stroke: false,
            erase_committed: false,
            cleanup_serial: 0,
            optimization: None,
            optimization_serial: 0,
            model_job: None,
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            seeded_model_job: None,
            model_failure: None,
            model_serial: 0,
            view_selection: Default::default(),
            last_selection: Default::default(),
            model_stale: Default::default(),
            export_source: Default::default(),
            model_sliding: None,
            model_morph: None,
            analysis: None,
            busy: false,
            engine_job: None,
            engine_serial: 0,
            clipboard_busy: false,
            reading_files: 0,
            labels_dirty: false,
            label_refresh: Default::default(),
            label_generation: 0,
            #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
            agent_receipts: Default::default(),
            chemistry_notice: None,
            stereo_notes: vec![],
            pulse: None,
            reactions: Default::default(),
            naming: Default::default(),
            mapping: Default::default(),
            bond_drawing: Default::default(),
            chain_drawing: Default::default(),
            drawing_length_input: reshiki::style::DEFAULT.bond_length_pt.to_string(),
            rear_opacity_draft: None,
            chain_atoms_input: String::new(),
            chain_angle_input: "120".into(),
            arc_editor: arcs::Editor::default(),
            graphic_style: GraphicStyle::default(),
            color_pick: None,
            path_point: None,
            orbital_phase: Default::default(),
            phase_flipped: false,
            attach_symbols: true,
            snap_orbitals: true,
            graphic_width_input: "0.6".into(),
            tlc: Default::default(),
            ir_figure: Default::default(),
            graphic_corner_input: String::new(),
            graphic_opacity_input: "100".into(),
            graphic_gradient_input: "#FFFFFF".into(),
            graphic_angle_input: "90".into(),
            path_head_inputs: graphics::HeadField::ALL
                .map(|field| field.get(&Default::default()).to_string()),
            graphic_stroke_input: "#000000".into(),
            graphic_fill_input: String::new(),
            graphic_color_errors: super::graphics::ColorErrors::default(),
            bracket_sides: BracketSides::Both,
            bracket_superscript: Default::default(),
            bracket_superscript_input: String::new(),
            panel_titles: Vec::new(),
            panel_dividers: Vec::new(),
            layout_gutter: String::new(),
            layout_columns: "2".into(),
            cycle_inputs: Default::default(),
            table_inputs: Default::default(),
            arrow_style: Default::default(),
            arrows: Default::default(),
            caption: "Reaction conditions".into(),
            caption_editor: iced::widget::text_editor::Content::with_text("Reaction conditions"),
            caption_format: Default::default(),
            caption_target: None,
            font_size_input: "10".into(),
            text_color_input: "#000000".into(),
            color_scope: Default::default(),
            text_width_input: String::new(),
            text_background: Default::default(),
            text_background_width_input: "0".into(),
            text_background_stroke_input: String::new(),
            text_background_fill_input: String::new(),
            text_background_padding_input: "0".into(),
            text_background_opacity_input: "100".into(),
            text_background_gradient_input: "#FFFFFF".into(),
            text_background_angle_input: "90".into(),
            text_background_corner_input: String::new(),
            text_background_color_errors: graphics::ColorErrors::default(),
            arrow_label_gap_input: String::new(),
            arrow_label_gap_edited: false,
            bond_color_input: "#000000".into(),
            isotope: String::new(),
            labels: Default::default(),
            pictures: pictures::State::default(),
            numeric_transforms: numeric_transforms::State::default(),
            nmr: super::nmr::State::default(),
            xtb: super::xtb::State::default(),
            styles: Default::default(),
            inspector_ui: inspector::State::default(),
            recovery,
            autosave: autosave::State::default(),
            autosaved_revision: None,
            autosave_status: String::new(),
            studio3d: None,
        }
    }

    /// The displayed file identity. A Studio tab owns its path separately
    /// from the drawing save machinery.
    pub(super) fn display_path(&self) -> Option<&std::path::Path> {
        match &self.studio3d {
            Some(studio) => studio.saved_path().map(PathBuf::as_path),
            None => self.path.as_deref(),
        }
    }

    pub(super) fn name(&self) -> String {
        self.display_path()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                self.untitled_name
                    .as_deref()
                    .or_else(|| self.studio3d.as_ref().map(|studio| studio.title_name()))
                    .unwrap_or("Untitled")
                    .to_owned()
            })
    }

    /// The name on the tab: a ChemDraw or MOL file shows its format, as in
    /// "aspirin · MOL".
    pub(super) fn label(&self) -> String {
        match self.path.as_deref().and_then(super::files::kept_format) {
            Some(format) => format!(
                "{} · {}",
                self.path
                    .as_ref()
                    .and_then(|path| path.file_stem())
                    .unwrap_or_default()
                    .to_string_lossy(),
                format.to_uppercase()
            ),
            None => self.name(),
        }
    }

    pub(super) fn dirty(&self) -> bool {
        if let Some(studio) = &self.studio3d {
            return studio.is_dirty();
        }
        self.inline_changed() || !super::same_drawing(&self.doc, &self.saved)
    }

    /// Views and subscriptions share one comparison until an update can
    /// edit the drawing. Never query this in the middle of an edit.
    pub(super) fn shown_dirty(&self) -> bool {
        let key = (self.revision, self.file_epoch);
        if let Some((cached, dirty)) = self.unsaved.get()
            && cached == key
        {
            debug_assert_eq!(
                dirty,
                self.dirty(),
                "the drawing changed since it was shown"
            );
            return dirty;
        }
        let dirty = self.dirty();
        self.unsaved.set(Some((key, dirty)));
        dirty
    }

    /// Drops the remembered answer once an update may have changed `doc`.
    pub(super) fn forget_unsaved(&self) {
        self.unsaved.set(None);
    }

    /// Records `saved` as the drawing's saved state.
    pub(super) fn mark_saved(&mut self, mut saved: Document) {
        for volume in self
            .doc
            .models
            .iter()
            .filter_map(|model| model.volume.as_ref())
            .filter(|volume| volume.computed_only() && !volume.fields.is_empty())
        {
            saved.restore_esp_fields(volume);
        }
        self.saved = saved;
        self.forget_unsaved();
    }

    /// An unchanged empty Untitled drawing with nothing in progress, which New,
    /// Open and Restore take over instead of adding a tab.
    pub(super) fn reusable(&self) -> bool {
        self.path.is_none()
            && self.office.is_none()
            && self.untitled_name.is_none()
            && self.doc.all_ids().is_empty()
            && !self.history.can_undo()
            && !self.history.can_redo()
            && !self.dirty()
            && !self.busy
            && !self.clipboard_busy
            && !self.naming.is_pending()
            && !self.mapping.is_pending()
            && !self.nmr.is_pending()
            && self.optimization.is_none()
            && self.inline_text.is_none()
            && self.atom_text.is_none()
            && self.joining.is_none()
            && self.pictures.active.is_none()
            && self.studio3d.is_none()
    }

    /// An unchanged empty 3D Studio tab with nothing in progress, which clicking
    /// the 3D header toggle replaces back into a blank 2D drawing tab.
    pub(super) fn reusable_studio3d(&self) -> bool {
        self.reading_files == 0
            && self.path.is_none()
            && self.office.is_none()
            && self.untitled_name.is_none()
            && self.studio3d.as_ref().is_some_and(|s| s.is_blank())
    }
}

#[cfg(test)]
mod tests;
