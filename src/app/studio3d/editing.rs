//! Coordinate editing, placement tools and viewport gestures for the active Studio tab.
use super::{
    BuildPalette, ContextMenuState, ElementGeometry, ElementPlacement, InternalConstraint,
    SliderKind, SmartSelectKind, Studio, StudioSnapshot, Tool, ViewportEvent, add3, plural,
    structure,
};
use reshiki::models3d;

impl Studio {
    pub(super) fn cancel_move(&mut self, before: StudioSnapshot) {
        self.restore_snapshot(before);
        if let Some(held) = self.suspended_calculation.take() {
            if let Some(result) = held.result {
                self.compute_result = Some(result);
                self.compute_source_state_id = held.source_state_id;
                self.pre_apply_structure = held.pre_apply_structure;
                self.active_mode = held.active_mode;
                self.bump_compute_rev();
            }
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(orbitals) = held.orbitals {
                self.restore_move_orbitals(orbitals);
            }
        }
        self.sync_selection_inputs();
    }

    pub(super) fn activate_element(&mut self, element: String) {
        self.active_geometry = ElementGeometry::default_for(&element);
        self.active_element = element;
        self.activate_palette(BuildPalette::Element);
    }

    pub(super) fn activate_palette(&mut self, palette: BuildPalette) {
        self.build_palette = palette;
        match palette {
            BuildPalette::Element => {
                self.tool = Tool::Atom;
                self.status = format!(
                    "Element fragment: {} ({})",
                    self.active_geometry
                        .fragment_preview(&self.active_element, false),
                    self.active_geometry.short_label()
                );
            }
            BuildPalette::FunctionalGroup => {
                self.tool = Tool::Fragment;
                self.status = self
                    .active_fragment
                    .placement_hint_at(self.fragment_attach_site)
                    .into();
            }
        }
    }

    fn extend_selection(&mut self, indices: Vec<usize>) {
        for index in indices {
            if !self.selection.contains(&index) {
                self.selection.push(index);
            }
        }
    }

    pub(super) fn add_valence(&mut self, index: usize) {
        if let Some(h) = self.try_edit(|s| s.add_single_valence_h(index)) {
            self.select_atom(index);
            if let Some(parent) = self.structure.atoms.get(index) {
                self.status = format!("Added H #{} to {} #{}", h + 1, parent.element, index + 1);
            }
        }
    }

    fn place_element(&mut self, placement: ElementPlacement) {
        use ElementPlacement::{
            AttachAtPos, AttachToAtom, EmptySpace, ReplaceAtomInPlace, ReplaceHydrogen,
        };
        let element = self.active_element.clone();
        let geometry = self.active_geometry;
        let preview = |bonded| geometry.fragment_preview(&element, bonded);
        let status = match placement {
            ReplaceAtomInPlace(i) | AttachToAtom(i) => {
                let Some(target) = self.structure.atoms.get(i) else {
                    return;
                };
                if matches!(placement, ReplaceAtomInPlace(_)) {
                    format!("Replaced {} #{} with {element}", target.element, i + 1)
                } else {
                    format!(
                        "Attached {} to {} #{}",
                        preview(true),
                        target.element,
                        i + 1
                    )
                }
            }
            ReplaceHydrogen(i) => format!("Replaced H #{} with {}", i + 1, preview(true)),
            AttachAtPos { parent, .. } => format!("Snapped {} onto #{}", preview(true), parent + 1),
            EmptySpace([x, y, z]) => {
                format!("Placed {} at ({x:.1}, {y:.1}, {z:.1}) Å", preview(false))
            }
        };
        if let Some(index) =
            self.try_edit(|s| s.place_element_fragment(&element, geometry, placement))
        {
            self.select_atom(index);
            self.status = status;
        }
    }

    // Keep named structures and saved files independent of the composition badge.
    pub(super) fn named_by_formula(&self) -> bool {
        self.origin.is_some()
            && self.saved_path.is_none()
            && self.structure.name == self.structure.formula_unicode()
    }

