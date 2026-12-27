//! Transfers between Studio and drawing tabs, including source links and atom order.

mod handedness;
mod layout;

use super::{App, Camera3d, Origin, Structure, Studio, plural, structure::sub3};
use reshiki::bonds::{BondPreset, DATIVE};
use reshiki::document::{Atom, Bond, Document, SnapshotId};
use reshiki::models3d::{self, Display, Hydrogen, Model3d, Placed};
use reshiki::science::stereo_changes_strict;
use std::collections::{HashMap, HashSet};

enum Update {
    Geometry(usize),
    // A flat drawing has no conformer until the first successful update.
    Rebuild { index: Option<usize>, ids: Vec<u64> },
}

// Compare each control with its value at the last transfer. A drawing
// may have been restyled or rotated while its Studio tab stayed open.
#[derive(Debug, Clone, Copy)]
pub(super) struct StudioView {
    style: models3d::Style,
    look: models3d::Look,
    rotation: [f32; 4],
    repeat: [u8; 3],
    copy_opacity: f32,
}

impl StudioView {
    fn capture(studio: &Studio) -> Self {
        Self {
            style: studio.render_style.to_model3d_style(),
            look: studio.look,
            rotation: studio.camera.rotation,
            repeat: studio.repeat.map(|r| r.clamp(1, 4)),
            copy_opacity: studio.copy_opacity,
        }
    }

    fn merge(&mut self, last: Self, drawing: &Model3d) {
        if self.style == last.style {
            self.style = drawing.style;
        }
        if self.look == last.look {
            self.look = drawing.look;
        }
        if self.rotation == last.rotation {
            self.rotation = drawing.rotation;
        }
        if self.repeat == last.repeat {
            self.repeat = drawing.repeat;
        }
        if self.copy_opacity == last.copy_opacity {
            self.copy_opacity = drawing.copy_opacity;
        }
    }
}

/// Drawing-side state at the last successful transfer. Camera, style and
/// display changes do not invalidate a link.
#[derive(Debug, Clone)]
pub(super) struct LinkedModel {
    index: Option<usize>,
    source_check: std::cell::Cell<Option<(u64, bool)>>,
    // A drawing edited since its last conformer owns the live sites. Keep
    // the old frame separately to verify it before replacing that model.
    rebuild_sites: Option<Vec<u64>>,
    sources: Vec<Option<u64>>,
    // A detached drawing can recycle IDs. Only its own history snapshot
    // can put those IDs back into service for this Studio tab.
    detached: Option<(SnapshotId, Vec<Option<u64>>)>,
    // Implicit H bonds live only on the conformer, outside the drawing fingerprint.
    hydrogen_parents: Vec<u64>,
    chemistry: String,
    positions: Vec<[f32; 3]>,
    drawing: HashMap<u64, layout::Site>,
    cell: Option<models3d::Cell>,
    // Studio stores order and direction, not drawing stereochemistry or projection paint.
    styled_bonds: HashSet<(u64, u64)>,
}

impl LinkedModel {
    fn styled_bonds(doc: &Document) -> HashSet<(u64, u64)> {
        doc.bonds
            .iter()
            .filter(|b| {
                b.projection || b.order == 1 && (b.display != "plain" || b.specifies_stereo())
            })
            .map(|b| (b.a.min(b.b), b.a.max(b.b)))
            .collect()
    }

    fn capture(doc: &Document, index: usize) -> Option<Self> {
        let model = doc.models.get(index)?;
        let (chemistry, rebuild_sites) = model.studio_source(doc);
        let sources = model.frame_sources();
        let positions = model.frame_positions();
        let drawing = if model.cell.is_none() {
            layout::drawing_sites(
                doc,
                sources
                    .iter()
                    .zip(&positions)
                    .filter_map(|(&id, &p)| Some((id?, p))),
                model.drawn.as_ref(),
            )
        } else {
            HashMap::new()
        };
        Some(Self {
            index: Some(index),
            source_check: Default::default(),
            rebuild_sites,
            sources,
            detached: None,
            drawing,
            hydrogen_parents: model.hydrogens.iter().map(|h| h.parent).collect(),
            chemistry,
            positions,
            cell: model.cell.clone(),
            styled_bonds: Self::styled_bonds(doc),
        })
    }

    fn unchanged_flat(&self, doc: &Document, ids: &[u64]) -> bool {
        let live: HashSet<_> = doc.atoms.iter().map(|a| a.id).collect();
        ids.iter().all(|id| live.contains(id))
            && models3d::generated_fingerprint(doc, ids) == self.chemistry
    }

    // The context bar is rebuilt on every orbit. Recheck the drawing only
    // when it changes. The actual send always verifies the live source.
    pub(super) fn source_current(&self, doc: &Document, revision: u64) -> bool {
        if self.sources.is_empty() {
            return false;
        }
        if let Some((seen, current)) = self.source_check.get()
            && seen == revision
        {
            return current;
        }
        let current = if self.index.is_some() {
            self.unchanged_index(doc).is_some()
        } else {
            let ids = self.sources.iter().flatten().copied().collect::<Vec<_>>();
            self.unchanged_flat(doc, &ids)
        };
        self.source_check.set(Some((revision, current)));
        current
    }

    fn unchanged_index(&self, doc: &Document) -> Option<usize> {
        // Removing another model can shift this one's index.
        let matches = |m: &Model3d| m.frame_sources() == self.sources;
        let index = self
            .index
            .filter(|&i| doc.models.get(i).is_some_and(matches))
            .or_else(|| doc.models.iter().position(matches))?;
        let model = doc.models.get(index)?;
        if model.cell != self.cell
            || model
                .hydrogens
                .iter()
                .map(|h| h.parent)
                .ne(self.hydrogen_parents.iter().copied())
            || model.frame_positions() != self.positions
        {
            return None;
        }
        let (chemistry, rebuild_sites) = model.studio_source(doc);
        (chemistry == self.chemistry && rebuild_sites == self.rebuild_sites).then_some(index)
    }
}

impl Studio {
    fn select_drawing_atoms(&mut self, picked: &[u64]) {
        let indices = match picked {
            [] => return,
            [id] => self
                .structure
                .atoms
                .iter()
                .position(|a| a.source == Some(*id))
                .map(|i| vec![i]),
            _ => {
                // The pick order determines the bond direction and measurement order.
                let sources: HashMap<_, _> = self
                    .structure
                    .atoms
                    .iter()
                    .enumerate()
                    .filter_map(|(i, atom)| Some((atom.source?, i)))
                    .collect();
                picked.iter().map(|id| sources.get(id).copied()).collect()
            }
        };
        if let Some(indices) = indices {
            // A drawing pick must be visible before the next Studio edit.
            if !self.show_hydrogens
                && indices
                    .iter()
                    .filter_map(|&i| self.structure.atoms.get(i))
                    .any(|atom| atom.element == "H")
            {
                self.show_hydrogens = true;
            }
            self.selection = indices;
            self.sync_selection_inputs();
        } else {
            // Never leave a previous or partial pick armed for Delete.
            self.selection.clear();
            self.status = "The drawing selection is no longer in Studio".into();
        }
    }

    /// Direct single/dative bond in donor-first order for the Dative checkbox.
    pub(super) fn selected_dative_bond(&self) -> Option<(usize, super::structure::Bond3)> {
        let [a, b] = self.selection[..] else {
            return None;
        };
        let s = &self.structure;
        let (left, right) = (s.atoms.get(a)?, s.atoms.get(b)?);
        let (index, &bond) = s
            .bonds
            .iter()
            .enumerate()
            .find(|(_, edge)| edge.connects(a, b))?;
        if !matches!(bond.order, 1 | DATIVE) {
            return None;
        }
        // A crossing has no directional order in the drawing. Avoid ambiguous image pairs.
        if s.cell.is_some()
            && s.crossings
                .as_ref()?
                .iter()
                .any(|edge| (edge.a == a && edge.b == b) || (edge.a == b && edge.b == a))
        {
            return None;
        }
        if let (Some(i), Some(j), Some(link)) = (
            left.source,
            right.source,
            self.origin.as_ref().and_then(|o| o.model.as_ref()),
        ) && link.styled_bonds.contains(&(i.min(j), i.max(j)))
        {
            return None;
        }
        if bond.order == DATIVE {
            return Some((index, bond));
        }
        // The metal accepts regardless of click order. Otherwise the first pick donates.
        let (a, b) = if super::structure::is_metal_element(&left.element)
            && !super::structure::is_metal_element(&right.element)
        {
            (b, a)
        } else {
            (a, b)
        };
        Some((index, super::structure::Bond3 { a, b, order: 1 }))
    }
}

fn drawing_bond_display(order: u8, dative_arrows: bool) -> &'static str {
    if order == DATIVE && !dative_arrows {
        "solid"
    } else {
        "plain"
    }
}

