//! Periodic bond connectivity for calculation, trajectory frames and drawing transfers.
use super::{
    Atom3, Bond3, Crossing, ImageBond, Lattice, Structure, add3, cross3, dot3, is_metal_element,
    len3, pair_bond_cutoff, sub3,
};
use std::borrow::Cow;

#[cfg(test)]
mod tests;

// Project the cutoff sphere onto each reciprocal axis to bound the
// search. Studio stores image shifts through ±3 cells.
pub(super) fn images_within(
    cell: Lattice,
    reciprocal: [[f64; 3]; 3],
    delta: [f64; 3],
    cutoff: f64,
) -> impl Iterator<Item = ([i8; 3], f64)> {
    let [xs, ys, zs] = reciprocal.map(|axis| {
        let center = -super::dot3(delta, axis) / std::f64::consts::TAU;
        let radius = cutoff * len3(axis) / std::f64::consts::TAU;
        ((center - radius).ceil() as i8).max(-Crossing::MAX_IMAGE_SHIFT)
            ..=((center + radius).floor() as i8).min(Crossing::MAX_IMAGE_SHIFT)
    });
    xs.flat_map(move |x| {
        let zs = zs.clone();
        ys.clone()
            .flat_map(move |y| zs.clone().map(move |z| [x, y, z]))
    })
    .filter_map(move |image| {
        let d = len3(add3(delta, cell.cartesian(image.map(f64::from))));
        (d <= cutoff).then_some((image, d))
    })
}

pub(super) fn neighbor_images(
    cell: Lattice,
    reciprocal: [[f64; 3]; 3],
    delta: [f64; 3],
    cutoff: f64,
) -> impl Iterator<Item = [i8; 3]> {
    images_within(cell, reciprocal, delta, cutoff)
        .filter_map(|(image, d)| (d > 0.4).then_some(image))
}

pub(super) struct BondedNeighbor {
    pub index: usize,
    pub delta: [f64; 3],
    /// Image of the neighbor relative to the queried site.
    pub image: [i8; 3],
    pub order: u8,
    pub valence_units: u32,
}

impl BondedNeighbor {
    pub(super) fn direct(index: usize, delta: [f64; 3], order: u8, second: bool) -> Self {
        Self {
            index,
            delta,
            image: [0; 3],
            order,
            valence_units: reshiki::bonds::valence_units(order, second),
        }
    }
}

impl Structure {
    /// Use the displayed bond network for both valence and coordination.
    /// Resolve only the incident pairs when the cell has no stored images.
    pub(super) fn bonded_neighbors(&self, idx: usize) -> Vec<BondedNeighbor> {
        let Some(atom) = self.atoms.get(idx) else {
            return Vec::new();
        };
        let resolved;
        let (direct, images) = if let Some(cell) = self.cell
            && self.crossings.is_none()
        {
            let incident: Vec<_> = self
                .bonds
                .iter()
                .copied()
                .filter(|b| b.a == idx || b.b == idx)
                .collect();
            let ionic = is_metal_element(&atom.element)
                && self
                    .coordination(self.bonds.iter().copied())
                    .ionic_metals
                    .contains(&idx);
            resolved = self.resolve_images(
                cell,
                &incident,
                (!ionic).then_some(idx).into_iter(),
                |_, a| a.xyz,
                |_| true,
            );
            (resolved.0.as_slice(), resolved.1.as_slice())
        } else {
            (
                self.bonds.as_slice(),
                self.crossings.as_deref().unwrap_or_default(),
            )
        };
        let mut neighbors = Vec::new();
        let mut visit = |a: usize, b: usize, order, image: Option<[i8; 3]>| {
            // The image translates b relative to a. A self-image occupies both directions.
            for (from, to, second) in [(a, b, false), (b, a, true)] {
                if from != idx {
                    continue;
                }
                let Some(nb) = self.atoms.get(to) else {
                    continue;
                };
                let mut delta = sub3(nb.xyz, atom.xyz);
                let mut offset = image.unwrap_or_default();
                if second {
                    offset = offset.map(|n| -n);
                }
                if let Some(cell) = self.cell
                    && image.is_some()
                {
                    delta = add3(delta, cell.cartesian(offset.map(f64::from)));
                }
                neighbors.push(BondedNeighbor {
                    image: offset,
                    ..BondedNeighbor::direct(to, delta, order, second)
                });
            }
        };
        for b in direct {
            visit(b.a, b.b, b.order, None);
        }
        for b in images {
            visit(b.a, b.b, b.order, Some(b.image));
        }
        neighbors
    }

