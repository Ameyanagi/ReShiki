//! The results palette's Orbitals tab: the level diagram and list, the
//! chosen orbital previewed on the molecule's 3D model, its isovalue and
//! look, and placing: any number of orbitals as captioned panels under the
//! molecule, or one pinned on the model itself. See
//! docs/plans/xtb-surfaces.md, "Phase 5: real orbitals in the drawing".
//!
//! Meshes are built off the UI thread and registered with the renderer
//! (`surface::draw::register`); xTB results keep no coefficients, so the
//! worker recomputes them first. Nothing here is saved but a placed figure.
// Model indices come from `xtb_model` on the same document, and column and
// level indices from a choice made for the same result's columns.
#![allow(clippy::indexing_slicing)]
use super::results::View;
use crate::app::shortcuts::undo_key;
use crate::app::{App, Message};
use iced::Task;
use levels::Column;
use reshiki::document::Document;
use reshiki::models3d::Model3d;
use reshiki::models3d::surface::{self, Figure, Fill, Look, OrbitalRef, Panel, mesh::Mesh};
use reshiki::qcdata::{self, CalcResult, Settings, Spin};
use reshiki::science::{self, Stored};
use std::sync::Arc;

pub(in crate::app::xtb) mod compute;
mod diagram;
mod levels;
mod localized;
mod view;

pub(crate) use diagram::DiagramEdit;
use diagram::PendingPicture;

#[cfg(test)]
pub(in crate::app::xtb) mod tests;

/// The isovalue a new preview starts at, and the slider's range (a.u.).
pub(crate) const ISO: f32 = 0.05;
pub(crate) const ISO_RANGE: std::ops::RangeInclusive<f32> = 0.01..=0.10;
pub(crate) const PRESETS: [f32; 3] = [0.02, 0.05, 0.10];
/// Recomputed orbital sets kept per document: one per recent result.
const COMPUTED: usize = 4;
/// Empty orbitals recomputed above the frontier, with every occupied one.
const AROUND: u32 = 8;

message_from!(Action, |action| Message::Xtb(super::Action::Orbitals(
    action
)));

#[derive(Clone, Debug)]
pub(crate) enum Action {
    /// A level in a spin column, from the list or the diagram.
    Choose(usize, usize),
    /// The list's spin column, for open shells.
    Column(usize),
    Homo,
    Lumo,
    /// ↑ (+1) or ↓ (−1) while nothing is selected on the canvas.
    Step(i32),
    /// The isovalue slider: a placed figure changes at once, one Undo step
    /// per drag.
    Iso(f32),
    /// An isovalue preset: its own Undo step.
    Preset(f32),
    Opacity(u8),
    /// A slider let go: the next change starts a new Undo step.
    Settle,
    Look(LookChoice),
    MeshLines(bool),
    /// Toggle the inline phase-color picker (`Some(0)` = `+`, `Some(1)` = `−`).
    EditPhase(Option<usize>),
    /// Override phase `.0` (`0` = `+`, `1` = `−`) color on the active orbital.
    PhaseColor(usize, reshiki::palette::Color),
    /// Reset orbital phase colors back to the active theme.
    ResetPhaseColors,
    /// Pin the shown orbital on the molecule's model, or replace the
    /// pinned one with it.
    Place,
    /// Unpin the orbital from the model.
    Remove,
    /// A list row's tick: add the orbital to the canvas as a captioned
    /// panel under the molecule (true), or remove its panel; one Undo step.
    Panel(Pick, bool),
    /// HOMO and LUMO as panels, the one-click preset.
    PlaceFrontier,
    /// Remove panel `.1` (None: every panel) of model `.0`.
    RemovePanels(usize, Option<usize>),
    /// Show or hide orbital/cube panel captions under model `.0`.
    PanelLabels(usize, bool),
    /// Set the text color of orbital/cube panel captions under model `.0`.
    PanelLabelColor(usize, reshiki::palette::Color),
    /// Open the Orbitals tab on the result of model `.0`'s panels.
    ShowPanels(usize),
    PlaceDiagram {
        for_selection: bool,
    },
    ToggleDiagramPicture(u64, u8, usize),
    DescribeDiagramLevel(u64, u8, usize),
    EditDiagram(u64, DiagramEdit),
    /// Show or fold the isovalue, look, opacity and colors.
    Appearance(bool),
    Computed(String, Result<Arc<qcdata::Orbitals>, String>),
    Built(u64, Result<Meshes, String>),
    /// The Canonical | Localized switch.
    Localized(bool),
    /// A localized orbital, by its rank in the list.
    ChooseIbo(usize),
    /// The pointer over a localized orbital in the list.
    /// Pointing at (true) or leaving (false) localized orbital `rank`.
    HoverIbo(usize, bool),
    Localizing(String, localized::Outcome),
}

/// An orbital of the shown result the tab can place: a level of a spin
/// column, or a localized orbital by rank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Level(usize, usize),
    Ibo(usize),
}

/// The coefficient row of an orbital to keep with stored result `.0`.
type Pin = (usize, Spin, u32);

/// Placements waiting for rows of result `key` this session lacks: list
/// ticks and Place HOMO + LUMO (`panels`), and Place MO diagram.
#[derive(Clone, Debug, PartialEq)]
struct Queued {
    key: String,
    /// Copies share the calculation key, but each has its own stored row.
    row: u64,
    panels: Vec<Pick>,
    diagram: bool,
    /// The picks whose rows the running recomputation asked for; `None`
    /// while none asked. Picks ticked since wait for the next one.
    asked: Option<Vec<Pick>>,
}

impl Queued {
    fn matches(&self, target: &Target) -> bool {
        self.row == target.row && self.key == target.key
    }
}

/// Built meshes in a message; debug output shows their size only.
#[derive(Clone)]
pub(crate) struct Meshes(pub Arc<[Mesh; 2]>);

impl std::fmt::Debug for Meshes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Meshes({} triangles)", self.0[0].triangles.len())
    }
}

/// The Look segmented control: three fills, or mesh lines alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LookChoice {
    Solid,
    Shaded,
    Outline,
    Mesh,
}

impl LookChoice {
    pub(crate) const ALL: [Self; 4] = [Self::Solid, Self::Shaded, Self::Outline, Self::Mesh];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Shaded => "Shaded",
            Self::Outline => "Outline",
            Self::Mesh => "Mesh",
        }
    }

    pub(crate) fn of(look: Look) -> Self {
        match look.fill {
            Fill::Solid => Self::Solid,
            Fill::Shaded => Self::Shaded,
            Fill::Outline => Self::Outline,
            Fill::None => Self::Mesh,
        }
    }

    /// `look` with this choice; fills keep the mesh lines, unless they come
    /// from Mesh, which is mesh lines alone.
    fn apply(self, look: Look) -> Look {
        let lines = look.mesh && look.fill != Fill::None;
        let (fill, mesh) = match self {
            Self::Solid => (Fill::Solid, lines),
            Self::Shaded => (Fill::Shaded, lines),
            Self::Outline => (Fill::Outline, lines),
            Self::Mesh => (Fill::None, true),
        };
        Look { fill, mesh, ..look }
    }
}

impl Orbitals {
    /// The preview's isovalue and look, which path orbitals share.
    pub(in crate::app::xtb) fn appearance(&self) -> (f32, Look) {
        (self.iso, self.look)
    }
}

