//! Show a selected molecule as its 2D drawing, a 3D model or both (#386).
//!
//! A molecule without a model gets one from the geometry worker: one abortable
//! job per tab, whose result is dropped when the drawing changed meanwhile.
//! Each switch, including the one that adds the model, is one Undo step, and
//! so is each turn or resize of a model on the canvas.
use super::icons::{Glyph, Icon};
use super::widgets::{Fit, Segment, segmented};
use super::workspace::{accessible_command, control, error_text, muted_text};
use super::{App, Message, document_tab::TabId, inspector::Section, studio3d::EDIT_MODEL};
use crate::appearance::Model3dMethod;
use crate::branding::LITE;
use crate::canvas::Edit;
use iced::widget::{Space, canvas, column, row, slider, text};
use iced::{Alignment, Element, Length, Task};
use reshiki::calculation_model::{
    models_overlap, prepare_replacement,
    stages::{self, Build, Failure, Generated, UNNAMED_PARENT, radical_subject},
};
use reshiki::document::Document;
use reshiki::geometry::{self, Client, ForceField, ModelGeneration, Optimized, Prepared};
use reshiki::models3d::{
    self, Background, Display, Hydrogens, Labels, Layout, Look, Probability, Style,
};
use std::sync::Arc;

mod polyhedra;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(super) mod refine;
mod selection;
pub(in crate::app) mod thumbnail;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    tab: TabId,
    epoch: u64,
    revision: u64,
    serial: u64,
}

/// Shared by the canvas, inspector and menus while navigating the same selection.
/// Edit handlers always resolve against the live drawing, including mid-gesture.
#[derive(Default)]
pub(super) struct ViewSelection {
    pub(super) drawing: Option<(TabId, u64, u64)>,
    pub(super) selected: Vec<u64>,
    pub(super) model_view: Option<(u64, u64)>,
    pub(super) model: std::cell::OnceCell<Option<(Vec<u64>, Option<usize>)>>,
    pub(super) frame: std::cell::OnceCell<Option<u64>>,
    pub(super) summary: std::cell::OnceCell<String>,
    pub(super) contrast: std::cell::OnceCell<Vec<u64>>,
    pub(super) notice_anchor: std::cell::OnceCell<Option<reshiki::document::Point>>,
    pub(super) property_target: std::cell::OnceCell<Option<Vec<u64>>>,
    pub(super) selected_atoms: std::cell::OnceCell<Vec<u64>>,
    pub(super) chemical_atoms: std::cell::OnceCell<Vec<u64>>,
    pub(super) special_scope: std::cell::OnceCell<bool>,
}