fn sync_drawing_bonds(
    doc: &mut Document,
    before: &Document,
    bonds: &[super::structure::Bond3],
    dative_arrows: bool,
    id: impl Fn(usize) -> Option<u64>,
    members: impl Fn(u64) -> bool,
) {
    // Most linked bonds are unchanged. Index them once, retaining their
    // drawing styles unless the order or dative donor changed.
    let current: HashMap<_, _> = doc
        .bonds
        .iter()
        .filter(|b| members(b.a) && members(b.b))
        .map(|b| ((b.a.min(b.b), b.a.max(b.b)), (b.a, b.order)))
        .collect();
    let mut desired = HashSet::with_capacity(bonds.len());
    for bond in bonds {
        let (Some(a), Some(b)) = (id(bond.a), id(bond.b)) else {
            continue;
        };
        let key = (a.min(b), a.max(b));
        desired.insert(key);
        if current
            .get(&key)
            .is_some_and(|&(donor, order)| order == bond.order && (order != DATIVE || donor == a))
        {
            continue;
        }
        doc.add_bond(
            a,
            b,
            bond.order,
            drawing_bond_display(bond.order, dative_arrows),
        );
        if bond.order == 7
            && let Some(edge) = doc.bonds.iter_mut().find(|edge| edge.connects(a, b))
        {
            BondPreset::DashedDouble.apply(edge);
        }
    }
    // Order zero is a drawing-only hydrogen interaction.
    doc.bonds.retain(|b| {
        b.order == 0
            || !members(b.a)
            || !members(b.b)
            || desired.contains(&(b.a.min(b.b), b.a.max(b.b)))
    });

    // add_bond invalidates adjacent annotations as well. The transfer has
    // already checked the 3D configuration against the drawing. A change
    // one bond farther out does not change an explicit neighbor ordering.
    let neighbors = |doc: &Document, id| {
        doc.bonds
            .iter()
            .filter_map(|b| {
                if b.a == id {
                    Some((b.b, b.order))
                } else if b.b == id {
                    Some((b.a, b.order))
                } else {
                    None
                }
            })
            .collect::<HashSet<_>>()
    };
    let unchanged = |doc: &Document, id| {
        members(id)
            && before.atom(id).zip(doc.atom(id)).is_some_and(|(old, new)| {
                old.element == new.element
                    && old.charge == new.charge
                    && old.explicit_h == new.explicit_h
                    && neighbors(before, id) == neighbors(doc, id)
            })
    };
    for old in &before.atoms {
        if old.stereo.is_some()
            && unchanged(doc, old.id)
            && let Some(atom) = doc.atom_mut(old.id)
        {
            atom.stereo.clone_from(&old.stereo);
        }
    }
    for old in &before.bonds {
        if (old.stereo_authoritative || old.stereo.is_some())
            && unchanged(doc, old.a)
            && unchanged(doc, old.b)
            && let Some((i, _)) = doc.bond_between(old.a, old.b)
            && let Some(bond) = doc.bonds.get_mut(i)
        {
            bond.stereo_authoritative = old.stereo_authoritative;
            bond.stereo.clone_from(&old.stereo);
            bond.stereo_atoms.clone_from(&old.stereo_atoms);
        }
    }
}

/// Closest projected atom centers in Å. Implicit hydrogens have no drawing sites.
pub(super) fn projected_spacing(view: Camera3d, sites: &[[f64; 3]]) -> f32 {
    // Sites are centered. Sweep along the wider axis so an upright chain
    // doesn't require comparing every pair. Once the gap along that axis
    // reaches the best distance, no earlier point can improve it.
    let mut extent = [0.0_f64; 2];
    let mut projected = Vec::with_capacity(sites.len());
    for &site in sites {
        let [x, y, _] = view.rotate_vec(site);
        extent[0] = extent[0].max(x.abs());
        extent[1] = extent[1].max(y.abs());
        projected.push((x, y));
    }
    if extent[1] > extent[0] {
        for (x, y) in &mut projected {
            std::mem::swap(x, y);
        }
    }
    projected.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut min_squared = f64::INFINITY;
    let mut earlier = 0;
    // Within an aligned column the closest pair must be adjacent in y.
    // Compare each site only with other columns still within reach.
    for column in projected.chunk_by(|a, b| a.0.total_cmp(&b.0).is_eq()) {
        for (&(_, y), &(_, next)) in column.iter().zip(column.iter().skip(1)) {
            min_squared = min_squared.min((next - y).powi(2));
        }
        if min_squared == 0. {
            return 0.;
        }
        for &(x, y) in column {
            for &(qx, qy) in projected.iter().take(earlier).rev() {
                let dx = x - qx;
                if dx * dx >= min_squared {
                    break;
                }
                let dy = y - qy;
                min_squared = min_squared.min(dx * dx + dy * dy);
            }
        }
        earlier += column.len();
    }
    min_squared.sqrt() as f32
}

impl Structure {
    // A drawing keeps the geometry, while freeze flags and internal
    // coordinates for optimization or scans stay in the Studio document.
    pub(super) fn transfer_reminder(&self) -> Option<&'static str> {
        let frozen = self.atoms.iter().any(|atom| atom.frozen);
        match (frozen, !self.constraints.is_empty()) {
            (true, true) => Some("Save a Studio file to keep frozen atoms and constraints."),
            (true, false) => Some("Save a Studio file to keep atoms frozen."),
            (false, true) => Some("Save a Studio file to keep constraints."),
            (false, false) => None,
        }
    }

    fn append_transfer_reminder(&self, status: &mut String) {
        if let Some(reminder) = self.transfer_reminder() {
            status.push_str(" · ");
            status.push_str(reminder);
        }
    }
}

impl App {
    /// The drawing can recycle a deleted atom ID immediately. Invalidate the
    /// old link when its sites disappear, even if an identical molecule is
    /// drawn again before the next transfer.
    pub(in crate::app) fn reconcile_studio_sources(
        &mut self,
        restored: Option<SnapshotId>,
        saved_for_redo: bool,
    ) {
        let mut ids = None;
        for tab in &mut self.tabs.background {
            let Some(origin) = tab.studio3d.as_mut().and_then(|s| s.origin.as_mut()) else {
                continue;
            };
            if origin.matches_drawing(&self.tab)
                && let Some(link) = &mut origin.model
                && link.index.is_none()
            {
                if link.sources.is_empty() {
                    if let Some((_, sources)) =
                        link.detached.take_if(|(id, _)| Some(*id) == restored)
                    {
                        link.sources = sources;
                    }
                    continue;
                }
                let live = ids.get_or_insert_with(|| {
                    self.tab
                        .doc
                        .atoms
                        .iter()
                        .map(|a| a.id)
                        .collect::<HashSet<_>>()
                });
                if link.sources.iter().flatten().any(|id| !live.contains(id)) {
                    let sources = std::mem::take(&mut link.sources);
                    link.detached = self
                        .tab
                        .history
                        .snapshot_id(saved_for_redo)
                        .map(|id| (id, sources));
                }
            }
        }
    }

    pub(super) fn studio_send_target(&self, origin: Option<&Origin>) -> Option<usize> {
        match origin {
            Some(origin) => self.studio_drawing_index(origin),
            None => self.preferred_workspace_tab(false),
        }
    }

    pub(super) fn studio_drawing_index(&self, origin: &Origin) -> Option<usize> {
        self.strip().position(|tab| origin.matches_drawing(tab))
    }

