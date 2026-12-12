//! Bond inference for molecules, metal surfaces and ionic crystals.
use super::{
    Bond3, Lattice, Structure, add3, dot3, element_info, images::neighbor_images, is_metal_element,
    len3, pair_bond_cutoff, scale3, should_skip_ionic_pair, sub3,
};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Coordination {
    pub(super) ionic_metals: HashSet<usize>,
    pub(super) molecular: HashSet<usize>,
}

fn inferred_order(a: &str, b: &str, distance: f64) -> u8 {
    if matches!((a, b), ("C", "O") | ("O", "C")) && distance < 1.24 {
        if distance < 1.17 { 3 } else { 2 }
    } else {
        1
    }
}

impl Structure {
    /// Only consider pairs involving at least one atom at or after `start`.
    pub(super) fn detected_bonds(&self, start: usize) -> (Vec<Bond3>, HashSet<usize>) {
        let mut bonds = Vec::new();
        let image = reshiki::materials3d::minimum_image_search(self.cell.map(|cell| cell.vectors));
        let n = self.atoms.len();
        for i in 0..n {
            let Some(ai) = self.atoms.get(i) else {
                continue;
            };
            for j in (i + 1).max(start)..n {
                let Some(aj) = self.atoms.get(j) else {
                    continue;
                };
                if should_skip_ionic_pair(&ai.element, &aj.element) {
                    continue;
                }
                let dist = len3(image(sub3(aj.xyz, ai.xyz)));
                let max_bond = pair_bond_cutoff(&ai.element, &aj.element);
                if dist > 0.4 && dist <= max_bond {
                    let order = inferred_order(&ai.element, &aj.element, dist);
                    bonds.push(Bond3 { a: i, b: j, order });
                }
            }
        }
        // An interstitial can neighbor a cation whose other contacts
        // are already stored. Use them for classification only.
        let existing = || {
            self.bonded_images()
                .map(|(b, _)| b)
                .filter(|b| b.a < start && b.b < start)
        };
        // Short C–O distances also occur in CO₂. Reserve triple bonds
        // for terminal CO, allowing metal contacts at either end.
        if bonds.iter().any(|b| b.order == 3) {
            let degrees = self.nonmetal_degrees(existing().chain(bonds.iter().copied()));
            for b in &mut bonds {
                if b.order == 3 && (degrees.get(b.a) != Some(&1) || degrees.get(b.b) != Some(&1)) {
                    b.order = 2;
                }
            }
        }
        let ionic = self
            .coordination(existing().chain(bonds.iter().copied()))
            .ionic_metals;
        if !ionic.is_empty() {
            bonds.retain(|b| !ionic.contains(&b.a) || !ionic.contains(&b.b));
        }
        (bonds, ionic)
    }

