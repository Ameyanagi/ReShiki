//! A detached substituent for reuse within a Studio tab.
use super::{
    Atom3, Bond3, MAX_STUDIO_ATOMS, Structure, add3, atom, bfs_component, cross3, dot3, len3,
    rotate_around_axis, scale3, sub3,
};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct CopiedGroup {
    /// Local atom zero is the root, at the origin. All bonds use local indices.
    pub structure: Structure,
    /// Unit vector from the source scaffold toward the root.
    pub direction: [f64; 3],
}

fn bond_direction(from: [f64; 3], to: [f64; 3]) -> Result<[f64; 3], String> {
    let delta = sub3(to, from);
    let length = len3(delta);
    if !length.is_finite() || length < 1e-6 {
        return Err("Move the overlapping atoms apart to define a bond direction".into());
    }
    Ok(scale3(delta, length.recip()))
}

impl Structure {
    /// As in Group selection, A → B takes B's side. A ring cut has no such side.
    pub(in super::super) fn copy_group(&self, selection: &[usize]) -> Result<CopiedGroup, String> {
        if self.cell.is_some() {
            return Err("Isolate a molecule before copying a group".into());
        }
        let &[a, b] = selection else {
            return Err("Select the scaffold atom, then the first atom of the group".into());
        };
        let Some((scaffold, root)) = self.atoms.get(a).zip(self.atoms.get(b)) else {
            return Err("Select two atoms in the current molecule".into());
        };
        if !self
            .bonds
            .iter()
            .any(|bond| bond.connects(a, b) && bond.order == 1)
        {
            return Err("Choose two atoms joined by a single bond".into());
        }
        let sites = bfs_component(&self.adjacency(), b, Some((a, b)));
        if sites.contains(&a) {
            return Err("Choose a bond outside the ring to copy the entire ring".into());
        }
        if self
            .constraints
            .iter()
            .any(|c| c.atoms.iter().any(|i| sites.contains(i)))
        {
            return Err("Remove constraints on the group before copying it".into());
        }
        let direction = bond_direction(scaffold.xyz, root.xyz)?;
        let mut structure = Self::empty();
        let mut local = HashMap::with_capacity(sites.len());
        // Root first, then source order, independent of graph traversal order.
        let rest = (0..self.atoms.len()).filter(|&i| i != b && sites.contains(&i));
        for i in std::iter::once(b).chain(rest) {
            let site = self.atoms.get(i).ok_or("Missing atom in the group")?;
            if site.frozen {
                return Err("Unfreeze the group before copying it".into());
            }
            local.insert(i, structure.atoms.len());
            structure.atoms.push(Atom3 {
                charge: site.charge,
                isotope: site.isotope,
                ..atom(&site.element, sub3(site.xyz, root.xyz))
            });
        }
        for bond in &self.bonds {
            if let (Some(&a), Some(&b)) = (local.get(&bond.a), local.get(&bond.b)) {
                structure.bonds.push(Bond3::normalized(a, b, bond.order));
            }
        }
        Ok(CopiedGroup {
            structure,
            direction,
        })
    }

    /// The current scaffold index and world positions, in copied atom order.
    pub(in super::super) fn copied_group_plan(
        &self,
        group: &CopiedGroup,
        hydrogen: usize,
    ) -> Result<(usize, Vec<[f64; 3]>), String> {
        if self.cell.is_some() {
            return Err("Isolate a molecule before attaching a copied group".into());
        }
        let h = self
            .atoms
            .get(hydrogen)
            .ok_or("Select a terminal hydrogen")?;
        // Only a plain hydrogen may disappear. This also excludes a hydrogen
        // explicitly drawn in 2D, even after Undo retired its drawing ID.
        if h.element != "H" {
            return Err("Select a terminal hydrogen to replace".into());
        }
        if h != &atom("H", h.xyz) {
            return Err("Choose an unfrozen, neutral H without labels or a 2D link".into());
        }
        let neighbors = self.bonded_neighbors(hydrogen);
        let [neighbor] = neighbors.as_slice() else {
            return Err("Choose a terminal hydrogen with one single bond".into());
        };
        let parent = self
            .atoms
            .get(neighbor.index)
            .ok_or("Missing scaffold atom")?;
        if neighbor.order != 1 || parent.element == "H" {
            return Err("Choose a hydrogen singly bonded to a non-hydrogen atom".into());
        }
        if parent.frozen || self.constraints.iter().any(|c| c.atoms.contains(&hydrogen)) {
            return Err(
                "Choose a hydrogen without constraints on an unfrozen scaffold atom".into(),
            );
        }
        let root = group.structure.atoms.first().ok_or("Copy a group first")?;
        if self.atoms.len() - 1 + group.structure.atoms.len() > MAX_STUDIO_ATOMS {
            return Err(format!(
                "The attached molecule would exceed {MAX_STUDIO_ATOMS} atoms"
            ));
        }
        let direction = bond_direction(parent.xyz, h.xyz)?;
        let length = Self::ideal_attach_distance(&parent.element, &root.element, 1);
        let origin = add3(parent.xyz, scale3(direction, length));
        let cross = cross3(group.direction, direction);
        let sine = len3(cross);
        let angle = sine.atan2(dot3(group.direction, direction));
        let axis = if sine > 1e-12 {
            scale3(cross, sine.recip())
        } else {
            // Antiparallel bonds need a proper half-turn, not a reflection.
            let reference = if direction[2].abs() < 0.85 {
                [0., 0., 1.]
            } else {
                [0., 1., 0.]
            };
            let normal = cross3(direction, reference);
            scale3(normal, len3(normal).recip())
        };
        let positions = group
            .structure
            .atoms
            .iter()
            .map(|site| add3(origin, rotate_around_axis(site.xyz, axis, angle)))
            .collect();
        Ok((neighbor.index, positions))
    }