    /// Unlike a site adjacency list, every image contributes separately to
    /// the energy and virial, including a site's bond to its own copy.
    pub(in super::super) fn bonded_images(
        &self,
    ) -> impl Iterator<Item = (Bond3, Option<[i8; 3]>)> + '_ {
        // A cell with explicit image connectivity can have both a direct
        // bond (image zero) and a crossing between the same two sites.
        let direct = self.crossings.as_ref().map(|_| [0; 3]);
        self.bonds.iter().map(move |&bond| (bond, direct)).chain(
            self.crossings.iter().flatten().map(|edge| {
                (
                    Bond3 {
                        a: edge.a,
                        b: edge.b,
                        order: edge.order,
                    },
                    Some(edge.image),
                )
            }),
        )
    }

    /// Stored offsets are authoritative. For inferred pairs only the nearest
    /// image can exceed the range, since images_within bounds all extra copies.
    pub(in super::super) fn validate_bond_images(
        &self,
        for_drawing: bool,
    ) -> Result<(), &'static str> {
        let Some(cell) = self.cell else {
            return Ok(());
        };
        let nearest = Self::nearest_image_search(cell);
        for (bond, image) in self.bonded_images() {
            let image = if let Some(image) = image {
                image
            } else {
                let (Some(a), Some(b)) = (self.atoms.get(bond.a), self.atoms.get(bond.b)) else {
                    continue;
                };
                nearest(a.xyz, b.xyz)
            };
            if !Crossing::supports_image(image) {
                return Err("Bond spans more than 3 cells. Use Cell → Wrap and retry.");
            }
            if for_drawing && image != [0; 3] && bond.order > 3 {
                return Err(
                    "2D drawings support only single, double or triple bonds across cells. Keep this bond within one cell or save a Studio file.",
                );
            }
        }
        Ok(())
    }

    /// Follow changes in the bond vector, so drifting across half a cell
    /// together cannot separate the endpoints. Express the reference in the
    /// frame's basis before finding the nearest translation for this pair.
    fn frame_bonds(
        &self,
        cell: Lattice,
        xyz: impl Fn(usize, &Atom3) -> [f64; 3],
    ) -> (Vec<Bond3>, Vec<ImageBond>) {
        let old = self.cell.unwrap_or(cell);
        let minimum = reshiki::materials3d::minimum_image_search(Some(cell.vectors));
        self.shifted_bonds(|bond, image| {
            let a = self.atoms.get(bond.a)?;
            let b = self.atoms.get(bond.b)?;
            let original = sub3(b.xyz, a.xyz);
            let next = sub3(xyz(bond.b, b), xyz(bond.a, a));
            if original == next && old == cell {
                return Some(image);
            }
            let reference = cell.cartesian(old.fractional(original)?);
            let shift = sub3(add3(reference, minimum(sub3(next, reference))), next);
            Some(add3(image, cell.fractional(shift)?))
        })
    }

    fn shifted_bonds(
        &self,
        transform: impl Fn(Bond3, [f64; 3]) -> Option<[f64; 3]>,
    ) -> (Vec<Bond3>, Vec<ImageBond>) {
        let mut direct = Vec::with_capacity(self.bonds.len());
        let mut crossings = Vec::with_capacity(self.crossings.as_ref().map_or(0, Vec::len));
        for (bond, image) in self.bonded_images() {
            let Some(offset) = transform(bond, image.unwrap_or_default().map(f64::from)) else {
                continue;
            };
            let mut image = offset.map(|v| v.round() as i8);
            if image == [0; 3] {
                direct.push(Bond3::normalized(bond.a, bond.b, bond.order));
            } else {
                if bond.a == bond.b && image < [0; 3] {
                    image = image.map(|n| -n);
                }
                crossings.push(ImageBond {
                    a: bond.a,
                    b: bond.b,
                    image,
                    order: bond.order,
                });
            }
        }
        (direct, crossings)
    }

    pub(super) fn resolve_drawing_seeds(&mut self, origins: &[Option<[f64; 3]>]) {
        if self.cell.is_some() {
            return;
        }
        let graph = self.adjacency();
        for (i, neighbors) in graph.into_iter().enumerate() {
            let Some(site) = self.atoms.get(i) else {
                continue;
            };
            if !site.resolvable_drawing_seed() || !matches!(neighbors.len(), 3 | 4) {
                continue;
            }
            let Some(origin) = origins.get(i).copied().flatten() else {
                continue;
            };
            let mut local = Vec::with_capacity(neighbors.len());
            let mut vectors = Vec::with_capacity(neighbors.len());
            for j in neighbors {
                let Some(neighbor) = self.atoms.get(j) else {
                    continue;
                };
                let v = sub3(neighbor.xyz, site.xyz);
                vectors.push(v);
                if let Some(p) = origins.get(j).copied().flatten() {
                    local.push((sub3(p, origin), v));
                }
            }
            // Synthetic hydrogen positions cannot resolve a methylene.
            let [(a, x), (b, y), (c, z), ..] = local.as_slice() else {
                continue;
            };
            // A regular tetrahedron gives 0.77. For a drawing's ±0.04 Å
            // depths and bonds ≥ 0.6 Å the determinant is at most 0.4.
            let volume = |u, v, w| dot3(cross3(u, v), w) / (len3(u) * len3(v) * len3(w));
            let spatial = match *vectors.as_slice() {
                [a, b, c] => volume(a, b, c).abs() > 0.4,
                [a, b, c, d] => {
                    let faces = [
                        volume(a, b, c),
                        volume(a, d, b),
                        volume(a, c, d),
                        volume(b, d, c),
                    ];
                    faces.iter().all(|&v| v > 0.4) || faces.iter().all(|&v| v < -0.4)
                }
                _ => false,
            };
            // Distances and orientation survive proper rigid motions. Allow
            // for f32 rounding when the calculation translates the model.
            let tolerance = 1e-4 + 4. * f64::from(f32::EPSILON) * len3(origin).max(len3(site.xyz));
            if spatial
                && (dot3(cross3(*a, *b), *c) * dot3(cross3(*x, *y), *z) < 0.
                    || local.iter().enumerate().any(|(j, &(u, v))| {
                        (len3(u) - len3(v)).abs() > tolerance
                            || local.iter().take(j).any(|&(p, q)| {
                                (len3(sub3(u, p)) - len3(sub3(v, q))).abs() > tolerance
                            })
                    }))
                && let Some(site) = self.atoms.get_mut(i)
            {
                site.clear_resolved_drawing_seed();
            }
        }
    }

    pub(in super::super) fn apply_frame(
        &mut self,
        coords: &[[f64; 3]],
        frame_cell: Option<Lattice>,
    ) {
        let cell = frame_cell.or(self.cell);
        let seed_origins = (cell.is_none()
            && self.atoms.iter().any(|atom| atom.resolvable_drawing_seed()))
        .then(|| {
            self.atoms
                .iter()
                .map(|atom| {
                    if let Some((_, p)) = atom.drawing_input {
                        Some(p.map(f64::from))
                    } else if atom.drawing_seed()
                        || atom.source.is_some()
                        || atom.was_drawn_hydrogen
                        || atom.element != "H"
                        || atom.isotope.is_some()
                    {
                        Some(atom.xyz)
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>()
        });
        if let Some(lat) = cell
            && self.crossings.is_some()
        {
            let (direct, crossings) =
                self.frame_bonds(lat, |i, atom| coords.get(i).copied().unwrap_or(atom.xyz));
            self.bonds = direct;
            self.crossings = Some(crossings);
        }
        for (atom, &xyz) in self.atoms.iter_mut().zip(coords) {
            atom.xyz = xyz;
        }
        self.cell = cell;
        if let Some(origins) = seed_origins {
            self.resolve_drawing_seeds(&origins);
        }
    }

    /// Wrap into the current or a reduced basis. When just one endpoint
    /// wraps, the image index must change to keep the same physical bond.
    pub(in super::super) fn wrap_into_cell(&mut self, cell: Lattice) -> Result<(), String> {
        let old = self
            .cell
            .ok_or("Enable a periodic unit cell before wrapping.")?;
        let fractional = |xyz| cell.fractional(xyz).ok_or("Degenerate unit cell.");
        let mut wrapped = Vec::with_capacity(self.atoms.len());
        let mut shifts = Vec::with_capacity(self.atoms.len());
        for atom in &self.atoms {
            let frac = fractional(atom.xyz)?;
            let shift = frac.map(|f| (f + 1e-6).floor());
            wrapped.push(cell.cartesian(sub3(frac, shift).map(|f| f.max(0.))));
            shifts.push(shift);
        }
        if old == cell && shifts.iter().all(|&shift| shift == [0.; 3]) {
            return Ok(());
        }
        // Copy and rotation unwrap each bonded fragment relative to its first
        // site. All those anchors must shift together, even for a mixture of
        // molecules and isolated atoms. Ignore bonds to the substrate.
        let mut marked = self
            .atoms
            .iter()
            .zip(&shifts)
            .filter_map(|(atom, shift)| atom.adsorbate.then_some(shift));
        if let Some(first) = marked.next()
            && marked.any(|shift| shift != first)
        {
            let adsorbate = |i: usize| self.atoms.get(i).is_some_and(|atom| atom.adsorbate);
            for component in self.rotation_components(adsorbate) {
                if let Some(&(root, _)) = component.sites.first()
                    && adsorbate(root)
                    && shifts.get(root) != Some(first)
                {
                    return Err(
                        "Wrap skipped to keep unbonded adsorbate fragments together. Move the group inside the cell first."
                            .into(),
                    );
                }
            }
        }
        if self.crossings.is_some() {
            let (direct, crossings) = self.shifted_bonds(|bond, image| {
                let offset = cell.fractional(old.cartesian(image))?;
                let delta = sub3(*shifts.get(bond.b)?, *shifts.get(bond.a)?);
                Some(add3(offset, delta))
            });
            if crossings
                .iter()
                .any(|edge| !Crossing::supports_image(edge.image))
            {
                return Err(
                    "Wrapping would move a bonded image beyond the supported cell range.".into(),
                );
            }
            self.bonds = direct;
            self.crossings = Some(crossings);
        }
        for (atom, xyz) in self.atoms.iter_mut().zip(wrapped) {
            atom.xyz = xyz;
        }
        self.cell = Some(cell);
        Ok(())
    }

    /// Use the same direct bonds and periodic images in the viewport and the drawing.
    /// An implicit hydrogen has no drawing ID and stays attached to its parent.
    pub(in super::super) fn drawing_bonds(
        &self,
        cell: Option<Lattice>,
        xyz: impl Fn(usize, &Atom3) -> [f64; 3],
        id: impl Fn(usize) -> Option<u64>,
    ) -> (Cow<'_, [Bond3]>, Vec<Crossing>) {
        let Some(cell) = cell else {
            return (Cow::Borrowed(&self.bonds), Vec::new());
        };
        let (direct, images) = if self.crossings.is_some() {
            self.frame_bonds(cell, xyz)
        } else {
            self.inferred_bonds(cell, xyz, |i| id(i).is_some())
        };
        let crossing = images
            .into_iter()
            .filter_map(|edge| {
                let (a, b) = (id(edge.a)?, id(edge.b)?);
                let (a, b, image) = if a <= b {
                    (a, b, edge.image)
                } else {
                    (b, a, edge.image.map(|n| -n))
                };
                Some(Crossing {
                    a,
                    b,
                    image,
                    order: edge.order,
                })
            })
            .collect();
        (Cow::Owned(direct), crossing)
    }

    /// Count the same direct and boundary bonds as the viewport.
    pub(in super::super) fn total_bond_count(&self) -> usize {
        if let Some(edges) = &self.crossings {
            return self.bonds.len() + edges.len();
        }
        if let Some(cell) = self.cell {
            let (direct, images) = self.inferred_bonds(cell, |_, atom| atom.xyz, |_| true);
            return direct.len() + images.len();
        }
        self.bonds.len()
    }

    /// Capture the displayed network before an edit so newly added sites
    /// cannot change which other bonds are inferred.
    pub(in super::super) fn store_periodic_bonds(&mut self) {
        if let Some(cell) = self.cell
            && self.crossings.is_none()
        {
            let (direct, images) = self.inferred_bonds(cell, |_, atom| atom.xyz, |_| true);
            self.bonds = direct;
            self.crossings = Some(images);
        }
    }

    /// Follow the same inferred boundary bonds as the viewport, without
    /// committing them to the document just to inspect a ligand.
    pub(in super::super) fn with_displayed_bonds(&self) -> Cow<'_, Self> {
        if self.cell.is_some() && self.crossings.is_none() {
            let mut structure = self.clone();
            structure.store_periodic_bonds();
            Cow::Owned(structure)
        } else {
            Cow::Borrowed(self)
        }
    }

    /// Unwrap the finite component around a displayed site for steric
    /// analysis. Keep the site's current image and the document atom IDs.
    /// Call on the displayed bond graph. In molecule mode disconnected
    /// fragments already have their intended relative coordinates.
    pub(in super::super) fn complex_positions(
        &self,
        anchor: usize,
    ) -> Result<Vec<Option<[f64; 3]>>, &'static str> {
        let Some(cell) = self.cell else {
            return Ok(self.atoms.iter().map(|atom| Some(atom.xyz)).collect());
        };
        for component in self.stored_components() {
            let Some(&(_, reference)) = component.sites.iter().find(|&&(i, _)| i == anchor) else {
                continue;
            };
            if component.extended {
                return Err(
                    "Isolate a finite complex before measuring angles in a periodic network.",
                );
            }
            let mut positions = vec![None; self.atoms.len()];
            for (i, shift) in component.sites {
                if let (Some(site), Some(atom)) = (positions.get_mut(i), self.atoms.get(i)) {
                    let offset =
                        cell.cartesian(sub3(shift.map(f64::from), reference.map(f64::from)));
                    *site = Some(add3(atom.xyz, offset));
                }
            }
            return Ok(positions);
        }
        Err("Choose an atom in a finite molecule.")
    }

    fn stored_components(&self) -> impl Iterator<Item = reshiki::materials3d::PeriodicComponent> {
        let links = self
            .bonded_images()
            .map(|(bond, image)| (bond.a, bond.b, image.unwrap_or_default().map(i32::from)));
        reshiki::materials3d::periodic_components(self.atoms.len(), links)
    }

    /// Molecule mode keeps every site and its link to the drawing. Cutting
    /// even one extended component would silently change the bond graph.
    pub(in super::super) fn remove_cell(&mut self) -> Result<(), String> {
        self.store_periodic_bonds();
        let components = self.stored_components().collect::<Vec<_>>();
        if components.iter().any(|c| c.extended) {
            return Err("Cannot remove the cell from an extended bond network.".into());
        }
        self.unwrap_components(components);
        Ok(())
    }

    fn unwrap_components(
        &mut self,
        components: impl IntoIterator<Item = reshiki::materials3d::PeriodicComponent>,
    ) {
        let mut offsets = vec![None; self.atoms.len()];
        for component in components {
            for (index, shift) in component.sites {
                if let Some(slot) = offsets.get_mut(index) {
                    *slot = Some(shift);
                }
            }
        }
        let mut remove = Vec::new();
        for (index, (atom, shift)) in self.atoms.iter_mut().zip(offsets).enumerate() {
            let Some(shift) = shift else {
                remove.push(index);
                continue;
            };
            if let Some(cell) = self.cell {
                atom.xyz = add3(atom.xyz, cell.cartesian(shift.map(f64::from)));
            }
            atom.adsorbate = false;
        }
        self.delete_atoms(&remove);
        for edge in self.crossings.take().into_iter().flatten() {
            self.bonds
                .push(Bond3::normalized(edge.a, edge.b, edge.order));
        }
        self.cell = None;
        self.slab = false;
        self.space_group = None;
        self.notes.retain(|note| note != Self::SLAB_NOTE);
    }

    /// Unwrap the selected molecule, or the largest finite component by
    /// heavy-atom count. Follow stored bond images even in a skewed cell.
    pub(in crate::app::studio3d) fn isolated_molecule(
        &self,
        seed: Option<usize>,
    ) -> Result<Self, String> {
        let mut molecule = self.clone();
        molecule.store_periodic_bonds();
        let component = molecule
            .stored_components()
            .filter(|c| {
                !c.extended && seed.is_none_or(|site| c.sites.iter().any(|&(i, _)| i == site))
            })
            .min_by_key(|c| {
                // Keep the first symmetry equivalent when counts tie.
                std::cmp::Reverse(
                    c.sites
                        .iter()
                        .filter_map(|&(i, _)| self.atoms.get(i))
                        .filter(|a| a.element != "H")
                        .count(),
                )
            })
            .ok_or_else(|| {
                if seed.is_some() {
                    "The selected atom is not in a finite molecule".to_owned()
                } else {
                    "No finite molecule found in this structure".to_owned()
                }
            })?;
        molecule.unwrap_components([component]);
        for atom in &mut molecule.atoms {
            atom.source = None;
        }
        molecule.display_formula = None;
        molecule.center_in_cell_or_origin();
        Ok(molecule)
    }

    /// Reduce the lattice once for all the pairs in this frame.
    pub(super) fn nearest_image_search(cell: Lattice) -> impl Fn([f64; 3], [f64; 3]) -> [i8; 3] {
        let minimum = reshiki::materials3d::minimum_image_search(Some(cell.vectors));
        move |a, b| {
            let direct = sub3(b, a);
            let nearest = minimum(direct);
            if len3(direct) <= len3(nearest) + 1e-7 {
                return [0; 3];
            }
            cell.fractional(sub3(nearest, direct))
                .unwrap_or_default()
                .map(|n| n.round() as i8)
        }
    }

    /// Return the previous and new orders, with zero for an absent edge.
    /// Selection can be reversed, but the image always translates the first
    /// site to the second.
    pub(super) fn edit_bond(
        &mut self,
        a: usize,
        b: usize,
        update: impl FnOnce(u8) -> u8,
    ) -> (u8, u8) {
        let (a, b) = (a.min(b), a.max(b));
        if a == b || b >= self.atoms.len() {
            return (0, 0);
        }
        self.store_periodic_bonds();
        let direct = self.bonds.iter_mut().find(|bond| bond.connects(a, b));
        if let (Some(cell), Some(edges), Some(left), Some(right)) = (
            self.cell,
            &mut self.crossings,
            self.atoms.get(a),
            self.atoms.get(b),
        ) {
            // Atom selection does not specify an image. Edit the shortest
            // stored bond, even if a different, unbonded copy is now closer.
            let mut shortest = if direct.is_some() {
                len3(sub3(right.xyz, left.xyz))
            } else {
                f64::INFINITY
            };
            let mut crossing = None;
            for (i, edge) in edges.iter_mut().enumerate() {
                let delta = match (edge.a, edge.b) {
                    pair if pair == (a, b) => sub3(right.xyz, left.xyz),
                    pair if pair == (b, a) => sub3(left.xyz, right.xyz),
                    _ => continue,
                };
                let distance = len3(add3(delta, cell.cartesian(edge.image.map(f64::from))));
                if distance < shortest {
                    shortest = distance;
                    crossing = Some((i, edge));
                }
            }
            if let Some((i, edge)) = crossing {
                let old = edge.order;
                let order = update(old);
                if order == 0 {
                    edges.remove(i);
                } else {
                    edge.order = order;
                }
                return (old, order);
            }
            if direct.is_none() {
                let image = Self::nearest_image_search(cell)(left.xyz, right.xyz);
                if image != [0; 3] {
                    let order = update(0);
                    if order != 0 {
                        edges.push(ImageBond { a, b, image, order });
                    }
                    return (0, order);
                }
            }
        }
        if let Some(bond) = direct {
            let old = bond.order;
            let order = update(old);
            *bond = Bond3 { a, b, order };
            if order == 0 {
                self.bonds.retain(|edge| edge.order != 0);
            }
            return (old, order);
        }
        let order = update(0);
        if order != 0 {
            self.bonds.push(Bond3 { a, b, order });
        }
        (0, order)
    }

    fn inferred_bonds(
        &self,
        cell: Lattice,
        xyz: impl Fn(usize, &Atom3) -> [f64; 3],
        has_id: impl Fn(usize) -> bool,
    ) -> (Vec<Bond3>, Vec<ImageBond>) {
        let ionic = self.coordination(self.bonds.iter().copied()).ionic_metals;
        let sites = (0..self.atoms.len()).filter(|i| !ionic.contains(i));
        self.resolve_images(cell, &self.bonds, sites, xyz, has_id)
    }

    /// Append the selected pairs and periodic copies of the specified
    /// sites without rebuilding unrelated bonds or changing their orders.
    pub(super) fn extend_periodic_bonds(
        &mut self,
        cell: Lattice,
        pairs: &[Bond3],
        self_sites: impl Iterator<Item = usize>,
    ) {
        let (direct, images) =
            self.resolve_images(cell, pairs, self_sites, |_, atom| atom.xyz, |_| true);
        self.bonds.extend(direct);
        self.crossings.get_or_insert_default().extend(images);
    }

    pub(super) fn resolve_images(
        &self,
        cell: Lattice,
        bonds: &[Bond3],
        self_sites: impl Iterator<Item = usize>,
        xyz: impl Fn(usize, &Atom3) -> [f64; 3],
        has_id: impl Fn(usize) -> bool,
    ) -> (Vec<Bond3>, Vec<ImageBond>) {
        let mut direct = Vec::new();
        let mut crossing = Vec::new();
        // Each detected pair already has a nearest neighbor within the
        // cutoff. Check its other images and each site's own copies, rather
        // than repeating an all-pairs search whenever the view redraws.
        let self_images = self_sites.map(|i| Bond3 {
            a: i,
            b: i,
            order: 1,
        });
        let reciprocal = cell.reciprocal();
        let nearest_image = Self::nearest_image_search(cell);
        for bond in bonds.iter().copied().chain(self_images) {
            let (i, j) = (bond.a, bond.b);
            let (Some(a), Some(b)) = (self.atoms.get(i), self.atoms.get(j)) else {
                continue;
            };
            if !has_id(i) || !has_id(j) {
                if i != j {
                    direct.push(bond);
                }
                continue;
            }
            let (left, right) = (xyz(i, a), xyz(j, b));
            let nearest = if i == j {
                [0; 3]
            } else {
                nearest_image(left, right)
            };
            if i != j {
                if nearest == [0; 3] {
                    direct.push(bond);
                } else {
                    crossing.push(ImageBond {
                        a: i,
                        b: j,
                        image: nearest,
                        order: bond.order,
                    });
                }
            }
            let Some(reciprocal) = reciprocal else {
                continue;
            };
            if super::should_skip_ionic_pair(&a.element, &b.element) {
                continue;
            }
            let cutoff = pair_bond_cutoff(&a.element, &b.element);
            for image in neighbor_images(cell, reciprocal, sub3(right, left), cutoff) {
                if image == nearest || (i == j && image < [0; 3]) {
                    continue;
                }
                // Only the nearest image inherits the stored bond order.
                if image == [0; 3] {
                    direct.push(Bond3::normalized(i, j, 1));
                } else {
                    crossing.push(ImageBond {
                        a: i,
                        b: j,
                        image,
                        order: 1,
                    });
                }
            }
        }
        (direct, crossing)
    }
}