    /// A frame click targets that model even when the selection spans several.
    pub(super) fn open_linked_studio3d_tab(&mut self, clicked: Option<u64>) -> Result<(), String> {
        let doc = &self.tab.doc;
        let selection = clicked.is_none().then(|| self.selected_model()).flatten();
        let index = if let Some(atom) = clicked {
            doc.models.iter().position(|model| model.contains(atom))
        } else {
            selection
                .as_ref()
                .and_then(|(_, index)| *index)
                .or_else(|| (self.tab.selected.is_empty() && !doc.models.is_empty()).then_some(0))
        };
        // Reopening a frame or the entire molecule resumes Studio's selection.
        // An explicitly picked bond still counts on a two-atom molecule.
        let picked = if selection.as_ref().is_some_and(|(ids, _)| {
            self.selected_model_view().is_none()
                && (self.tab.selected.len() == 1
                    || self.tab.selected.len() < ids.len()
                    || self.selected_bond().is_some())
        }) {
            self.tab.selected.clone()
        } else {
            Vec::new()
        };
        // A sheet can have a Studio tab for each molecule. Compare the
        // selected frame's IDs before checking any tab's live chemistry.
        let selected_sources = std::cell::LazyCell::new(|| {
            index
                .and_then(|i| doc.models.get(i))
                .map(Model3d::frame_sources)
        });
        // Resume an Edit in 3D session without losing constraints, history
        // or calculations. Standalone Studio documents stay independent.
        let existing = self.strip().position(|tab| {
            let Some(origin) = tab.studio3d.as_ref().and_then(|s| s.origin.as_ref()) else {
                return false;
            };
            if !origin.opened_from_drawing || !origin.matches_drawing(&self.tab) {
                return false;
            }
            let Some(link) = &origin.model else {
                return false;
            };
            match (index, link.index) {
                (Some(i), Some(_)) => {
                    selected_sources.as_ref() == Some(&link.sources)
                        && link.unchanged_index(doc) == Some(i)
                }
                (None, None) if clicked.is_none() => selection.as_ref().is_some_and(|(ids, _)| {
                    link.sources.iter().flatten().eq(ids) && link.unchanged_flat(doc, ids)
                }),
                _ => false,
            }
        });
        if let Some(tab) = existing {
            self.select_tab(tab);
            if let Some(studio) = &mut self.tab.studio3d {
                // Coming back from a drawing is a selection gesture. Never
                // resume placement or deletion on the next viewport click.
                studio.tool = super::Tool::Select;
                studio.bond_anchor = None;
                studio.select_drawing_atoms(&picked);
                if !picked.is_empty()
                    && !studio.selection.is_empty()
                    && let Some(pan) = super::view::viewport(
                        studio,
                        self.tab.doc.canvas_theme,
                        self.tab.doc.color_theme,
                    )
                    .drawing_pick_pan(studio.viewport_size)
                {
                    studio.camera.pan = pan;
                }
            }
            return Ok(());
        }
        let mut model_frame_order = Vec::new();
        let (structure, model, rotation, repeat) = if let Some(index) = index
            && let Some(model) = doc.models.get(index)
        {
            let link = LinkedModel::capture(doc, index);
            let structure =
                if let Some(ids) = link.as_ref().and_then(|link| link.rebuild_sites.as_deref()) {
                    // Do not mix current bond orders with the previous conformer's
                    // elements or hydrogen count. Start from the live drawing.
                    Structure::from_document_2d(doc, ids)?
                } else {
                    model_frame_order.clone_from(&model.studio_atom_order);
                    Structure::from_linked_model(doc, model)
                        .ok_or("Could not read this saved model.")?
                };
            (
                structure,
                link,
                Some(model.rotation),
                model.repeat.map(|r| r.clamp(1, 4)),
            )
        } else if clicked.is_none()
            && let Some((ids, None)) = selection
        {
            let structure = Structure::from_document_2d(doc, &ids)?;
            let link = LinkedModel {
                styled_bonds: LinkedModel::styled_bonds(doc),
                index: None,
                source_check: Default::default(),
                rebuild_sites: None,
                sources: ids.iter().copied().map(Some).collect(),
                detached: None,
                drawing: layout::drawing_sites(
                    doc,
                    structure
                        .atoms
                        .iter()
                        .filter_map(|a| Some((a.source?, a.xyz.map(|v| v as f32)))),
                    None,
                ),
                chemistry: models3d::generated_fingerprint(doc, &ids),
                positions: Vec::new(),
                hydrogen_parents: Vec::new(),
                cell: None,
            };
            (structure, Some(link), None, [1; 3])
        } else {
            return Err("Select one molecule or its 3D frame.".into());
        };
        let mut studio = Studio::new(None, structure, None, rotation, repeat);
        if let Some(model) = index.and_then(|i| doc.models.get(i)) {
            studio.render_style = match model.style {
                models3d::Style::Stick => super::RenderStyle::Stick,
                models3d::Style::SpaceFilling => super::RenderStyle::SpaceFilling,
                models3d::Style::Wireframe => super::RenderStyle::Wireframe,
                models3d::Style::BallStick | models3d::Style::Ellipsoids => {
                    super::RenderStyle::BallAndStick
                }
            };
            studio.look = model.look;
            studio.copy_opacity = model.copy_opacity;
        }
        if model_frame_order.is_empty() {
            model_frame_order.extend(0..studio.structure.atoms.len());
        }
        studio.origin = Some(Origin {
            tab: self.tab.id,
            file_epoch: self.tab.file_epoch,
            model,
            opened_from_drawing: true,
            last_view: StudioView::capture(&studio),
            model_frame_order,
            original_nuclei: Origin::nuclei(&studio.structure),
            original_bonds: Origin::bonds(&studio.structure),
            fixed_h: HashMap::new(),
            copied_sites: HashMap::new(),
            copied_wedges: Vec::new(),
        });
        studio.select_drawing_atoms(&picked);
        self.add_tab();
        self.tab.studio3d = Some(Box::new(studio));
        Ok(())
    }

    // The drawing may have been used to edit another molecule while Studio
    // was open. Keep an atom, bond or frame pick only on the returned model.
    fn select_updated_model(&mut self, index: usize, added_fragments: bool) {
        let Some(model) = self.tab.doc.models.get(index) else {
            return;
        };
        let retained = !self.tab.selected.is_empty()
            && (self.tab.selected == model.linked_atoms || {
                let members: HashSet<_> = model.linked_atoms.iter().copied().collect();
                self.tab.selected.iter().all(|id| members.contains(id))
            });
        // Show a separate paste, even if the original pick is already in
        // view. A manually parked frame may be far from the new drawing.
        let frame_pick = self.selected_model_view().is_some();
        let reveal = added_fragments && model.display != Display::ThreeD && !frame_pick;
        let bounds = if !retained {
            self.set_selection(model.linked_ids(&self.tab.doc));
            reshiki::scene::selection_bounds(&self.tab.doc, &self.tab.selected)
        } else if reveal && model.manual_frame {
            reshiki::scene::drawing_selection_bounds(&self.tab.doc, &model.linked_atoms, None)
        } else if reveal {
            reshiki::scene::selection_bounds(&self.tab.doc, &model.linked_atoms)
        } else if model.display == Display::ThreeD || frame_pick {
            models3d::frame(&self.tab.doc, model)
        } else {
            reshiki::scene::drawing_selection_bounds(&self.tab.doc, &self.tab.selected, None)
        };
        let Some((lo, hi)) = bounds else { return };
        if retained && !reveal {
            // Keep a close-up of the picked atom or frame. In Both mode the
            // other view can be on a different part of the sheet.
            let paper = self.guides.paper(iced::Rectangle::with_size(self.viewport));
            let start = self.tab.camera.screen(lo, paper);
            let end = self.tab.camera.screen(hi, paper);
            if end.x >= 0.
                && end.y >= 0.
                && start.x < self.uncovered_paper_width(paper.width)
                && start.y < paper.height
            {
                return;
            }
            // When the pick is completely offscreen, include its surroundings
            // if the linked drawing and frame fit without changing zoom.
            if let Some(model) = self.tab.doc.models.get(index)
                && model.display == Display::Both
                && let Some((start, end)) =
                    reshiki::scene::selection_bounds(&self.tab.doc, &model.linked_atoms)
                && (end.x - start.x) * self.tab.camera.zoom
                    <= self.uncovered_paper_width(paper.width)
                && (end.y - start.y) * self.tab.camera.zoom <= paper.height
            {
                self.pan_to_show(start, end);
                return;
            }
        }
        self.reveal_placed_figure(lo, hi);
    }

    /// A neutral three-coordinate phosphine bound to a metal by a single
    /// bond also admits a different 2D interpretation. Imported singles
    /// carry no indication of whether the user intended coordination.
    pub(super) fn request_studio_transfer(&mut self) {
        use super::structure::is_metal_element;

        let Some(studio) = self.tab.studio3d.as_deref() else {
            return;
        };
        let s = &studio.structure;
        if s.cell.is_some() || !s.atoms.iter().any(|a| a.element == "P" && a.charge == 0) {
            return self.send_studio3d_to_2d();
        }
        let mut neighbors = std::collections::BTreeMap::<usize, Vec<_>>::new();
        for (index, bond) in s.bonds.iter().enumerate() {
            for (p, other) in [(bond.a, bond.b), (bond.b, bond.a)] {
                if s.atoms
                    .get(p)
                    .is_some_and(|a| a.element == "P" && a.charge == 0)
                {
                    neighbors
                        .entry(p)
                        .or_default()
                        .push((index, other, bond.order));
                }
            }
        }
        let drawing = studio.origin.as_ref().and_then(|origin| {
            let tab = self.strip().nth(self.studio_send_target(Some(origin))?)?;
            let link = origin.model.as_ref()?;
            if !link.source_current(&tab.doc, tab.revision) {
                return None;
            }
            let same_bonds = origin
                .original_bonds
                .iter()
                .map(|(bond, _)| bond)
                .eq(&s.bonds);
            Some((&tab.doc, link, same_bonds))
        });
        let mut contacts = Vec::new();
        let mut labels = Vec::new();
        let mut has_ph = false;
        for (p, bonds) in neighbors {
            if bonds.len() != 4 || bonds.iter().any(|&(_, _, order)| order != 1) {
                continue;
            }
            let mut metals = bonds
                .iter()
                .filter(|&&(_, i, _)| s.atoms.get(i).is_some_and(|a| is_metal_element(&a.element)));
            let Some(&(index, metal, _)) = metals.next() else {
                continue;
            };
            if metals.next().is_some() {
                continue;
            }
            // A linked drawing already owns its typed H and single-bond
            // choices. Do not ask again on an ordinary coordinate update.
            if let Some((doc, link, same_bonds)) = drawing
                && let Some(p_id) = s.atoms.get(p).and_then(|a| a.source)
                && let Some(site) = doc.atom(p_id)
                && site.element == "P"
                && (site.no_implicit
                    || site.explicit_h > 0
                    || s.atoms.get(metal).and_then(|a| a.source).is_some_and(|m| {
                        link.styled_bonds.contains(&(p_id.min(m), p_id.max(m)))
                            || (same_bonds && site.charge == 0)
                    }))
            {
                continue;
            }
            has_ph |= bonds
                .iter()
                .any(|&(_, i, _)| s.atoms.get(i).is_some_and(|a| a.element == "H"));
            contacts.push((index, p));
            if labels.len() < 3 {
                labels.push(format!(
                    "{} → {}",
                    studio.atom_label(p),
                    studio.atom_label(metal)
                ));
            }
        }
        if contacts.is_empty() {
            return self.send_studio3d_to_2d();
        }
        let mut sites = labels.join(", ");
        if contacts.len() > labels.len() {
            sites.push_str(&format!(" and {} more", contacts.len() - labels.len()));
        }
        let effect = if has_ph {
            "Single bonds can change the number of hydrogens on phosphorus in 2D."
        } else {
            "Single bonds would add one hydrogen per phosphorus in 2D."
        };
        let mut description = format!(
            "{effect} Use dative bonds for {sites} to keep the current hydrogen count. You can undo this change in Studio."
        );
        if studio.compute_job.running() {
            description.push_str(" Changing bonds stops the running calculation.");
        } else if studio.compute_result.is_some() || studio.conformer_ensemble.is_some() {
            description.push_str(" Changing bonds clears the current calculation results.");
        }
        self.prompt = Some(crate::app::prompt::Prompt::PhosphineBonds {
            description,
            source: (studio.image_owner, studio.geometry_state_id),
            contacts,
        });
    }

