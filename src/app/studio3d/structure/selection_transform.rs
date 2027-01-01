//! Camera-independent rigid edits of the current Studio selection.
use super::{Structure, add3, dot3, element_info, len3, scale3, sub3};
use std::collections::HashMap;
use std::f64::consts::TAU;

impl Structure {
    /// Rotate around the selection's centroid, then translate along the
    /// same world axis (Å). Returns the unique selection size, or zero if
    /// unchanged. A rejected edit also leaves inferred images untouched.
    // All selection indices are validated before use.
    #[allow(clippy::indexing_slicing)]
    pub(in super::super) fn transform_selection_along(
        &mut self,
        indices: &[usize],
        axis: [f64; 3],
        degrees: f64,
        distance: f64,
    ) -> Result<usize, String> {
        let norm = len3(axis);
        if !norm.is_finite() || norm < 1e-8 || !degrees.is_finite() || !distance.is_finite() {
            return Err("Choose a direction and enter a finite angle and distance.".into());
        }
        if indices.is_empty() || indices.iter().any(|&i| i >= self.atoms.len()) {
            return Err("Select atoms in the current structure.".into());
        }
        let mut moving = vec![false; self.atoms.len()];
        let mut selected = Vec::with_capacity(indices.len());
        for &i in indices {
            if !moving[i] {
                moving[i] = true;
                selected.push(i);
            }
        }
        let angle = degrees % 360.;
        let rotate = angle != 0. && (selected.len() > 1 || self.cell.is_some());
        if !rotate && distance.abs() <= 1e-10 {
            return Ok(0);
        }
        if let Some(&i) = selected.iter().find(|&&i| self.atoms[i].frozen) {
            return Err(format!(
                "Atom #{} is frozen. Unfreeze it or remove it from the selection.",
                i + 1
            ));
        }

        // rotate_atoms unwraps bonded pieces independently and rotates them
        // about one pivot. Disconnected pieces keep their chosen cell images.
        let mut next = self.clone();
        next.store_periodic_bonds();
        let rotated = rotate && next.rotate_atoms(&selected, axis, angle);
        if rotate
            && !rotated
            && self.cell.is_some()
            && next
                .rotation_components(|i| moving.get(i) == Some(&true))
                .any(|c| c.extended)
        {
            return Err(
                "Cannot rotate an extended periodic network. Select a finite cluster or translate it instead.".into(),
            );
        }
        if !rotated && distance.abs() <= 1e-10 {
            return Ok(0);
        }
        let shift = scale3(scale3(axis, norm.recip()), distance);
        for &i in &selected {
            next.atoms[i].xyz = add3(next.atoms[i].xyz, shift);
        }
        // Distances between moving sites are invariant except when a
        // periodic copy can come closer during rotation.
        let check_copies = rotated && self.cell.is_some();
        if (check_copies || selected.len() != self.atoms.len())
            && !self.check_adsorbate_motion(&next, &selected, check_copies)?
        {
            self.check_selection_contacts(&next, &selected, &moving, check_copies)?;
        }
        *self = next;
        Ok(selected.len())
    }

