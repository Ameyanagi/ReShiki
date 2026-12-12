//! Periodic bond connectivity for calculation, trajectory frames and drawing transfers.
use super::{
    Atom3, Bond3, Crossing, ImageBond, Lattice, Structure, add3, len3, pair_bond_cutoff,
    should_skip_ionic_pair, sub3,
};
use std::borrow::Cow;

impl Structure {
    /// Unlike a site adjacency list, every image contributes separately to
    /// the energy and virial, including a site's bond to its own copy.
    pub(in super::super) fn bonded_images(
        &self,
    ) -> impl Iterator<Item = (Bond3, Option<[i8; 3]>)> + '_ {
        // A cell with explicit image connectivity can have both a direct
        // bond (image zero) and a crossing between the same two sites.
        let direct = (!self.crossings.is_empty()).then_some([0; 3]);
        self.bonds
            .iter()
            .map(move |&bond| (bond, direct))
            .chain(self.crossings.iter().map(|edge| {
                (
                    Bond3 {
                        a: edge.a,
                        b: edge.b,
                        order: 1,
                    },
                    Some(edge.image),
                )
            }))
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
        let mut crossings = Vec::with_capacity(self.crossings.len());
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
            && !self.crossings.is_empty()
        {
            (self.bonds, self.crossings) =
                self.frame_bonds(lat, |i, atom| coords.get(i).copied().unwrap_or(atom.xyz));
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
        if !self.crossings.is_empty() {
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
            self.crossings = crossings;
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
        let oriented = |a, b, image: [i8; 3]| {
            if a <= b {
                Crossing { a, b, image }
            } else {
                Crossing {
                    a: b,
                    b: a,
                    image: image.map(|n| -n),
                }
            }
        };
        if !self.crossings.is_empty() {
            let (direct, images) = self.frame_bonds(cell, xyz);
            let crossing = images
                .iter()
                .filter_map(|edge| Some(oriented(id(edge.a)?, id(edge.b)?, edge.image)))
                .collect();
            return (Cow::Owned(direct), crossing);
        }
        let mut direct = Vec::new();
        let mut crossing = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut add_images = |i: usize, j: usize, pa: [f64; 3], pb: [f64; 3], cutoff: f64| {
            let (Some(a), Some(b)) = (id(i), id(j)) else {
                return;
            };
            for x in -1_i8..=1 {
                for y in -1_i8..=1 {
                    for z in -1_i8..=1 {
                        let image = [x, y, z];
                        if image == [0; 3] || (i == j && image < [0; 3]) {
                            continue;
                        }
                        let shift = cell.cartesian(image.map(f64::from));
                        let d = len3(sub3(add3(pb, shift), pa));
                        if d > 0.4 && d <= cutoff {
                            let edge = oriented(a, b, image);
                            if seen.insert(edge) {
                                crossing.push(edge);
                            }
                        }
                    }
                }
            }
        };
        for bond in &self.bonds {
            let (Some(a), Some(b)) = (self.atoms.get(bond.a), self.atoms.get(bond.b)) else {
                continue;
            };
            let pa = xyz(bond.a, a);
            let pb = xyz(bond.b, b);
            let nearest = len3(cell.minimum_image(pa, pb));
            if len3(sub3(pb, pa)) <= nearest + 0.05 || id(bond.a).is_none() || id(bond.b).is_none()
            {
                direct.push(*bond);
            } else {
                add_images(
                    bond.a,
                    bond.b,
                    pa,
                    pb,
                    pair_bond_cutoff(&a.element, &b.element).max(nearest + 0.05),
                );
            }
        }
        // Only infer additional images for cells without stored connectivity.
        if self.atoms.len() <= 400 {
            for (i, a) in self.atoms.iter().enumerate() {
                for (j, b) in self.atoms.iter().enumerate().skip(i) {
                    if !should_skip_ionic_pair(&a.element, &b.element) {
                        add_images(
                            i,
                            j,
                            xyz(i, a),
                            xyz(j, b),
                            pair_bond_cutoff(&a.element, &b.element),
                        );
                    }
                }
            }
        }
        (Cow::Owned(direct), crossing)
    }
}