    pub(super) fn send_with_phosphines(
        &mut self,
        source: (u64, u64),
        contacts: Vec<(usize, usize)>,
    ) {
        let Some(studio) = self.tab.studio3d.as_deref_mut() else {
            return;
        };
        if source != (studio.image_owner, studio.geometry_state_id) {
            studio.status = "The structure changed. Send to 2D again.".into();
            return;
        }
        if !contacts.is_empty() {
            // All donors belong to the same working structure. Change them
            // together so one Studio Undo restores the original singles.
            let Some(()) = studio.try_edit(|structure| {
                for (index, p) in contacts {
                    let bond = structure
                        .bonds
                        .get_mut(index)
                        .ok_or("The selected bond changed. Send to 2D again.")?;
                    if bond.a != p {
                        std::mem::swap(&mut bond.a, &mut bond.b);
                    }
                    bond.order = DATIVE;
                }
                Ok(())
            }) else {
                return;
            };
            // Direction and bond order changed, but all sites are identical.
            // Keep the measured donor even if the pick list is now empty.
            if let Some(target) = &mut studio.minimum_target {
                target.geometry = studio.geometry_state_id;
            }
            studio.sync_selection_inputs();
            studio.status = "Updated phosphine coordination bonds".into();
        }
        self.send_studio3d_to_2d();
    }

