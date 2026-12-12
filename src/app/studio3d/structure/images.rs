//! Periodic bond connectivity for calculation, trajectory frames and drawing transfers.
use super::{
    Atom3, Bond3, Crossing, ImageBond, Lattice, Structure, add3, is_metal_element, len3,
    pair_bond_cutoff, sub3,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

// Project the cutoff sphere onto each reciprocal axis to bound the
// search. Studio stores image shifts through ±3 cells.
fn neighbor_images(
    cell: Lattice,
    reciprocal: [[f64; 3]; 3],
    delta: [f64; 3],
    cutoff: f64,
) -> impl Iterator<Item = [i8; 3]> {
    let [xs, ys, zs] = reciprocal.map(|axis| {
        let center = -super::dot3(delta, axis) / std::f64::consts::TAU;
        let radius = cutoff * len3(axis) / std::f64::consts::TAU;
        ((center - radius).ceil() as i8).max(-3)..=((center + radius).floor() as i8).min(3)
    });
    xs.flat_map(move |x| {
        let zs = zs.clone();
        ys.clone()
            .flat_map(move |y| zs.clone().map(move |z| [x, y, z]))
    })
    .filter(move |image| {
        let d = len3(add3(delta, cell.cartesian(image.map(f64::from))));
        d > 0.4 && d <= cutoff
    })
}

impl Structure {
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

    /// Follow changes in the bond vector, so drifting across half a cell
    /// together cannot separate the endpoints. Express the reference in the
    /// frame's basis before finding the nearest translation for this pair.
    fn frame_bonds(
        &self,
        cell: Lattice,
        xyz: impl Fn(usize, &Atom3) -> [f64; 3],
    ) -> (Vec<Bond3>, Vec<ImageBond>) {
        let old = self.cell.unwrap_or(cell);
        self.shifted_bonds(|bond, image| {
            let a = self.atoms.get(bond.a)?;
            let b = self.atoms.get(bond.b)?;
            let original = sub3(b.xyz, a.xyz);
            let next = sub3(xyz(bond.b, b), xyz(bond.a, a));
            if original == next && old == cell {
                return Some(image);
            }
            let reference = cell.cartesian(old.fractional(original)?);
            let shift = sub3(add3(reference, cell.minimum_image(reference, next)), next);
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

    pub(in super::super) fn apply_frame(
        &mut self,
        coords: &[[f64; 3]],
        frame_cell: Option<Lattice>,
    ) {
        let cell = frame_cell.or(self.cell);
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
        if self.crossings.is_some() {
            let (direct, crossings) = self.shifted_bonds(|bond, image| {
                let offset = cell.fractional(old.cartesian(image))?;
                let delta = sub3(*shifts.get(bond.b)?, *shifts.get(bond.a)?);
                Some(add3(offset, delta))
            });
            if crossings
                .iter()
                .any(|edge| edge.image.iter().any(|x| !(-3..=3).contains(x)))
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

    /// Resolve the same closest copy used by measurement, including skew cells.
    fn nearest_image(cell: Lattice, a: [f64; 3], b: [f64; 3]) -> [i8; 3] {
        let direct = sub3(b, a);
        let nearest = cell.minimum_image(a, b);
        if len3(direct) <= len3(nearest) + 1e-7 {
            return [0; 3];
        }
        cell.fractional(sub3(nearest, direct))
            .unwrap_or_default()
            .map(|n| n.round() as i8)
    }

    /// A zero order means the edge is absent. Selection can be reversed,
    /// but the image is always the translation from the first site to the second.
    pub(super) fn edit_bond(&mut self, a: usize, b: usize, update: impl FnOnce(u8) -> u8) -> u8 {
        let (a, b) = (a.min(b), a.max(b));
        if a == b || b >= self.atoms.len() {
            return 1;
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
                let order = update(edge.order);
                if order == 0 {
                    edges.remove(i);
                } else {
                    edge.order = order;
                }
                return order;
            }
            if direct.is_none() {
                let image = Self::nearest_image(cell, left.xyz, right.xyz);
                if image != [0; 3] {
                    let order = update(0);
                    if order != 0 {
                        edges.push(ImageBond { a, b, image, order });
                    }
                    return order;
                }
            }
        }
        if let Some(bond) = direct {
            let order = update(bond.order);
            *bond = Bond3 { a, b, order };
            if order == 0 {
                self.bonds.retain(|edge| edge.order != 0);
            }
            return order;
        }
        let order = update(0);
        if order != 0 {
            self.bonds.push(Bond3 { a, b, order });
        }
        order
    }

    fn inferred_bonds(
        &self,
        cell: Lattice,
        xyz: impl Fn(usize, &Atom3) -> [f64; 3],
        has_id: impl Fn(usize) -> bool,
    ) -> (Vec<Bond3>, Vec<ImageBond>) {
        let ionic = self.ionic_metals(self.bonds.iter().copied());
        let sites = (0..self.atoms.len()).filter(|i| !ionic.contains(i));
        self.resolve_images(cell, &self.bonds, sites, xyz, has_id)
    }

    /// Classify each cation from its own coordination, so a metal
    /// cluster and its oxide support can have different bonding rules.
    /// Inferred pairs may only list the nearest contact to a repeated site.
    pub(super) fn ionic_metals(&self, pairs: impl Iterator<Item = Bond3>) -> HashSet<usize> {
        let mut ionic = HashSet::new();
        let Some(cell) = self.cell else { return ionic };
        let Some(reciprocal) = cell.reciprocal() else {
            return ionic;
        };
        let mut light_neighbors: HashMap<usize, HashSet<usize>> = HashMap::new();
        let mut contacts = Vec::new();
        for bond in pairs {
            let (i, j) = (bond.a, bond.b);
            let (Some(a), Some(b)) = (self.atoms.get(i), self.atoms.get(j)) else {
                continue;
            };
            match (is_metal_element(&a.element), is_metal_element(&b.element)) {
                (true, false) => contacts.push((i, j, a, b)),
                (false, true) => contacts.push((j, i, b, a)),
                (false, false)
                    if super::is_template_element(&a.element)
                        && super::is_template_element(&b.element) =>
                {
                    light_neighbors.entry(i).or_default().insert(j);
                    light_neighbors.entry(j).or_default().insert(i);
                }
                _ => {}
            }
        }
        // Distinct atom indices avoid counting a second periodic copy as
        // the other hydrogen of water. Keep hydroxide and oxyanion oxygen
        // available for cation coordination, even without charge labels.
        let element = |i: &usize| self.atoms.get(*i).map(|a| a.element.as_str());
        let mut molecular = HashSet::new();
        for (&i, neighbors) in &light_neighbors {
            match element(&i) {
                Some("O") => {
                    let hydrogens = neighbors.iter().filter(|j| element(j) == Some("H")).count();
                    let mut oxygens = neighbors
                        .iter()
                        .filter(|j| element(j) == Some("O"))
                        .peekable();
                    // Exclude both ends of O–O–H, even when only the
                    // unprotonated end contacts the surface. An O–O
                    // bond alone can also belong to a peroxide salt.
                    if hydrogens >= 2 || (hydrogens == 1 && oxygens.peek().is_some()) {
                        molecular.insert(i);
                        molecular.extend(oxygens);
                    }
                }
                Some(center @ ("C" | "N")) => {
                    molecular.insert(i);
                    let oxygens = neighbors.iter().filter(|j| element(j) == Some("O"));
                    let count = oxygens.clone().count();
                    // Carbonates, nitrates and carboxylates retain their
                    // oxygen contacts. A two-coordinate O=C=O is solvent.
                    let oxyanion =
                        count >= 3 || (count == 2 && (center == "N" || neighbors.len() > 2));
                    if !oxyanion {
                        molecular.extend(oxygens);
                    }
                }
                _ => {}
            }
        }
        let mut coordinated = HashSet::new();
        for (i, j, metal, ion) in contacts {
            if ionic.contains(&i)
                || !matches!(
                    ion.element.as_str(),
                    "C" | "N" | "O" | "F" | "P" | "S" | "Cl" | "Se" | "Br" | "Te" | "I"
                )
                || (ion.charge == 0 && molecular.contains(&j))
            {
                continue;
            }
            // Count distinct neighbors, including repeated images in a
            // primitive surface cell. A single adsorbate is insufficient.
            if (metal.charge > 0 && ion.charge < 0)
                || matches!(
                    metal.element.as_str(),
                    "Li" | "Na" | "K" | "Rb" | "Cs" | "Fr"
                )
                || !coordinated.insert(i)
                || neighbor_images(
                    cell,
                    reciprocal,
                    sub3(ion.xyz, metal.xyz),
                    pair_bond_cutoff(&metal.element, &ion.element),
                )
                .nth(1)
                .is_some()
            {
                ionic.insert(i);
            }
        }
        ionic
    }

    /// Find short, neutral CO units on a metal surface. Each end can
    /// contact several metal images, but no other nonmetal atom.
    pub(super) fn surface_co(&self, cell: Lattice) -> Vec<Bond3> {
        let mut degree = vec![0; self.atoms.len()];
        let mut candidates = Vec::new();
        for (bond, image) in self.bonded_images() {
            let (Some(a), Some(b)) = (self.atoms.get(bond.a), self.atoms.get(bond.b)) else {
                continue;
            };
            if is_metal_element(&a.element) || is_metal_element(&b.element) {
                continue;
            }
            for i in [bond.a, bond.b] {
                if let Some(n) = degree.get_mut(i) {
                    *n += 1;
                }
            }
            if a.charge != 0 || b.charge != 0 {
                continue;
            }
            let delta = match image {
                Some(offset) => add3(sub3(b.xyz, a.xyz), cell.cartesian(offset.map(f64::from))),
                None => cell.minimum_image(a.xyz, b.xyz),
            };
            let order = super::inferred_order(&a.element, &b.element, len3(delta));
            if order > 1 {
                candidates.push(Bond3 { order, ..bond });
            }
        }
        candidates.retain(|b| degree.get(b.a) == Some(&1) && degree.get(b.b) == Some(&1));
        candidates
    }

    /// The crystal reader suppresses all metal pairs when it finds a
    /// potential anion. Restore missing contacts using local coordination,
    /// even when solvent fills the gap above a metal surface.
    /// Only coordinate-file imports use this path, never saved drawings.
    pub(in super::super) fn restore_imported_metal_contacts(&mut self) {
        let Some(cell) = self.cell else { return };
        let metals: Vec<_> = self
            .atoms
            .iter()
            .map(|a| is_metal_element(&a.element))
            .collect();
        let metal_pair =
            |bond: &Bond3| metals.get(bond.a) == Some(&true) && metals.get(bond.b) == Some(&true);
        if !metals.contains(&true) || self.bonded_images().any(|(b, _)| metal_pair(&b)) {
            return;
        }
        // The reader leaves single bonds when neutral valences cannot
        // be filled exactly. For terminal CO use the same length rule as
        // Auto-bond, without replacing any assigned multiple bond.
        for co in self.surface_co(cell) {
            if let Some(b) = self.bonds.iter_mut().find(|b| b.connects(co.a, co.b)) {
                if b.order == 1 {
                    b.order = co.order;
                }
            } else if let Some(b) = self
                .crossings
                .iter_mut()
                .flatten()
                .find(|b| (b.a == co.a && b.b == co.b) || (b.a == co.b && b.b == co.a))
                && b.order == 1
            {
                b.order = co.order;
            }
        }
        let (mut pairs, ionic) = self.detected_bonds(0);
        pairs.retain(metal_pair);
        let sites = metals
            .into_iter()
            .enumerate()
            .filter_map(|(i, metal)| (metal && !ionic.contains(&i)).then_some(i));
        self.extend_periodic_bonds(cell, &pairs, sites);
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

    fn resolve_images(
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
                Self::nearest_image(cell, left, right)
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
