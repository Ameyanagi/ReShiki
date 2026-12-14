//! A detached substituent for reuse across Studio tabs.
use super::{
    Atom3, Bond3, GroupSource, MAX_STUDIO_ATOMS, Structure, add3, atom, bfs_component, cross3,
    dot3, element_info, len3, rotate_around_axis, scale3, sub3,
};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct CopiedGroup {
    /// Local atom zero is the root, at the origin. All bonds use local indices.
    pub(in super::super) structure: Structure,
    /// Unit vector from the source scaffold toward the root.
    pub(in super::super) direction: [f64; 3],
}

/// Indices refer to the target before deletion. The preview and edit share
/// the same world coordinates, in copied atom order.
#[derive(Debug, Clone, PartialEq)]
pub(in super::super) struct CopiedGroupPlan {
    pub parent: usize,
    /// The selected H or methyl carbon first, then any methyl hydrogens.
    pub removed: Vec<usize>,
    pub positions: Vec<[f64; 3]>,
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
    pub(in super::super) fn copy_group(&self, [a, b]: [usize; 2]) -> Result<CopiedGroup, String> {
        if self.cell.is_some() {
            return Err("Isolate a molecule before copying a group".into());
        }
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
        let graph = self.adjacency();
        let sites = bfs_component(&graph, b, Some((a, b)));
        if sites.contains(&a) {
            return Err("Choose a bond outside the ring to copy the entire ring".into());
        }
        if sites.len() == 1 && root.element == "H" && root.isotope.is_none() && root.charge == 0 {
            return Err("Select the group side of the bond instead of a single H".into());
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
            if site.group_source == Some(GroupSource::MarkedDrawing) {
                return Err(
                    "Generate a 3D model in the drawing before copying marked stereochemistry"
                        .into(),
                );
            }
            if site.frozen {
                return Err("Unfreeze the group before copying it".into());
            }
            // An applied conformer can resolve a previously flat center.
            // Check before cutting, including the bond that will be replaced.
            // Synthetic H positions must not give an untouched CH₂ a winding.
            let mut from_drawing = site.drawing_seed();
            if site.group_source == Some(GroupSource::AppliedFrame) {
                let neighbors: Vec<_> = graph
                    .get(i)
                    .into_iter()
                    .flatten()
                    .filter_map(|&j| self.atoms.get(j))
                    .collect();
                let volume = |a: &Atom3, b: &Atom3, c: &Atom3| {
                    let [u, v, w] = [a, b, c].map(|atom| sub3(atom.xyz, site.xyz));
                    dot3(cross3(u, v), w) / (len3(u) * len3(v) * len3(w))
                };
                // A regular tetrahedron gives 0.77. For a drawing's ±0.04 Å
                // depths and bonds ≥ 0.6 Å the determinant is at most 0.4.
                // All four faces must put the center on the same side.
                from_drawing = neighbors.iter().filter(|n| n.drawing_seed()).count() < 3
                    || !match neighbors.as_slice() {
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
            }
            local.insert(i, structure.atoms.len());
            structure.atoms.push(Atom3 {
                charge: site.charge,
                isotope: site.isotope,
                // An ordinary H must remain eligible for a later replacement.
                group_source: (site.element != "H" || site.isotope.is_some()).then_some(
                    GroupSource::Copied {
                        from_drawing,
                        edit: 0,
                    },
                ),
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

    /// Replace the selected H or an entire terminal methyl along its scaffold bond.
    pub(in super::super) fn copied_group_plan(
        &self,
        group: &CopiedGroup,
        target: usize,
    ) -> Result<CopiedGroupPlan, String> {
        if self.cell.is_some() {
            return Err("Isolate a molecule before attaching a copied group".into());
        }
        let site = self
            .atoms
            .get(target)
            .ok_or("Select a terminal H or CH₃ to replace")?;
        let (parent, removed) = match site.element.as_str() {
            "H" => {
                if site.frozen || self.constraints.iter().any(|c| c.atoms.contains(&target)) {
                    return Err("Choose an unfrozen hydrogen without constraints".into());
                }
                if site != &atom("H", site.xyz) {
                    return Err("Choose a neutral H without labels, isotopes or a 2D link".into());
                }
                let neighbors = self.bonded_neighbors(target);
                let [neighbor] = neighbors.as_slice() else {
                    return Err("Choose a terminal hydrogen with one single bond".into());
                };
                if neighbor.order != 1 {
                    return Err("Choose a hydrogen attached by a single bond".into());
                }
                (neighbor.index, vec![target])
            }
            "C" => {
                let (neighbor, methyl) = self.terminal_methyl(target).ok_or(
                    "Choose a terminal CH₃ with three ordinary H atoms and no frozen or constrained sites",
                )?;
                (neighbor.index, methyl.to_vec())
            }
            _ => return Err("Select a terminal H or CH₃ to replace".into()),
        };
        let scaffold = self.atoms.get(parent).ok_or("Missing scaffold atom")?;
        if scaffold.element == "H" {
            return Err("Choose a hydrogen bonded to a non-hydrogen atom".into());
        }
        if scaffold.frozen {
            return Err("Unfreeze the scaffold atom before attaching the group".into());
        }
        let root = group.structure.atoms.first().ok_or("Copy a group first")?;
        if self.atoms.len() - removed.len() + group.structure.atoms.len() > MAX_STUDIO_ATOMS {
            return Err(format!(
                "The attached molecule would exceed {MAX_STUDIO_ATOMS} atoms"
            ));
        }
        let direction = bond_direction(scaffold.xyz, site.xyz)?;
        let length = Self::ideal_attach_distance(&scaffold.element, &root.element, 1);
        let origin = add3(scaffold.xyz, scale3(direction, length));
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
        let mut positions = group
            .structure
            .atoms
            .iter()
            .map(|site| rotate_around_axis(site.xyz, axis, angle))
            .collect::<Vec<_>>();
        // On-axis sites, including the root, cannot gain clearance by turning.
        let moving = positions
            .iter()
            .zip(&group.structure.atoms)
            .filter(|(p, _)| len3(cross3(direction, **p)) > 1e-10)
            .map(|(&p, site)| (p, f64::from(element_info(&site.element).2)))
            .collect::<Vec<_>>();
        let at_angle = |p, turn| {
            if turn == 0. {
                add3(origin, p)
            } else {
                add3(origin, rotate_around_axis(p, direction, turn))
            }
        };
        let turn = self.attachment_turn(parent, &removed, origin, &moving, at_angle);
        for p in &mut positions {
            *p = at_angle(*p, turn);
        }
        Ok(CopiedGroupPlan {
            parent,
            removed,
            positions,
        })
    }

    /// Validate and plan before deleting anything. The result is the new root.
    pub(in super::super) fn attach_copied_group(
        &mut self,
        group: &CopiedGroup,
        target: usize,
    ) -> Result<usize, String> {
        let CopiedGroupPlan {
            parent,
            removed,
            positions,
        } = self.copied_group_plan(group, target)?;
        // Only the methyl carbon can have a drawing link. Its replacement
        // keeps the same site even when the root changes element.
        let source = self.atoms.get(target).and_then(|site| site.source);
        self.delete_atoms(&removed);
        let parent = parent - removed.iter().filter(|&&i| i < parent).count();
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
        if let Some(site) = self.atoms.get_mut(root) {
            site.source = source;
        }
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
    use super::super::{FragmentKind, InternalConstraint, Lattice};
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
        for pair in [[root, other], [left, right], [root, left], [other, 99]] {
            assert!(source.copy_group(pair).is_err(), "{pair:?}");
        }
        let copy = source.copy_group([scaffold, root]).unwrap();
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
        let reverse = source.copy_group([root, scaffold]).unwrap();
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
        let group = source.copy_group([scaffold, center]).unwrap();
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
            let preview = target.copied_group_plan(&group, h).unwrap();
            assert_eq!(preview.parent, c);
            assert_eq!(preview.removed, [h]);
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
                assert_eq!(site.xyz, preview.positions[i]);
                let axial = dot3(sub3(site.xyz, inserted[0].xyz), direction);
                assert!((axial - group.structure.atoms[i].xyz[2]).abs() < 1e-10);
                assert_eq!(
                    *site,
                    Atom3 {
                        isotope: site.isotope,
                        charge: site.charge,
                        group_source: Some(GroupSource::Copied {
                            from_drawing: false,
                            edit: 0
                        }),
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
        let group = original.copy_group([0, 1]).unwrap();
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
            |s| s.atoms[2].was_drawn_hydrogen = true,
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
                assert!(s.copy_group([0, 1]).is_err(), "{i}");
            }
            assert!(s.attach_copied_group(&group, 2).is_err(), "{i}");
            assert_eq!(s, before);
        }
        assert!(original.attach_copied_group(&group, 0).is_err());
        assert!(original.attach_copied_group(&group, 99).is_err());
    }

    #[test]
    fn copying_one_hydrogen_requires_distinct_chemistry() {
        let mut source = Structure::empty();
        let c = source.add_atom("C", [0.; 3], None);
        let h = source.add_atom("H", [1., 0., 0.], Some(c));
        source.atoms[h].source = Some(91);
        assert!(source.copy_group([c, h]).is_err());
        source.atoms[h].isotope = Some(2);
        let group = source.copy_group([c, h]).unwrap();
        assert_eq!(group.structure.atoms[0].isotope, Some(2));
        assert_eq!(group.structure.atoms[0].source, None);
    }

    /// One methyl hydrogen precedes the selected carbon and two follow the scaffold.
    fn linked_methyl() -> Structure {
        let mut s = Structure::empty();
        let h = s.add_atom("H", [1.9, 1., 0.], None);
        let methyl = s.add_atom("C", [1.5, 0., 0.], Some(h));
        let f = s.add_atom("F", [-0.5, 1.3, 0.], None);
        let scaffold = s.add_atom("C", [0.; 3], Some(methyl));
        s.set_bond_order(f, scaffold, 1);
        assert_eq!(s.add_hydrogens(), 4);
        s.atoms[methyl].source = Some(17);
        s.atoms[scaffold].source = Some(23);
        s.atoms[f].frozen = true;
        s.constraints.push(InternalConstraint {
            atoms: vec![f, scaffold],
            scan: None,
        });
        s
    }

    #[test]
    fn copied_nitro_replaces_a_linked_methyl_at_the_previewed_sites() {
        let mut source = Structure::empty();
        let c = source.add_atom("C", [0.; 3], None);
        let n = source.add_atom("N", [0., 1.5, 0.], Some(c));
        let o = source.add_atom("O", [1.1, 2.1, 0.], Some(n));
        let anion = source.add_atom("O", [-1.1, 2.1, 0.], Some(n));
        source.set_bond_order(n, o, 2);
        source.atoms[n].charge = 1;
        source.atoms[n].isotope = Some(15);
        source.atoms[n].source = Some(51);
        source.atoms[anion].charge = -1;
        let group = source.copy_group([c, n]).unwrap();

        let mut s = linked_methyl();
        let survivors = [2, 3, 6, 7].map(|i| s.atoms[i].clone());
        let plan = s.copied_group_plan(&group, 1).unwrap();
        assert_eq!(plan.parent, 3);
        assert_eq!(plan.removed, [1, 0, 4, 5]);
        let length = Structure::ideal_attach_distance("C", "N", 1);
        assert_eq!(plan.positions[0], [length, 0., 0.]);
        let root = s.attach_copied_group(&group, 1).unwrap();
        assert_eq!(root, survivors.len());
        assert_eq!(s.atoms[..root], survivors);
        assert_eq!(s.constraints[0].atoms, [0, 1]);
        let added = &s.atoms[root..];
        assert!(added.iter().map(|a| a.xyz).eq(plan.positions));
        assert_eq!(added[0].element, "N");
        assert_eq!(added[0].source, Some(17));
        assert_eq!((added[0].charge, added[0].isotope), (1, Some(15)));
        assert_eq!(added[2].charge, -1);
        assert!(s.bonds.contains(&Bond3::normalized(1, root, 1)));
        assert!(s.bonds.contains(&Bond3::normalized(root, root + 1, 2)));
        assert!(s.bonds.contains(&Bond3::normalized(root, root + 2, 1)));
    }

    #[test]
    fn a_copied_phenyl_turns_clear_of_an_adjacent_ring_only_when_needed() {
        let hydrogen = |s: &Structure, carbon| {
            s.bonded_neighbors(carbon)
                .into_iter()
                .find(|nb| s.atoms[nb.index].element == "H")
                .unwrap()
                .index
        };
        let mut biphenyl = Structure::empty();
        let ring = biphenyl.attach_fragment(None, FragmentKind::Phenyl);
        let h = hydrogen(&biphenyl, ring);
        let neighbor = biphenyl.attach_fragment(Some(h), FragmentKind::Phenyl);
        let copy = biphenyl.copy_group([ring, neighbor]).unwrap();

        let mut open = Structure::empty();
        let c = open.add_atom("C", [0.; 3], None);
        let h = open.add_atom("H", copy.direction, Some(c));
        let plan = open.copied_group_plan(&copy, h).unwrap();
        for (p, site) in plan.positions.iter().zip(&copy.structure.atoms) {
            assert_eq!(*p, add3(plan.positions[0], site.xyz));
        }

        // Both rings start in the drawing plane. A coplanar third ring at
        // the ortho position puts a new H within 0.5 Å of an existing C.
        for methyl in [false, true] {
            let mut s = biphenyl.clone();
            let h = hydrogen(&s, ring + 1);
            let target = if methyl {
                s.attach_fragment(Some(h), FragmentKind::Methyl)
            } else {
                h
            };
            let plan = s.copied_group_plan(&copy, target).unwrap();
            let root = s.attach_copied_group(&copy, target).unwrap();
            let (kept, added) = s.atoms.split_at(root);
            assert!(added.iter().map(|a| a.xyz).eq(plan.positions));
            assert_eq!(added[0].xyz[2], 0.);
            assert!(added.iter().any(|a| a.xyz[2].abs() > 1.));
            for (i, atom) in added.iter().enumerate().skip(1) {
                for other in kept {
                    assert!(len3(sub3(atom.xyz, other.xyz)) > 1.8);
                }
                for j in 0..i {
                    let original = &copy.structure.atoms;
                    let before = len3(sub3(original[i].xyz, original[j].xyz));
                    assert!((len3(sub3(atom.xyz, added[j].xyz)) - before).abs() < 1e-10);
                }
            }
        }
    }

    #[test]
    fn large_dense_attachments_skip_the_pair_search() {
        let mut s = Structure::empty();
        s.atoms.resize(502, atom("C", [1., 1., 0.]));
        let moving = vec![([1., 1., 0.], 1.7); 500];
        let turn = s.attachment_turn(0, &[1], [0.; 3], &moving, |_, _| {
            panic!("the aligned pose should be kept without sampling angles")
        });
        assert_eq!(turn, 0.);
    }

    #[test]
    fn protected_methyl_sites_fail_before_any_deletion() {
        let mut source = Structure::empty();
        let c = source.add_atom("C", [0.; 3], None);
        let cl = source.add_atom("Cl", [1.8, 0., 0.], Some(c));
        let group = source.copy_group([c, cl]).unwrap();
        let edits: &[fn(&mut Structure)] = &[
            |s| s.atoms[0].frozen = true,
            |s| s.atoms[1].isotope = Some(13),
            |s| s.atoms[3].frozen = true,
            |s| s.atoms[4].source = Some(32),
            |s| s.atoms[4].was_drawn_hydrogen = true,
            |s| s.atoms[5].isotope = Some(2),
            |s| {
                s.constraints.push(InternalConstraint {
                    atoms: vec![1, 5],
                    scan: None,
                })
            },
        ];
        for edit in edits {
            let mut s = linked_methyl();
            edit(&mut s);
            let before = s.clone();
            let reason = s.copied_group_plan(&group, 1).unwrap_err();
            assert_eq!(s.attach_copied_group(&group, 1), Err(reason));
            assert_eq!(s, before);
        }
    }
}