    /// Send the active 3D tab's structure back into its linked 2D tab or an open 2D tab,
    /// leaving the 3D tab open.
    pub(super) fn send_studio3d_to_2d(&mut self) {
        let dative_arrows = self.appearance.dative_arrows;
        let studio_tab_id = self.tab.id;
        let Some(studio) = self.tab.studio3d.as_mut() else {
            return;
        };
        if studio.structure.atoms.is_empty() {
            return;
        }
        if let Err(reason) = studio.structure.validate_bond_images(true) {
            studio.status = reason.into();
            self.status = reason.into();
            self.error = true;
            return;
        }
        let mut structure = studio.structure.clone();
        // Snapshot exactly the graph we send. An inferred bond can be a
        // crossing even before the first edit materializes the image list.
        structure.store_periodic_bonds();
        let bonds = Origin::bonds(&structure);
        let camera = studio.camera;
        let studio_view = StudioView::capture(studio);
        let mut origin = studio.origin.clone();
        let bonds_changed = origin.as_ref().is_some_and(|o| o.original_bonds != bonds);

        // Only a standalone Studio can choose an arbitrary open drawing.
        let target_index = self.studio_send_target(origin.as_ref());

        if let Some(idx) = target_index {
            self.select_tab(idx);
        } else {
            self.add_tab();
        }

        // A model hydrogen can represent just one single bond to a heavy atom.
        // Any second bond rules it out, regardless of bond order or neighbor.
        let mut implicit_parents = vec![None; structure.atoms.len()];
        if structure.cell.is_none() {
            let mut seen = vec![false; structure.atoms.len()];
            for bond in &structure.bonds {
                for (i, other) in [(bond.a, bond.b), (bond.b, bond.a)] {
                    let (Some(atom), Some(parent), Some(bonded)) = (
                        structure.atoms.get(i),
                        implicit_parents.get_mut(i),
                        seen.get_mut(i),
                    ) else {
                        continue;
                    };
                    *parent = (!*bonded
                        && atom.element == "H"
                        // A transferred drawing can become a new file on a
                        // later send. Keep its explicitly drawn H in either case.
                        && atom.source.is_none()
                        && !atom.was_drawn_hydrogen
                        && atom.charge == 0
                        && atom.isotope.is_none()
                        && bond.order == 1
                        && structure.atoms.get(other).is_some_and(|a| a.element != "H"))
                    .then_some(other);
                    *bonded = true;
                }
            }
        }

        let mut copy_reason = None;
        let update = origin.as_ref().and_then(|orig| {
            let linked = orig.model.as_ref()?;
            if target_index.is_none() || linked.sources.is_empty() {
                return None;
            }
            let doc = &self.tab.doc;
            let ids = linked
                .rebuild_sites
                .clone()
                .unwrap_or_else(|| linked.sources.iter().flatten().copied().collect());
            let members: HashSet<_> = ids.iter().copied().collect();
            let index = if linked.index.is_some() {
                Some(linked.unchanged_index(doc)?)
            } else {
                if !linked.unchanged_flat(doc, &ids) {
                    return None;
                }
                None
            };
            let model = index.and_then(|i| doc.models.get(i));
            let copied = structure
                .atoms
                .iter()
                .filter_map(|a| Some((a.source?, a.copy_edit()?)))
                .collect::<HashMap<_, _>>();
            let rebuild = model.is_none()
                || linked.rebuild_sites.is_some()
                || copied != orig.copied_sites
                || structure
                    .atoms
                    .iter()
                    .map(|a| &a.element)
                    .ne(orig.original_nuclei.iter().map(|(element, _)| element));
            let multicenter = doc
                .atoms
                .iter()
                .any(|a| a.centroid.iter().any(|id| members.contains(id)));
            if (rebuild || bonds_changed)
                && (multicenter || model.is_some_and(Model3d::is_file_derived))
            {
                return None;
            }
            if rebuild {
                // Only overwrite a molecule we still own in full. A newer
                // attachment or a second view in the drawing must survive.
                if structure.cell.is_some()
                    || doc.models.iter().enumerate().any(|(i, m)| {
                        Some(i) != index && m.linked_atoms.iter().any(|id| members.contains(id))
                    })
                    || doc
                        .bonds
                        .iter()
                        .any(|b| members.contains(&b.a) != members.contains(&b.b))
                    || ids
                        .iter()
                        .any(|&id| doc.abbreviation_containing(id).is_some())
                {
                    return None;
                }
                let isotopes: HashMap<_, _> = doc
                    .atoms
                    .iter()
                    .filter(|atom| members.contains(&atom.id))
                    .map(|atom| (atom.id, atom.isotope))
                    .collect();
                let mut retained = HashSet::new();
                for atom in &structure.atoms {
                    if let Some(id) = atom.source
                        && (!retained.insert(id)
                            || (*isotopes.get(&id)? != u32::from(atom.isotope.unwrap_or(0))
                                && atom.copy_edit().as_ref() == orig.copied_sites.get(&id)))
                    {
                        return None;
                    }
                }
                if retained.is_empty() {
                    return None;
                }
            } else {
                for (&source, &index) in linked.sources.iter().zip(&orig.model_frame_order) {
                    let atom = structure.atoms.get(index)?;
                    // The same element sequence can hide a delete + duplicate.
                    if atom.source != source
                        || atom.isotope != orig.original_nuclei.get(index)?.1
                        || (source.is_none()
                            && (atom.charge != 0
                                || (atom.element == "H" && implicit_parents.get(index)?.is_none())))
                    {
                        return None;
                    }
                }
            }
            // Unchanged drawing bonds keep their stereo. Plain double bonds
            // can specify E/Z through the positions of their substituents.
            // A multicenter anchor has no frame slot, so the linked atom
            // can be at either end of the marked bond.
            let has_stereo = doc.atoms.iter().any(|a| {
                (a.stereo.is_some() || a.stereo_group.is_some()) && members.contains(&a.id)
            }) || doc.bonds.iter().any(|b| {
                (b.order == 2 || b.specifies_stereo())
                    && (members.contains(&b.a) || members.contains(&b.b))
            });
            if has_stereo {
                // Keep the original if the drawing cannot be checked, e.g.
                // while the user is still completing an atom's valence.
                copy_reason = Some("Could not verify stereochemistry");
                if bonds_changed || rebuild {
                    // The frame can only verify sites it still contains. Detect
                    // lost stereo references on the original graph, including
                    // E/Z specified solely by the drawing coordinates.
                    let kept: HashSet<_> = structure
                        .bonds
                        .iter()
                        .filter_map(|b| {
                            let a = structure.atoms.get(b.a)?.source?;
                            let other = structure.atoms.get(b.b)?.source?;
                            Some((a.min(other), a.max(other), b.order))
                        })
                        .collect();
                    let affected: HashSet<_> = doc
                        .bonds
                        .iter()
                        .filter(|b| {
                            b.order != 0
                                && members.contains(&b.a)
                                && members.contains(&b.b)
                                && !kept.contains(&(b.a.min(b.b), b.a.max(b.b), b.order))
                        })
                        .flat_map(|b| [b.a, b.b])
                        .collect();
                    if !affected.is_empty() {
                        // Keep user marks protected. Studio Undo can retire the
                        // copied branch, including the ink it added itself.
                        let reverted = |id: u64| {
                            orig.copied_sites
                                .get(&id)
                                .is_some_and(|edit| copied.get(&id) != Some(edit))
                        };
                        let surviving = structure
                            .atoms
                            .iter()
                            .filter_map(|a| a.source)
                            .collect::<HashSet<_>>();
                        if doc.atoms.iter().any(|a| {
                            affected.contains(&a.id)
                                && (a.stereo.is_some() || a.stereo_group.is_some())
                        }) || doc.bonds.iter().any(|b| {
                            // A directed wedge defines its narrow end. Removing
                            // a substituent at the wide end leaves the center
                            // intact, provided the wedge itself is retained.
                            let directed = b.order == 1
                                && !b.projection
                                && b.display != "wavy"
                                && b.stereo.is_none()
                                && !b.stereo_authoritative
                                && b.stereo_atoms.is_empty();
                            b.specifies_stereo()
                                && !(reverted(b.a)
                                    && (!surviving.contains(&b.a) || !surviving.contains(&b.b))
                                    && orig.copied_wedges.contains(b))
                                && (affected.contains(&b.a)
                                    || (!directed && affected.contains(&b.b)))
                        }) {
                            return None;
                        }
                        // A carbonyl or an aromatic double bond alone is no
                        // reason to insert a duplicate on Studio Undo.
                        let mut original = reshiki::editing::analysis_document(doc, &ids);
                        original.models.clear();
                        let source = reshiki::chemistry::document::prepare(&original).ok()?;
                        let state = &source.state;
                        for (bond, meta) in state.graph.bonds.iter().zip(&state.metadata.bonds) {
                            let a = *source.ids.get(bond.a)?;
                            let b = *source.ids.get(bond.b)?;
                            if meta.stereo != 0
                                && !(reverted(a)
                                    && reverted(b)
                                    && (!surviving.contains(&a) || !surviving.contains(&b)))
                                && (affected.contains(&a) || affected.contains(&b))
                            {
                                return None;
                            }
                        }
                    }
                }
                let mut frame = structure.to_qc_frame(
                    structure.total_charge(),
                    structure.recommended_multiplicity(),
                )?;
                let changes = stereo_changes_strict(doc, &frame.drawing_atoms, &frame).ok()?;
                if !changes.is_empty() {
                    if rebuild {
                        return None;
                    }
                    // Imported geometry may already disagree with the drawing.
                    for (&index, xyz) in orig.model_frame_order.iter().zip(&linked.positions) {
                        *frame.positions_angstrom.get_mut(index)? = xyz.map(f64::from);
                    }
                    let prior = stereo_changes_strict(doc, &frame.drawing_atoms, &frame).ok()?;
                    if changes.iter().any(|c| !prior.contains(c)) {
                        copy_reason = Some("Stereochemistry differs from the drawing");
                        return None;
                    }
                }
                copy_reason = None;
            }
            if rebuild {
                Some(Update::Rebuild { index, ids })
            } else {
                Some(Update::Geometry(index?))
            }
        });

        let previous = match &update {
            Some(Update::Geometry(i) | Update::Rebuild { index: Some(i), .. }) => {
                self.tab.doc.models.get(*i)
            }
            _ => None,
        };
        let mut view = studio_view;
        if let (Some(source), Some(model)) = (&origin, previous) {
            view.merge(source.last_view, model);
        }
        let StudioView {
            style: model_style,
            look,
            rotation,
            repeat,
            copy_opacity,
        } = view;
        let before = self.tab.doc.clone();
        // A typed CH3 keeps its carbon ID when a hydrogen is replaced. Count
        // only folded H, since drawn hydrogens already have their own bonds.
        let mut counts = HashMap::<u64, u32>::new();
        if let Some(update) = &update
            && structure.cell.is_none()
            && (bonds_changed || matches!(update, Update::Rebuild { .. }))
        {
            let mut old_counts = HashMap::<u64, u32>::new();
            if let Some(model) = previous {
                let sources = model.geometry_sources();
                for h in &model.hydrogens {
                    let parent = if model.generated.is_some() {
                        sources.get(h.parent as usize).copied().flatten()
                    } else {
                        Some(h.parent)
                    };
                    if let Some(id) = parent {
                        *old_counts.entry(id).or_default() += 1;
                    }
                }
            }
            for (site, parent) in structure.atoms.iter().zip(&implicit_parents) {
                if let Some(id) = site.source {
                    counts.entry(id).or_default();
                } else if let Some(id) = parent.and_then(|i| structure.atoms.get(i)?.source) {
                    *counts.entry(id).or_default() += 1;
                }
            }
            for atom in &mut self.tab.doc.atoms {
                if (atom.no_implicit || atom.explicit_h > 0)
                    && let Some(&count) = counts.get(&atom.id)
                    && atom.explicit_h != count
                    // Some conformers omit H. Leave untouched sites as drawn.
                    && (previous.is_none() || old_counts.get(&atom.id).copied().unwrap_or(0) != count)
                {
                    atom.explicit_h = count;
                    atom.label_h = count;
                }
            }
        }
        if let Some(Update::Geometry(model_idx)) = update
            && let Some(original) = before.models.get(model_idx)
        {
            let mut model = original.clone();
            model.style = model_style;
            model.look = look;
            model.rotation = rotation;
            if structure.cell.is_some() {
                model.repeat = repeat;
                model.copy_opacity = copy_opacity;
            }
            let frame_order = origin.as_ref().map(|o| o.model_frame_order.as_slice());
            let positions: Vec<[f64; 3]> = if let Some(order) = frame_order
                && order.len() == structure.atoms.len()
            {
                order
                    .iter()
                    .filter_map(|&si| structure.atoms.get(si).map(|a| a.xyz))
                    .collect()
            } else {
                structure.atoms.iter().map(|a| a.xyz).collect()
            };
            // Compare coordinates in calculation order before reconstructing
            // a possible view-only update in Studio order.
            let previous_positions = model.frame_positions();
            if !bonds_changed
                && previous_positions
                    .iter()
                    .map(|p| p.map(f64::from))
                    .eq(positions.iter().copied())
                && let Some(mut source) = Structure::from_linked_model(&before, original)
            {
                source.store_periodic_bonds();
                if source == structure
                    && let Some(current) = self.tab.doc.models.get_mut(model_idx)
                {
                    self.error = false;
                    if model == *current {
                        self.status = "Linked 3D model is up to date".into();
                    } else {
                        *current = model;
                        self.commit_model(before, false);
                        if !self.error {
                            self.status = "Updated linked 3D model appearance".into();
                        }
                    }
                    if !self.error {
                        self.select_updated_model(model_idx, false);
                        if let Some(origin) = self
                            .studio3d_for_tab_mut(studio_tab_id)
                            .and_then(|s| s.origin.as_mut())
                        {
                            origin.last_view = studio_view;
                        }
                    }
                    return;
                }
            }
            // Orbital figures and sampled fields depend on geometry and formal
            // charges. Keep them on camera and style edits.
            let mut geometry_changed = bonds_changed
                || previous_positions
                    .iter()
                    .copied()
                    .ne(positions.iter().map(|p| p.map(|x| x as f32)));
            let _ = model.set_frame_positions(&positions);
            model.notes.retain(|n| !n.starts_with("studio_name:"));
            if model.atoms.len() + model.hydrogens.len() == structure.atoms.len() {
                // Use the verified drawing IDs directly in Studio order.
                let drawing_id = |i: usize| structure.atoms.get(i)?.source;
                let (direct, crossing) =
                    structure.drawing_bonds(structure.cell, |_, atom| atom.xyz, drawing_id);
                if let Some(lattice) = structure.cell {
                    let cell = Some(lattice.to_cell(crossing));
                    if model.generated.is_some() {
                        // Periodic models use drawing IDs, including hydrogen parents.
                        let size = model.size;
                        model = model.with_cell(&before, cell, Vec::new());
                        model.size = size;
                    } else {
                        model.cell = cell;
                    }
                    model.display = Display::ThreeD;
                } else {
                    model.cell = None;
                    model.repeat = [1, 1, 1];
                }
                structure.record_slab(&mut model);
                model.rotation = rotation;
                let linked_charges: HashMap<_, _> = structure
                    .atoms
                    .iter()
                    .filter_map(|atom| Some((atom.source?, i32::from(atom.charge))))
                    .collect();
                for atom in &mut self.tab.doc.atoms {
                    if let Some(&charge) = linked_charges.get(&atom.id)
                        && atom.charge != charge
                    {
                        atom.charge = charge;
                        geometry_changed = true;
                    }
                }
                // Expanded contacts belong to Studio only. Rewriting an unchanged
                // graph would add ordinary bonds alongside the drawing anchors.
                if bonds_changed {
                    sync_drawing_bonds(
                        &mut self.tab.doc,
                        &before,
                        &direct,
                        dative_arrows,
                        drawing_id,
                        |id| linked_charges.contains_key(&id),
                    );
                }
                // Model slots put implicit hydrogens last. The frame and Studio
                // can each use a different order. Resolve both permutations once.
                // Atom IDs here are local for generated models and drawing IDs otherwise.
                if !model.hydrogens.is_empty() {
                    let mut studio_to_slot = vec![0; structure.atoms.len()];
                    for frame in 0..structure.atoms.len() {
                        let index = frame_order
                            .and_then(|o| o.get(frame))
                            .copied()
                            .unwrap_or(frame);
                        if let Some(slot) = studio_to_slot.get_mut(index) {
                            *slot = model.frame_atom_order.get(frame).copied().unwrap_or(frame);
                        }
                    }
                    for (&slot, parent) in studio_to_slot.iter().zip(&implicit_parents) {
                        if let Some(h) = slot
                            .checked_sub(model.atoms.len())
                            .and_then(|i| model.hydrogens.get_mut(i))
                            && let Some(&parent_slot) =
                                parent.and_then(|idx| studio_to_slot.get(idx))
                            && let Some(parent_atom) = model.atoms.get(parent_slot)
                        {
                            h.parent = parent_atom.id;
                        }
                    }
                }
                let mut slot_to_studio = vec![None; model.atoms.len()];
                for frame in 0..structure.atoms.len() {
                    let index = frame_order
                        .and_then(|o| o.get(frame))
                        .copied()
                        .unwrap_or(frame);
                    let slot = model.frame_atom_order.get(frame).copied().unwrap_or(frame);
                    if let Some(entry) = slot_to_studio.get_mut(slot) {
                        *entry = Some(index);
                    }
                }
                if let Some(skeletal) = slot_to_studio.into_iter().collect::<Option<Vec<_>>>() {
                    sync_drawing_seed_metadata(
                        &mut model,
                        &structure,
                        &skeletal,
                        structure.cell.is_some(),
                    );
                }
            }
            geometry_changed |= model.cell != original.cell;
            if geometry_changed {
                model.studio_geometry = true;
                model.coordination_guess = false;
                if let Some(complex) = &mut model.encounter {
                    complex.forget_route();
                }
            }
            if geometry_changed || structure.cell.is_some() {
                model.panels.clear();
                model.surface = None;
                model.volume = None;
            }
            model.sync_generated_chemistry(&self.tab.doc);
            if let Some(target) = self.tab.doc.models.get_mut(model_idx) {
                *target = model;
            }
            models3d::require_version(&mut self.tab.doc);
            self.error = false;
            self.commit_model(before, false);
            if !self.error {
                self.select_updated_model(model_idx, false);
                let refreshed = LinkedModel::capture(&self.tab.doc, model_idx);
                if let Some(studio) = self.studio3d_for_tab_mut(studio_tab_id)
                    && let Some(origin) = &mut studio.origin
                {
                    origin.model = refreshed;
                    origin.last_view = studio_view;
                    origin.original_bonds = bonds;
                }
                self.status = format!(
                    "Updated linked 3D model ({})",
                    plural(structure.atoms.len(), "atom", "atoms")
                );
                structure.append_transfer_reminder(&mut self.status);
            }
            return;
        }

        // Insert into 2D tab:
        // - Molecules arrive as crisp, directly editable 2D skeletal structures (heavy atoms + drawing bonds)
        //   with their full 3D conformer and explicit hydrogens attached in `Model3d`.
        // - Periodic crystals arrive as rotatable 3D models with unit cell + supercell repeats preserved.
        let was_empty_unnamed = self.tab.doc.object_ids().next().is_none()
            && self.tab.path.is_none()
            && self.tab.untitled_name.is_none();
        let center = structure.center_of_mass();
        let mut replace = None;
        let mut existing = HashSet::new();
        let mut fixed_h = HashMap::new();
        let mut copied_wedges = Vec::new();
        let insert_origin = if let Some(Update::Rebuild { index, ids }) = update {
            replace = index;
            if let Some(link) = &mut origin {
                fixed_h = std::mem::take(&mut link.fixed_h);
                copied_wedges = std::mem::take(&mut link.copied_wedges);
            }
            existing.extend(ids.iter().copied());
            reshiki::editing::center(&before, &ids)
        } else {
            self.tab.camera.center
        };
        // A frame pick includes every linked atom. Remember it before the
        // rebuild changes that list, so Delete will still hide just the frame.
        let picked_frame = replace.and_then(|index| {
            let atom = self.selected_model_view()?;
            before.models.get(index)?.contains(atom).then_some(atom)
        });
        let is_periodic = structure.cell.is_some();
        let style = &self.tab.doc.drawing_style;
        let base_scale = style.molecular_units_per_angstrom();
        let mut scale_2d = base_scale;
        // A reopened source has a different epoch. Keep its last known
        // scaffold on the new page, but never reuse its document IDs. If
        // the geometry itself changed, project it normally (e.g. E/Z edits).
        let detached = origin.as_ref().and_then(|origin| {
            use super::structure::{dot3, len3};
            let link = origin.model.as_ref()?;
            if target_index.is_some() || is_periodic || link.drawing.is_empty() {
                return None;
            }
            let mut graph = None;
            for (i, atom) in structure.atoms.iter().enumerate() {
                let Some(id) = atom.source else {
                    continue;
                };
                let site = link.drawing.get(&id)?;
                if site.xyz == atom.xyz.map(|v| v as f32) {
                    continue;
                }
                // A replacement root can shift along its single bond to
                // the scaffold. A change of direction requires a new pose.
                if !bonds_changed {
                    return None;
                }
                let neighbors = graph.get_or_insert_with(|| structure.adjacency());
                let mut kept = neighbors
                    .get(i)?
                    .iter()
                    .filter_map(|&j| structure.atoms.get(j))
                    .filter(|a| a.source.is_some());
                let parent = kept.next()?;
                let start = link.drawing.get(&parent.source?)?;
                let old = sub3(site.xyz.map(f64::from), start.xyz.map(f64::from));
                let new = sub3(atom.xyz, parent.xyz);
                if kept.next().is_some() || dot3(old, new) <= (1. - 1e-8) * len3(old) * len3(new) {
                    return None;
                }
            }
            Some(&link.drawing)
        });
        let length = style.bond_length_world;
        // Keep planar drawings face-on. When the XY view superimposes sites,
        // try the Studio, principal-axis and tilted views. Only the
        // drawing positions change, never the physical conformer or camera.
        let mut projection = camera;
        projection.rotation = [1., 0., 0., 0.];
        // Reusing every drawn site needs no pairwise projection search.
        let needs_projection = (existing.is_empty() && detached.is_none())
            || structure
                .atoms
                .iter()
                .zip(&implicit_parents)
                .any(|(a, parent)| a.source.is_none() && parent.is_none());
        if !is_periodic && needs_projection {
            let sites = structure
                .atoms
                .iter()
                .zip(&implicit_parents)
                .filter(|(_, parent)| parent.is_none())
                .map(|(a, _)| sub3(a.xyz, center))
                .collect::<Vec<_>>();
            let mut best = projected_spacing(projection, &sites) * scale_2d;
            let label = style.font_size();
            if best < label {
                let xyz = sites
                    .iter()
                    .map(|p| p.map(|v| v as f32))
                    .collect::<Vec<_>>();
                // A 60° tilt separates stacked rings without turning them edge-on.
                let (s, c) = std::f32::consts::FRAC_PI_6.sin_cos();
                for rotation in [
                    camera.rotation,
                    models3d::initial_rotation(&xyz),
                    [c, s, 0., 0.],
                    [c, 0., s, 0.],
                ] {
                    let view = Camera3d { rotation, ..camera };
                    let score = projected_spacing(view, &sites) * scale_2d;
                    if score > best {
                        projection = view;
                        best = score;
                    }
                }
                scale_2d *= (1.1 * label / best).max(1.);
            }
            // Leave room for two dashes and their gap after label clipping.
            // Apply one uniform scale only on insertion, never on a linked edit.
            let dash = reshiki::style::DEFAULT.world(reshiki::graphics::DASH_PT);
            for bond in structure.bonds.iter().filter(|b| b.order == 7) {
                let (Some(a), Some(b)) = (structure.atoms.get(bond.a), structure.atoms.get(bond.b))
                else {
                    continue;
                };
                let [x, y, _] = projection.rotate_vec(sub3(b.xyz, a.xyz));
                let space = label + 2. * style.world(style.margin_width_pt) + 3. * dash;
                scale_2d = scale_2d.max(space / x.hypot(y) as f32);
            }
            // A single crowded pair should not dominate a large drawing.
            scale_2d = scale_2d.min(2. * base_scale);
        }
        let mut placed = Vec::with_capacity(structure.atoms.len());
        let mut hydrogens: Vec<Hydrogen> = Vec::new();
        let mut placed_studio_indices: Vec<usize> = Vec::with_capacity(structure.atoms.len());
        let mut hydrogen_studio_indices: Vec<usize> = Vec::new();
        let mut new_ids = Vec::with_capacity(structure.atoms.len());
        let mut idx_to_doc_id: Vec<Option<u64>> = vec![None; structure.atoms.len()];

        // Until the removal pass below, existing atoms stay in their slots.
        // Allocate new IDs after all drawing objects and groups in one scan.
        let mut next_id = self.tab.doc.next_id();
        let slots = std::cell::LazyCell::new(|| {
            before
                .atoms
                .iter()
                .enumerate()
                .map(|(i, a)| (a.id, i))
                .collect::<HashMap<_, _>>()
        });
        for (i, (atom, parent)) in structure.atoms.iter().zip(&implicit_parents).enumerate() {
            if parent.is_some() {
                continue;
            }
            let (p2d, depth) =
                if let Some(site) = detached.and_then(|sites| sites.get(&atom.source?)) {
                    (
                        insert_origin.offset(site.offset.x * length, site.offset.y * length),
                        site.depth * length,
                    )
                } else {
                    let [x, y, z] = projection.rotate_vec(sub3(atom.xyz, center));
                    let z_world = z as f32 * scale_2d;
                    (
                        insert_origin.offset(x as f32 * scale_2d, -y as f32 * scale_2d),
                        if z_world.abs() < 1e-4 { 0.0 } else { z_world },
                    )
                };
            let (id, site) = if let Some(id) = atom.source.filter(|id| existing.contains(id))
                && let Some(&slot) = slots.get(&id)
            {
                if before.atoms.get(slot).is_some_and(|a| {
                    a.element != atom.element
                        || a.charge != i32::from(atom.charge)
                        || a.isotope != u32::from(atom.isotope.unwrap_or(0))
                }) {
                    self.tab.doc.invalidate_chemistry(&[id]);
                }
                (id, self.tab.doc.atoms.get_mut(slot))
            } else {
                let id = next_id;
                next_id = next_id.saturating_add(1);
                let mut site = Atom::new(id, &atom.element, p2d);
                site.depth = depth;
                self.tab.doc.atoms.push(site);
                (id, self.tab.doc.atoms.last_mut())
            };
            if let Some(a) = site {
                if a.element != atom.element {
                    // Fixed H counts and radical states belong to the old element.
                    if a.no_implicit || a.explicit_h > 0 {
                        fixed_h.insert(id, (a.element.clone(), a.no_implicit));
                    }
                    a.element.clone_from(&atom.element);
                    let restored = fixed_h
                        .get(&id)
                        .filter(|(element, _)| *element == a.element);
                    a.no_implicit = restored.is_some_and(|(_, fixed)| *fixed);
                    a.explicit_h = restored.and_then(|_| counts.get(&id)).copied().unwrap_or(0);
                    a.label_h = a.explicit_h;
                    a.radical_electrons = 0;
                    a.singlet = false;
                    a.display.set_variable(None);
                }
                a.charge = i32::from(atom.charge);
                a.isotope = u32::from(atom.isotope.unwrap_or(0));
            }
            placed.push(Placed {
                id,
                xyz: atom.xyz.map(|v| v as f32),
            });
            placed_studio_indices.push(i);
            new_ids.push(id);
            if let Some(slot) = idx_to_doc_id.get_mut(i) {
                *slot = Some(id);
            }
        }
        let id = |i: usize| idx_to_doc_id.get(i).copied().flatten();
        let (direct, crossing) = structure.drawing_bonds(structure.cell, |_, atom| atom.xyz, id);
        if let Some(index) = replace {
            self.tab.doc.models.remove(index);
        }
        let attached_positions = |doc: &Document, saved: Option<&models3d::Drawn>| {
            layout::attached_positions(
                doc,
                saved,
                &structure,
                &direct,
                &idx_to_doc_id,
                projection,
                scale_2d,
            )
        };
        let mut removed = HashSet::new();
        if !existing.is_empty() {
            let kept: HashSet<_> = new_ids.iter().copied().collect();
            removed.extend(existing.difference(&kept).copied());
            if !removed.is_empty() {
                self.tab
                    .doc
                    .delete(&removed.iter().copied().collect::<Vec<_>>());
                fixed_h.retain(|id, _| !removed.contains(id));
            }
            sync_drawing_bonds(
                &mut self.tab.doc,
                &before,
                &direct,
                dative_arrows,
                id,
                |id| existing.contains(&id),
            );
        } else {
            // A disconnected insertion has no existing bonds or stereo to
            // invalidate. The edit commit clears computed labels once.
            self.tab.doc.bonds.extend(direct.iter().filter_map(|edge| {
                let (a, b) = (id(edge.a)?, id(edge.b)?);
                let mut bond = Bond::plain(
                    a,
                    b,
                    edge.order,
                    drawing_bond_display(edge.order, dative_arrows),
                );
                if edge.order == 7 {
                    BondPreset::DashedDouble.apply(&mut bond);
                }
                Some(bond)
            }));
        }
        let mut copied_sites = HashMap::new();
        let mut spatial_copies = HashSet::new();
        for (atom, &drawing_id) in structure.atoms.iter().zip(&idx_to_doc_id) {
            if let (Some(edit), Some(site)) = (atom.copy_edit(), drawing_id) {
                copied_sites.insert(site, edit);
                if !atom.drawing_seed() {
                    spatial_copies.insert(site);
                }
            }
        }
        if !existing.is_empty() || detached.is_some() || !copied_sites.is_empty() {
            let positions = attached_positions(&self.tab.doc, None);
            for atom in &mut self.tab.doc.atoms {
                if let Some(&position) = positions.get(&atom.id) {
                    atom.position = position;
                    atom.depth = 0.0;
                }
            }
        }
        copied_wedges.retain(|b| copied_sites.contains_key(&b.a) && self.tab.doc.bonds.contains(b));
        match handedness::copied_stereo_wedges(
            &mut self.tab.doc,
            &structure,
            &idx_to_doc_id,
            &existing,
            &copied_sites,
            &spatial_copies,
        ) {
            Ok(generated) => copied_wedges.extend(generated),
            Err(reason) => {
                self.tab.doc = before;
                if target_index.is_none() {
                    let _ = self.close_active_tab();
                }
                if let Some(index) = self.tab_index(studio_tab_id) {
                    self.select_tab(index);
                }
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.status.clone_from(&reason);
                }
                self.status = reason;
                self.error = true;
                return;
            }
        }