/// One document's Orbitals tab.
pub(crate) struct Orbitals {
    choice: Option<Choice>,
    /// The preview's isovalue and look; a placed figure keeps its own.
    iso: f32,
    look: Look,
    /// The drawing state after the last slider change to a placed figure:
    /// the next change from that state joins its Undo step.
    sliding: Option<(u64, u64)>,
    /// The appearance controls are unfolded.
    appearance: bool,
    /// Which orbital phase (`0` = `+`, `1` = `−`) has its inline color picker open.
    editing_phase: Option<usize>,
    /// The drawing state when an orbital was chosen in the tab: ↑ and ↓ go
    /// on choosing while it lasts.
    keys: Option<(u64, u64)>,
    pending_pictures: Vec<PendingPicture>,
    /// Orbitals the worker recomputed, by result key.
    computed: Vec<(String, Arc<qcdata::Orbitals>)>,
    computing: Option<Computing>,
    queued: Option<Queued>,
    /// The mesh being built, by registry key, and meshes that failed.
    building: Option<u64>,
    failed: Vec<(u64, String)>,
    /// Why the orbitals of a result could not be recomputed, by key.
    errors: Vec<(String, String)>,
    /// The canvas's drawing copy with the previewed figure, and what it
    /// was made from.
    preview: Option<(Stamp, Box<Document>)>,
    /// What the last sync saw; the same state needs no work.
    synced: Option<Synced>,
    /// The Canonical | Localized switch, once used.
    localized: Option<bool>,
    /// The chosen localized orbital, by result key and rank.
    ibo: Option<(String, usize)>,
    /// The localized orbital under the pointer in the list.
    hover: Option<usize>,
    /// Localized orbitals by result key, and the result being localized.
    ibos: Vec<(String, localized::Outcome)>,
    localizing: Option<String>,
}

impl Default for Orbitals {
    fn default() -> Self {
        Self {
            choice: None,
            iso: ISO,
            look: Look::default(),
            sliding: None,
            appearance: false,
            editing_phase: None,
            keys: None,
            pending_pictures: vec![],
            computed: vec![],
            computing: None,
            queued: None,
            building: None,
            failed: vec![],
            errors: vec![],
            preview: None,
            synced: None,
            localized: None,
            ibo: None,
            hover: None,
            ibos: vec![],
            localizing: None,
        }
    }
}

impl Orbitals {
    fn cached_row(
        &self,
        key: &str,
        spin: Spin,
        index: usize,
    ) -> Option<(&qcdata::BasisSet, &[f64])> {
        let (_, orbitals) = self.computed.iter().find(|(k, _)| k == key)?;
        compute::row(orbitals, spin, index)
    }

    /// Keep session rows with placed figures in the copy being written.
    pub(in crate::app) fn save_snapshot(&self, doc: Document) -> Document {
        self.export_snapshot(doc, None)
    }

    pub(in crate::app) fn export_snapshot(
        &self,
        mut doc: Document,
        selection: Option<&[u64]>,
    ) -> Document {
        if self.computed.is_empty() {
            return doc;
        }
        // Expand tables, attachments and abbreviations just as the exporter
        // does. Resolve the retained figures before pinning changes any result.
        let selected = selection.map(|ids| {
            reshiki::editing::selection_ids(&doc, ids)
                .into_iter()
                .collect()
        });
        let pins: Vec<_> = doc
            .orbital_pins_in(selected.as_ref())
            .flat_map(|(stored_index, orbital)| {
                let stored = &doc.science.results[stored_index];
                let rows = science::figure_rows(&doc.science, orbital);
                rows.into_iter().filter_map(move |(spin, index)| {
                    if stored_row(stored, spin, index as usize).is_some() {
                        return None;
                    }
                    let (basis, row) = self.cached_row(&orbital.result, spin, index as usize)?;
                    Some((stored_index, spin, index, basis, row))
                })
            })
            .collect();
        for (stored_index, spin, index, basis, row) in pins {
            let _ = science::pin_orbital(&mut doc, stored_index, spin, index, basis, row);
        }
        doc
    }
}

fn stored_row(stored: &Stored, spin: Spin, index: usize) -> Option<(&qcdata::BasisSet, &[f64])> {
    stored
        .result
        .orbitals
        .as_ref()
        .and_then(|o| compute::row(o, spin, index))
}

/// The chosen orbital: a result, a spin column and a level.
#[derive(Clone, Debug, PartialEq)]
struct Choice {
    pub result: String,
    pub column: usize,
    pub index: usize,
}

/// The shown result's storage index and Arc address.
type ResultId = (usize, usize);

/// The document state and figure a preview was made for.
#[derive(Clone, Debug, PartialEq)]
struct Stamp {
    revision: (u64, u64),
    shown: ResultId,
    model: usize,
    figure: Figure,
}

/// Everything the sync reads besides the drawing's revision.
#[derive(Clone, Debug, PartialEq)]
struct Synced {
    revision: (u64, u64, u64),
    visible: bool,
    shown: Option<ResultId>,
    choice: Option<Choice>,
    pending_pictures: Vec<PendingPicture>,
    iso: u32,
    look: Look,
    building: Option<u64>,
    computing: bool,
    queued: Option<Queued>,
    /// Recomputed row sets by result and row count.
    computed: Vec<(String, usize)>,
    counts: [usize; 2],
    meshes: u64,
    /// Which drawing the canvas shows: another preview may take over.
    display: usize,
    localized: Option<bool>,
    ibo: Option<(String, usize)>,
    ibos: Vec<String>,
    localizing: bool,
}

/// A recomputation in flight; dropping it (a closed tab, an answer) stops
/// the worker.
struct Computing {
    key: String,
    _task: iced::task::Handle,
    #[cfg(not(target_arch = "wasm32"))]
    cancel: reshiki_xtb_worker::client::Cancel,
}

impl Drop for Computing {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.cancel.cancel();
    }
}

/// What the tab shows for the palette's result.
pub(in crate::app::xtb) struct Target {
    pub key: String,
    row: u64,
    pub columns: Vec<Column>,
    /// The result's current 3D model, by index, when it shows the
    /// result's geometry.
    pub model: Option<usize>,
    /// Why no surface can be shown, in words.
    pub problem: Option<String>,
    /// The orbital pinned on the model.
    pub placed: Option<Figure>,
    /// The model linked to the molecule, whatever geometry it shows.
    pub linked: Option<usize>,
    /// This result's orbitals among that model's canvas panels.
    pub panels: Vec<OrbitalRef>,
    pub diagram: Option<u64>,
}

impl App {
    /// The Orbitals tab is on screen: the palette shows it docked at the
    /// bottom and expanded, or in the inspector's xTB page.
    fn xtb_orbitals_visible(&self) -> bool {
        self.xtb_view_visible(View::Orbitals)
    }

    /// The palette's `view` tab is on screen.
    pub(in crate::app::xtb) fn xtb_view_visible(&self, view: View) -> bool {
        self.xtb_palette_visible()
            && self.xtb_failed().is_none()
            && self.tab.xtb.palette.view == view
            && if self.xtb.dock.inspector {
                self.inspector_open
                    && self.inspector_tab == crate::app::InspectorTab::Predict
                    && self.xtb.page == super::Page::Xtb
            } else {
                !self.tab.xtb.palette.collapsed
            }
    }