#[cfg(test)]
thread_local! {
    static MODEL_SELECTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Chemistry preparation is too expensive to repeat while drawing the panels.
/// A tab's epoch distinguishes file loads that reuse a revision number.
#[derive(Default)]
pub(super) struct StaleCache {
    key: Option<(TabId, u64, u64)>,
    values: Vec<Option<bool>>,
    #[cfg(test)]
    comparisons: usize,
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Show(Display),
    /// A Structure button that moves to a different inspector page or section.
    ShowAndFocus(Display, &'static str),
    Update,
    Regenerate,
    /// Show as 2D, the drawing flattened from the model as it is turned now.
    Flatten,
    /// The layout used when switching back to 2D.
    Layout(Layout),
    Generated(Key, Result<Arc<Optimized>, String>),
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    Refined(Key, super::xtb::RunEvent),
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    SeededRefined(Key, super::xtb::RunEvent),
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    Cancel,
    /// The closed-shell parent's name for the radical model that the tab's
    /// (file epoch, model serial) built.
    ParentNamed((u64, u64), String),
    /// Change the selected model; each change is one Undo step, and a slider
    /// drag is one step until [`Action::SlideEnd`].
    Set(Setting),
    SlideEnd,
    /// The button of what is shown already: it keeps its selected look
    /// rather than looking disabled, and changes nothing.
    Unchanged,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Setting {
    Style(Style),
    Probability(Probability),
    MoleculeOnly(bool),
    IncludeSolvent(bool),
    Look(Look),
    Hydrogens(Hydrogens),
    Labels(Labels),
    Background(Background),
    DepthFade(f32),
    Perspective(f32),
    ResetView,
    /// Show a crystal's ion charges in its 2D drawing.
    Charges(bool),
    /// How many cells along a, b and c a crystal shows.
    Repeat([u8; 3]),
    /// The opacity of a crystal's boundary and repeat copies.
    CopyOpacity(f32),
    /// Turn a crystal to look along a lattice direction.
    LookAlong(models3d::Along),
    /// Show coordination polyhedra on a crystal's 3D model.
    Polyhedra(models3d::Polyhedra),
    /// Toggle an element as a coordination polyhedron center.
    PolyhedraCenter(&'static str),
    /// Reset coordination polyhedron centers to automatic defaults.
    PolyhedraDefaults,
}

/// The generation in flight; dropping it aborts the worker.
pub(crate) struct Job {
    /// The key the worker answers with; it never changes.
    pub(super) key: Key,
    /// The drawing state the result still applies to: `key` until switching
    /// another molecule's display moves it on.
    current: Key,
    display: Display,
    reaction: Option<u64>,
    build: Arc<Build>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    refining: Option<refine::Refining>,
    started: iced::time::Instant,
    _handle: iced::task::Handle,
}

// The UI job owns the immutable build while geometry and refinement tasks run.
impl std::ops::Deref for Job {
    type Target = Build;
    fn deref(&self) -> &Build {
        &self.build
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
impl Job {
    pub(super) fn is_rough(&self) -> bool {
        self.rough.is_some()
    }
}

pub(super) struct ModelFailure {
    epoch: u64,
    revision: u64,
    molecule: Vec<u64>,
    message: String,
    atom: Option<u64>,
}

impl App {
    pub(super) fn models3d_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Show(display) => self.show_model(display),
            Action::ShowAndFocus(display, label) => {
                let change = self.models3d_action(self.show_as(display));
                let focus =
                    reshiki::accessibility::FocusControl::new(format!("structure-show-{label}"));
                change.chain(iced::advanced::widget::operate(focus).discard())
            }
            Action::Update => self.regenerate_model(false),
            Action::Regenerate => self.regenerate_model(true),
            Action::Set(setting) => {
                self.set_model(setting);
                Task::none()
            }
            Action::SlideEnd => {
                self.tab.model_sliding = None;
                Task::none()
            }
            Action::Unchanged => Task::none(),
            Action::Flatten => {
                self.flatten_model();
                Task::none()
            }
            Action::Layout(layout) => {
                if let Some((_, Some(index))) = self.selected_model() {
                    if layout == Layout::View && self.model_stale(index) {
                        self.status = "Update the model first".into();
                        self.error = false;
                        return Task::none();
                    }
                    let before = self.tab.doc.clone();
                    let was_projected = before
                        .models
                        .get(index)
                        .is_some_and(|model| model.layout == Layout::View);
                    let drawn = before
                        .models
                        .get(index)
                        .filter(|model| {
                            model.layout == Layout::Original
                                && layout == Layout::View
                                && model.drawn.is_some()
                        })
                        .map(|model| models3d::Drawn::of(&before, model));
                    if let Some(model) = self.tab.doc.models.get_mut(index) {
                        model.layout = layout;
                        if let Some(drawn) = drawn {
                            // Original is the editable drawing, so its cached
                            // snapshot must include edits since conversion.
                            model.drawn = Some(drawn);
                        }
                    }
                    // Original drawing always means the drawn layout is in
                    // place, so a flattened drawing comes back in this step.
                    let restored = was_projected
                        && layout == Layout::Original
                        && models3d::restore_drawing(&mut self.tab.doc, index);
                    if self.tab.doc != before {
                        self.commit_model(before, false);
                        if restored && !self.error {
                            self.status = "Original 2D drawing restored".into();
                        }
                    }
                }
                Task::none()
            }
            Action::ParentNamed(model, name) => {
                // Only while the status still describes that model.
                if model == (self.tab.file_epoch, self.tab.model_serial)
                    && self.tab.model_job.is_none()
                {
                    self.status = self.status.replacen(UNNAMED_PARENT, &name, 1);
                }
                Task::none()
            }
            Action::Generated(key, result) => self.model_generated(key, result),
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Action::Refined(key, event) => self.model_refined(key, event),
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Action::SeededRefined(key, event) => self.seeded_model_refined(key, event),
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Action::Cancel => {
                self.cancel_model_generation();
                Task::none()
            }
        }
    }

    /// Apply a finished generation; a radical model's parent is named after.
    fn model_generated(
        &mut self,
        key: Key,
        result: Result<Arc<Optimized>, String>,
    ) -> Task<Message> {
        let Some(job) = self.tab.model_job.take_if(|job| job.key == key) else {
            return Task::none();
        };
        if let Some(reason) = self.xtb_model_refused(key) {
            return self.xtb_model_finished(key, Some(reason));
        }
        if let Err(reason) = self.model_job_applies(&job) {
            return self.xtb_model_finished(key, Some(reason));
        }
        let generated = result.map_err(Failure::other).and_then(|optimized| {
            job.generated(&self.tab.doc, &optimized)
                .map(|model| (model, optimized.force_field))
        });
        let named = match generated {
            Ok((Generated::Model(model), field)) => self.model_succeeded(&job, model, field, None),
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Ok((Generated::Refine(Some(refinement)), _)) => {
                return self.start_model_refinement(job, refinement);
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Ok((Generated::Refine(None), _)) => {
                self.record_model_failure(vec![], Failure::no_atoms_to_refine());
                return self.xtb_model_finished(key, None);
            }
            Err(failure) => {
                self.record_model_failure(job.prepared.ids().to_vec(), failure);
                Task::none()
            }
        };
        Task::batch([named, self.xtb_model_finished(key, None)])
    }

    fn model_job_applies(&mut self, job: &Job) -> Result<(), &'static str> {
        // A preview or label editor owns the drawing; adding a model
        // under it would cancel or outdate it.
        let reason = if job.current != self.model_key() {
            self.status = "Drawing changed · 3D model not applied".into();
            "Drawing changed"
        } else if self.tab.drawing_edit_active() {
            self.status = "3D model not applied · Choose 3D again after this edit".into();
            "Finish the current edit, then run again"
        } else {
            return Ok(());
        };
        self.error = false;
        Err(reason)
    }

    fn model_succeeded(
        &mut self,
        job: &Job,
        mut model: models3d::Model3d,
        field: ForceField,
        refinement: Option<String>,
    ) -> Task<Message> {
        let ids = job.prepared.ids();
        self.tab
            .model_failure
            .take_if(|failure| failure.molecule.iter().any(|id| ids.contains(id)));
        job.finish(&mut model, field, refinement);
        let name_parent = !job.prepared.radicals().is_empty();
        let notes = model.notes.clone();
        if job.reaction.is_some() {
            let model = job.stage(&self.tab.doc, model);
            self.xtb_stage_model(job.key, model);
        } else if let Some(index) = job.target {
            self.replace_model(index, model);
        } else {
            self.add_model(model, job.display);
        }
        if !self.error {
            for note in &notes {
                self.status.push_str(" · ");
                self.status.push_str(note);
            }
            if name_parent {
                return self.name_parent(&job.prepared);
            }
        }
        Task::none()
    }

    fn model_key(&self) -> Key {
        Key {
            tab: self.tab.id,
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            serial: self.tab.model_serial,
        }
    }

    /// Show why a 3D start failed: status, a red ring on the named atom and
    /// the Structure section with the next step.
    fn record_model_failure(&mut self, molecule: Vec<u64>, failure: Failure) {
        let failure = ModelFailure {
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            molecule,
            message: failure.message,
            atom: failure.atom,
        };
        // The selection stays, so Properties keeps the Structure section.
        if let Some(atom) = failure.atom {
            if let Some((lo, hi)) = reshiki::scene::selection_bounds(&self.tab.doc, &[atom]) {
                self.reveal_if_clipped(lo, hi);
            }
            self.tab.pulse = Some((vec![atom], iced::time::Instant::now()));
        }
        self.status = failure.message.clone();
        self.error = true;
        self.tab.model_failure = Some(failure);
    }

    /// The current failure, if the drawing has not changed since.
    fn current_failure(&self) -> Option<&ModelFailure> {
        self.tab.model_failure.as_ref().filter(|failure| {
            failure.epoch == self.tab.file_epoch && failure.revision == self.tab.revision
        })
    }

    /// The atom a current 3D build failure names, ringed on the canvas.
    pub(super) fn model_failure_atom(&self) -> Option<u64> {
        self.current_failure()?.atom
    }

    pub(super) fn model_failure_message(&self, atoms: &[u64]) -> Option<&str> {
        let failure = self.current_failure()?;
        failure
            .molecule
            .iter()
            .any(|id| atoms.contains(id))
            .then_some(failure.message.as_str())
    }

    /// Name the closed-shell parent of a radical model off the UI thread;
    /// the model itself is already shown.
    fn name_parent(&self, prepared: &Prepared) -> Task<Message> {
        // Exactly the capped graph the geometry used: each centre's fixed
        // hydrogen count, no radical.
        let mut parent = self.tab.doc.clone();
        let graph = &prepared.molecule().state.graph.atoms;
        for (id, capped) in prepared.ids().iter().zip(graph) {
            if let Some(atom) = parent
                .atom_mut(*id)
                .filter(|_| prepared.radicals().iter().any(|r| r.atom == *id))
            {
                atom.radical_electrons = 0;
                atom.singlet = false;
                atom.no_implicit = true;
                atom.explicit_h = u32::from(capped.explicit_hydrogens);
            }
        }
        let atoms = prepared.ids().to_vec();
        let model = (self.tab.file_epoch, self.tab.model_serial);
        Task::future(async move {
            let identity = reshiki::task::spawn_blocking(move || {
                reshiki::naming::selected_identity(&parent, &atoms)
            })
            .await
            .ok()?
            .ok()?;
            reshiki::naming::generate_name(&identity, reshiki::naming::Cancel::default())
                .await
                .ok()?
                .systematic_name
        })
        .and_then(move |name| Task::done(Message::Models3d(Action::ParentNamed(model, name))))
    }

    /// The display a still-current generation for these atoms will show.
    pub(super) fn pending(&self, atoms: &[u64]) -> Option<Display> {
        if let Some(display) = self
            .tab
            .model_job
            .as_ref()
            .filter(|job| {
                let ids = job.prepared.ids();
                job.current == self.model_key()
                    && (job.target.is_some() || ids.len() == atoms.len())
                    && !atoms.is_empty()
                    // The normal selection and job share drawing order. A rebuild
                    // can also target a subset, for example after an attachment.
                    && (ids == atoms || {
                        let members: std::collections::HashSet<_> = ids.iter().copied().collect();
                        atoms.iter().all(|id| members.contains(id))
                    })
            })
            .map(|job| {
                job.target
                    .and_then(|i| self.tab.doc.models.get(i))
                    .map_or(job.display, |model| model.display)
            })
        {
            return Some(display);
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(job) = self.tab.seeded_model_job.as_ref().filter(|job| {
            job.current == self.model_key()
                && !atoms.is_empty()
                && atoms.iter().any(|id| job.atoms.contains(id))
        }) {
            return Some(job.display_for(&self.tab.doc));
        }
        None
    }

    /// The current generation's own target, independent of later selection,
    /// or the molecule an xTB calculation runs on.
    pub(super) fn model_generation(&self) -> Option<crate::canvas::ModelGeneration<'_>> {
        if let Some(job) = self.tab.model_job.as_ref() {
            return (job.current == self.model_key()).then_some(crate::canvas::ModelGeneration {
                atoms: job.prepared.ids(),
                started: job.started,
                label: "Generating 3D",
            });
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(job) = self.tab.seeded_model_job.as_ref() {
            return (job.current == self.model_key()).then_some(crate::canvas::ModelGeneration {
                atoms: &job.atoms,
                started: job.started,
                label: "Refining 3D",
            });
        }
        self.xtb_outline()
    }

    pub(super) fn cancel_model_generation(&mut self) -> bool {
        if let Some(job) = self.tab.model_job.take() {
            self.status = "3D model canceled · Drawing unchanged".into();
            self.error = false;
            // A calculation waiting for this model stops too.
            let _ = self.xtb_model_finished(job.key, Some("3D model canceled"));
            return true;
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(job) = self.tab.seeded_model_job.take() {
            self.status = "3D model canceled · Drawing unchanged".into();
            self.error = false;
            let _ = self.xtb_model_finished(job.key, Some("3D model canceled"));
            return true;
        }
        false
    }

    /// The selected molecule and the index of its model, if it has one.
    pub(super) fn selected_model(&self) -> Option<(Vec<u64>, Option<usize>)> {
        if let Some(view) = self.tab.view_selection.borrow().as_ref() {
            return view
                .model
                .get_or_init(|| self.resolve_selected_model())
                .clone();
        }
        self.resolve_selected_model()
    }

    fn resolve_selected_model(&self) -> Option<(Vec<u64>, Option<usize>)> {
        #[cfg(test)]
        MODEL_SELECTIONS.set(MODEL_SELECTIONS.get() + 1);
        if let Some(atom) = self.selected_model_view() {
            // selected_model_view already verified these IDs in drawing order.
            let index = self.tab.doc.models.iter().position(|m| m.contains(atom))?;
            return Some((self.tab.selected.clone(), Some(index)));
        }
        let atoms = models3d::selected_molecule(&self.tab.doc, &self.tab.selected)?;
        let members: std::collections::HashSet<_> = atoms.iter().copied().collect();
        let index = self
            .tab
            .doc
            .models
            .iter()
            .position(|model| {
                // Its links hold every atom of an equal molecule, so the
                // first one rules out the other models without a scan.
                atoms.first().is_some_and(|id| model.contains(*id)) && {
                    let linked = model.linked_ids(&self.tab.doc);
                    linked.len() == atoms.len() && linked.iter().all(|id| members.contains(id))
                }
            })
            .or_else(|| {
                // A newly attached atom can select its one existing model without
                // becoming a source link until Update. Joined views need an
                // explicit selection of one model's links.
                let mut matching =
                    self.tab.doc.models.iter().enumerate().filter(|(_, model)| {
                        model.linked_atoms.iter().any(|id| members.contains(id))
                    });
                let (index, _) = matching.next()?;
                matching.next().is_none().then_some(index)
            });
        Some((atoms, index))
    }

    /// Drawing mode keeps controls for a linked model or a build already in progress.
    pub(super) fn structure_controls(&self) -> Option<(Vec<u64>, Option<usize>)> {
        if !self.drawing_focus() {
            return self.selected_model();
        }
        if self.tab.doc.models.is_empty() && self.model_generation().is_none() {
            return None;
        }
        self.selected_model()
            .filter(|(atoms, index)| index.is_some() || self.pending(atoms).is_some())
    }

    /// An existing model only. Unmodeled molecules still use `selected_model`
    /// for the Structure section's generation controls.
    pub(super) fn selected_existing_model(&self) -> Option<&models3d::Model3d> {
        if self.tab.doc.models.is_empty() {
            return None;
        }
        self.selected_model()
            .and_then(|(_, index)| self.tab.doc.models.get(index?))
    }

    fn idle(&self) -> bool {
        !self.tab.busy && self.tab.optimization.is_none() && !self.tab.drawing_edit_active()
    }

    pub(super) fn can_open_model_in_studio(&self) -> bool {
        self.idle() && self.tab.model_job.is_none()
    }

    /// Switching to 2D follows the model's layout choice.
    pub(super) fn show_as(&self, display: Display) -> Action {
        if display == Display::TwoD
            && self
                .selected_existing_model()
                .is_some_and(|m| m.layout == Layout::View)
        {
            Action::Flatten
        } else {
            Action::Show(display)
        }
    }

    /// A turn or a frame resize from the canvas.
    pub(super) fn model_edit(&mut self, edit: Edit) {
        let before = self.tab.doc.clone();
        match edit {
            Edit::MoveModelView(atom, delta) => {
                if self.model_view_atoms(atom).is_none() {
                    return;
                }
                models3d::translate(&mut self.tab.doc, &[atom], delta);
                if self.tab.doc != before {
                    self.select_model_view(atom);
                }
            }
            Edit::ModelView { atoms, rotation } => {
                if let Some(id) = atoms.first() {
                    models3d::set_rotation(&mut self.tab.doc, *id, rotation);
                }
            }
            Edit::ResizeModels { ids, pivot, scale } => {
                let selected_view = self.selected_model_view();
                models3d::resize(&mut self.tab.doc, &ids, pivot, scale);
                if selected_view.is_none() {
                    self.tab.selected = ids;
                }
            }
            _ => return,
        }
        self.commit_model(before, false);
    }

    fn show_model(&mut self, display: Display) -> Task<Message> {
        if !self.idle() {
            return Task::none();
        }
        let Some((atoms, index)) = self.selected_model() else {
            self.status = "Select one molecule to show it in 3D".into();
            self.error = true;
            return Task::none();
        };
        if let Some(index) = index {
            let before = self.tab.doc.clone();
            let Some(model) = before.models.get(index) else {
                return Task::none();
            };
            let previous = model.display;
            let native_file = self
                .tab
                .path
                .as_deref()
                .and_then(std::path::Path::extension)
                .and_then(|extension| extension.to_str())
                .is_some_and(reshiki::compatibility::is_native_extension);
            if display == Display::TwoD
                && previous == Display::ThreeD
                && model.layout == Layout::Original
                && model.drawn.is_none()
                && model.is_file_derived()
                && !native_file
                && !self.model_stale(index)
                && model.cell.is_none()
            {
                self.convert_imported_drawing(index);
                return Task::none();
            }
            // 2D is the drawn layout, brought back if it was flattened. The
            // current display again changes nothing, so a resized frame stays.
            let restore =
                display == Display::TwoD && model.layout == Layout::View && model.drawn.is_some();
            if previous != display || restore {
                if model.layout == Layout::Original
                    && (model.drawn.is_some() || previous == Display::Both)
                {
                    let drawn = models3d::Drawn::of(&self.tab.doc, model);
                    if let Some(model) = self.tab.doc.models.get_mut(index) {
                        model.drawn = Some(drawn);
                    }
                }
                if display == Display::TwoD {
                    if restore {
                        models3d::restore_drawing(&mut self.tab.doc, index);
                    }
                    if let Some(model) = self.tab.doc.models.get_mut(index) {
                        model.layout = Layout::Original;
                    }
                }
                models3d::set_display(&mut self.tab.doc, index, display);
                self.commit_model(before, false);
                if !self.error {
                    self.status = if restore {
                        "Original 2D drawing restored".into()
                    } else {
                        status(display)
                    };
                    self.start_morph(&atoms, previous, display);
                    self.reveal_model(&atoms, display);
                }
            }
            return Task::none();
        }
        if display == Display::TwoD {
            if self.pending(&atoms).is_some() {
                self.cancel_model_generation();
            }
            return Task::none();
        }
        self.start_model_generation(
            atoms,
            display,
            ModelGeneration::default(),
            None,
            self.appearance.model_3d_method,
        )
    }

    fn regenerate_model(&mut self, fresh: bool) -> Task<Message> {
        if !self.idle() {
            return Task::none();
        }
        let Some((atoms, Some(index))) = self.selected_model() else {
            return Task::none();
        };
        let Some(generation) = ModelGeneration::for_model(&self.tab.doc, index, fresh) else {
            return Task::none();
        };
        self.generate_model(atoms, Display::Both, generation, None)
    }

    /// Calculations and regeneration use their own field and automatic refinement.
    pub(super) fn generate_model(
        &mut self,
        atoms: Vec<u64>,
        display: Display,
        generation: ModelGeneration,
        reaction: Option<u64>,
    ) -> Task<Message> {
        self.start_model_generation(atoms, display, generation, reaction, Model3dMethod::Auto)
    }

    fn start_model_generation(
        &mut self,
        atoms: Vec<u64>,
        display: Display,
        generation: ModelGeneration,
        reaction: Option<u64>,
        method: Model3dMethod,
    ) -> Task<Message> {
        // Every new or rebuilt model starts here. ReShiki Lite only shows saved ones.
        if LITE {
            self.status = "New 3D models need full ReShiki".into();
            self.error = false;
            return Task::none();
        }
        let (atoms, display) = match stages::source(&self.tab.doc, atoms, display, generation) {
            Ok(Some(source)) => source,
            Ok(None) => return Task::none(),
            Err(reason) => {
                self.status = reason.into();
                self.error = true;
                return Task::none();
            }
        };
        self.tab
            .model_failure
            .take_if(|failure| failure.molecule.iter().any(|id| atoms.contains(id)));
        // Fixed multi-center haptic complexes (metallocenes, half-sandwiches,
        // arene/allyl/alkene complexes, metal clusters) bypass the force-field
        // worker via our pure-Rust coordination seeder and refine with MLIP/xTB.
        match reshiki::geometry::coordination_start(&self.tab.doc, &atoms) {
            Ok(Some(mut model)) => {
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                if super::xtb::available() || self.appearance.mlip.active_model(None).is_some() {
                    return self.start_seeded_model_refinement(
                        atoms, model, display, generation, reaction, method,
                    );
                }
                model.seed = generation.seed;
                if let Some(index) = generation.target {
                    self.replace_model(index, model);
                } else {
                    self.add_model(model, display);
                }
                return Task::none();
            }
            Ok(None) => {}
            Err(error) => {
                self.record_model_failure(atoms, Failure::other(error.to_string()));
                return if generation.target.is_none() {
                    iced::widget::operation::snap_to(
                        "inspector-content",
                        iced::widget::operation::RelativeOffset::END,
                    )
                } else {
                    Task::none()
                };
            }
        }
        let build = match Build::prepare_with_method(&self.tab.doc, &atoms, generation, method) {
            Ok(build) => Arc::new(build),
            Err(failure) => {
                self.record_model_failure(atoms, failure);
                // A new model's Structure is the last section of Properties,
                // in the tab in front: show the next step.
                return if generation.target.is_none() {
                    iced::widget::operation::snap_to(
                        "inspector-content",
                        iced::widget::operation::RelativeOffset::END,
                    )
                } else {
                    Task::none()
                };
            }
        };
        let who = radical_subject(build.prepared.radicals());
        self.tab.model_serial = self.tab.model_serial.wrapping_add(1);
        let key = self.model_key();
        let request = build.clone();
        let (task, handle) = Task::perform(
            async move {
                request
                    .generate(&Client::default())
                    .await
                    .map(Arc::new)
                    .map_err(|error| error.to_string())
            },
            move |result| Message::Models3d(Action::Generated(key, result)),
        )
        .abortable();
        // A calculation waiting for a replaced generation stops.
        if let Some(old) = self.tab.model_job.take() {
            let _ = self.xtb_model_finished(old.key, Some("Another 3D model was started"));
        }
        self.status = if let Some(who) = who {
            format!("{who} · Building the 3D start from its closed-shell parent…")
        } else if build.relaxed() {
            "Generating an approximate 3D model · relaxed checks".into()
        } else {
            format!("Generating 3D model · {}", build.force_field.name())
        };
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(rough) = &build.rough {
            self.status = rough.status();
        }
        self.tab.model_job = Some(Job {
            key,
            current: key,
            display,
            reaction,
            build,
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            refining: None,
            started: iced::time::Instant::now(),
            _handle: handle.abort_on_drop(),
        });
        self.error = false;
        task
    }

    fn set_model(&mut self, setting: Setting) {
        if !self.idle() {
            return;
        }
        let Some((_, Some(index))) = self.selected_model() else {
            return;
        };
        let is_polyhedra = matches!(
            setting,
            Setting::Polyhedra(_) | Setting::PolyhedraCenter(_) | Setting::PolyhedraDefaults
        );
        if (matches!(setting, Setting::Repeat(_) | Setting::LookAlong(_)) || is_polyhedra)
            && self.model_stale(index)
        {
            self.status = "Update the model first".into();
            self.error = false;
            return;
        }
        if is_polyhedra
            && self
                .tab
                .doc
                .models
                .get(index)
                .is_none_or(|model| model.cell.is_none() || model.display == Display::TwoD)
        {
            return;
        }
        let before = self.tab.doc.clone();
        // The opening view is a search for a crystal; only Reset view needs it.
        let reset = matches!(setting, Setting::ResetView)
            .then(|| before.models.get(index).map(|m| m.initial_view(&before)))
            .flatten();
        let polyhedra_elements = matches!(setting, Setting::PolyhedraCenter(_))
            .then(|| {
                before
                    .models
                    .get(index)
                    .map(|m| models3d::polyhedra::elements(&before, m))
            })
            .flatten();
        let Some(model) = self.tab.doc.models.get_mut(index) else {
            return;
        };
        match setting {
            Setting::Style(style) => model.style = style,
            Setting::Probability(probability) => model.probability = probability,
            Setting::MoleculeOnly(only) => model.molecule_only = only,
            Setting::IncludeSolvent(include) => model.include_solvent = include,
            Setting::Look(look) => model.look = look,
            Setting::Hydrogens(shown) => model.show_hydrogens = shown,
            Setting::Labels(labels) => model.labels = labels,
            Setting::Background(background) => model.background = background,
            Setting::DepthFade(value) => model.depth_fade = value.clamp(0., 1.),
            Setting::Perspective(value) => model.perspective = value.clamp(0., 1.),
            Setting::CopyOpacity(value) => model.copy_opacity = value.clamp(0., 1.),
            Setting::ResetView => {
                model.rotation = reset.unwrap_or(model.rotation);
                model.along = None;
                model.manual_along = false;
            }
            Setting::Charges(shown) => model.charges = shown,
            Setting::Repeat(repeat) => {
                let reach = model.reach(&before);
                model.repeat = repeat;
                model.size *= model.reach(&before) / reach;
            }
            Setting::LookAlong(_) => model.manual_along = true,
            Setting::Polyhedra(mode) => model.polyhedra = mode,
            Setting::PolyhedraCenter(symbol) => {
                let elements = polyhedra_elements.as_deref().unwrap_or(&[]);
                let mut centers = match &model.polyhedra_centers {
                    Some(list) => list.clone(),
                    None => elements
                        .iter()
                        .filter(|element| models3d::polyhedra::default_center(element.as_str()))
                        .cloned()
                        .collect(),
                };
                if centers.iter().any(|element| element.as_str() == symbol) {
                    centers.retain(|element| element.as_str() != symbol);
                    model.polyhedra_centers = Some(centers);
                } else if elements.iter().any(|element| element.as_str() == symbol) {
                    centers.push(symbol.to_owned());
                    model.polyhedra_centers = Some(centers);
                }
            }
            Setting::PolyhedraDefaults => model.polyhedra_centers = None,
        }
        let display = model.display;
        // Every changed repeat lays out a visible 2D drawing along a clear
        // view until a direction is chosen explicitly; that direction keeps
        // its tilt as the block grows. A 3D-only model keeps its view.
        let repeat_changed = matches!(setting, Setting::Repeat(r)
            if before.models.get(index).is_some_and(|m| m.repeat != r && !m.manual_along))
            && display != Display::ThreeD;
        let along = match setting {
            Setting::LookAlong(along) => Some(along),
            _ if repeat_changed => self
                .tab
                .doc
                .models
                .get(index)
                .map(|m| models3d::best_along(&self.tab.doc, m)),
            _ => None,
        };
        if let Some(along) = along {
            if display == Display::ThreeD {
                if let Some(model) = self.tab.doc.models.get_mut(index)
                    && let Some(cell) = &model.cell
                {
                    model.rotation = along.rotation(cell);
                    model.along = Some(along);
                }
            } else {
                // Both shares the tilt that keeps the 2D labels apart.
                models3d::look_along(&mut self.tab.doc, index, along);
            }
        }
        if display == Display::Both && matches!(setting, Setting::Repeat(_) | Setting::LookAlong(_))
        {
            models3d::set_display(&mut self.tab.doc, index, Display::Both);
        }
        // An unchanged choice adds no Undo step.
        if self.tab.doc == before {
            return;
        }
        models3d::require_version(&mut self.tab.doc);
        // A drag continues only on the same slider while nothing else has
        // been committed.
        let sliding = matches!(
            setting,
            Setting::DepthFade(_) | Setting::Perspective(_) | Setting::CopyOpacity(_)
        )
        .then(|| (self.tab.revision, index, std::mem::discriminant(&setting)));
        let continuing = sliding.is_some() && self.tab.model_sliding == sliding;
        self.commit_model(before, continuing);
        self.tab.model_sliding =
            sliding.map(|(_, index, slider)| (self.tab.revision, index, slider));
    }

    /// Commit a change to the models' displays, views, frames or styles. A
    /// generation in flight for another molecule stays valid (unless already
    /// stale).
    pub(super) fn commit_model(&mut self, before: Document, continuing: bool) {
        let current = self.model_key();
        if continuing {
            self.changed_continuing(before, true);
        } else {
            self.changed(before);
        }
        let next = self.model_key();
        if let Some(job) = &mut self.tab.model_job
            && job.current == current
        {
            job.current = next;
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(job) = &mut self.tab.seeded_model_job
            && job.current == current
        {
            job.current = next;
        }
    }

    /// Show the selected molecule as 2D, flattened from its model as turned
    /// now with far bonds lighter, as 3D optimize's projection does.
    fn flatten_model(&mut self) {
        if !self.idle() {
            return;
        }
        let Some((mut atoms, Some(index))) = self.selected_model() else {
            self.status = "Select a molecule with a 3D model to flatten it".into();
            self.error = true;
            return;
        };
        let Some(model) = self.tab.doc.models.get(index) else {
            return;
        };
        if self.model_stale(index) {
            self.status = "Update the model first".into();
            self.error = false;
            return;
        }
        let origin = models3d::frame_origin(&self.tab.doc, model);
        // The drawn layout stays on the model, for Original drawing.
        let drawn = if model.layout == Layout::Original {
            models3d::Drawn::of(&self.tab.doc, model)
        } else {
            model
                .drawn
                .clone()
                .unwrap_or_else(|| models3d::Drawn::of(&self.tab.doc, model))
        };
        let direct_projection = model.cell.is_some() || {
            let linked: std::collections::HashSet<_> = model.linked_atoms.iter().copied().collect();
            let mut metals = 0;
            self.tab
                .doc
                .atoms
                .iter()
                .filter(|a| linked.contains(&a.id))
                .any(|a| {
                    metals += usize::from(reshiki::joining::coordination_metal(a));
                    metals >= 2 || a.attachment == Some(reshiki::attachments::Kind::MultiCenter)
                })
        };
        let prepared = if direct_projection {
            None
        } else {
            match Prepared::new(&self.tab.doc, &atoms) {
                // These are validated, nonempty source links. A selection
                // failure means the imported frame spans separate molecules;
                // relaxed preparation has the same one-component requirement.
                Err(error @ geometry::Error::Selection(_)) => {
                    if model.is_file_derived() {
                        None
                    } else {
                        Some(Err(error))
                    }
                }
                result => Some(result.or_else(|_| Prepared::relaxed(&self.tab.doc, &atoms))),
            }
        };
        let flat = if let Some(prepared) = prepared {
            // Connected molecules retain ordinary stereo preparation.
            prepared
                .and_then(|prepared| prepared.flattened(model))
                .map_err(|error| error.to_string())
        } else {
            // Crystals, coordination complexes and imported assemblies retain
            // their coordinate topology without an ordinary molecular identity.
            let mut doc = self.tab.doc.clone();
            fold_imported_model_hydrogens(&mut doc, index, model);
            let model = doc
                .models
                .get(index)
                .cloned()
                .ok_or("Missing imported model".to_owned());
            model.map(|model| {
                atoms = model.linked_ids(&doc);
                let centre = reshiki::editing::center(&doc, &atoms);
                models3d::lay_out_flat(&mut doc, &model);
                let projected = reshiki::editing::center(&doc, &atoms);
                doc.translate(&atoms, centre.x - projected.x, centre.y - projected.y);
                doc
            })
        }
        .and_then(|mut doc| {
            // The model keeps its place for showing it in 3D again.
            if let Some(origin) = origin {
                models3d::keep_place(&mut doc, index, origin);
            }
            models3d::set_display(&mut doc, index, Display::TwoD);
            // Kept where the flattened drawing is, to come back wherever
            // the molecule goes.
            let drawn = doc.models.get(index).map(|m| drawn.kept(&doc, m));
            if let Some(model) = doc.models.get_mut(index) {
                model.layout = Layout::View;
                model.drawn = drawn;
            }
            reshiki::depth_appearance::enable(
                &mut doc,
                &atoms,
                reshiki::depth_appearance::DEFAULT_STRENGTH,
            )?;
            Ok(doc)
        });
        match flat {
            Ok(doc) => {
                let before = std::mem::replace(&mut self.tab.doc, doc);
                self.commit_model(before, false);
                if !self.error {
                    self.status = "Shown as 2D from the 3D view".into();
                }
            }
            Err(error) => {
                self.status = format!("2D layout not flattened: {error}");
                self.error = true;
            }
        }
    }

    fn convert_imported_drawing(&mut self, index: usize) {
        let before = self.tab.doc.clone();
        let Some(model) = before.models.get(index) else {
            return;
        };
        let origin = models3d::frame_origin(&before, model);
        let mut doc = before.clone();
        let coordination = models3d::can_draw_coordination_diagram(&before, model);
        if coordination {
            fold_imported_model_hydrogens(&mut doc, index, model);
        }
        let Some(model) = doc.models.get(index).cloned() else {
            return;
        };
        let atoms = model.linked_ids(&doc);
        let centre = reshiki::editing::center(&doc, &atoms);
        if !coordination || !models3d::lay_out_coordination_diagram(&mut doc, &model) {
            models3d::lay_out_flat(&mut doc, &model);
        }
        let arranged = reshiki::editing::center(&doc, &atoms);
        doc.translate(&atoms, centre.x - arranged.x, centre.y - arranged.y);
        if let Some(origin) = origin {
            models3d::keep_place(&mut doc, index, origin);
        }
        models3d::set_display(&mut doc, index, Display::TwoD);
        // Future display toggles restore this drawing, including native edits.
        let drawn = doc
            .models
            .get(index)
            .map(|model| models3d::Drawn::of(&doc, model));
        if let Some(model) = doc.models.get_mut(index) {
            model.layout = Layout::Original;
            model.drawn = drawn;
        }
        self.tab.doc = doc;
        self.commit_model(before, false);
        if !self.error {
            self.status = "Shown as 2D drawing".into();
            self.reveal_model(&atoms, Display::TwoD);
        }
    }

    /// Start the 2D → 3D morph when a molecule's model first appears.
    fn start_morph(&mut self, atoms: &[u64], previous: Display, display: Display) {
        if previous == Display::TwoD
            && display != Display::TwoD
            && let Some(id) = atoms.first()
        {
            self.tab.model_morph = Some((self.model_key(), *id, iced::time::Instant::now()));
        }
    }

    /// The morph playing, until Undo, Redo or any other change to the drawing.
    pub(super) fn model_morph(&self) -> Option<(u64, iced::time::Instant)> {
        let (key, id, start) = self.tab.model_morph?;
        (key == self.model_key()).then_some((id, start))
    }

    fn add_model(&mut self, model: models3d::Model3d, display: Display) {
        let before = self.tab.doc.clone();
        let atoms = model.linked_ids(&before);
        let previous = before
            .models
            .iter()
            .find(|m| atoms.iter().any(|id| m.contains(*id)))
            .map_or(Display::TwoD, |m| m.display);
        self.tab.doc.models.push(model);
        models3d::require_version(&mut self.tab.doc);
        let index = self.tab.doc.models.len() - 1;
        models3d::set_display(&mut self.tab.doc, index, display);
        self.changed(before);
        if !self.error {
            self.status = status(display);
            self.start_morph(&atoms, previous, display);
            self.reveal_model(&atoms, display);
        }
    }

    fn replace_model(&mut self, index: usize, mut model: models3d::Model3d) {
        let before = self.tab.doc.clone();
        if !prepare_replacement(&before, index, &mut model) {
            return;
        }
        // Joining sources makes one molecule: replace all its models, keeping
        // the selected view's place among the unaffected models.
        let index = before
            .models
            .iter()
            .take(index)
            .filter(|other| !models_overlap(&model, other))
            .count();
        self.tab
            .doc
            .models
            .retain(|other| !models_overlap(&model, other));
        self.tab.doc.models.insert(index, model);
        self.changed(before);
        if !self.error {
            self.status = "3D conformer regenerated".into();
        }
    }

    fn stale_model(&self) -> Option<&models3d::Model3d> {
        let (_, index) = self.selected_model()?;
        let index = index?;
        self.model_stale(index)
            .then(|| self.tab.doc.models.get(index))
            .flatten()
    }

    fn check_models(&self, indices: impl IntoIterator<Item = usize>) {
        let key = (self.tab.id, self.tab.file_epoch, self.tab.revision);
        let mut cache = self.tab.model_stale.borrow_mut();
        if cache.key != Some(key) || cache.values.len() != self.tab.doc.models.len() {
            cache.key = Some(key);
            cache.values = vec![None; self.tab.doc.models.len()];
        }
        let pending = indices
            .into_iter()
            .filter(|&i| cache.values.get(i).is_some_and(Option::is_none));
        for (index, stale) in models3d::check_staleness(&self.tab.doc, pending) {
            if let Some(value) = cache.values.get_mut(index) {
                *value = Some(stale);
            }
            #[cfg(test)]
            {
                cache.comparisons += 1;
            }
        }
    }

    pub(super) fn model_stale(&self, index: usize) -> bool {
        self.check_models([index]);
        matches!(
            self.tab.model_stale.borrow().values.get(index),
            Some(Some(true))
        )
    }

    /// Linked atom IDs identify the shown outdated models in canvas previews.
    pub(super) fn outdated_models(&self) -> Vec<&[u64]> {
        let shown = self
            .tab
            .doc
            .models
            .iter()
            .enumerate()
            .filter(|(_, model)| model.display != Display::TwoD);
        self.check_models(shown.clone().map(|(index, _)| index));
        let cache = self.tab.model_stale.borrow();
        shown
            .filter(|(index, _)| matches!(cache.values.get(*index), Some(Some(true))))
            .map(|(_, model)| model.linked_atoms.as_slice())
            .collect()
    }

    fn update_model_button(&self, id: &'static str, recalculate: bool) -> Element<'_, Message> {
        let (name, label, message) = if recalculate {
            (
                "Recalculate xTB, rebuilding the 3D model first",
                "Recalculate (rebuilds the 3D model)",
                Message::Xtb(super::xtb::Action::Palette(
                    super::xtb::palette::Action::RecalculateMolecule,
                )),
            )
        } else if LITE {
            (
                EDIT_MODEL,
                EDIT_MODEL,
                Message::Studio3d(super::studio3d::Action::OpenLinkedFromSelection),
            )
        } else {
            (
                "Update the model from the current structure",
                "Update model",
                Message::Models3d(Action::Update),
            )
        };
        accessible_command(id, name, label)
            .on_press_maybe((self.idle() && self.tab.model_job.is_none()).then_some(message))
            .into()
    }

    /// The old Show-as chooser is gone; only a stale model needs a floating action.
    pub(super) fn with_model_notice<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        use iced::widget::{container, pin, stack};
        let base = stack![base];
        let Some(model) = self.stale_model() else {
            return base.into();
        };
        let atoms = model.linked_ids(&self.tab.doc);
        if self.pending(&atoms).is_some()
            || (super::xtb::can_calculate() && self.xtb_palette_can_repeat_stale(&atoms))
        {
            return base.into();
        }
        let paper = self.guides.paper(iced::Rectangle::with_size(self.viewport));
        let recalculate = self.xtb_can_recalculate_molecule();
        let prefix = if recalculate {
            "Outdated ·"
        } else {
            "Structure changed ·"
        };
        let label = if recalculate {
            "Recalculate (rebuilds the 3D model)"
        } else if LITE {
            EDIT_MODEL
        } else {
            "Update model"
        };
        let width = (super::text_width(prefix, 12.) + super::text_width(label, 12.) + 40.)
            .min((paper.width - 12.).max(0.));
        let id = if !recalculate {
            "model-floating-update"
        } else if self.inspector_open
            && self.inspector_tab == super::InspectorTab::Properties
            && self
                .tab
                .inspector_ui
                .expanded(Section::Structure)
                .unwrap_or(true)
        {
            // The Structure section can show the same action at the same time.
            "model-floating-recalculate"
        } else {
            "model-recalculate"
        };
        let notice = container(
            row![
                text(prefix).size(12),
                self.update_model_button(id, recalculate)
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(width)
        .padding([4, 8])
        .style(super::workspace::panel);
        let anchor = || {
            reshiki::scene::selection_bounds(&self.tab.doc, &atoms)
                .map(|(lo, hi)| reshiki::document::Point::new((lo.x + hi.x) / 2., lo.y))
        };
        let point = match self.tab.view_selection.borrow().as_ref() {
            Some(view) => *view.notice_anchor.get_or_init(anchor),
            None => anchor(),
        };
        let at = point
            .map(|p| self.tab.camera.screen(p, paper))
            .unwrap_or_default();
        let x = (paper.x + at.x - width / 2.).clamp(
            paper.x + 6.,
            (paper.x + paper.width - width - 6.).max(paper.x + 6.),
        );
        let y = (paper.y + at.y - 48.).clamp(
            paper.y + 6.,
            (paper.y + paper.height - 40.).max(paper.y + 6.),
        );
        base.push(pin(notice).x(x).y(y)).into()
    }

    fn reveal_model(&mut self, atoms: &[u64], display: Display) {
        if display == Display::TwoD {
            return;
        }
        let ids = reshiki::molecule_names::include_annotations(&self.tab.doc, atoms);
        if let Some((lo, hi)) = reshiki::scene::selection_bounds(&self.tab.doc, &ids) {
            // Keep the selection frame, rotation knob and bottom hint clear
            // without moving an already visible result or zooming in.
            use crate::canvas::{
                FRAME_PADDING_PX, HINT_STRIP_HEIGHT_PX, ROTATION_KNOB_RADIUS_PX, ROTATION_STEM_PX,
            };
            let top = FRAME_PADDING_PX + ROTATION_STEM_PX + ROTATION_KNOB_RADIUS_PX;
            let bottom = FRAME_PADDING_PX + HINT_STRIP_HEIGHT_PX;
            let padded = |zoom: f32| {
                (
                    lo.offset(-FRAME_PADDING_PX / zoom, -top / zoom),
                    hi.offset(FRAME_PADDING_PX / zoom, bottom / zoom),
                )
            };
            let zoom = self.tab.camera.zoom;
            let (a, b) = padded(zoom);
            self.reveal_if_clipped(a, b);
            // Zooming out shrinks the margins: pad again at the new zoom.
            if self.tab.camera.zoom < zoom {
                let (a, b) = padded(self.tab.camera.zoom);
                self.reveal_bounds(a, b);
            }
        }
    }

    // The molecule lookup ignores non-atoms. A mixed selection must not
    // silently leave objects behind when opening Studio.
    pub(super) fn only_chemical_atoms_selected(&self) -> bool {
        let selected: std::collections::HashSet<_> = self.tab.selected.iter().copied().collect();
        self.tab
            .doc
            .atoms
            .iter()
            .filter(|atom| {
                selected.contains(&atom.id) && atom.purpose.is_chemical() && atom.element != "*"
            })
            .count()
            == selected.len()
    }

    /// Linked models keep their display switch just below Edit in 3D, even
    /// when the user scrolls to the appearance controls or changes pages.
    pub(super) fn inspector_structure_actions(&self) -> Option<Element<'_, Message>> {
        if self.tab.optimization.is_some() {
            return None;
        }
        let (atoms, index) = self.structure_controls()?;
        let pending = self.pending(&atoms);
        let model = index.and_then(|i| self.tab.doc.models.get(i));
        let visible = model.is_some_and(|m| m.display != Display::TwoD);
        let edit =
            (pending.is_none() && (visible || self.only_chemical_atoms_selected())).then(|| {
                reshiki::accessibility::button(
                    "structure-open-studio-3d",
                    EDIT_MODEL,
                    text(EDIT_MODEL).size(12).width(Length::Fill).center(),
                )
                .padding([6, 8])
                .width(Length::Fill)
                .style(crate::appearance::secondary)
                .on_press_maybe(self.can_open_model_in_studio().then_some(Message::Studio3d(
                    super::studio3d::Action::OpenLinkedFromSelection,
                )))
            });
        let switch = model.map(|model| {
            let stale_view =
                model.layout == Layout::View && index.is_some_and(|i| self.model_stale(i));
            self.structure_display_switch(Some(model), pending, stale_view)
        });
        (edit.is_some() || switch.is_some()).then(|| column![edit, switch].spacing(4).into())
    }

    fn structure_display_switch(
        &self,
        model: Option<&models3d::Model3d>,
        pending: Option<Display>,
        stale_view: bool,
    ) -> Element<'_, Message> {
        let current = pending
            .or_else(|| model.map(|m| m.display))
            .unwrap_or(Display::TwoD);
        let enabled = !self.tab.busy && self.tab.optimization.is_none();
        let refocus = model.is_some_and(|m| m.cell.is_some())
            || self.tab.inspector_ui.model_controls
            || self.selected_model_view().is_some();
        segmented(
            [
                (Display::TwoD, "2D", "Show the 2D drawing"),
                (Display::ThreeD, "3D", "Show the 3D model in place"),
                (
                    Display::Both,
                    "Both",
                    "Show the 2D drawing and the 3D model",
                ),
            ]
            .map(|(display, label, name)| {
                let active = current == display;
                let needs_update = stale_view && display == Display::TwoD;
                let message = (enabled && !needs_update).then(|| {
                    Message::Models3d(if active {
                        Action::Unchanged
                    } else if refocus {
                        Action::ShowAndFocus(display, label)
                    } else {
                        self.show_as(display)
                    })
                });
                let segment =
                    Segment::new(format!("structure-show-{label}"), label, active, message)
                        .name(name);
                if needs_update {
                    segment.hint("Update the model before flattening its 3D view")
                } else {
                    segment
                }
            }),
            Fit::Fill,
        )
    }

    /// Keep the first build and its progress together in Structure.
    pub(super) fn structure_section(&self) -> Option<Element<'_, Message>> {
        let (atoms, index) = self.structure_controls()?;
        let pending = self.pending(&atoms);
        let pending_job = self.tab.model_job.as_ref().filter(|_| pending.is_some());
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let pending_seeded = self
            .tab
            .seeded_model_job
            .as_ref()
            .filter(|_| pending.is_some());
        let model = index.and_then(|i| self.tab.doc.models.get(i));
        let stale = index.is_some_and(|i| self.model_stale(i));
        let enabled = !self.tab.busy && self.tab.optimization.is_none();
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let subtitle_text = pending_seeded
            .map(refine::SeededJob::line)
            .unwrap_or_else(|| subtitle(pending_job, model));
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
        let subtitle_text = subtitle(pending_job, model);
        let mut body = column![
            model
                .is_none()
                .then(|| self.structure_display_switch(None, pending, false)),
            text(subtitle_text).size(11).style(muted_text),
        ]
        .spacing(6);
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if pending_job.is_some_and(|job| job.refining.is_some()) || pending_seeded.is_some() {
            body = body.push(
                accessible_command("structure-cancel-3d", "Cancel the 3D build", "Cancel")
                    .on_press(Message::Models3d(Action::Cancel)),
            );
        }
        if let Some(failure) = &self.tab.model_failure
            && failure.epoch == self.tab.file_epoch
            && failure.revision == self.tab.revision
            && atoms
                .first()
                .is_some_and(|id| failure.molecule.contains(id))
        {
            body = body
                .push(
                    text(failure.message.as_str())
                        .size(11)
                        .width(Length::Fill)
                        .style(error_text),
                )
                .push(
                    row![
                        accessible_command(
                            "structure-open-3d-file",
                            "Open a 3D file",
                            "Open a 3D file…",
                        )
                        .on_press(Message::Open)
                    ]
                    .spacing(4),
                );
        }
        if stale {
            let recalculate = self.xtb_can_recalculate_molecule();
            body = body.push(
                row![
                    text(if recalculate {
                        "Outdated ·"
                    } else {
                        "Structure changed ·"
                    })
                    .size(11)
                    .style(muted_text),
                    self.update_model_button(
                        if recalculate {
                            "model-recalculate"
                        } else {
                            "structure-update-model"
                        },
                        recalculate,
                    ),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );
        }
        // The 2D layout the drawing returns to, while the model is shown.
        if let Some(model) = model.filter(|m| m.display != Display::TwoD && pending.is_none()) {
            let layout = model.layout;
            body = body.push(text("2D layout").size(12)).push(
                row([
                    (Layout::Original, "Original drawing", "original"),
                    (Layout::View, "From the 3D view", "view"),
                ]
                .map(|(choice, label, id)| {
                    let active = layout == choice;
                    accessible_command(format!("structure-layout-{id}"), label, label)
                        .checked(active)
                        .style(control(active))
                        .width(Length::Fill)
                        .on_press_maybe(
                            (enabled && (choice != Layout::View || !stale))
                                .then_some(Message::Models3d(Action::Layout(choice))),
                        )
                        .into()
                }))
                .spacing(4),
            );
            body = body.push(
                text(if stale {
                    "Update the model first"
                } else {
                    match layout {
                        Layout::Original => "The layout you drew, unchanged.",
                        Layout::View => {
                            "Flatten the model as it is turned now, with far bonds lighter."
                        }
                    }
                })
                .size(11)
                .style(muted_text),
            );
        }
        // A crystal's ion charges, hidden in 2D unless asked for.
        if let Some(model) = model.filter(|model| {
            if model.cell.is_none() {
                return false;
            }
            // Avoid a linear document lookup for every site in a neutral crystal.
            let charged: std::collections::HashSet<_> = self
                .tab
                .doc
                .atoms
                .iter()
                .filter(|atom| atom.charge != 0)
                .map(|atom| atom.id)
                .collect();
            model.atoms.iter().any(|site| charged.contains(&site.id))
        }) {
            body = body.push(text("Ion charges").size(12)).push(
                row(
                    [(false, "Hide", "hide"), (true, "Show", "show")].map(|(shown, label, id)| {
                        let active = model.charges == shown;
                        accessible_command(
                            format!("structure-charges-{id}"),
                            format!("{label} ion charges"),
                            label,
                        )
                        .checked(active)
                        .style(control(active))
                        .width(Length::Fill)
                        .on_press_maybe(
                            enabled
                                .then_some(Message::Models3d(Action::Set(Setting::Charges(shown)))),
                        )
                        .into()
                    }),
                )
                .spacing(4),
            );
        }
        if let Some(model) = model.filter(|m| m.cell.is_some()) {
            body = body.push(crystal_controls("structure", model, enabled && !stale));
        }
        Some(self.inspector_section(Section::Structure, "Structure", "", true, body))
    }
}

impl App {
    /// Style, look and view of the selected molecule's model while it is shown.
    pub(super) fn model_section(&self) -> Option<Element<'_, Message>> {
        if self.tab.doc.models.is_empty() {
            return None;
        }
        let index = self.selected_model()?.1?;
        let model = self.tab.doc.models.get(index)?;
        if model.display == Display::TwoD {
            return None;
        }
        let enabled = !self.tab.busy && self.tab.optimization.is_none();
        let stale = self.model_stale(index);
        let set = move |setting| enabled.then_some(Message::Models3d(Action::Set(setting)));
        let choice = |id: String, name: &str, label: &'static str, active: bool, setting| {
            accessible_command(format!("model-{id}"), name, label)
                .checked(active)
                .style(control(active))
                .width(Length::Fill)
                .on_press_maybe(set(setting))
        };
        let field = |label: &'static str, content: Element<'static, Message>| {
            column![text(label).size(12), content].spacing(4)
        };
        let style_button = |style| {
            let active = model.style == style;
            reshiki::accessibility::button(
                format!("model-style-{}", slug(style)),
                format!("{} style", name(style)),
                row![
                    canvas(Glyph(Icon::ModelStyle(style), true))
                        .width(24)
                        .height(24),
                    text(name(style)).size(12)
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .checked(active)
            .style(control(active))
            .padding([3, 6])
            .width(Length::Fill)
            .on_press_maybe(set(Setting::Style(style)))
        };
        let [ball, stick, wire, space] = [
            Style::BallStick,
            Style::Stick,
            Style::Wireframe,
            Style::SpaceFilling,
        ]
        .map(style_button);
        let mut styles =
            column![row![ball, stick].spacing(4), row![wire, space].spacing(4)].spacing(4);
        if model.sites.iter().any(|site| site.adp.is_some()) {
            styles = styles.push(style_button(Style::Ellipsoids));
        }
        let segments = |options: Vec<(String, &'static str, &'static str, bool, Setting)>| {
            row(options
                .into_iter()
                .map(|(id, name, label, active, setting)| {
                    choice(id, name, label, active, setting).into()
                }))
            .spacing(4)
            .into()
        };
        let look = |look: Look, id: &str, name, label| {
            (
                format!("look-{id}"),
                name,
                label,
                model.look == look,
                Setting::Look(look),
            )
        };
        let hydrogens = |shown: Hydrogens, label, name| {
            (
                format!("hydrogens-{label}"),
                name,
                label,
                model.show_hydrogens == shown,
                Setting::Hydrogens(shown),
            )
        };
        let background = |background: Background, id: &str, name, label| {
            (
                format!("background-{id}"),
                name,
                label,
                model.background == background,
                Setting::Background(background),
            )
        };
        let toggle = |id: &str, name: &str, active: bool, setting: fn(bool) -> Setting| {
            row(
                [(false, "Off", "off"), (true, "On", "on")].map(|(enabled, label, suffix)| {
                    choice(
                        format!("{id}-{suffix}"),
                        &format!("{name} {label}"),
                        label,
                        active == enabled,
                        setting(enabled),
                    )
                    .into()
                }),
            )
            .spacing(4)
            .into()
        };
        let mut body = column![].spacing(10);
        if let Some(controls) = self.cube_controls(index, enabled && !stale, false) {
            body = body.push(controls);
        }
        if let Some(controls) = self.xtb_orbital_panel_controls(index, enabled) {
            body = body.push(controls);
        }
        body = body.push(field("Style", styles.into()));
        if model.style == Style::Ellipsoids {
            body = body.push(field(
                "Probability",
                row(Probability::ALL.map(|probability| {
                    let percent = probability.percent();
                    let active = model.probability == probability;
                    accessible_command(
                        format!("model-probability-{percent}"),
                        format!("{percent}% ellipsoid probability"),
                        format!("{percent}%"),
                    )
                    .checked(active)
                    .style(control(active))
                    .width(Length::Fill)
                    .on_press_maybe(set(Setting::Probability(probability)))
                    .into()
                }))
                .spacing(4)
                .into(),
            ));
        }
        if model.cell.is_some() {
            body = body.push(crystal_controls("model", model, enabled && !stale));
            body = body.push(polyhedra::controls(
                "model",
                &self.tab.doc,
                model,
                enabled && !stale,
            ));
            body = body.push(field(
                "Molecule only",
                toggle(
                    "molecule-only",
                    "Molecule only",
                    model.molecule_only,
                    Setting::MoleculeOnly,
                ),
            ));
            if model.molecule_only {
                body = body.push(field(
                    "Include solvent",
                    toggle(
                        "include-solvent",
                        "Include solvent",
                        model.include_solvent,
                        Setting::IncludeSolvent,
                    ),
                ));
            }
        }
        body = body.extend([
            field(
                "Look",
                segments(vec![
                    look(
                        Look::Flat,
                        "flat",
                        "Flat look, for journals",
                        "Flat · journal",
                    ),
                    look(
                        Look::Glossy,
                        "glossy",
                        "Glossy look, for slides",
                        "Glossy · slides",
                    ),
                ]),
            )
            .into(),
            field(
                "Hydrogens",
                segments(vec![
                    hydrogens(Hydrogens::All, "All", "Show all hydrogens"),
                    hydrogens(Hydrogens::Polar, "Polar", "Show hydrogens on N, O and S"),
                    hydrogens(Hydrogens::None, "None", "Hide hydrogens"),
                ]),
            )
            .into(),
            field(
                "Atom labels",
                row([
                    (Labels::None, "none", "None", "Hide atom labels"),
                    (
                        Labels::Heteroatoms,
                        "heteroatoms",
                        "Heteroatoms",
                        "Label atoms except C and H",
                    ),
                    (Labels::All, "all", "All", "Label all visible atoms"),
                ]
                .map(|(labels, id, label, name)| {
                    choice(
                        format!("labels-{id}"),
                        name,
                        label,
                        model.labels == labels,
                        Setting::Labels(labels),
                    )
                    .width(Length::FillPortion(if labels == Labels::Heteroatoms {
                        2
                    } else {
                        1
                    }))
                    .into()
                }))
                .spacing(4)
                .into(),
            )
            .into(),
            slider_field("Depth fade", model.depth_fade, Setting::DepthFade).into(),
            slider_field("Perspective", model.perspective, Setting::Perspective).into(),
            field(
                "Background",
                segments(vec![
                    background(Background::None, "none", "Transparent", "Transparent"),
                    background(
                        Background::Card,
                        "card",
                        "Soft card background",
                        "Soft card",
                    ),
                ]),
            )
            .into(),
            accessible_command("model-reset-view", "Reset the 3D view", "Reset view")
                .on_press_maybe(set(Setting::ResetView))
                .into(),
        ]);
        if stale && !self.xtb_can_recalculate_molecule() {
            body = column![
                row![
                    text("Structure changed ·").size(11).style(muted_text),
                    self.update_model_button("model-update", false)
                ]
                .spacing(4)
                .align_y(Alignment::Center),
                body,
            ]
            .spacing(10);
        }
        if !LITE && !model.is_file_derived() {
            body = body.push(
                accessible_command(
                    "model-regenerate",
                    "Generate a fresh conformer, keeping the view",
                    "Regenerate conformer",
                )
                .on_press_maybe(
                    (self.idle() && self.tab.model_job.is_none())
                        .then_some(Message::Models3d(Action::Regenerate)),
                ),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            body = body.push(
                accessible_command(
                    "model-export-animation",
                    "Export an animation of this 3D model",
                    "Export animation…",
                )
                .on_press_maybe(
                    self.can_export_model_animation()
                        .then_some(Message::GifExport(super::gif_export::Action::OpenModel)),
                ),
            );
        }
        Some(self.inspector_section(Section::Model3d, "3D model", name(model.style), true, body))
    }
}

fn slider_field(
    label: &'static str,
    value: f32,
    setting: fn(f32) -> Setting,
) -> iced::widget::Column<'static, Message> {
    column![
        row![
            text(label).size(12),
            Space::new().width(Length::Fill),
            text(format!("{:.0}%", value * 100.))
                .size(12)
                .style(muted_text)
        ],
        slider(0_f32..=100., value * 100., move |v| {
            Message::Models3d(Action::Set(setting(v / 100.)))
        })
        .step(1_f32)
        .on_release(Message::Models3d(Action::SlideEnd)),
    ]
    .spacing(4)
}

/// The same crystal repeat, opacity and direction choices in Structure and 3D model.
fn crystal_controls(
    prefix: &'static str,
    model: &models3d::Model3d,
    enabled: bool,
) -> Element<'static, Message> {
    let set = move |setting| enabled.then_some(Message::Models3d(Action::Set(setting)));
    let mut body = column![text("Repeat").size(12)].spacing(6);
    for (k, axis) in ["a", "b", "c"].into_iter().enumerate() {
        let counts = (1..=models3d::MAX_REPEAT).map(|n| {
            let active = model.repeat.get(k) == Some(&n);
            let mut repeat = model.repeat;
            if let Some(slot) = repeat.get_mut(k) {
                *slot = n;
            }
            accessible_command(
                format!("{prefix}-repeat-{axis}-{n}"),
                format!("{n} cells along {axis}"),
                n.to_string(),
            )
            .checked(active)
            .style(control(active))
            .width(Length::Fill)
            .on_press_maybe(set(Setting::Repeat(repeat)))
            .into()
        });
        body = body.push(
            row![text(axis).size(12).width(16)]
                .extend(counts)
                .spacing(4)
                .align_y(Alignment::Center),
        );
    }
    body.push(slider_field(
        "Copy opacity",
        model.copy_opacity,
        Setting::CopyOpacity,
    ))
    .push(text("Look along").size(12))
    .push(
        row(models3d::Along::ALL.map(|along| {
            let name = along.name();
            let active = model.along == Some(along);
            accessible_command(
                format!("{prefix}-look-{name}"),
                format!("Look along {name}"),
                name,
            )
            .checked(active)
            .style(control(active))
            .width(Length::Fill)
            .on_press_maybe(set(Setting::LookAlong(along)))
            .into()
        }))
        .spacing(4),
    )
    .into()
}

fn fold_imported_model_hydrogens(doc: &mut Document, index: usize, model: &models3d::Model3d) {
    if model.is_file_derived()
        && model.cell.is_none()
        && let Some(&atom) = model.linked_atoms.first()
        && let Ok(launch) = reshiki::science::launch(doc, atom, 0, 1)
    {
        super::frames_import::fold_model_hydrogens(doc, index, &launch.frame);
    }
    if let Some(imported) = doc.models.get_mut(index) {
        // Import-time folding refits the opening view. Drawing operations
        // retain the view the user has already turned and resized.
        imported.rotation = model.rotation;
        imported.size = model.size;
    }
}

/// The Structure section's note: the generation in flight, the 2D drawing
/// while a model is kept but not shown, or the model's style (ball & stick
/// before there is a model).
fn subtitle(job: Option<&Job>, model: Option<&models3d::Model3d>) -> String {
    if let Some(job) = job {
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(note) = refine::subtitle(job) {
            return note;
        }
        let field = job.force_field;
        return if !job.prepared.radicals().is_empty() {
            format!("Generating the conformer · closed-shell parent, then {field}")
        } else if job.relaxed() {
            "Generating an approximate conformer · relaxed checks".into()
        } else {
            format!("Generating the conformer · ETKDG, then {field}")
        };
    }
    if model.is_some_and(|m| m.display == Display::TwoD) {
        return "2D drawing · Chemistry and atom IDs stay the same".into();
    }
    let style = model.map_or(Style::BallStick, |m| m.style);
    format!("{} · Chemistry and atom IDs stay the same", name(style))
}

pub(in crate::app) fn name(style: Style) -> &'static str {
    match style {
        Style::BallStick => "Ball & stick",
        Style::Stick => "Stick",
        Style::Wireframe => "Wireframe",
        Style::SpaceFilling => "Space-filling",
        Style::Ellipsoids => "Ellipsoids",
    }
}

fn slug(style: Style) -> &'static str {
    match style {
        Style::BallStick => "ball-stick",
        Style::Stick => "stick",
        Style::Wireframe => "wireframe",
        Style::SpaceFilling => "space-filling",
        Style::Ellipsoids => "ellipsoids",
    }
}

#[cfg(test)]
impl App {
    /// Answer the generation in flight with this conformer: drawing atoms in
    /// the prepared order, then force-field hydrogens bonded to `parents`.
    pub(super) fn finish_model(
        &mut self,
        positions: Vec<reshiki::geometry::Point3>,
        parents: Vec<usize>,
    ) -> Task<Message> {
        let Some(job) = &self.tab.model_job else {
            return Task::none();
        };
        let optimized = Optimized {
            conformer: reshiki::geometry::Conformer {
                positions,
                original_atom_count: job.prepared.ids().len(),
                hydrogen_parents: parents,
            },
            initial_energy: 1.,
            energy: 1.,
            gradient: None,
            converged: true,
            iterations: 1,
            force_field: job.force_field,
            diagnostics: vec![],
            approximations: vec![],
            ensemble: vec![],
        };
        let key = job.key;
        self.update(Message::Models3d(Action::Generated(
            key,
            Ok(Arc::new(optimized)),
        )))
    }

    /// The atoms of the generation in flight, in conformer order.
    pub(super) fn model_atoms(&self) -> Vec<u64> {
        self.tab
            .model_job
            .as_ref()
            .map(|job| job.prepared.ids().to_vec())
            .unwrap_or_default()
    }
}

/// The view now shown.
fn status(display: Display) -> String {
    let shown = match display {
        Display::TwoD => "2D",
        Display::ThreeD => "3D model",
        Display::Both => "2D and 3D",
    };
    format!("Shown as {shown}")
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod crystal_tests;

#[cfg(test)]
mod ortep_tests;

#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
pub(super) mod refine_tests;