        for bond in direct.iter() {
            let (parent, h) = match (id(bond.a), id(bond.b)) {
                (Some(_), Some(_)) => continue,
                (Some(parent), None) => (parent, bond.b),
                (None, Some(parent)) => (parent, bond.a),
                (None, None) => continue,
            };
            if let Some(h_atom) = structure.atoms.get(h) {
                hydrogens.push(Hydrogen {
                    parent,
                    xyz: h_atom.xyz.map(|v| v as f32),
                });
                hydrogen_studio_indices.push(h);
            }
        }
        let skeletal_count = placed.len();
        let implicit_h_count = hydrogens.len();
        // Only a preference for future regeneration. Studio supplies the positions.
        let field = models3d::ForceField::default();
        let mut model = if let Some(lattice) = structure.cell {
            // Crystal sites use drawing IDs. Keep them intact instead of freezing
            // a generated molecule and fitting it before applying the Studio view.
            let mut model = Model3d::unfitted(placed, hydrogens, field);
            model.cell = Some(lattice.to_cell(crossing));
            model.sites = model
                .atoms
                .iter()
                .zip(&placed_studio_indices)
                .filter_map(|(placed, &index)| {
                    let label = &structure.atoms.get(index)?.label;
                    (!label.is_empty()).then(|| models3d::Site {
                        id: placed.id,
                        label: label.clone(),
                        adp: None,
                        asymmetric: false,
                    })
                })
                .collect();
            model.display = Display::ThreeD;
            model.repeat = repeat;
            model.copy_opacity = copy_opacity;
            model
        } else {
            let mut model = Model3d::new(&self.tab.doc, placed, hydrogens, field);
            sync_drawing_seed_metadata(&mut model, &structure, &placed_studio_indices, false);
            model
        };
        model.studio_geometry = true;
        let mut model_frame_order = placed_studio_indices;
        model_frame_order.extend(hydrogen_studio_indices);
        if !model_frame_order
            .iter()
            .copied()
            .eq(0..model_frame_order.len())
        {
            model.studio_atom_order.clone_from(&model_frame_order);
        }
        structure.record_slab(&mut model);
        model.rotation = rotation;
        model.style = model_style;
        model.look = look;
        model.size = 190.0;
        let inserted_model_idx = replace.unwrap_or(self.tab.doc.models.len());
        let previous = replace.and_then(|i| before.models.get(i));
        let mut drawn = None;
        if let Some(old) = previous {
            model.display = old.display;
            model.size = old.size;
            model.manual_frame = old.manual_frame;
            model.layout = old.layout;
            drawn = models3d::Drawn::combined(&self.tab.doc, &model, [old]);
            if let Some(saved) = &mut drawn {
                let positions = attached_positions(&self.tab.doc, Some(saved));
                for (id, point, ..) in &mut saved.atoms {
                    if let Some(&position) = positions.get(id) {
                        *point = position;
                    }
                }
            }
            model.labels = old.labels;
            model.background = old.background;
            model.show_hydrogens = old.show_hydrogens;
            model.depth_fade = old.depth_fade;
            model.perspective = old.perspective;
        }
        let added_fragments = !is_periodic && !existing.is_empty() && {
            let frame = previous
                .filter(|m| m.manual_frame && m.display == Display::Both)
                .and_then(|m| models3d::frame_with_panels(&before, m));
            layout::separate_fragments(
                &mut self.tab.doc,
                &before,
                &new_ids,
                &existing,
                drawn.as_mut(),
                frame,
            )
        };
        model.drawn = drawn.map(|drawing| drawing.kept(&self.tab.doc, &model));
        self.tab.doc.models.insert(inserted_model_idx, model);
        if let Some(center) = previous.and_then(|m| models3d::frame_origin(&before, m)) {
            models3d::keep_place(&mut self.tab.doc, inserted_model_idx, center);
        } else if !existing.is_empty() {
            models3d::set_display(&mut self.tab.doc, inserted_model_idx, Display::Both);
        }
        models3d::require_version(&mut self.tab.doc);
        // Keep the camera-centered insertion if there is room. This also
        // covers standalone files sent back to the drawing they came from.
        let mut shifted = None;
        if existing.is_empty()
            && let Some((lo, hi)) = reshiki::scene::selection_bounds(&before, &before.all_ids())
            && let Some((left, right)) = reshiki::scene::selection_bounds(&self.tab.doc, &new_ids)
        {
            let gap = before.drawing_style.bond_length_world;
            if left.x < hi.x + gap
                && right.x > lo.x - gap
                && left.y < hi.y + gap
                && right.y > lo.y - gap
            {
                let dx = hi.x + gap - left.x;
                self.tab.doc.translate(&new_ids, dx, 0.);
                shifted = Some((left.offset(dx, 0.), right.offset(dx, 0.)));
            }
        }
        self.error = false;
        self.commit_model(before, false);
        if self.error {
            return;
        }
        if existing.is_empty() {
            self.set_selection(new_ids);
            if let Some((lo, hi)) = shifted {
                self.reveal_placed_figure(lo, hi);
            }
        } else {
            // The commit drops deleted IDs. Retain surviving drawing picks
            // and reveal the updated model just as for geometry-only edits.
            if let Some(atom) = picked_frame
                && let Some(anchor) = new_ids.iter().find(|&&id| id == atom).or(new_ids.first())
            {
                self.select_model_view(*anchor);
            }
            self.select_updated_model(inserted_model_idx, added_fragments);
        }
        if was_empty_unnamed && !structure.name.trim().is_empty() {
            self.tab.untitled_name = Some(structure.name.clone());
            self.tab.studio_placement_name =
                self.tab.history.snapshot_id(false).map(|id| (id, None));
        }

