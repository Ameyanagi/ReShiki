//! Transfers between Studio and drawing tabs, including source links and atom order.

use super::{App, Camera3d, Origin, Structure, Studio, plural, structure::sub3};
use reshiki::bonds::BondPreset;
use reshiki::document::Document;
use reshiki::models3d::{self, Display, Hydrogen, Model3d, Placed};
use reshiki::science::stereo_changes_strict;

/// Drawing-side state at the last successful transfer. Camera, style and
/// display changes do not invalidate a link.
#[derive(Debug, Clone)]
pub(super) struct LinkedModel {
    index: usize,
    sources: Vec<Option<u64>>,
    // Implicit H bonds live only on the conformer, outside the drawing fingerprint.
    hydrogen_parents: Vec<u64>,
    chemistry: String,
    positions: Vec<[f32; 3]>,
    cell: Option<models3d::Cell>,
}

impl LinkedModel {
    fn capture(doc: &Document, index: usize) -> Option<Self> {
        let model = doc.models.get(index)?;
        Some(Self {
            index,
            sources: model.frame_sources(),
            hydrogen_parents: model.hydrogens.iter().map(|h| h.parent).collect(),
            chemistry: model.source_chemistry(doc),
            positions: model.frame_positions(),
            cell: model.cell.clone(),
        })
    }

    fn unchanged_index(&self, doc: &Document) -> Option<usize> {
        // Removing another model can shift this one's index.
        let matches = |m: &Model3d| m.frame_sources() == self.sources;
        let index = Some(self.index)
            .filter(|&i| doc.models.get(i).is_some_and(matches))
            .or_else(|| doc.models.iter().position(matches))?;
        let model = doc.models.get(index)?;
        (!model.is_stale(doc)
            && model
                .hydrogens
                .iter()
                .map(|h| h.parent)
                .eq(self.hydrogen_parents.iter().copied())
            && model.source_chemistry(doc) == self.chemistry
            && model.frame_positions() == self.positions
            && model.cell == self.cell)
            .then_some(index)
    }
}

/// Studio stores chemical order only. Give new partial bonds the drawing's
/// solid/dashed appearance. Unchanged linked bonds retain their own styling.
fn write_drawing_bond(doc: &mut Document, a: u64, b: u64, order: u8) {
    doc.add_bond(a, b, order, "plain");
    if order == 7
        && let Some(bond) = doc.bonds.iter_mut().find(|bond| bond.connects(a, b))
    {
        BondPreset::DashedDouble.apply(bond);
    }
}

/// Closest projected atom centers in Å. Implicit hydrogens have no drawing sites.
fn projected_spacing(view: Camera3d, sites: &[[f64; 3]]) -> f32 {
    let mut min_squared = f64::INFINITY;
    let mut projected = Vec::with_capacity(sites.len());
    for &site in sites {
        let [x, y, _] = view.rotate_vec(site);
        for &(qx, qy) in &projected {
            let dx: f64 = x - qx;
            let dy: f64 = y - qy;
            min_squared = min_squared.min(dx * dx + dy * dy);
        }
        projected.push((x, y));
    }
    min_squared.sqrt() as f32
}

impl App {
    pub(super) fn studio_drawing_index(&self, origin: &Origin) -> Option<usize> {
        self.strip().position(|tab| {
            tab.id == origin.tab && tab.file_epoch == origin.file_epoch && tab.studio3d.is_none()
        })
    }

    /// Open a first-class independent 3D tab in ReShiki's tab strip.
    /// When `link_selection` is true and the active 2D tab has a selected model or molecule,
    /// link the new 3D tab to it; otherwise open a standalone 3D tab.
    pub(super) fn open_studio3d_tab(&mut self, link_selection: bool) {
        let mut origin = None;
        let mut rotation = None;
        let mut repeat = [1, 1, 1];
        let active_preset = None;
        let structure = if link_selection && self.tab.studio3d.is_none() {
            let model_idx = self
                .selected_model()
                .and_then(|(_, idx)| idx)
                .or_else(|| (!self.tab.doc.models.is_empty()).then_some(0));
            if let Some(idx) = model_idx
                && let Some(s) = Structure::from_document_model(&self.tab.doc, idx)
            {
                let m = self.tab.doc.models.get(idx);
                rotation = m.map(|x| x.rotation);
                repeat = m.map_or([1, 1, 1], |x| x.repeat.map(|r| r.clamp(1, 4)));
                origin = Some(Origin {
                    tab: self.tab.id,
                    file_epoch: self.tab.file_epoch,
                    model: LinkedModel::capture(&self.tab.doc, idx),
                    model_frame_order: (0..s.atoms.len()).collect(),
                    original_nuclei: Origin::nuclei(&s),
                    original_bonds: Origin::bonds(&s),
                });
                s
            } else if !self.tab.selected.is_empty()
                && let Some(s) = Structure::from_document_2d(&self.tab.doc, &self.tab.selected)
            {
                origin = Some(Origin {
                    tab: self.tab.id,
                    file_epoch: self.tab.file_epoch,
                    model: None,
                    model_frame_order: (0..s.atoms.len()).collect(),
                    original_nuclei: Origin::nuclei(&s),
                    original_bonds: Origin::bonds(&s),
                });
                s
            } else {
                Structure::empty()
            }
        } else {
            Structure::empty()
        };

        let studio = Studio::new(origin, structure, active_preset, rotation, repeat);
        self.add_tab();
        self.tab.studio3d = Some(Box::new(studio));
    }