    pub(super) fn place_fragment(&mut self, anchor: Option<usize>, world: [f64; 3]) {
        let kind = self.active_fragment;
        let site = self.fragment_attach_site;
        if let Some(reason) =
            anchor.and_then(|i| self.structure.fragment_attachment_error_at(i, kind, site))
        {
            self.status = reason.into();
            return;
        }
        let replaces_methyl =
            anchor.is_some_and(|idx| self.structure.methyl_replacement_at(idx, kind, site));
        let named_by_formula = self.named_by_formula();
        self.push_undo();
        let (index, overlap) = self
            .structure
            .attach_fragment_with_site(anchor, world, kind, site);
        if named_by_formula {
            self.structure.name = self.structure.formula_unicode();
        }
        self.select_atom(index);
        let group = if site.is_some() {
            kind.active_site_label(site)
        } else {
            kind.label()
        };
        self.status = if replaces_methyl {
            format!("Replaced CH₃ with {group}")
        } else if anchor.is_some() {
            format!("Attached {group} fragment")
        } else {
            format!("Placed {group} fragment")
        };
        if overlap {
            self.status
                .push_str(" · Atoms overlap. Adjust the geometry or use Undo.");
        }
    }

    pub(super) fn record_slider(&mut self, kind: SliderKind, before: Option<StudioSnapshot>) {
        let geometry = kind != SliderKind::CopyOpacity;
        if self.active_slider != Some(kind) {
            self.record_undo(
                before.unwrap_or_else(|| self.snapshot()),
                geometry,
                geometry,
            );
            self.active_slider = Some(kind);
        } else {
            self.allocate_state_id(geometry);
            if geometry {
                self.invalidate_compute();
            }
        }
    }

    pub(super) fn edit_coordinate(&mut self, kind: SliderKind, slider: Option<f32>) {
        use InternalConstraint::{Angle, Bond, Dihedral};
        let Some(coordinate) = self.current_selection_constraint() else {
            return;
        };
        let input = match (kind, coordinate) {
            (SliderKind::BondLength, Bond { .. }) => &self.bond_length_input,
            (SliderKind::BondAngle, Angle { .. }) => &self.bond_angle_input,
            (SliderKind::Dihedral, Dihedral { .. }) => &self.dihedral_input,
            _ => return,
        };
        let Some(target) = slider.map(f64::from).or_else(|| input.trim().parse().ok()) else {
            return;
        };
        let before = self.snapshot();
        let (left, right) = (self.coord_end1_mode, self.coord_end2_mode);
        let applied = match coordinate {
            Bond { a, b } => self
                .structure
                .set_bond_length_with_modes(a, b, target, left, right),
            Angle { a, b, c } => self
                .structure
                .set_bond_angle_deg_with_modes(a, b, c, target, left, right),
            Dihedral { a, b, c, d } => {
                self.structure
                    .set_dihedral_deg_with_modes([a, b, c, d], target, left, right)
            }
        };
        if let Some(value) = slider {
            if applied && self.structure != before.structure {
                self.record_slider(kind, Some(before));
                self.pending_slider_constraint = Some(coordinate);
                match coordinate {
                    Bond { .. } => self.bond_length_input = format!("{value:.3}"),
                    Angle { .. } => self.bond_angle_input = format!("{value:.1}"),
                    Dihedral { .. } => self.dihedral_input = format!("{value:.1}"),
                }
            }
        } else if applied {
            self.record_undo(before, true, true);
            self.sync_selection_inputs();
            self.status = match coordinate {
                Bond { a, b } => format!("Set distance #{}–#{} to {target:.3} Å", a + 1, b + 1),
                Angle { a, b, c } => {
                    format!("Set angle #{}–#{}–#{} to {target:.1}°", a + 1, b + 1, c + 1)
                }
                Dihedral { .. } => format!("Set dihedral to {target:+.1}°"),
            };
        } else {
            self.status = match coordinate {
                Bond { .. } if !(0.4..=12.0).contains(&target) => {
                    "Distance must be between 0.4 and 12.0 Å"
                }
                Angle { .. } if !(15.0..=179.5).contains(&target) => {
                    "Angle must be between 15° and 179.5°"
                }
                Dihedral { .. } if !target.is_finite() => "Enter a valid dihedral angle (°)",
                Bond { .. } if self.structure.cell.is_some() => {
                    "Check frozen atoms or try a shorter periodic distance"
                }
                _ if self.structure.cell.is_some() => "Check frozen atoms and periodic bond images",
                _ => "Cannot move frozen atoms — unfreeze or hold that side",
            }
            .into();
        }
    }