    /// Validate and plan before deleting anything. The result is the new root.
    pub(in super::super) fn attach_copied_group(
        &mut self,
        group: &CopiedGroup,
        hydrogen: usize,
    ) -> Result<usize, String> {
        let (parent, positions) = self.copied_group_plan(group, hydrogen)?;
        self.delete_atoms(&[hydrogen]);
        let parent = parent - usize::from(parent > hydrogen);
        let root = self.atoms.len();
        self.atoms.extend(
            group
                .structure
                .atoms
                .iter()
                .zip(positions)
                .map(|(site, xyz)| Atom3 {
                    xyz,
                    ..site.clone()
                }),
        );
        self.bonds.extend(
            group
                .structure
                .bonds
                .iter()
                .map(|b| Bond3::normalized(root + b.a, root + b.b, b.order)),
        );
        self.bonds.push(Bond3::normalized(parent, root, 1));
        Ok(root)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{InternalConstraint, Lattice};
    use super::*;

    #[test]
    fn an_exocyclic_cut_keeps_the_ring_and_reindexes_every_internal_bond() {
        let mut source = Structure::empty();
        let left = source.add_atom("C", [0.7, 1., 0.], None);
        let scaffold = source.add_atom("C", [-1.5, 0., 0.], None);
        let root = source.add_atom("C", [0.; 3], Some(scaffold));
        let right = source.add_atom("C", [1.4, 0., 0.], Some(root));
        source.set_bond_order(left, right, 2);
        source.set_bond_order(left, root, 1);
        source.add_atom("H", [0., -1., 0.], Some(root));
        let other = source.add_atom("Cl", [-4., 0., 0.], None);
        let before = source.clone();
        for pair in [
            &[][..],
            &[root],
            &[root, other],
            &[left, right],
            &[root, left],
            &[other, 99],
        ] {
            assert!(source.copy_group(pair).is_err(), "{pair:?}");
        }
        let copy = source.copy_group(&[scaffold, root]).unwrap();
        assert_eq!(copy.structure.atoms.len(), 4);
        assert_eq!(copy.structure.atoms[0].xyz, [0.; 3]);
        assert_eq!(copy.structure.atoms[3].element, "H");
        assert_eq!(copy.structure.bonds.len(), 4);
        for (a, b, order) in [(0, 1, 1), (0, 2, 1), (1, 2, 2), (0, 3, 1)] {
            assert!(
                copy.structure
                    .bonds
                    .contains(&Bond3::normalized(a, b, order))
            );
        }
        let reverse = source.copy_group(&[root, scaffold]).unwrap();
        assert_eq!(reverse.structure.atoms.len(), 1);
        assert_eq!(reverse.direction, [-1., 0., 0.]);
        assert_eq!(source, before);
    }

    #[test]
    fn preview_and_repeated_attachment_keep_handedness_and_only_copy_chemistry() {
        let mut source = Structure::empty();
        let scaffold = source.add_atom("C", [1., 2., 3.], None);
        let center = source.add_atom("C", [1., 2., 4.5], Some(scaffold));
        source.add_atom("F", [2., 2., 5.], Some(center));
        source.add_atom("Cl", [0.5, 3., 5.], Some(center));
        let oxygen = source.add_atom("O", [0.5, 1., 5.], Some(center));
        source.atoms[oxygen].charge = -1;
        source.atoms[oxygen].isotope = Some(18);
        for (id, site) in (91..).zip(&mut source.atoms) {
            site.source = Some(id);
            site.label = "old label".into();
            site.adsorbate = true;
            site.magmom = 0.5;
        }
        let group = source.copy_group(&[scaffold, center]).unwrap();
        source.delete_atoms(&[center, oxygen]);
        let volume = |sites: &[Atom3]| {
            let v = |i: usize| sub3(sites[i].xyz, sites[0].xyz);
            dot3(cross3(v(1), v(2)), v(3))
        };
        assert!(volume(&group.structure.atoms).abs() > 0.1);
        for direction in [[0., 0., 1.], [0., 0., -1.], [0.6, 0.8, 0.]] {
            let mut target = Structure::empty();
            let origin = [2., -1., 1.];
            let h = target.add_atom("H", add3(origin, direction), None);
            let c = target.add_atom("C", origin, Some(h));
            target.atoms[c].source = Some(47);
            let keep = target.add_atom("H", [1., -1., 1.], Some(c));
            target.constraints.push(InternalConstraint {
                atoms: vec![c, keep],
                scan: None,
            });
            let (parent, preview) = target.copied_group_plan(&group, h).unwrap();
            assert_eq!(parent, c);
            let root = target.attach_copied_group(&group, h).unwrap();
            assert_eq!(root, 2);
            assert_eq!(target.atoms[0].source, Some(47));
            assert_eq!(target.atoms[1].element, "H");
            assert_eq!(target.constraints[0].atoms, [0, 1]);
            assert!(target.bonds.contains(&Bond3::normalized(0, root, 1)));
            let inserted = &target.atoms[root..];
            let length = Structure::ideal_attach_distance("C", "C", 1);
            assert!(
                len3(sub3(
                    inserted[0].xyz,
                    add3(origin, scale3(direction, length))
                )) < 1e-10
            );
            assert!((volume(inserted) - volume(&group.structure.atoms)).abs() < 1e-10);
            assert_eq!(inserted.len(), 4);
            assert_eq!((inserted[3].charge, inserted[3].isotope), (-1, Some(18)));
            for (i, site) in inserted.iter().enumerate() {
                assert_eq!(site.xyz, preview[i]);
                let axial = dot3(sub3(site.xyz, inserted[0].xyz), direction);
                assert!((axial - group.structure.atoms[i].xyz[2]).abs() < 1e-10);
                assert_eq!(
                    *site,
                    Atom3 {
                        isotope: site.isotope,
                        charge: site.charge,
                        ..atom(&site.element, site.xyz)
                    }
                );
                for j in 0..i {
                    let copied = &group.structure.atoms;
                    let distance = len3(sub3(site.xyz, inserted[j].xyz));
                    assert!((distance - len3(sub3(copied[i].xyz, copied[j].xyz))).abs() < 1e-10);
                }
            }
        }
    }

    #[test]
    fn unsupported_cuts_and_protected_targets_leave_the_structure_intact() {
        let mut original = Structure::empty();
        original.add_atom("C", [0.; 3], None);
        original.add_atom("O", [1.4, 0., 0.], Some(0));
        original.add_atom("H", [1.4, 1., 0.], Some(1));
        let group = original.copy_group(&[0, 1]).unwrap();
        let both: &[fn(&mut Structure)] = &[
            |s| {
                s.cell = Some(Lattice {
                    vectors: [[5., 0., 0.], [0., 5., 0.], [0., 0., 5.]],
                })
            },
            |s| s.atoms[2].frozen = true,
            |s| s.atoms[1].frozen = true,
            |s| {
                s.constraints.push(InternalConstraint {
                    atoms: vec![1, 2],
                    scan: None,
                })
            },
        ];
        let target_only: &[fn(&mut Structure)] = &[
            |s| s.atoms[2].source = Some(4),
            |s| s.atoms[2].isotope = Some(2),
            |s| s.atoms[2].charge = 1,
            |s| s.atoms[2].label = "H2".into(),
            |s| s.atoms[2].xyz = s.atoms[1].xyz,
            |s| {
                s.set_bond_order(1, 2, 2);
            },
            |s| {
                s.remove_bond(1, 2);
            },
            |s| {
                s.add_atom("B", [1., 2., 0.], Some(2));
            },
            |s| s.atoms.resize(MAX_STUDIO_ATOMS, atom("C", [4.; 3])),
        ];
        for (i, edit) in both.iter().chain(target_only).enumerate() {
            let mut s = original.clone();
            edit(&mut s);
            let before = s.clone();
            if i < both.len() {
                assert!(s.copy_group(&[0, 1]).is_err(), "{i}");
            }
            assert!(s.attach_copied_group(&group, 2).is_err(), "{i}");
            assert_eq!(s, before);
        }
        assert!(original.attach_copied_group(&group, 0).is_err());
        assert!(original.attach_copied_group(&group, 99).is_err());
    }
}