        // Link the originating 3D Studio tab to this newly inserted 2D model so subsequent
        // "Send to 2D" actions update it in place instead of appending duplicates.
        let dest_tab_id = self.tab.id;
        let dest_epoch = self.tab.file_epoch;
        let linked_model = LinkedModel::capture(&self.tab.doc, inserted_model_idx);
        if let Some(src_studio) = self.studio3d_for_tab_mut(studio_tab_id) {
            // New drawing IDs follow the same atoms through motion and
            // bond edits, even when a different number of H are folded.
            let current = &mut src_studio.structure;
            // On a fresh insertion the destination has its own ID space.
            // Numeric IDs can coincide across files, so map each source
            // once, using only sites present in the structure we sent.
            let relink = existing.is_empty().then(|| {
                current
                    .atoms
                    .iter()
                    .zip(&idx_to_doc_id)
                    .filter_map(|(atom, &new)| Some((atom.source?, new?)))
                    .collect::<HashMap<_, _>>()
            });
            let update_history = |saved: &mut Structure, contiguous: bool| {
                if contiguous {
                    let same_len = saved.atoms.len() == current.atoms.len();
                    let tracked = |atom: &super::structure::Atom3| {
                        same_len
                            || atom.element != "H"
                            || atom.source.is_some()
                            || atom.was_drawn_hydrogen
                    };
                    let sent = || {
                        current
                            .atoms
                            .iter()
                            .zip(&idx_to_doc_id)
                            .filter(|(a, _)| tracked(a))
                    };
                    let mut sent_sites = sent();
                    let same_sites = saved.atoms.iter().filter(|a| tracked(a)).all(|a| {
                        sent_sites.next().is_some_and(|(b, _)| {
                            a.source == b.source
                                && a.element == b.element
                                && a.isotope == b.isotope
                                && a.was_drawn_hydrogen == b.was_drawn_hydrogen
                        })
                    }) && sent_sites.next().is_none();
                    if same_sites {
                        for (a, (_, &id)) in
                            saved.atoms.iter_mut().filter(|a| tracked(a)).zip(sent())
                        {
                            a.source = id;
                            a.was_drawn_hydrogen = false;
                        }
                        return true;
                    }
                }
                // Past a topology change, atom order no longer proves identity.
                if relink.is_some() || !removed.is_empty() {
                    for atom in &mut saved.atoms {
                        let Some(id) = atom.source else {
                            continue;
                        };
                        if let Some(map) = &relink {
                            atom.source = map.get(&id).copied();
                        } else if removed.contains(&id) {
                            atom.source = None;
                        }
                        atom.was_drawn_hydrogen = atom.source.is_none() && atom.element == "H";
                    }
                }
                false
            };
            for stack in [&mut src_studio.undo_stack, &mut src_studio.redo_stack] {
                let mut contiguous = true;
                for snapshot in stack.iter_mut().rev() {
                    contiguous = update_history(&mut snapshot.structure, contiguous);
                    if let Some(saved) = snapshot
                        .calculation
                        .as_mut()
                        .and_then(|saved| saved.original.as_mut())
                    {
                        update_history(saved, contiguous);
                    }
                }
            }
            if let Some(snapshot) = &mut src_studio.dragging_snapshot {
                update_history(&mut snapshot.structure, true);
                if let Some(saved) = snapshot
                    .calculation
                    .as_mut()
                    .and_then(|saved| saved.original.as_mut())
                {
                    update_history(saved, true);
                }
            }
            src_studio.preview_structure.take();
            src_studio.displaced_structure.take();
            if let Some(saved) = &mut src_studio.pre_apply_structure {
                update_history(saved, true);
            }
            for (atom, &id) in current.atoms.iter_mut().zip(&idx_to_doc_id) {
                atom.source = id;
                atom.was_drawn_hydrogen = false;
            }
            src_studio.origin = Some(Origin {
                tab: dest_tab_id,
                file_epoch: dest_epoch,
                model: linked_model,
                opened_from_drawing: origin.as_ref().is_some_and(|o| o.opened_from_drawing),
                last_view: studio_view,
                model_frame_order,
                original_nuclei: Origin::nuclei(&structure),
                original_bonds: bonds,
                fixed_h,
                copied_sites,
                copied_wedges,
            });
        }