    pub(super) fn handle_viewport_event(&mut self, ev: ViewportEvent) {
        if !matches!(
            ev,
            ViewportEvent::HoverAtom(_) | ViewportEvent::ContextMenu { .. }
        ) {
            self.context_menu = None;
        }
        match ev {
            ViewportEvent::Orbit(dx, dy, roll) => {
                self.hover = None;
                self.camera.rotation = models3d::turn(self.camera.rotation, dx, dy, roll);
            }
            ViewportEvent::EndOrbit => {}
            ViewportEvent::Pan(dx, dy) => {
                self.hover = None;
                self.camera.pan[0] += dx;
                self.camera.pan[1] += dy;
            }
            ViewportEvent::Zoom { factor, offset } => {
                // The point under the pointer stays put, even at a zoom limit.
                let zoom = (self.camera.zoom * factor).clamp(0.25, 16.);
                let ratio = zoom / self.camera.zoom;
                for (pan, anchor) in self.camera.pan.iter_mut().zip(offset) {
                    *pan += (anchor - *pan) * (1. - ratio);
                }
                self.camera.zoom = zoom;
            }
            ViewportEvent::HoverAtom(h) => {
                self.hover = h;
            }
            ViewportEvent::ContextMenu { pos, atom } => {
                if let Some(idx) = atom
                    && idx < self.structure.atoms.len()
                    && !self.selection.contains(&idx)
                {
                    self.select_atom(idx);
                }
                self.context_menu = Some(ContextMenuState { pos });
            }
            ViewportEvent::SelectRegion { indices, additive } => {
                if additive {
                    self.extend_selection(indices);
                } else {
                    self.selection = indices;
                }
                self.sync_selection_inputs();
                self.status = if self.selection.is_empty() {
                    "Selection cleared".into()
                } else {
                    format!("Selected {}", plural(self.selection.len(), "atom", "atoms"))
                };
            }
            ViewportEvent::BeginAtomDrag { index, frame } => {
                self.hover = None;
                if !self.selection.contains(&index) {
                    self.select_atom(index);
                }
                if self.structure.adsorbate_group(&self.selection)
                    && self
                        .selection
                        .iter()
                        .any(|&i| self.structure.atoms.get(i).is_some_and(|a| a.frozen))
                {
                    self.status = "Unfreeze the selected frozen atoms before moving them.".into();
                    return;
                }
                // The press picks the atom. A click or Escape keeps that pick
                // when restoring the geometry and camera frame before motion.
                self.dragging_snapshot = Some(self.snapshot());
                self.interaction_frame = frame;
            }
            ViewportEvent::DragAtom { index, delta_world } => {
                if self.dragging_snapshot.is_none() {
                    return;
                }
                let targets = if self.selection.contains(&index) {
                    self.selection.as_slice()
                } else {
                    std::slice::from_ref(&index)
                };
                let mut moved = false;
                let mut blocked_frozen = 0usize;
                for &idx in targets {
                    if let Some(atom) = self.structure.atoms.get_mut(idx) {
                        if atom.frozen {
                            blocked_frozen += 1;
                        } else {
                            atom.xyz = add3(atom.xyz, delta_world);
                            moved = true;
                        }
                    }
                }
                if moved {
                    #[cfg(not(target_arch = "wasm32"))]
                    let orbitals = self.suspend_move_orbitals();
                    let has_results = self.compute_result.is_some();
                    #[cfg(not(target_arch = "wasm32"))]
                    let has_results = has_results || orbitals.is_some();
                    if has_results {
                        self.suspended_calculation = Some(Box::new(super::SuspendedCalculation {
                            result: self.compute_result.take(),
                            #[cfg(not(target_arch = "wasm32"))]
                            orbitals,
                            source_state_id: self.compute_source_state_id,
                            pre_apply_structure: self.pre_apply_structure.take(),
                            active_mode: self.active_mode,
                        }));
                    }
                    self.allocate_state_id(true);
                    self.invalidate_compute();
                    self.sync_selection_inputs();
                } else if blocked_frozen > 0 {
                    self.status = "Atom is frozen — unfreeze to move".into();
                }
            }
            ViewportEvent::EndAtomDrag => {
                if let Some(before) = self.dragging_snapshot.take() {
                    if before.structure != self.structure {
                        // Validate the final pose once, never on each pointer update.
                        if let Err(reason) = before.structure.check_adsorbate_motion(
                            &self.structure,
                            &before.selection,
                            false,
                        ) {
                            self.cancel_move(before);
                            self.status = reason;
                            return;
                        }
                        self.suspended_calculation = None;
                        let frame = self.interaction_frame;
                        self.record_undo(before, true, false);
                        self.interaction_frame = frame;
                        let moved = self
                            .selection
                            .iter()
                            .filter_map(|&i| self.structure.atoms.get(i))
                            .filter(|a| !a.frozen)
                            .count();
                        self.status = format!("Moved {} in 3D", plural(moved, "atom", "atoms"));
                    } else {
                        self.cancel_move(before);
                    }
                }
            }
            ViewportEvent::DoubleClickAtom {
                index,
                additive,
                triple,
            } => match self.tool {
                Tool::Select | Tool::BoxSelect | Tool::Lasso | Tool::Move => {
                    let mut kind = if triple {
                        SmartSelectKind::Molecule
                    } else if self.structure.has_metals()
                        && self
                            .structure
                            .atoms
                            .get(index)
                            .is_some_and(|a| !structure::is_metal_element(&a.element))
                    {
                        SmartSelectKind::Ligand
                    } else {
                        SmartSelectKind::Group
                    };
                    let result = match self.structure.smart_select(&[index], kind) {
                        Err(_) if kind == SmartSelectKind::Ligand => {
                            kind = SmartSelectKind::Group;
                            self.structure.smart_select(&[index], kind)
                        }
                        other => other,
                    };
                    match result {
                        Ok((picked, msg)) => {
                            if additive {
                                self.extend_selection(picked);
                                self.status = format!(
                                    "{}: selected {}",
                                    kind.label(),
                                    plural(self.selection.len(), "atom", "atoms")
                                );
                            } else if !picked.is_empty() {
                                self.selection = picked;
                                self.status = msg;
                            }
                            self.sync_selection_inputs();
                        }
                        Err(err) => {
                            self.status = err;
                        }
                    }
                }
                _ => {}
            },
            ViewportEvent::ClickAtom {
                index,
                additive,
                alt,
            } => match self.tool {
                Tool::Select | Tool::BoxSelect | Tool::Lasso | Tool::Move => {
                    if additive {
                        if let Some(pos) = self.selection.iter().position(|&i| i == index) {
                            self.selection.remove(pos);
                        } else {
                            self.selection.push(index);
                        }
                    } else {
                        self.selection = vec![index];
                    }
                    self.sync_selection_inputs();
                }
                Tool::Measure => {
                    if self.selection.len() >= 4 || self.selection.contains(&index) {
                        self.selection = vec![index];
                    } else {
                        self.selection.push(index);
                    }
                    self.sync_selection_inputs();
                    self.status = match self.selection.len() {
                        1 => format!("Picked atom #{} — pick 1–3 more", index + 1),
                        2 => "Editing bond length".into(),
                        3 => "Editing bond angle".into(),
                        _ => "Editing dihedral angle".into(),
                    };
                }
                Tool::AddValence => self.add_valence(index),
                Tool::Atom => {
                    let Some(target) = self.structure.atoms.get(index) else {
                        return;
                    };
                    let placement = if target.element == "H" {
                        ElementPlacement::ReplaceHydrogen(index)
                    } else if alt {
                        ElementPlacement::ReplaceAtomInPlace(index)
                    } else {
                        ElementPlacement::AttachToAtom(index)
                    };
                    self.place_element(placement);
                }
                Tool::Fragment => self.place_fragment(Some(index), [0.; 3]),
                Tool::Bond => {
                    if let Some(anchor) = self.bond_anchor.take() {
                        if anchor != index {
                            self.push_undo();
                            let order = self.structure.cycle_bond_order(anchor, index);
                            self.selection = vec![anchor, index];
                            self.sync_selection_inputs();
                            self.status =
                                format!("Bond #{}–#{} (order {order})", anchor + 1, index + 1);
                        }
                    } else {
                        self.bond_anchor = Some(index);
                        self.select_atom(index);
                        self.status = format!("Bond from #{} — click a second atom", index + 1);
                    }
                }
                Tool::Erase => {
                    self.push_undo();
                    self.structure.delete_atoms(&[index]);
                    self.selection.clear();
                    self.hover = None;
                    self.bond_anchor = None;
                    self.status = format!("Deleted atom #{}", index + 1);
                }
            },
            ViewportEvent::ClickAdsorptionSite(site_idx) => {
                if self.pending_cluster.is_some() {
                    self.pick_cluster_site(site_idx);
                    return;
                }
                let (h, tilt) = match self.adsorbate_inputs() {
                    Ok(inputs) => inputs,
                    Err(reason) => {
                        self.status = reason.into();
                        return;
                    }
                };
                let sites = match self.adsorption_markers() {
                    Ok(sites) => sites,
                    Err(reason) => {
                        self.status = reason;
                        return;
                    }
                };
                if let Some(site) = sites.get(site_idx)
                    && !site.occupied
                {
                    let kind = self.adsorbate_kind;
                    if let Some(added) = self.try_edit(|s| {
                        s.place_adsorbate_at_position(site.position, site.normal, kind, tilt)
                    }) {
                        self.selection = added;
                        self.sync_selection_inputs();
                        let kind_lbl = match site.kind {
                            reshiki::materials3d::SurfaceSiteKind::Top => "Top",
                            reshiki::materials3d::SurfaceSiteKind::Bridge => "Bridge",
                            reshiki::materials3d::SurfaceSiteKind::HollowFcc => "FCC hollow",
                            reshiki::materials3d::SurfaceSiteKind::HollowHcp => "HCP hollow",
                            reshiki::materials3d::SurfaceSiteKind::Hollow4Fold => "4-fold hollow",
                        };
                        self.status = format!(
                            "Placed {} on {kind_lbl} site ({h:.2} Å)",
                            self.adsorbate_kind.label()
                        );
                    }
                }
            }
            ViewportEvent::ClickEmpty {
                world,
                snap_anchor,
                additive,
            } => match self.tool {
                Tool::Atom => {
                    let placement = match snap_anchor {
                        Some(i)
                            if self
                                .structure
                                .atoms
                                .get(i)
                                .is_some_and(|a| a.element == "H") =>
                        {
                            ElementPlacement::ReplaceHydrogen(i)
                        }
                        Some(parent) => ElementPlacement::AttachAtPos { parent, pos: world },
                        None => ElementPlacement::EmptySpace(world),
                    };
                    self.place_element(placement);
                }
                Tool::Fragment => self.place_fragment(snap_anchor, world),
                _ => {
                    if !additive {
                        self.selection.clear();
                    }
                    self.bond_anchor = None;
                    self.periodic_picker_opener = None;
                }
            },
        }
    }
}