    /// The tab's result, its levels and where its surface would go.
    pub(in crate::app::xtb) fn xtb_orbital_target(&self) -> Option<Target> {
        let shown = self.xtb_shown()?;
        let result = &shown.stored.result;
        let orbitals = result.orbitals.as_ref()?;
        let columns = levels::columns(orbitals);
        if columns.is_empty() {
            return None;
        }
        let key = science::result_key(result);
        let atom = shown.atoms.iter().flatten().next().copied();
        let model = atom.and_then(|atom| self.xtb_model(atom));
        let doc = &self.tab.doc;
        let shows = model.is_some_and(|m| {
            let points = doc.models[m].frame_positions();
            points.len() == shown.frame.positions_angstrom.len()
                && points
                    .iter()
                    .zip(&shown.frame.positions_angstrom)
                    // The renderer's own test (`figure_ready`).
                    .all(|(p, q)| {
                        (0..3)
                            .map(|k| (f64::from(p[k]) - q[k]).powi(2))
                            .sum::<f64>()
                            <= 1e-6
                    })
        });
        let placed = model
            .and_then(|m| doc.models[m].surface.clone())
            .filter(|figure| figure.orbital.result == key);
        let linked =
            atom.and_then(|atom| (doc.models.iter()).position(|m| m.linked_atoms.contains(&atom)));
        let panels = linked.map_or_else(Vec::new, |m| {
            (doc.models[m].panels.iter())
                .map(|p| p.figure.orbital.clone())
                .filter(|o| o.result == key)
                .collect()
        });
        let mut diagrams = doc.graphics.iter().filter_map(|g| {
            let mo = g.mo.as_deref()?;
            (mo.result == key && shown.atoms.contains(&Some(mo.molecule?))).then_some(g.id)
        });
        let diagram = diagrams
            .clone()
            .find(|id| self.tab.selected.contains(id))
            .or_else(|| diagrams.next());
        let problem = if shown.stale {
            Some(
                "The molecule changed after this calculation. Recalculate to show orbitals.".into(),
            )
        } else if model.is_none() {
            Some("The molecule has no current 3D model to show orbitals on.".into())
        } else if !shows {
            Some(
                "The 3D model shows another geometry than this result. Use the result's geometry in Steps to show orbitals."
                    .into(),
            )
        } else if let Some(bytes) = result.omitted_bytes {
            Some(format!(
                "Not saved in the file ({}). Reopen the original file to see orbitals.",
                super::results::size(bytes)
            ))
        } else if orbitals.basis.is_none() && !matches!(result.settings, Settings::Xtb(_)) {
            Some(
                "This file's orbital shapes are not available: its basis uses functions ReShiki does not read yet (see the warnings when it opened)."
                    .into(),
            )
        } else if orbitals.basis.is_none()
            && !super::available()
            && self
                .tab
                .xtb
                .orbitals
                .computed
                .iter()
                .all(|(k, _)| *k != key)
        {
            Some("Needs xTB to show: this build cannot recompute orbitals.".into())
        } else if cfg!(target_arch = "wasm32") {
            Some("Orbital surfaces are drawn in the desktop app.".into())
        } else {
            self.tab
                .xtb
                .orbitals
                .errors
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, error)| error.clone())
        };
        Some(Target {
            key,
            row: shown.stored.row,
            columns,
            model: model.filter(|_| shows),
            problem,
            placed,
            linked,
            panels,
            diagram,
        })
    }

    /// The chosen orbital of `target`: the tab's, else the pinned figure's,
    /// else the HOMO (the first level without occupations).
    fn xtb_orbital_choice(&self, target: &Target) -> Choice {
        let state = &self.tab.xtb.orbitals;
        if let Some(choice) = (state.choice.as_ref())
            .filter(|c| c.result == target.key && c.column < target.columns.len())
        {
            return choice.clone();
        }
        if let Some(figure) = target.placed.as_ref().filter(|f| !f.orbital.localized) {
            let column = (target.columns.iter())
                .position(|c| c.spin == figure.orbital.spin)
                .unwrap_or(0);
            // A saved index outside the spectrum falls back to its last level.
            let last = target.columns[column].energies_ev.len() - 1;
            return Choice {
                result: target.key.clone(),
                column,
                index: (figure.orbital.index as usize).min(last),
            };
        }
        Choice {
            result: target.key.clone(),
            column: 0,
            index: target.columns[0].homo().unwrap_or(0),
        }
    }

    /// The orbital the tab shows: the chosen localized one, or level.
    fn xtb_orbital_pick(&self, target: &Target) -> Option<Pick> {
        if self.xtb_localized_shown(target) {
            return self.xtb_ibo_chosen(target).map(Pick::Ibo);
        }
        let choice = self.xtb_orbital_choice(target);
        Some(Pick::Level(choice.column, choice.index))
    }

    /// `pick` in the tab's isovalue and look, with its caption:
    /// "HOMO−1 (−9.12 eV)", or "σ O1–H2" for a localized orbital.
    fn xtb_pick_panel(&self, target: &Target, pick: Pick) -> Option<Panel> {
        let (orbital, caption) = match pick {
            Pick::Level(column, index) => {
                let column = target.columns.get(column)?;
                let energy = super::state::signed(*column.energies_ev.get(index)?, 2);
                let orbital = OrbitalRef {
                    result: target.key.clone(),
                    spin: column.spin,
                    index: index as u32,
                    localized: false,
                };
                (orbital, format!("{} ({energy} eV)", column.name(index)))
            }
            Pick::Ibo(rank) => (
                self.xtb_ibo_orbital(&target.key, rank)?,
                self.xtb_ibo_label(&target.key, rank)?,
            ),
        };
        let (iso, look) = self.xtb_orbital_settings(target);
        let figure = Figure {
            orbital,
            iso,
            look,
            snapshot: None,
        };
        Some(Panel { figure, caption })
    }

    /// Every row `pick` needs is at hand: it can be placed.
    fn xtb_pick_ready(&self, target: &Target, pick: Pick) -> bool {
        let doc = &self.tab.doc;
        (target.model.zip(self.xtb_pick_panel(target, pick)))
            .and_then(|(model, panel)| pins(doc, &doc.models[model], [&panel.figure.orbital]))
            .is_some_and(|pins| {
                pins.iter().all(|&(stored, spin, index)| {
                    (self.xtb_orbital_row(&doc.science.results[stored], spin, index as usize))
                        .is_some()
                })
            })
    }

    fn xtb_orbital_result_id(&self) -> Option<ResultId> {
        self.xtb_shown_entry()
            .map(|(index, stored)| (index, Arc::as_ptr(&stored.result) as usize))
    }

    /// The canvas's drawing with the previewed orbital, while the Orbitals
    /// tab is in front.
    pub(super) fn xtb_orbital_preview(&self) -> Option<&Document> {
        let (stamp, doc) = self.tab.xtb.orbitals.preview.as_ref()?;
        (stamp.revision == (self.tab.file_epoch, self.tab.revision)
            && Some(stamp.shown) == self.xtb_orbital_result_id())
        .then_some(doc.as_ref())
    }

    /// After every message: keep the preview in step with the tab and the
    /// drawing, and start the work the shown figures still need. Cheap when
    /// nothing it reads changed.
    pub(in crate::app) fn xtb_orbitals_sync(&mut self) -> Task<Message> {
        self.xtb_mo_retire_invalid_pictures();
        let state = &self.tab.xtb.orbitals;
        let visible = self.xtb_orbitals_visible();
        let shown = self.xtb_orbital_result_id();
        let synced = Synced {
            revision: (self.tab.id.0, self.tab.file_epoch, self.tab.revision),
            visible,
            shown,
            choice: state.choice.clone(),
            pending_pictures: state.pending_pictures.clone(),
            iso: state.iso.to_bits(),
            look: state.look,
            building: state.building,
            computing: state.computing.is_some(),
            queued: state.queued.clone(),
            computed: state
                .computed
                .iter()
                .map(|(k, o)| (k.clone(), o.alpha.rows.len()))
                .collect(),
            counts: [state.failed.len(), state.errors.len()],
            meshes: surface::draw::generation(),
            display: std::ptr::from_ref(self.display_document()) as usize,
            localized: state.localized,
            ibo: state.ibo.clone(),
            ibos: state.ibos.iter().map(|(k, _)| k.clone()).collect(),
            localizing: state.localizing.is_some(),
        };
        if state.synced.as_ref() == Some(&synced) {
            return Task::none();
        }
        self.tab.xtb.orbitals.synced = Some(synced);
        self.xtb_orbitals_preview_sync(shown.filter(|_| visible));
        self.xtb_orbitals_feed()
    }

    fn xtb_orbitals_preview_sync(&mut self, shown: Option<ResultId>) {
        let wanted = (|| {
            let shown = shown?;
            let target = self.xtb_orbital_target()?;
            let model = target.model.filter(|_| target.problem.is_none())?;
            let figure = self
                .xtb_pick_panel(&target, self.xtb_orbital_pick(&target)?)?
                .figure;
            // The pinned orbital shows itself; another one is previewed in
            // its place without editing the drawing.
            if target
                .placed
                .as_ref()
                .is_some_and(|p| p.orbital == figure.orbital)
            {
                return None;
            }
            Some(Stamp {
                revision: (self.tab.file_epoch, self.tab.revision),
                shown,
                model,
                figure,
            })
        })();
        let state = &mut self.tab.xtb.orbitals;
        match wanted {
            None => state.preview = None,
            Some(stamp) if state.preview.as_ref().is_some_and(|(s, _)| *s == stamp) => {}
            Some(stamp) => {
                let mut doc = self.tab.doc.clone();
                doc.models[stamp.model].surface = Some(stamp.figure.clone());
                if let Some(volume) = &mut doc.models[stamp.model].volume {
                    volume.placed = None;
                }
                show_in_3d(&mut doc, stamp.model);
                self.tab.xtb.orbitals.preview = Some((stamp, Box::new(doc)));
            }
        }
    }

    /// Start a mesh build or a recomputation for the first figure on the
    /// canvas that needs one; one of each at a time.
    fn xtb_orbitals_feed(&mut self) -> Task<Message> {
        // The browser draws saved snapshots only: no threads for meshes.
        if cfg!(target_arch = "wasm32") {
            return Task::none();
        }
        let doc = self.display_document();
        // The main models, their panels, and the diagram's own small models.
        let models: Vec<std::borrow::Cow<'_, reshiki::models3d::Model3d>> = doc
            .models
            .iter()
            .filter(|model| model.figures().next().is_some())
            .flat_map(|model| {
                std::iter::once(std::borrow::Cow::Borrowed(model)).chain(
                    reshiki::models3d::panels(doc, model)
                        .into_iter()
                        .map(|(small, _)| std::borrow::Cow::Owned(small)),
                )
            })
            .chain(
                doc.graphics
                    .iter()
                    .flat_map(|g| g.mo_picture_models(doc).map(std::borrow::Cow::Owned)),
            )
            .collect();
        let state = &self.tab.xtb.orbitals;
        let mut recompute = self.xtb_mo_recompute();
        let mut asked = None;
        // Placements queued for rows of the shown result; the recomputation
        // always brings the frontier a diagram needs.
        if recompute.is_none()
            && state.computing.is_none()
            && let Some(queued) = &state.queued
            && let Some((_, stored)) = self.xtb_orbital_stored()
            && stored.row == queued.row
            && science::result_key(&stored.result) == queued.key
            && let Some(frame) = self.tab.doc.science.frame(&stored.result.frame)
        {
            let rows = (queued.panels.iter())
                .filter_map(|pick| match pick {
                    Pick::Level(_, index) => Some(*index as u32),
                    Pick::Ibo(_) => None,
                })
                .collect();
            recompute = Some((stored.result.clone(), frame.clone(), rows));
            asked = Some(queued.panels.clone());
        }
        let mut build = None;
        let mut failed = vec![];
        // Results whose placed localized orbitals wait for localizing.
        let mut localize = vec![];
        for model in &models {
            let model = model.as_ref();
            let Some(figure) = &model.surface else {
                continue;
            };
            if surface::draw::volume_build(doc, model).is_some() {
                continue;
            }
            let Some(key) = surface::draw::key(doc, model) else {
                continue;
            };
            if state.building == Some(key)
                || state.failed.iter().any(|(k, _)| *k == key)
                || !surface::draw::figure_ready(doc, model)
                || surface::draw::registered(key).is_some()
            {
                continue;
            }
            let Some((_, stored)) = science::figure_result(doc, model) else {
                continue;
            };
            let result = &stored.result;
            let index = figure.orbital.index as usize;
            let row = if figure.orbital.localized {
                self.xtb_ibo_row(&figure.orbital.result, index)
            } else {
                (self.xtb_orbital_row(stored, figure.orbital.spin, index))
                    .map(|(basis, row)| (basis.clone(), row.to_vec()))
            };
            match row {
                Some((basis, row)) if build.is_none() && state.building.is_none() => {
                    let points = model.frame_positions();
                    build = Some((key, basis, row, points, figure.iso));
                }
                Some(_) => {}
                None if figure.orbital.localized => match self.xtb_ibos(&figure.orbital.result) {
                    Some(Err(error)) => failed.push((key, error.clone())),
                    Some(Ok(_)) => {
                        failed.push((key, "This localized orbital is not in the result".into()));
                    }
                    None => localize.push(result.clone()),
                },
                None if !levels_hold(result, figure.orbital.spin, index) => {
                    failed.push((key, "This orbital is not in the result".to_owned()));
                }
                None if matches!(result.settings, Settings::Xtb(_))
                    && super::available()
                    && state.computing.is_none()
                    && !state
                        .errors
                        .iter()
                        .any(|(k, _)| *k == figure.orbital.result) =>
                {
                    let frame = doc.science.frame(&result.frame).cloned();
                    recompute = recompute
                        .or(frame.map(|f| (result.clone(), f, vec![figure.orbital.index])));
                }
                None => {}
            }
        }
        // The tab's HOMO + LUMO preset needs its rows, even when a placed
        // figure already has its own (a reopened drawing).
        if recompute.is_none()
            && state.computing.is_none()
            && self.xtb_orbitals_visible()
            && let Some(target) = self.xtb_orbital_target()
            && target.problem.is_none()
            && self.xtb_orbital_frontier(&target).is_none()
            && let choice = self.xtb_orbital_choice(&target)
            && let Some(column) = target.columns.get(choice.column)
            && let (Some(homo), Some(lumo)) = (column.homo(), column.lumo())
            && let Some((_, stored)) = self.xtb_orbital_stored()
            && matches!(stored.result.settings, Settings::Xtb(_))
            && super::available()
            && !state.errors.iter().any(|(k, _)| *k == target.key)
            && let Some(frame) = self.tab.doc.science.frame(&stored.result.frame)
        {
            // The chosen column's pair (β's can lie outside the rows around
            // α's frontier) and the shown level, so neither evicts the other.
            let rows = [homo, lumo, choice.index].map(|i| i as u32).to_vec();
            recompute = Some((stored.result.clone(), frame.clone(), rows));
        }
        // The shown xTB result lists its localized orbitals and each MO's makeup.
        if self.xtb_orbitals_visible()
            && let Some((_, stored)) = self.xtb_orbital_stored()
            && matches!(stored.result.settings, Settings::Xtb(_))
            && self
                .xtb_orbital_target()
                .is_some_and(|t| t.problem.is_none())
        {
            localize.push(stored.result.clone());
        }
        let mut tasks = vec![];
        for result in localize {
            let (task, needs_rows) = self.xtb_ibos_start(&result);
            tasks.push(task);
            let state = &self.tab.xtb.orbitals;
            let key = science::result_key(&result);
            if needs_rows
                && recompute.is_none()
                && state.computing.is_none()
                && super::available()
                && !state.errors.iter().any(|(k, _)| *k == key)
                && let Some(frame) = self.tab.doc.science.frame(&result.frame)
            {
                recompute = Some((result, frame.clone(), vec![]));
            }
        }
        let tab = self.tab.id;
        self.tab.xtb.orbitals.failed.extend(failed);
        if let Some((key, basis, row, points, iso)) = build {
            self.tab.xtb.orbitals.building = Some(key);
            tasks.push(Task::perform(
                off_thread(move || compute::meshes(&basis, &row, &points, iso)),
                move |meshes| routed(tab, Action::Built(key, meshes)),
            ));
        }
        if let Some((result, frame, rows)) = recompute {
            tasks.push(self.xtb_orbitals_recompute(result, frame, rows));
            if let Some(queued) = self.tab.xtb.orbitals.queued.as_mut()
                && asked.is_some()
            {
                queued.asked = asked;
            }
        }
        Task::batch(tasks)
    }

    /// The coefficient row of an orbital of `stored`: kept with the result,
    /// or recomputed in this session.
    fn xtb_orbital_row<'a>(
        &'a self,
        stored: &'a Stored,
        spin: Spin,
        index: usize,
    ) -> Option<(&'a qcdata::BasisSet, &'a [f64])> {
        stored_row(stored, spin, index).or_else(|| {
            self.tab
                .xtb
                .orbitals
                .cached_row(&science::result_key(&stored.result), spin, index)
        })
    }

    #[cfg(target_arch = "wasm32")]
    fn xtb_orbitals_recompute(
        &mut self,
        _: Arc<CalcResult>,
        _: Arc<qcdata::Frame>,
        _: Vec<u32>,
    ) -> Task<Message> {
        Task::none()
    }

    /// Recompute the frontier orbitals of `result`, and `wanted`.
    #[cfg(not(target_arch = "wasm32"))]
    fn xtb_orbitals_recompute(
        &mut self,
        result: Arc<CalcResult>,
        frame: Arc<qcdata::Frame>,
        wanted: Vec<u32>,
    ) -> Task<Message> {
        let key = science::result_key(&result);
        let levels = result
            .orbitals
            .as_ref()
            .map_or(0, |o| o.alpha.energies_hartree.len() as u32);
        let frontier = result
            .orbitals
            .as_ref()
            .and_then(|o| levels::columns(o).first().and_then(|c| c.occupied))
            .unwrap_or(0) as u32;
        // Every occupied row, which localizing needs, and virtual ones around the gap.
        let occupied: Vec<u32> = result
            .orbitals
            .iter()
            .flat_map(|o| science::occupied_rows(o).map(|(_, row)| row))
            .collect();
        let mut rows: Vec<u32> = (0..(frontier + AROUND).min(levels))
            .chain(occupied)
            .chain(wanted.into_iter().filter(|&row| row < levels))
            .collect();
        rows.sort_unstable();
        rows.dedup();
        let cancel = reshiki_xtb_worker::client::Cancel::default();
        let worker = cancel.clone();
        let reply = key.clone();
        let tab = self.tab.id;
        let (task, handle) = Task::perform(
            off_thread(move || {
                reshiki_xtb_jobs::orbitals::recompute(&result, &frame, rows, &worker).map(Arc::new)
            }),
            move |orbitals| routed(tab, Action::Computed(reply.clone(), orbitals)),
        )
        .abortable();
        self.tab.xtb.orbitals.computing = Some(Computing {
            key,
            _task: handle.abort_on_drop(),
            cancel,
        });
        task
    }

    pub(super) fn xtb_orbitals(&mut self, action: Action) -> Task<Message> {
        if !matches!(
            action,
            Action::Iso(_) | Action::Opacity(_) | Action::Computed(..) | Action::Built(..)
        ) {
            self.tab.xtb.orbitals.sliding = None;
        }
        match action {
            Action::Computed(key, outcome) => {
                let state = &mut self.tab.xtb.orbitals;
                if state.computing.as_ref().is_some_and(|c| c.key == key) {
                    state.computing = None;
                }
                match outcome {
                    Ok(orbitals) => {
                        state.computed.retain(|(k, _)| *k != key);
                        state.computed.push((key.clone(), orbitals));
                        if state.computed.len() > COMPUTED {
                            state.computed.remove(0);
                        }
                        // Linked pictures use these cached rows for drawing. Save-time
                        // snapshots keep their appearance without another history edit.
                        self.xtb_mo_finish_pictures(&key);
                        self.xtb_orbital_finish_queued(&key);
                    }
                    Err(error) => {
                        let waiting = state.pending_pictures.len();
                        state
                            .pending_pictures
                            .retain(|p| p.picture.figure.orbital.result != key);
                        let queued = state.queued.take_if(|q| q.key == key).is_some();
                        if waiting != state.pending_pictures.len() || queued {
                            self.status = "Could not compute the orbital".into();
                            self.error = true;
                        }
                        state.errors.retain(|(k, _)| *k != key);
                        state
                            .errors
                            .push((key, format!("Orbitals could not be computed: {error}")));
                    }
                }
            }
            Action::Built(key, outcome) => {
                let state = &mut self.tab.xtb.orbitals;
                if state.building == Some(key) {
                    state.building = None;
                }
                match outcome {
                    Ok(meshes) => surface::draw::register(key, meshes.0),
                    Err(error) => state.failed.push((key, error)),
                }
            }
            Action::Choose(column, index) => self.xtb_orbital_choose(column, index),
            Action::Localized(on) => {
                let state = &mut self.tab.xtb.orbitals;
                state.localized = Some(on);
                state.hover = None;
            }
            Action::ChooseIbo(rank) => self.xtb_ibo_choose(rank),
            Action::HoverIbo(rank, true) => self.tab.xtb.orbitals.hover = Some(rank),
            Action::HoverIbo(rank, false) => {
                self.tab
                    .xtb
                    .orbitals
                    .hover
                    .take_if(|hovered| *hovered == rank);
            }
            Action::Localizing(key, outcome) => self.xtb_ibos_done(key, outcome),
            Action::Column(column) => {
                let Some(target) = self.xtb_orbital_target() else {
                    return Task::none();
                };
                let choice = self.xtb_orbital_choice(&target);
                let Some(spectrum) = target.columns.get(column) else {
                    return Task::none();
                };
                // The same level name in the other spin, counted from its
                // frontier (its LUMO when it has no occupied level).
                let from = target.columns[choice.column].occupied.unwrap_or(0) as i64;
                let to = spectrum.occupied.unwrap_or(0) as i64;
                let last = spectrum.energies_ev.len() as i64 - 1;
                let index = (to + choice.index as i64 - from).clamp(0, last.max(0));
                self.xtb_orbital_choose(column, index as usize);
            }
            Action::Homo | Action::Lumo => {
                let Some(target) = self.xtb_orbital_target() else {
                    return Task::none();
                };
                let column = self.xtb_orbital_choice(&target).column;
                let spectrum = &target.columns[column];
                let index = if matches!(action, Action::Homo) {
                    spectrum.homo()
                } else {
                    spectrum.lumo()
                };
                if let Some(index) = index {
                    self.xtb_orbital_choose(column, index);
                }
            }
            Action::Step(step) => {
                let Some(target) = self.xtb_orbital_target() else {
                    return Task::none();
                };
                let choice = self.xtb_orbital_choice(&target);
                let last = target.columns[choice.column].energies_ev.len() as i64 - 1;
                // ↑ goes up the diagram: to higher levels.
                let index = (choice.index as i64 + i64::from(step)).clamp(0, last.max(0));
                self.xtb_orbital_choose(choice.column, index as usize);
            }
            Action::Iso(iso) | Action::Preset(iso) => {
                let iso = iso.clamp(*ISO_RANGE.start(), *ISO_RANGE.end());
                self.xtb_orbital_setting(|figure| figure.iso = iso, |state| state.iso = iso);
            }
            Action::Opacity(opacity) => {
                let opacity = opacity.clamp(20, 100);
                self.xtb_orbital_setting(
                    |figure| figure.look.opacity = opacity,
                    |state| state.look.opacity = opacity,
                );
            }
            Action::Settle => {}
            Action::Look(choice) => self.xtb_orbital_setting(
                |figure| figure.look = choice.apply(figure.look),
                |state| state.look = choice.apply(state.look),
            ),
            Action::MeshLines(on) => {
                let lines = move |look: Look| match look.fill {
                    Fill::None => look,
                    _ => Look { mesh: on, ..look },
                };
                self.xtb_orbital_setting(
                    |figure| figure.look = lines(figure.look),
                    |state| state.look = lines(state.look),
                );
            }
            Action::EditPhase(phase) => {
                self.tab.xtb.orbitals.editing_phase = phase.filter(|&p| p < 2);
            }
            Action::PhaseColor(phase, color) => {
                if phase >= 2 {
                    return Task::none();
                }
                let theme_phases = reshiki::canvas_theme::orbital_phases(&self.tab.doc);
                let apply = move |look: Look| {
                    let mut phases = look.phase_colors.unwrap_or([
                        reshiki::palette::Color::Custom(theme_phases[0]),
                        reshiki::palette::Color::Custom(theme_phases[1]),
                    ]);
                    phases[phase] = color;
                    Look {
                        phase_colors: Some(phases),
                        ..look
                    }
                };
                self.xtb_orbital_setting(
                    |figure| figure.look = apply(figure.look),
                    |state| state.look = apply(state.look),
                );
            }
            Action::ResetPhaseColors => {
                self.tab.xtb.orbitals.editing_phase = None;
                self.xtb_orbital_setting(
                    |figure| figure.look.phase_colors = None,
                    |state| state.look.phase_colors = None,
                );
            }
            Action::Place => self.xtb_orbital_place(),
            Action::Panel(pick, on) => {
                let Some(target) = self.xtb_orbital_target() else {
                    return Task::none();
                };
                let at = (target.linked.zip(self.xtb_pick_panel(&target, pick))).and_then(
                    |(model, panel)| {
                        let panels = &self.tab.doc.models[model].panels;
                        let at = (panels.iter())
                            .position(|p| p.figure.orbital == panel.figure.orbital)?;
                        Some((model, at))
                    },
                );
                match (on, at) {
                    (true, None) => self.xtb_orbital_add_panels(&target, &[pick]),
                    (false, Some((model, at))) => self.xtb_orbital_remove_panels(model, Some(at)),
                    (false, None) => {
                        if let Some(queued) = &mut self.tab.xtb.orbitals.queued
                            && queued.matches(&target)
                        {
                            queued.panels.retain(|&queued| queued != pick);
                        }
                    }
                    (true, Some(_)) => {}
                }
            }
            Action::PlaceFrontier => {
                let Some(target) = self.xtb_orbital_target() else {
                    return Task::none();
                };
                let column = self.xtb_orbital_choice(&target).column;
                let spectrum = &target.columns[column];
                if let (Some(homo), Some(lumo)) = (spectrum.homo(), spectrum.lumo()) {
                    self.xtb_orbital_add_panels(
                        &target,
                        &[Pick::Level(column, homo), Pick::Level(column, lumo)],
                    );
                }
            }
            Action::RemovePanels(model, panel) => self.xtb_orbital_remove_panels(model, panel),
            Action::PanelLabels(model, show) => {
                if self
                    .tab
                    .doc
                    .models
                    .get(model)
                    .is_some_and(|m| m.show_panel_labels != show)
                {
                    let before = self.tab.doc.clone();
                    if let Some(m) = self.tab.doc.models.get_mut(model) {
                        m.show_panel_labels = show;
                    }
                    self.error = false;
                    self.changed(before);
                }
            }
            Action::PanelLabelColor(model, color) => {
                if self
                    .tab
                    .doc
                    .models
                    .get(model)
                    .is_some_and(|m| m.panel_label_color != color)
                {
                    let before = self.tab.doc.clone();
                    if let Some(m) = self.tab.doc.models.get_mut(model) {
                        m.panel_label_color = color;
                    }
                    self.remember_custom(Some(color), &before);
                    self.error = false;
                    self.changed(before);
                    self.sync_color_input();
                }
            }
            Action::ShowPanels(model) => {
                let doc = &self.tab.doc;
                let result = (doc.models.get(model))
                    .and_then(|m| {
                        let panel = m.panels.first()?;
                        science::figure_result_for(doc, m, &panel.figure.orbital)
                    })
                    .map(|(_, stored)| Arc::clone(&stored.result));
                if let Some(result) = result {
                    self.xtb_open_view(&result, View::Orbitals);
                }
            }
            Action::PlaceDiagram { for_selection } => self.xtb_mo_place(for_selection),
            Action::ToggleDiagramPicture(id, column, index) => {
                self.xtb_mo_toggle_picture(id, column, index)
            }
            Action::DescribeDiagramLevel(id, column, index) => {
                self.xtb_mo_describe_level(id, column, index);
            }
            Action::EditDiagram(id, edit) => self.xtb_mo_edit(id, edit),
            Action::Appearance(open) => self.tab.xtb.orbitals.appearance = open,
            Action::Remove => {
                let Some(model) = self
                    .xtb_orbital_target()
                    .and_then(|t| t.placed.and(t.model))
                else {
                    return Task::none();
                };
                let mut doc = self.tab.doc.clone();
                doc.models[model].surface = None;
                let before = std::mem::replace(&mut self.tab.doc, doc);
                self.changed(before);
                self.status = format!(
                    "Removed the orbital from the model · {} restores it",
                    undo_key()
                );
                self.error = false;
            }
        }
        Task::none()
    }

    /// Choose a level: the preview follows; the drawing stays as it is.
    fn xtb_orbital_choose(&mut self, column: usize, index: usize) {
        let Some(target) = self.xtb_orbital_target() else {
            return;
        };
        let Some(spectrum) = target.columns.get(column) else {
            return;
        };
        if index >= spectrum.energies_ev.len() {
            return;
        }
        self.status = format!(
            "{} · {} eV",
            spectrum.name(index),
            super::state::signed(spectrum.energies_ev[index], 2)
        );
        self.error = false;
        // Choosing again retries a recomputation that failed.
        let state = &mut self.tab.xtb.orbitals;
        state.errors.retain(|(k, _)| *k != target.key);
        state.localized = Some(false);
        state.choice = Some(Choice {
            result: target.key,
            column,
            index,
        });
        state.keys = Some((self.tab.file_epoch, self.tab.revision));
    }

    /// A setting: the preview takes it, a placed figure changes as an Undo
    /// step (a held slider's changes share one).
    fn xtb_orbital_setting(
        &mut self,
        placed: impl FnOnce(&mut Figure),
        preview: impl FnOnce(&mut Orbitals),
    ) {
        let Some(model) = self
            .xtb_orbital_target()
            .and_then(|t| t.placed.and(t.model))
        else {
            preview(&mut self.tab.xtb.orbitals);
            return;
        };
        let mut doc = self.tab.doc.clone();
        let Some(figure) = doc.models[model].surface.as_mut() else {
            return;
        };
        placed(figure);
        figure.snapshot = None;
        if doc == self.tab.doc {
            return;
        }
        let continuing =
            self.tab.xtb.orbitals.sliding == Some((self.tab.file_epoch, self.tab.revision));
        let before = std::mem::replace(&mut self.tab.doc, doc);
        self.changed_continuing(before, continuing);
        self.tab.xtb.orbitals.sliding = Some((self.tab.file_epoch, self.tab.revision));
    }

    /// Keep the coefficient rows `pins` with their results, then `edit` the
    /// drawing: one Undo step. False while a row is not at hand, or when it
    /// cannot be kept (`self.error` then says why). Every placement of a
    /// computed orbital goes through here.
    fn xtb_orbital_commit(&mut self, pins: &[Pin], edit: impl FnOnce(&mut Document)) -> bool {
        let mut doc = self.tab.doc.clone();
        for &(stored_index, spin, index) in pins {
            let Some(stored) = doc.science.results.get(stored_index) else {
                return false;
            };
            if stored_row(stored, spin, index as usize).is_some() {
                continue;
            }
            let Some((basis, row)) = (self.xtb_orbital_row(stored, spin, index as usize))
                .map(|(basis, row)| (basis.clone(), row.to_vec()))
            else {
                return false;
            };
            if let Err(error) =
                science::pin_orbital(&mut doc, stored_index, spin, index, &basis, &row)
            {
                self.status = format!("The orbital cannot be kept with the drawing: {error}");
                self.error = true;
                return false;
            }
        }
        edit(&mut doc);
        self.xtb_follow_results(&doc);
        let before = std::mem::replace(&mut self.tab.doc, doc);
        self.error = false;
        self.changed(before);
        !self.error
    }

    /// Pin to model, or Replace on model: the shown orbital on the
    /// molecule's model itself.
    fn xtb_orbital_place(&mut self) {
        let Some(target) = self.xtb_orbital_target().filter(|t| t.problem.is_none()) else {
            return;
        };
        let Some((model, panel)) = target.model.zip(
            (self.xtb_orbital_pick(&target)).and_then(|pick| self.xtb_pick_panel(&target, pick)),
        ) else {
            return;
        };
        if (target.placed.as_ref()).is_some_and(|p| p.orbital == panel.figure.orbital) {
            return;
        }
        let doc = &self.tab.doc;
        let Some(pins) = pins(doc, &doc.models[model], [&panel.figure.orbital]) else {
            return;
        };
        let Panel { figure, caption } = panel;
        let status = if target.placed.is_some() {
            format!(
                "Replaced the model's orbital with {caption} · {} undoes it",
                undo_key()
            )
        } else {
            format!("Pinned {caption} to the model · {} removes it", undo_key())
        };
        if self.xtb_orbital_commit(&pins, |doc| {
            doc.models[model].surface = Some(figure);
            show_in_3d(doc, model);
        }) {
            self.status = status;
        }
    }

    /// Add those of `picks` the canvas does not show yet as captioned
    /// panels under the molecule, keeping their rows: one Undo step.
    fn xtb_orbital_add_panels(&mut self, target: &Target, picks: &[Pick]) {
        let Some(model) = target.model.filter(|_| target.problem.is_none()) else {
            return;
        };
        // Rows the session lacks come first; the panels follow them.
        if picks.iter().any(|&pick| !self.xtb_pick_ready(target, pick))
            && picks
                .iter()
                .all(|&pick| self.xtb_pick_recoverable(target, pick))
        {
            self.xtb_orbital_queue(target, picks, false);
            return;
        }
        let mut panels: Vec<Panel> = vec![];
        for panel in picks
            .iter()
            .filter_map(|&pick| self.xtb_pick_panel(target, pick))
        {
            let orbital = &panel.figure.orbital;
            if !target.panels.contains(orbital)
                && !panels.iter().any(|p| p.figure.orbital == *orbital)
            {
                panels.push(panel);
            }
        }
        let doc = &self.tab.doc;
        let orbitals = panels.iter().map(|p| &p.figure.orbital);
        let Some(pins) = pins(doc, &doc.models[model], orbitals).filter(|_| !panels.is_empty())
        else {
            return;
        };
        let status = match panels.as_slice() {
            [panel] => format!(
                "Added {} to the canvas · {} removes it",
                panel.caption,
                undo_key()
            ),
            _ => format!(
                "Placed {} orbital panels · {} removes them",
                panels.len(),
                undo_key()
            ),
        };
        if self.xtb_orbital_commit(&pins, |doc| {
            doc.models[model].panels.extend(panels);
            show_in_3d(doc, model);
        }) {
            self.status = status;
            self.reveal_model_panels(model);
        }
    }

    /// Wait for the rows of `target`'s result: `panels` and the MO
    /// diagram then place as if they had been at hand.
    fn xtb_orbital_queue(&mut self, target: &Target, panels: &[Pick], diagram: bool) {
        let queued = &mut self.tab.xtb.orbitals.queued;
        let queued = match queued {
            Some(queued) if queued.matches(target) => queued,
            _ => queued.insert(Queued {
                key: target.key.clone(),
                row: target.row,
                panels: vec![],
                diagram: false,
                asked: None,
            }),
        };
        for &pick in panels {
            if !queued.panels.contains(&pick) {
                queued.panels.push(pick);
            }
        }
        queued.diagram |= diagram;
        self.status = "Computing the orbitals to place…".into();
        self.error = false;
    }

    /// Place what waited for `key`'s rows and has them: the panels as one
    /// Undo step, a waiting MO diagram as another. Picks the reply was asked
    /// for and still lacks report an error; picks ticked since, or left out by
    /// another recomputation, wait for the next request.
    fn xtb_orbital_finish_queued(&mut self, key: &str) {
        let Some(mut queued) = self.tab.xtb.orbitals.queued.take_if(|q| q.key == key) else {
            return;
        };
        let Some(target) = self.xtb_orbital_target().filter(|t| queued.matches(t)) else {
            return;
        };
        let asked = queued.asked.take();
        let was_asked = |pick: &Pick| asked.as_ref().is_some_and(|asked| asked.contains(pick));
        let (ready, waiting): (Vec<_>, Vec<_>) =
            (queued.panels.iter()).partition(|&&pick| self.xtb_pick_ready(&target, pick));
        let lost = waiting.iter().any(was_asked);
        queued.panels = waiting
            .into_iter()
            .filter(|pick| !was_asked(pick))
            .collect();
        let diagram = queued.diagram && self.xtb_orbital_frontier(&target).is_some();
        let lost = lost || (queued.diagram && !diagram && asked.is_some());
        queued.diagram &= !diagram && asked.is_none();
        if diagram {
            self.xtb_mo_place(false);
        }
        if !ready.is_empty() {
            // Placing the diagram selects it, which can change the shown result.
            self.xtb_orbital_add_panels(&target, &ready);
        }
        if lost {
            self.status = "Could not compute the orbital".into();
            self.error = true;
        }
        if !queued.panels.is_empty() || queued.diagram {
            self.tab.xtb.orbitals.queued = Some(queued);
        }
    }

    /// Whether `pick` is queued for the canvas, its rows still computing.
    pub(super) fn xtb_pick_queued(&self, target: &Target, pick: Pick) -> bool {
        (self.tab.xtb.orbitals.queued.as_ref())
            .is_some_and(|q| q.matches(target) && q.panels.contains(&pick))
    }

    /// The shown xTB result can recompute the rows of `pick` this session
    /// lacks: a canonical level, not a localized orbital.
    pub(super) fn xtb_pick_recoverable(&self, target: &Target, pick: Pick) -> bool {
        matches!(pick, Pick::Level(..)) && self.xtb_rows_recoverable(target)
    }

    fn xtb_rows_recoverable(&self, target: &Target) -> bool {
        target.problem.is_none()
            && super::available()
            && !(self.tab.xtb.orbitals.errors.iter()).any(|(k, _)| *k == target.key)
            && self.xtb_orbital_stored().is_some_and(|(_, stored)| {
                matches!(stored.result.settings, Settings::Xtb(_))
                    && science::result_key(&stored.result) == target.key
                    && self.tab.doc.science.frame(&stored.result.frame).is_some()
            })
    }

    /// Remove panel `panel` of model `model`, or (None) all its orbital
    /// panels; the kept rows stay for Undo.
    fn xtb_orbital_remove_panels(&mut self, model: usize, panel: Option<usize>) {
        let Some(panels) = self.tab.doc.models.get(model).map(|m| &m.panels) else {
            return;
        };
        let what = match panel {
            Some(at) => match panels.get(at) {
                Some(panel) => panel.caption.clone(),
                None => return,
            },
            None if panels.is_empty() => return,
            None => "the orbital panels".to_owned(),
        };
        let mut doc = self.tab.doc.clone();
        let panels = &mut doc.models[model].panels;
        match panel {
            Some(at) => drop(panels.remove(at)),
            None => panels.clear(),
        }
        let before = std::mem::replace(&mut self.tab.doc, doc);
        self.changed(before);
        self.status = format!("Removed {what} · {} restores it", undo_key());
        self.error = false;
    }

    /// ↑ and ↓ choose orbitals after one was chosen in the tab, while it is
    /// on screen and nothing is selected.
    pub(in crate::app) fn xtb_orbital_keys(&self) -> bool {
        self.tab.xtb.orbitals.keys == Some((self.tab.file_epoch, self.tab.revision))
            && self.tab.selected.is_empty()
            && self.connecting().is_none()
            && self.xtb_orbitals_visible()
            && self.xtb_orbital_target().is_some()
    }

    /// What the tab says about the work in flight for the shown figure.
    fn xtb_orbital_busy(&self, target: &Target) -> Option<String> {
        let state = &self.tab.xtb.orbitals;
        if state
            .computing
            .as_ref()
            .is_some_and(|c| c.key == target.key)
        {
            return Some("Computing orbitals…".into());
        }
        let doc = self.display_document();
        let model = doc.models.get(target.model?)?;
        let key = surface::draw::key(doc, model)?;
        if let Some((_, error)) = state.failed.iter().find(|(k, _)| *k == key) {
            return Some(error.clone());
        }
        if state.building == Some(key) {
            return Some("Drawing the surface…".into());
        }
        surface::draw::registered(key)
            .filter(|meshes| meshes[0].triangles.is_empty())
            .map(|_| "No surface at this isovalue: lower it.".into())
    }

    /// The shown result, by its place in the document.
    fn xtb_orbital_stored(&self) -> Option<(usize, &Stored)> {
        let shown = self.xtb_shown()?;
        let index = shown.index;
        Some((index, self.tab.doc.science.results.get(index)?))
    }

    /// HOMO and LUMO of the chosen spin column, with captions, while both
    /// rows are at hand.
    fn xtb_orbital_frontier(&self, target: &Target) -> Option<[(usize, String); 2]> {
        let choice = self.xtb_orbital_choice(target);
        let column = target.columns.get(choice.column)?;
        let (_, stored) = self.xtb_orbital_stored()?;
        [column.homo()?, column.lumo()?]
            .map(|index| {
                self.xtb_orbital_row(stored, column.spin, index).map(|_| {
                    let energy = super::state::signed(column.energies_ev[index], 2);
                    (index, format!("{} ({energy} eV)", column.name(index)))
                })
            })
            .into_iter()
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()
    }

    /// The MO diagram and the HOMO + LUMO panels can be placed: their rows
    /// are at hand or recompute first. Results and Add's "From
    /// calculations" both ask this.
    pub(in crate::app::xtb) fn xtb_orbital_frontier_ready(&self, target: &Target) -> bool {
        target.problem.is_none()
            && (self.xtb_orbital_frontier(target).is_some()
                || self.xtb_frontier_recoverable(target))
    }

    /// The chosen column has a HOMO and a LUMO whose rows can recompute.
    pub(super) fn xtb_frontier_recoverable(&self, target: &Target) -> bool {
        (target.columns.get(self.xtb_orbital_choice(target).column))
            .is_some_and(|column| column.homo().is_some() && column.lumo().is_some())
            && self.xtb_rows_recoverable(target)
    }

    /// Place HOMO + LUMO would add a panel: ready, and not both on the model.
    pub(in crate::app::xtb) fn xtb_frontier_placeable(&self, target: &Target) -> bool {
        let column = &target.columns[self.xtb_orbital_choice(target).column];
        let placed = [column.homo(), column.lumo()].iter().all(|index| {
            index.is_some_and(|index| {
                (target.panels.iter())
                    .any(|o| !o.localized && o.spin == column.spin && o.index as usize == index)
            })
        });
        !placed && self.xtb_orbital_frontier_ready(target)
    }

    /// The tab's isovalue and look: the placed figure's, else the preview's.
    fn xtb_orbital_settings(&self, target: &Target) -> (f32, Look) {
        let state = &self.tab.xtb.orbitals;
        target
            .placed
            .as_ref()
            .map_or((state.iso, state.look), |f| (f.iso, f.look))
    }
}