        self.status = if !existing.is_empty() {
            format!(
                "Updated linked 3D model ({})",
                plural(structure.atoms.len(), "atom", "atoms")
            )
        } else if origin.is_some() && target_index.is_none() {
            "Source drawing changed or closed. Sent to a new drawing.".into()
        } else if let Some(reason) = copy_reason {
            format!("{reason}. Inserted a separate 2D model.")
        } else if origin.as_ref().is_some_and(|o| o.model.is_some()) {
            "Preserved the source and sent a separate 2D model".into()
        } else if implicit_h_count > 0 {
            format!(
                "Sent {} ({skeletal_count} skeletal · {implicit_h_count} implicit H) to 2D",
                structure.name
            )
        } else {
            format!(
                "Sent {} ({}) to 2D",
                structure.name,
                plural(structure.atoms.len(), "atom", "atoms")
            )
        };
        structure.append_transfer_reminder(&mut self.status);
        self.error = false;
    }
}

fn sync_drawing_seed_metadata(
    model: &mut Model3d,
    structure: &Structure,
    skeletal_indices: &[usize],
    is_periodic: bool,
) {
    // The alternating seed depths of a drawing are not experimental
    // coordinates. Retain that distinction when the drawing is reopened.
    // A resolved site is spatial for copying, but its original Step 0
    // may still be unassigned. Restore only a complete input, never a
    // mixture of input coordinates and new substituent positions.
    model.drawing_seeds.clear();
    model.drawing_seed_positions.clear();
    if is_periodic {
        return;
    }
    if let Some(input) = skeletal_indices
        .iter()
        .map(|&i| structure.atoms.get(i)?.drawing_input)
        .collect::<Option<Vec<_>>>()
    {
        (model.drawing_seeds, model.drawing_seed_positions) = input.into_iter().unzip();
    } else if structure.atoms.iter().any(|a| a.drawing_seed()) {
        model.drawing_seeds = skeletal_indices
            .iter()
            .map(|&i| {
                structure
                    .atoms
                    .get(i)
                    .is_some_and(|site| site.drawing_seed())
            })
            .collect();
    }
}