    // All site indices refer to the same ordered atoms before and after the edit.
    #[allow(clippy::indexing_slicing)]
    fn check_selection_contacts(
        &self,
        next: &Self,
        selected: &[usize],
        moving: &[bool],
        check_copies: bool,
    ) -> Result<(), String> {
        // Use the same severe-contact threshold as steric_clashes. Allow
        // moving out of an existing clash, including across a cell face.
        let radii: Vec<_> = self
            .atoms
            .iter()
            .map(|atom| 0.65 * f64::from(element_info(&atom.element).1))
            .collect();
        let reach = 2. * radii.iter().copied().fold(0., f64::max);

        // Size bins by perpendicular face spacing, so even for oblique
        // cells only the adjacent bins can contain a new contact.
        let axes = if let Some(cell) = self.cell {
            cell.reciprocal()
                .ok_or("Cannot check overlaps in a degenerate cell.")?
                .map(|g| {
                    let bins = (TAU / (len3(g) * reach)).floor().max(1.) as i32;
                    (scale3(g, f64::from(bins) / TAU), Some(bins))
                })
        } else {
            [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|e| (scale3(e, reach.recip()), None))
        };
        let key = |p| {
            axes.map(|(g, period)| {
                let x = dot3(p, g).floor() as i32;
                period.map_or(x, |n| x.rem_euclid(n))
            })
        };
        let mut buckets: HashMap<_, Vec<usize>> = HashMap::new();
        for (j, atom) in next.atoms.iter().enumerate() {
            if !moving[j] || check_copies {
                buckets.entry(key(atom.xyz)).or_default().push(j);
            }
        }
        let image = reshiki::materials3d::minimum_image_search(self.cell.map(|c| c.vectors));
        let separation =
            |s: &Self, i: usize, j: usize| len3(image(sub3(s.atoms[i].xyz, s.atoms[j].xyz)));
        for &i in selected {
            let bin = key(next.atoms[i].xyz);
            let [xs, ys, zs] = [0, 1, 2].map(|k| {
                let period = axes[k].1;
                let offsets = match period {
                    Some(1) => 0..=0,
                    Some(2) => 0..=1,
                    _ => -1..=1,
                };
                offsets.map(move |d| {
                    let x = bin[k].saturating_add(d);
                    period.map_or(x, |n| x.rem_euclid(n))
                })
            });
            for x in xs {
                for y in ys.clone() {
                    for z in zs.clone() {
                        let Some(neighbors) = buckets.get(&[x, y, z]) else {
                            continue;
                        };
                        for &j in neighbors {
                            if moving[j] && j >= i {
                                continue;
                            }
                            let d = separation(next, i, j);
                            if d < radii[i] + radii[j] && d + 1e-8 < separation(self, i, j) {
                                return Err(format!(
                                    "Atoms #{} and #{} would overlap ({d:.2} Å). Try a smaller change.",
                                    i + 1,
                                    j + 1
                                ));
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{ImageBond, InternalConstraint, Lattice, Preset};
    use super::*;

    const X: [f64; 3] = [1., 0., 0.];
    const Z: [f64; 3] = [0., 0., 1.];

    #[test]
    fn disconnected_fragments_rotate_about_one_centroid_without_reimaging() {
        let mut s = Structure::empty();
        s.add_atom("C", [0., 0., 0.], None);
        s.add_atom("C", [1.5, 0., 0.], Some(0));
        s.add_atom("He", [7.5, 0., 0.], None);
        s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
        s.crossings = Some(vec![]);
        s.atoms[0].source = Some(17);
        s.atoms[0].adsorbate = true;
        s.atoms[1].isotope = Some(13);
        s.constraints.push(InternalConstraint {
            atoms: vec![0, 1],
            scan: None,
        });
        let mut expected = s.clone();
        assert_eq!(
            s.transform_selection_along(&[2, 1, 0, 1], [0., 0., 2.], 90., -1.),
            Ok(3)
        );
        for (atom, old) in s.atoms.iter().zip(&mut expected.atoms) {
            let target = [3., old.xyz[0] - 3., -1.];
            assert!(len3(sub3(atom.xyz, target)) < 1e-9);
            old.xyz = atom.xyz;
        }
        assert_eq!(s, expected);
    }

    #[test]
    fn moving_the_pt111_adsorbate_preserves_frozen_substrate_and_triple_bond() {
        let mut s = Structure::preset(Preset::Pt111Slab);
        let axis = s.cell.unwrap().surface_normal().unwrap();
        let mut expected = s.clone();
        expected.store_periodic_bonds();
        for a in &mut expected.atoms[12..] {
            a.xyz = add3(a.xyz, scale3(axis, 0.5));
        }
        assert_eq!(s.transform_selection_along(&[12, 13], axis, 0., 0.5), Ok(2));
        assert_eq!(s, expected);
        assert!(
            s.transform_selection_along(&[0, 12, 13], axis, 45., 1.)
                .unwrap_err()
                .contains("frozen")
        );
        assert_eq!(s, expected);
    }

    #[test]
    fn pt111_co_cannot_cross_the_next_pt_layer_but_can_return_from_it() {
        let mut slab = Structure::preset(Preset::Pt111Slab);
        for a in &mut slab.atoms {
            a.xyz[2] -= 2.; // Bottom Pt at zero, next bottom at 18 Å.
        }
        let before = slab.clone();
        // O would reach 18.13 Å in a hollow, clear of all individual Pt atoms.
        assert!(
            slab.transform_selection_along(&[12, 13], Z, 0., 10.5)
                .unwrap_err()
                .contains("next slab")
        );
        assert_eq!(slab, before);
        for a in &mut slab.atoms[12..] {
            a.xyz[2] += 10.5;
        }
        assert_eq!(
            slab.transform_selection_along(&[12, 13], Z, 0., -10.5),
            Ok(2)
        );
    }

    #[test]
    fn wrapped_co_can_cross_the_cell_face_before_the_next_pt_layer() {
        let mut slab = Structure::preset(Preset::Pt111Slab);
        for a in &mut slab.atoms {
            a.xyz[2] += 8.;
        }
        assert_eq!(slab.transform_selection_along(&[12, 13], Z, 0., 1.), Ok(2));
        slab.wrap_into_cell(slab.cell.unwrap()).unwrap();
        assert!(slab.atoms[12].xyz[2] > 17. && slab.atoms[13].xyz[2] < 1.);
        assert_eq!(slab.transform_selection_along(&[12, 13], Z, 0., 0.5), Ok(2));
        assert!(
            slab.transform_selection_along(&[12, 13], Z, 0., 9.)
                .unwrap_err()
                .contains("next slab")
        );
    }

    #[test]
    fn wrapped_selection_rotates_as_one_and_keeps_its_crossing() {
        let mut s = Structure::empty();
        s.add_atom("C", [0.7, 0., 0.], None);
        s.add_atom("C", [9.3, 0., 0.], None);
        s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
        s.crossings = Some(vec![ImageBond {
            a: 0,
            b: 1,
            order: 2,
            image: [-1, 0, 0],
        }]);
        let before = s.clone();
        assert_eq!(s.transform_selection_along(&[0, 1], Z, 90., 1.), Ok(2));
        assert_eq!(s.crossings, before.crossings);
        assert!(len3(sub3(s.atoms[0].xyz, [0., 0.7, 1.])) < 1e-9);
        assert!(len3(sub3(s.atoms[1].xyz, [10., -0.7, 1.])) < 1e-9);
    }

    #[test]
    fn winding_selection_can_translate_but_cannot_rotate() {
        let mut s = Structure::empty();
        s.add_atom("C", [0.; 3], None);
        s.add_atom("C", [1.4, 0., 0.], Some(0));
        s.cell = Lattice::from_parameters(2.8, 10., 10., 90., 90., 90.);
        let before = s.clone();
        assert!(
            s.transform_selection_along(&[0, 1], Z, 15., 0.5)
                .unwrap_err()
                .contains("extended")
        );
        assert_eq!(s, before);
        assert_eq!(s.transform_selection_along(&[0, 1], Z, 0., 0.5), Ok(2));
        assert_eq!(s.atoms[1].xyz, [1.4, 0., 0.5]);
    }

    #[test]
    fn no_ops_and_invalid_requests_preserve_inferred_bonds() {
        let mut s = Structure::empty();
        s.add_atom("C", [0.; 3], None);
        s.add_atom("C", [1.4, 0., 0.], Some(0));
        s.cell = Lattice::from_parameters(10., 10., 10., 90., 90., 90.);
        let before = s.clone();
        assert_eq!(s.transform_selection_along(&[0, 1], X, 30., 0.), Ok(0));
        assert_eq!(s.transform_selection_along(&[0, 1], Z, 360., 0.), Ok(0));
        assert_eq!(s.transform_selection_along(&[1], Z, 45., 0.), Ok(0));
        assert!(s.transform_selection_along(&[0, 2], X, 0., 1.).is_err());
        assert!(s.transform_selection_along(&[0], Z, 0., f64::NAN).is_err());
        assert_eq!(s, before);
    }

    #[test]
    fn reject_new_overlaps_across_skew_faces_and_between_rotated_copies() {
        let mut s = Structure::empty();
        s.add_atom("C", [0.; 3], None);
        s.add_atom("C", [2., 6., 0.], None);
        s.cell = Some(Lattice {
            vectors: [[10., 0., 0.], [2., 8., 0.], [0., 0., 10.]],
        });
        let before = s.clone();
        assert!(
            s.transform_selection_along(&[1], [0., 1., 0.], 0., 1.8)
                .unwrap_err()
                .contains("overlap")
        );
        assert_eq!(s, before);
        s.atoms[1].xyz = [0., 0., 9.75];
        s.cell = Lattice::from_parameters(10., 15., 15., 90., 90., 90.);
        let before = s.clone();
        assert!(
            s.transform_selection_along(&[0, 1], [0., 1., 0.], 90., 0.)
                .is_err()
        );
        assert_eq!(s, before);
    }

    #[test]
    fn only_worsening_an_existing_clash_is_blocked() {
        let mut s = Structure::empty();
        s.add_atom("C", [0.; 3], None);
        s.add_atom("C", [0.3, 0., 0.], None);
        assert_eq!(s.transform_selection_along(&[1], X, 0., 0.2), Ok(1));
        assert!(s.transform_selection_along(&[1], X, 0., -0.2).is_err());
        assert_eq!(s.atoms[1].xyz, [0.5, 0., 0.]);
    }
}