/// The rows `orbitals` shown on `model` need kept, each with the stored
/// result it belongs to; None when one has no result there.
fn pins<'a>(
    doc: &Document,
    model: &Model3d,
    orbitals: impl IntoIterator<Item = &'a OrbitalRef>,
) -> Option<Vec<Pin>> {
    let mut pins = vec![];
    for orbital in orbitals {
        let (stored, _) = science::figure_result_for(doc, model, orbital)?;
        let rows = science::figure_rows(&doc.science, orbital).into_iter();
        pins.extend(rows.map(|(spin, index)| (stored, spin, index)));
    }
    Some(pins)
}

/// A model shown as 2D only appears beside the drawing once it shows an
/// orbital.
fn show_in_3d(doc: &mut Document, model: usize) {
    if doc.models[model].display == reshiki::models3d::Display::TwoD {
        reshiki::models3d::set_display(doc, model, reshiki::models3d::Display::Both);
    }
}

/// Whether `result` lists orbital `index` of `spin`.
fn levels_hold(result: &CalcResult, spin: Spin, index: usize) -> bool {
    result.orbitals.as_ref().is_some_and(|orbitals| {
        let set = match (&orbitals.beta, spin) {
            (qcdata::Beta::Unrestricted(beta), Spin::Beta) => beta,
            _ => &orbitals.alpha,
        };
        index < set.energies_hartree.len()
    })
}

/// A reply for the tab that started the work, wherever the user is now.
fn routed(tab: crate::app::document_tab::TabId, action: Action) -> Message {
    Message::Tab(tab, Box::new(action.into()))
}

/// Run `work` on its own thread; the UI thread only waits for the answer.
pub(in crate::app::xtb) fn off_thread<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> impl std::future::Future<Output = Result<T, String>> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("orbitals".into())
        .spawn(move || {
            let _ = tx.send(work());
        });
    async move {
        spawned.map_err(|error| error.to_string())?;
        rx.await
            .unwrap_or_else(|_| Err("The orbital thread stopped".into()))
    }
}