    /// Send the active 3D tab's structure back into its linked 2D tab or an open 2D tab,
    /// leaving the 3D tab open.
    pub(super) fn send_studio3d_to_2d(&mut self) {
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
        let rotation = camera.rotation;
        let render_style = studio.render_style;
        let repeat = studio.repeat;
        let copy_opacity = studio.copy_opacity;
        let origin = studio.origin.clone();
        let bonds_changed = origin.as_ref().is_some_and(|o| o.original_bonds != bonds);

        // Only a standalone Studio can choose an arbitrary open drawing.
        let target_index = match &origin {
            Some(origin) => self.studio_drawing_index(origin),
            None => self.strip().position(|tab| tab.studio3d.is_none()),
        };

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
        let matched_model_idx = origin.as_ref().and_then(|orig| {
            let linked = orig.model.as_ref()?;
            let basic_match = self.tab.id == orig.tab
                && self.tab.file_epoch == orig.file_epoch
                && !linked.sources.is_empty()
                // Drawing reconciliation removes imported geometry after an
                // isotope change. Preserve it and insert the new isotopologue.
                && structure.atoms.iter().map(|a| (&a.element, a.isotope))
                    .eq(orig.original_nuclei.iter().map(|(element, mass)| (element, *mass)));
            if !basic_match {
                return None;
            }
            // Preserve the original if a previously implicit hydrogen now
            // needs its own drawing atom to store its charge or bonds.
            if linked
                .sources
                .iter()
                .zip(&orig.model_frame_order)
                .any(|(source, &index)| {
                    source.is_none()
                        && structure.atoms.get(index).is_some_and(|a| {
                            a.charge != 0
                                || (a.element == "H"
                                    && implicit_parents.get(index).is_some_and(Option::is_none))
                        })
                })
            {
                return None;
            }
            let doc = &self.tab.doc;
            let index = linked.unchanged_index(doc)?;
            let model = doc.models.get(index)?;
            // A topology change invalidates file geometry. For multi-center
            // drawings we also can't infer new anchors from individual contacts.
            if bonds_changed
                && (model.is_file_derived()
                    || doc.atoms.iter().any(|a| {
                        a.attachment == Some(reshiki::attachments::Kind::MultiCenter)
                            && a.centroid.iter().any(|&member| model.contains(member))
                    }))
            {
                return None;
            }
            // Unchanged drawing bonds keep their stereo. Plain double bonds
            // can specify E/Z through the positions of their substituents.
            // A multicenter anchor has no frame slot, so the linked atom
            // can be at either end of the marked bond.
            let has_stereo =
                doc.atoms.iter().any(|a| {
                    (a.stereo.is_some() || a.stereo_group.is_some()) && model.contains(a.id)
                }) || doc.bonds.iter().any(|b| {
                    (b.order == 2 || b.specifies_stereo())
                        && (model.contains(b.a) || model.contains(b.b))
                });
            if has_stereo {
                // Keep the original if the drawing cannot be checked, e.g.
                // while the user is still completing an atom's valence.
                copy_reason = Some("Could not verify stereochemistry");
                let mut frame = structure.to_qc_frame(
                    structure.total_charge(),
                    structure.recommended_multiplicity(),
                )?;
                // Use the same frame order as the coordinate update below.
                for (&index, id) in orig.model_frame_order.iter().zip(&linked.sources) {
                    *frame.drawing_atoms.get_mut(index)? = *id;
                }
                let changes = stereo_changes_strict(doc, &frame.drawing_atoms, &frame).ok()?;
                if !changes.is_empty() {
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
            Some(index)
        });

        let before = self.tab.doc.clone();
        if let Some(model_idx) = matched_model_idx
            && let Some(mut model) = before.models.get(model_idx).cloned()
        {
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
            // Orbital figures and sampled fields depend on geometry and formal
            // charges. Keep them on camera and style edits.
            let mut fields_stale = structure.cell.is_some()
                || bonds_changed
                || model
                    .frame_positions()
                    .iter()
                    .copied()
                    .ne(positions.iter().map(|p| p.map(|x| x as f32)));
            let _ = model.set_frame_positions(&positions);
            model.style = render_style.to_model3d_style();
            model.notes.retain(|n| !n.starts_with("studio_name:"));
            // Map charges and bonds through the recorded frame order so
            // interleaved implicit hydrogens never shift the drawing IDs.
            let sources = model.frame_sources();
            if sources.len() == structure.atoms.len() {
                let mut studio_to_doc: Vec<Option<u64>> = vec![None; structure.atoms.len()];
                if let Some(order) = frame_order
                    && order.len() == structure.atoms.len()
                {
                    for (frame_idx, &studio_idx) in order.iter().enumerate() {
                        if let Some(slot) = studio_to_doc.get_mut(studio_idx) {
                            *slot = sources.get(frame_idx).copied().flatten();
                        }
                    }
                } else {
                    studio_to_doc.clone_from(&sources);
                }
                let (direct, crossing) = structure.drawing_bonds(
                    structure.cell,
                    |_, atom| atom.xyz,
                    |i| studio_to_doc.get(i).copied().flatten(),
                );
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
                    model.repeat = repeat.map(|r| r.clamp(1, 4));
                    model.copy_opacity = copy_opacity;
                    model.display = Display::ThreeD;
                } else {
                    model.cell = None;
                    model.repeat = [1, 1, 1];
                }
                structure.record_slab(&mut model);
                model.rotation = rotation;
                let linked_charges: std::collections::HashMap<_, _> = studio_to_doc
                    .iter()
                    .zip(&structure.atoms)
                    .filter_map(|(&id, atom)| Some((id?, i32::from(atom.charge))))
                    .collect();
                for atom in &mut self.tab.doc.atoms {
                    if let Some(&charge) = linked_charges.get(&atom.id)
                        && atom.charge != charge
                    {
                        atom.charge = charge;
                        fields_stale = true;
                    }
                }
                // Expanded contacts belong to Studio only. Rewriting an unchanged
                // graph would add ordinary bonds alongside the drawing anchors.
                if bonds_changed {
                    let mut desired_bonds: std::collections::HashSet<(u64, u64)> =
                        std::collections::HashSet::new();
                    for bond in direct.iter() {
                        if let (Some(&Some(id_a)), Some(&Some(id_b))) =
                            (studio_to_doc.get(bond.a), studio_to_doc.get(bond.b))
                        {
                            desired_bonds.insert((id_a.min(id_b), id_a.max(id_b)));
                            if self
                                .tab
                                .doc
                                .bond_between(id_a, id_b)
                                .is_none_or(|(_, existing)| existing.order != bond.order)
                            {
                                write_drawing_bond(&mut self.tab.doc, id_a, id_b, bond.order);
                            }
                        }
                    }
                    self.tab.doc.bonds.retain(|eb| {
                        // Order zero is a drawing-only hydrogen interaction.
                        eb.order == 0
                            || !(linked_charges.contains_key(&eb.a)
                                && linked_charges.contains_key(&eb.b)
                                && !desired_bonds.contains(&(eb.a.min(eb.b), eb.a.max(eb.b))))
                    });
                }
                // Model slots put implicit hydrogens last. The frame and Studio
                // can each use a different order. Resolve both permutations once.
                // Atom IDs here are local for generated models and drawing IDs otherwise.
                if !model.hydrogens.is_empty() {
                    let mut studio_to_slot = vec![0; sources.len()];
                    for frame in 0..sources.len() {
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
            }
            if fields_stale {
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
                let refreshed = LinkedModel::capture(&self.tab.doc, model_idx);
                if let Some(studio) = self.studio3d_for_tab_mut(studio_tab_id)
                    && let Some(origin) = &mut studio.origin
                {
                    origin.model = refreshed;
                    origin.original_bonds = bonds;
                }
                self.status = format!(
                    "Updated linked 3D model ({})",
                    plural(structure.atoms.len(), "atom", "atoms")
                );
            }
            return;
        }

        // Insert into 2D tab:
        // - Molecules arrive as crisp, directly editable 2D skeletal structures (heavy atoms + drawing bonds)
        //   with their full 3D conformer and explicit hydrogens attached in `Model3d`.
        // - Periodic crystals arrive as rotatable 3D models with unit cell + supercell repeats preserved.
        let was_empty_unnamed = self.tab.doc.atoms.is_empty()
            && self.tab.path.is_none()
            && self.tab.untitled_name.is_none();
        let center = structure.center_of_mass();
        let insert_origin = self.tab.camera.center;
        let is_periodic = structure.cell.is_some();
        let style = &self.tab.doc.drawing_style;
        let base_scale = style.molecular_units_per_angstrom();
        let mut scale_2d = base_scale;
        // Keep planar drawings face-on. When the XY view superimposes sites,
        // try the Studio, principal-axis and tilted views. Only the
        // drawing positions change, never the physical conformer or camera.
        let mut projection = camera;
        projection.rotation = [1., 0., 0., 0.];
        if !is_periodic {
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

        for (i, (atom, parent)) in structure.atoms.iter().zip(&implicit_parents).enumerate() {
            if parent.is_some() {
                continue;
            }
            let [x, y, _] = projection.rotate_vec(sub3(atom.xyz, center));
            let p2d = insert_origin.offset(x as f32 * scale_2d, -y as f32 * scale_2d);
            let id = self.tab.doc.add_atom(&atom.element, p2d);
            if let Some(a) = self.tab.doc.atom_mut(id) {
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
        let (direct, crossing) = structure.drawing_bonds(
            structure.cell,
            |_, atom| atom.xyz,
            |i| idx_to_doc_id.get(i).copied().flatten(),
        );
        for bond in direct.iter() {
            let id_a = idx_to_doc_id.get(bond.a).copied().flatten();
            let id_b = idx_to_doc_id.get(bond.b).copied().flatten();
            let (parent, h) = match (id_a, id_b) {
                (Some(a), Some(b)) => {
                    write_drawing_bond(&mut self.tab.doc, a, b, bond.order);
                    continue;
                }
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
        let mut model_frame_order = placed_studio_indices;
        model_frame_order.extend(hydrogen_studio_indices);
        let skeletal_count = placed.len();
        let implicit_h_count = hydrogens.len();
        let mut model = Model3d::new(
            &self.tab.doc,
            placed,
            hydrogens,
            models3d::ForceField::Mmff94s,
        );
        model.display = if is_periodic {
            Display::ThreeD
        } else {
            Display::TwoD
        };
        if let Some(lattice) = structure.cell {
            model = model.with_cell(&self.tab.doc, Some(lattice.to_cell(crossing)), Vec::new());
            model.repeat = repeat.map(|r| r.clamp(1, 4));
            model.copy_opacity = copy_opacity;
        }
        structure.record_slab(&mut model);
        model.rotation = rotation;
        model.style = render_style.to_model3d_style();
        model.size = 190.0;
        let inserted_model_idx = self.tab.doc.models.len();
        self.tab.doc.models.push(model);
        models3d::require_version(&mut self.tab.doc);
        // Keep the camera-centered insertion if there is room. This also
        // covers standalone files sent back to the drawing they came from.
        if let Some((lo, hi)) = reshiki::scene::selection_bounds(&before, &before.all_ids())
            && let Some((left, right)) = reshiki::scene::selection_bounds(&self.tab.doc, &new_ids)
        {
            let gap = before.drawing_style.bond_length_world;
            if left.x < hi.x + gap
                && right.x > lo.x - gap
                && left.y < hi.y + gap
                && right.y > lo.y - gap
            {
                self.tab.doc.translate(&new_ids, hi.x + gap - left.x, 0.);
            }
        }
        self.set_selection(new_ids);
        self.error = false;
        self.commit_model(before, false);
        if self.error {
            return;
        }
        if was_empty_unnamed && !structure.name.trim().is_empty() {
            self.tab.untitled_name = Some(structure.name.clone());
        }

        // Link the originating 3D Studio tab to this newly inserted 2D model so subsequent
        // "Send to 2D" actions update it in place instead of appending duplicates.
        let dest_tab_id = self.tab.id;
        let dest_epoch = self.tab.file_epoch;
        let linked_model = LinkedModel::capture(&self.tab.doc, inserted_model_idx);
        if let Some(src_studio) = self.studio3d_for_tab_mut(studio_tab_id) {
            for (atom, doc_id) in src_studio
                .structure
                .atoms
                .iter_mut()
                .zip(idx_to_doc_id.iter())
            {
                atom.source = *doc_id;
            }
            src_studio.origin = Some(Origin {
                tab: dest_tab_id,
                file_epoch: dest_epoch,
                model: linked_model,
                model_frame_order,
                original_nuclei: Origin::nuclei(&structure),
                original_bonds: bonds,
            });
        }

        self.status = if origin.is_some() && target_index.is_none() {
            "Source drawing no longer open. Sent to a new drawing.".into()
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
        self.error = false;
    }
}