    /// Classify each cation from its own coordination, so a metal
    /// cluster and its oxide support can have different bonding rules.
    /// Inferred pairs may only list the nearest contact to a repeated site.
    pub(super) fn coordination(&self, pairs: impl Iterator<Item = Bond3>) -> Coordination {
        let mut ionic = HashSet::new();
        let Some(cell) = self.cell else {
            return Coordination::default();
        };
        let Some(reciprocal) = cell.reciprocal() else {
            return Coordination::default();
        };
        let mut light_neighbors: HashMap<usize, HashSet<usize>> = HashMap::new();
        let mut contacts = Vec::new();
        for bond in pairs {
            let (i, j) = (bond.a, bond.b);
            let (Some(a), Some(b)) = (self.atoms.get(i), self.atoms.get(j)) else {
                continue;
            };
            if a.adsorbate || b.adsorbate {
                continue;
            }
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
        // On neutral late transition metals, several metal contacts can
        // belong to one exposed bridge or hollow ligand. Keep a species in
        // the coordination count when it also forms part of the lattice.
        let mut surface_ligands = HashSet::new();
        if !contacts.is_empty()
            && let Some(exposed) = self.outside_metal_layers(cell)
        {
            let mut lattice_species = HashSet::new();
            for &(_, j, _, ion) in &contacts {
                if ion.charge == 0 && molecular.contains(&j) {
                    continue;
                }
                let element_name = ion.element.as_str();
                let bare_or_oh = element_name != "O"
                    || light_neighbors.get(&j).is_none_or(|neighbors| {
                        neighbors.len() == 1 && neighbors.iter().all(|j| element(j) == Some("H"))
                    });
                if ion.charge == 0 && bare_or_oh && exposed(ion.xyz) {
                    surface_ligands.insert(element_name);
                } else {
                    lattice_species.insert(element_name);
                }
            }
            surface_ligands.retain(|name| !lattice_species.contains(name));
        }
        let mut coordinated = HashSet::new();
        for (i, j, metal, ion) in contacts {
            if ionic.contains(&i)
                || !matches!(
                    ion.element.as_str(),
                    "C" | "N" | "O" | "F" | "P" | "S" | "Cl" | "Se" | "Br" | "Te" | "I"
                )
                || (ion.charge == 0 && molecular.contains(&j))
                || (metal.charge == 0
                    && matches!(element_info(&metal.element).0, 26..=29 | 44..=47 | 76..=79)
                    && surface_ligands.contains(ion.element.as_str()))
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
        Coordination {
            ionic_metals: ionic,
            molecular,
        }
    }

    /// Measure from the vacuum gap so the whole metal stack is continuous.
    /// On a single layer, keep oxygen enclosing the metal on both sides
    /// available for coordination (for example an O–Pt–O oxide layer).
    pub(super) fn outside_metal_layers(
        &self,
        cell: Lattice,
    ) -> Option<impl Fn([f64; 3]) -> bool + use<>> {
        let origin = self.slab_gap_origin()?;
        let normal = cell.reciprocal()?[2];
        let period = std::f64::consts::TAU / len3(normal);
        let height =
            move |p| (dot3(p, normal) / std::f64::consts::TAU - origin).rem_euclid(1.) * period;
        let surface = reshiki::materials3d::SurfaceLattice::new(cell.vectors)?;
        // Bring metal and ligand into the same stack before projecting them
        // onto the plane. A tilted c translates the wrapped image laterally.
        let stack = move |p| {
            let layer = dot3(p, normal) / std::f64::consts::TAU - origin;
            sub3(p, scale3(cell.vectors[2], layer.floor()))
        };
        let metals: Vec<_> = self
            .atoms
            .iter()
            .filter(|a| is_metal_element(&a.element))
            .map(|a| (stack(a.xyz), height(a.xyz)))
            .collect();
        let &(_, first) = metals.first()?;
        let (bottom, top) = metals
            .iter()
            .fold((first, first), |(lo, hi), &(_, h)| (lo.min(h), hi.max(h)));
        let margin = Self::SURFACE_TOLERANCE_ANG;
        Some(move |p| {
            let h = height(p);
            if h > top + margin || (top - bottom > margin && h < bottom - margin) {
                return true;
            }
            // A tall island elsewhere must not hide a terrace ligand. Measure
            // the local upper face within one metal neighbor shell.
            let point = stack(p);
            metals
                .iter()
                .filter_map(|&(m, z)| (surface.lateral_distance(point, m) <= 3.).then_some(z))
                .reduce(f64::max)
                .is_some_and(|local_top| h > local_top + margin)
        })
    }

    fn nonmetal_degrees(&self, pairs: impl Iterator<Item = Bond3>) -> Vec<usize> {
        let mut degree = vec![0; self.atoms.len()];
        for bond in pairs {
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
        }
        degree
    }

    /// Find short, neutral CO units on a metal surface. Each end can
    /// contact several metal images, but no other nonmetal atom.
    fn surface_co(&self, cell: Lattice) -> Vec<Bond3> {
        let degree = self.nonmetal_degrees(self.bonded_images().map(|(b, _)| b));
        let mut candidates = Vec::new();
        for (bond, image) in self.bonded_images() {
            let (Some(a), Some(b)) = (self.atoms.get(bond.a), self.atoms.get(bond.b)) else {
                continue;
            };
            if a.charge != 0
                || b.charge != 0
                || degree.get(bond.a) != Some(&1)
                || degree.get(bond.b) != Some(&1)
            {
                continue;
            }
            let delta = match image {
                Some(offset) => add3(sub3(b.xyz, a.xyz), cell.cartesian(offset.map(f64::from))),
                None => cell.minimum_image(a.xyz, b.xyz),
            };
            let order = inferred_order(&a.element, &b.element, len3(delta));
            if order > 1 {
                candidates.push(Bond3 { order, ..bond });
            }
        }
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
}
