use super::*;
use crate::document::Point;

fn drawing() -> Document {
    let mut doc = Document::from_native_file(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../website/public/examples/diruthenium-gxtb.rsk"
    )))
    .unwrap();
    doc.models.clear();
    doc
}

fn coordinates(model: &Model3d) -> HashMap<u64, V> {
    model
        .geometry_sources()
        .into_iter()
        .zip(&model.atoms)
        .map(|(id, atom)| (id.unwrap(), atom.xyz.map(f64::from)))
        .collect()
}

fn close(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-5, "{actual} != {expected}");
}

fn distance(a: V, b: V) -> f64 {
    dot(sub(a, b), sub(a, b)).sqrt()
}

#[test]
fn source_order_links_folded_hydrogens_and_physical_contacts_are_preserved() {
    let doc = drawing();
    let before = doc.clone();
    let model = starting_model(&doc, &[]).unwrap().unwrap();
    assert_eq!(doc, before);
    assert_eq!(model.atoms.len(), 26);
    assert_eq!(model.hydrogens.len(), 30);
    assert!(model.coordination_guess);
    assert!(!model.is_file_derived());
    assert!(!model.is_stale(&doc));
    assert!(model.frame_atom_order.is_empty());
    assert_eq!(
        model.linked_atoms,
        doc.atoms.iter().map(|a| a.id).collect::<Vec<_>>()
    );
    let generated = model.generated.as_ref().unwrap();
    assert_eq!(
        generated.sources,
        doc.atoms
            .iter()
            .filter(|a| a.attachment.is_none())
            .map(|a| Some(a.id))
            .collect::<Vec<_>>()
    );
    assert!(generated.elements.iter().all(|element| element != "*"));
    let xyz = coordinates(&model);
    close(distance(xyz[&1], xyz[&2]), 2.45);
    for id in [53, 54, 55, 56] {
        for metal in [1, 2] {
            close(distance(xyz[&id], xyz[&metal]), 1.76);
        }
    }
    for metal in [1, 2] {
        let anchor = doc
            .atoms
            .iter()
            .find(|a| {
                a.attachment.is_some()
                    && doc
                        .bonds
                        .iter()
                        .any(|b| [b.a, b.b].contains(&metal) && [b.a, b.b].contains(&a.id))
            })
            .unwrap();
        for id in &anchor.centroid {
            close(
                distance(xyz[id], xyz[&metal]),
                (1.8_f64.powi(2) + 1.2_f64.powi(2)).sqrt(),
            );
        }
    }
    let mut hydrogen_counts = HashMap::<u64, usize>::new();
    for h in &model.hydrogens {
        let parent = &model.atoms[h.parent as usize];
        close(
            distance(parent.xyz.map(f64::from), h.xyz.map(f64::from)),
            1.09,
        );
        *hydrogen_counts.entry(h.parent).or_default() += 1;
    }
    assert_eq!(hydrogen_counts.len(), 10);
    assert!(hydrogen_counts.values().all(|n| *n == 3));
    let mut with_model = doc.clone();
    with_model.models.push(model);
    with_model.validate().unwrap();
}

#[test]
fn retained_depth_guides_the_metal_axis_ligands_and_bridge_assignments() {
    let doc = drawing();
    let model = starting_model(&doc, &[54]).unwrap().unwrap();
    let xyz = coordinates(&model);
    let hint = |id| {
        let a = doc.atom(id).unwrap();
        [
            f64::from(a.position.x),
            -f64::from(a.position.y),
            f64::from(a.depth),
        ]
    };
    let axis = unit(sub(hint(2), hint(1))).unwrap();
    assert!(dot(axis, unit(sub(xyz[&2], xyz[&1])).unwrap()) > 0.99999);
    for anchor in [57, 58] {
        let ring = &doc.atom(anchor).unwrap().centroid;
        let center = scale(ring.iter().fold([0.; 3], |sum, id| add(sum, xyz[id])), 0.2);
        for &id in ring {
            let drawn = unit(sub(hint(id), hint(anchor))).unwrap();
            let placed = unit(sub(xyz[&id], center)).unwrap();
            assert!(dot(drawn, placed) > 0.99);
        }
    }
    let center = scale(add(hint(1), hint(2)), 0.5);
    for id in [53, 54, 55, 56] {
        let radial = sub(hint(id), center);
        let radial = sub(radial, scale(axis, dot(radial, axis)));
        assert!(dot(unit(radial).unwrap(), unit(xyz[&id]).unwrap()) > 0.99);
    }
}

#[test]
fn flat_drawings_receive_separated_nonplanar_starts() {
    let mut doc = drawing();
    for atom in &mut doc.atoms {
        atom.depth = 0.;
    }
    let model = starting_model(&doc, &[]).unwrap().unwrap();
    let xyz = coordinates(&model);
    assert!(model.atoms.iter().any(|a| a.xyz[2].abs() > 0.3));
    for a in &model.atoms {
        for b in &model.atoms {
            if a.id != b.id {
                assert!(distance(a.xyz.map(f64::from), b.xyz.map(f64::from)) > 0.75);
            }
        }
    }
    for id in [53, 54, 55, 56] {
        for metal in [1, 2] {
            close(distance(xyz[&id], xyz[&metal]), 1.76);
        }
    }
}

#[test]
fn two_and_three_bridge_cores_keep_isotope_labeled_hydrogen_identities() {
    for kept in [vec![53, 54], vec![53, 54, 55]] {
        let mut doc = drawing();
        let removed: HashSet<_> = [53, 54, 55, 56]
            .into_iter()
            .filter(|id| !kept.contains(id))
            .collect();
        doc.atoms.retain(|a| !removed.contains(&a.id));
        doc.bonds
            .retain(|b| !removed.contains(&b.a) && !removed.contains(&b.b));
        doc.atom_mut(53).unwrap().isotope = 2;
        let before = doc.clone();
        let model = starting_model(&doc, &[53]).unwrap().unwrap();
        assert_eq!(doc, before);
        assert!(model.geometry_sources().contains(&Some(53)));
        let xyz = coordinates(&model);
        for id in &kept {
            for metal in [1, 2] {
                close(distance(xyz[id], xyz[&metal]), 1.76);
            }
        }
        for pair in kept.windows(2) {
            close(
                distance(xyz[&pair[0]], xyz[&pair[1]]),
                2. * (1.76_f64.powi(2) - 1.225_f64.powi(2)).sqrt()
                    * (std::f64::consts::PI / kept.len() as f64).sin(),
            );
        }
        assert!(!model.is_stale(&doc));
    }
}

#[test]
fn cp_and_mixed_cp_cpstar_add_only_the_required_ligand_hydrogens() {
    for anchors in [vec![57], vec![58], vec![57, 58]] {
        let mut doc = drawing();
        let mut removed = HashSet::new();
        for anchor in &anchors {
            let ring = doc.atom(*anchor).unwrap().centroid.clone();
            for id in &ring {
                for b in &doc.bonds {
                    let other = if b.a == *id {
                        b.b
                    } else if b.b == *id {
                        b.a
                    } else {
                        continue;
                    };
                    if !ring.contains(&other) && doc.atom(other).unwrap().element == "C" {
                        removed.insert(other);
                    }
                }
                doc.atom_mut(*id).unwrap().explicit_h = 1;
            }
        }
        doc.atoms.retain(|a| !removed.contains(&a.id));
        doc.bonds
            .retain(|b| !removed.contains(&b.a) && !removed.contains(&b.b));
        let model = starting_model(&doc, &[]).unwrap().unwrap();
        assert_eq!(model.atoms.len(), 26 - anchors.len() * 5);
        assert_eq!(model.hydrogens.len(), 30 - anchors.len() * 10);
        assert!(!model.is_stale(&doc));
    }
}

#[test]
fn explicit_ligand_hydrogens_keep_their_source_ids_and_do_not_get_duplicated() {
    let mut doc = drawing();
    let methyls: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| a.explicit_h == 3)
        .map(|a| a.id)
        .collect();
    let mut added = Vec::new();
    for parent in methyls {
        let origin = doc.atom(parent).unwrap().position;
        for i in 0..3 {
            let h = doc.add_atom("H", Point::new(origin.x + i as f32, origin.y + 10.));
            doc.add_bond(parent, h, 1, "plain");
            added.push(h);
        }
        doc.atom_mut(parent).unwrap().explicit_h = 0;
    }
    let deuterium = added[0];
    doc.atom_mut(deuterium).unwrap().isotope = 2;
    let before = doc.clone();
    let model = starting_model(&doc, &[]).unwrap().unwrap();
    assert_eq!(doc, before);
    assert_eq!(model.atoms.len(), 56);
    assert!(model.hydrogens.is_empty());
    assert!(
        added
            .iter()
            .all(|id| model.geometry_sources().contains(&Some(*id)))
    );
    assert!(!model.is_stale(&doc));
}

#[test]
fn components_follow_fixed_targets_without_absorbing_unrelated_fragments() {
    let mut doc = drawing();
    let other = doc.add_atom("C", Point::new(500., 500.));
    assert!(matches!(
        starting_model(&doc, &[]),
        Err(Error::Selection(_))
    ));
    for seed in [1, 3, 8, 53, 57] {
        let model = starting_model(&doc, &[seed]).unwrap().unwrap();
        assert_eq!(model.linked_atoms.len(), 28);
        assert!(!model.linked_atoms.contains(&other));
    }
    assert!(starting_model(&doc, &[other]).unwrap().is_none());
    assert_eq!(
        super::super::Prepared::new(&doc, &[other]).unwrap().ids(),
        &[other]
    );
    assert!(matches!(
        super::super::Prepared::new(&doc, &[3]),
        Err(Error::Unsupported(_))
    ));
}

#[test]
fn unsupported_attachments_compositions_and_hydrogen_counts_do_not_get_a_template() {
    for change in [
        |d: &mut Document| d.atom_mut(57).unwrap().attachment = Some(Kind::Variable),
        |d: &mut Document| d.atom_mut(3).unwrap().element = "N".into(),
        |d: &mut Document| d.atom_mut(8).unwrap().explicit_h = 0,
        |d: &mut Document| d.atom_mut(1).unwrap().element = "Fe".into(),
        |d: &mut Document| d.atom_mut(8).unwrap().radical_electrons = 1,
        |d: &mut Document| {
            let h = d.add_atom("H", Point::new(0., 150.));
            d.add_bond(1, h, 1, "plain");
        },
    ] {
        let mut doc = drawing();
        change(&mut doc);
        assert!(starting_model(&doc, &[1]).unwrap().is_none());
    }
}

// Draw every atom on the page from scratch. H, M and T label ring sites
// carrying hydrogen, methyl and tert-butyl groups respectively.
fn substituted_pair(patterns: [&str; 2]) -> Document {
    let mut doc = Document::default();
    let metals = [
        doc.add_atom("Ru", Point::new(-48., 0.)),
        doc.add_atom("Ru", Point::new(48., 0.)),
    ];
    for ((metal, x), pattern) in metals.into_iter().zip([-180., 180.]).zip(patterns) {
        let anchor = doc.add_atom("C", Point::new(x, 0.));
        doc.add_bond(anchor, metal, 1, "plain");
        doc = crate::ligands::replace(&doc, anchor, "Cp").unwrap();
        doc.abbreviations.clear();
        let ring = doc.atom(anchor).unwrap().centroid.clone();
        for (id, group) in ring.into_iter().zip(pattern.chars()) {
            if group == 'H' {
                continue;
            }
            let c = doc.atom_mut(id).unwrap();
            c.explicit_h = 0;
            c.label_h = 0;
            let pos = Point::new(x + 2. * (c.position.x - x), 2. * c.position.y);
            let root = doc.add_atom("C", pos);
            doc.add_bond(id, root, 1, "plain");
            if group == 'T' {
                for i in 0..3 {
                    let a = std::f32::consts::TAU * i as f32 / 3.;
                    let methyl = doc.add_atom("C", pos.offset(32. * a.cos(), 32. * a.sin()));
                    doc.add_bond(root, methyl, 1, "plain");
                }
            }
        }
    }
    for y in [-75., -25., 25., 75.] {
        let h = doc.add_atom("H", Point::new(0., y));
        for metal in metals {
            doc.add_bond(metal, h, 1, "plain");
        }
    }
    doc
}

#[test]
fn reflecting_one_flat_cp_preserves_the_entire_start() {
    for carbon_bridges in [false, true] {
        let mut doc = substituted_pair(["TTHTH"; 2]);
        if carbon_bridges {
            let hs: Vec<_> = doc
                .atoms
                .iter()
                .filter(|a| a.element == "H")
                .map(|a| a.id)
                .collect();
            doc.atoms.retain(|a| !hs[1..3].contains(&a.id));
            doc.bonds
                .retain(|b| !hs[1..3].contains(&b.a) && !hs[1..3].contains(&b.b));
            for id in [hs[0], hs[3]] {
                let atom = doc.atom_mut(id).unwrap();
                atom.element = "C".into();
                atom.no_implicit = true;
                let pos = atom.position;
                let methyl = doc.add_atom("C", Point::new(0., 2. * pos.y));
                doc.add_bond(id, methyl, 1, "plain");
            }
        }
        let start = starting_model(&doc, &[1]).unwrap().unwrap();
        for atom in &mut doc.atoms {
            if atom.position.x < -48. {
                atom.position.y = -atom.position.y;
            }
        }
        let reflected = starting_model(&doc, &[1]).unwrap().unwrap();
        assert_eq!(start.geometry_sources(), reflected.geometry_sources());
        assert_eq!(start.frame_positions(), reflected.frame_positions());
    }
}

#[test]
fn flat_tert_butyl_cp_mixes_seed_separated_ligands_and_retain_the_hydride_core() {
    for (patterns, carbons, folded) in [
        (["TTHTH", "TTHTH"], 34, 58),
        (["MMMMM", "TTHTH"], 27, 44),
        (["THTHT", "HHHHH"], 22, 34),
        (["HHTHT", "THHMH"], 23, 36),
    ] {
        let mut doc = substituted_pair(patterns);
        assert!(doc.atoms.iter().all(|a| a.depth == 0.));
        let model = starting_model(&doc, &[]).unwrap().unwrap();
        assert_eq!(model.atoms.len(), carbons + 6);
        assert_eq!(model.hydrogens.len(), folded);
        assert_eq!(model.linked_atoms.len(), doc.atoms.len());
        assert!(!model.is_stale(&doc));
        let xyz = coordinates(&model);
        close(distance(xyz[&1], xyz[&2]), 2.45);
        for a in doc.atoms.iter().filter(|a| a.element == "H") {
            for metal in [1, 2] {
                close(distance(xyz[&a.id], xyz[&metal]), 1.76);
            }
        }
        let hs: Vec<_> = model
            .hydrogens
            .iter()
            .map(|h| h.xyz.map(f64::from))
            .collect();
        for (i, &p) in hs.iter().enumerate() {
            for &q in &hs[..i] {
                assert!(
                    distance(p, q) > 1.5,
                    "{patterns:?} short H–H {}",
                    distance(p, q)
                );
            }
        }
        for b in &doc.bonds {
            if let (Some(&p), Some(&q)) = (xyz.get(&b.a), xyz.get(&b.b)) {
                assert!((1.4..1.8).contains(&distance(p, q)));
            }
        }
        doc.models.push(model);
        crate::models3d::require_version(&mut doc);
        doc.validate().unwrap();
    }
}

#[test]
fn tert_butyl_hydrogens_can_be_partly_explicit_and_bad_roots_are_rejected() {
    let mut doc = substituted_pair(["TTHTH", "MMMMM"]);
    let ids = doc.atoms.iter().map(|a| a.id).collect();
    let face = &crate::models3d::coordination_topology(&doc, ids)
        .unwrap()
        .ligands[0];
    let (root, [parent, ..]) = face.tert_butyls[0];
    let h = doc.add_atom("H", Point::new(0., 150.));
    doc.add_bond(parent, h, 1, "plain");
    doc.atom_mut(h).unwrap().isotope = 2;
    let model = starting_model(&doc, &[h]).unwrap().unwrap();
    assert_eq!(model.hydrogens.len(), 43);
    let xyz = coordinates(&model);
    close(distance(xyz[&parent], xyz[&h]), 1.09);
    assert!(!model.is_stale(&doc));
    doc.atom_mut(root).unwrap().explicit_h = 1;
    assert!(starting_model(&doc, &[]).unwrap().is_none());
    doc.atom_mut(root).unwrap().explicit_h = 0;
    doc.atom_mut(parent).unwrap().explicit_h = 3;
    assert!(starting_model(&doc, &[]).unwrap().is_none());
}

#[test]
fn face_only_recognition_requires_the_extra_core_to_have_been_removed() {
    let mut doc = substituted_pair(["TTHTH", "MMMMM"]);
    let ids = |doc: &Document| doc.atoms.iter().map(|a| a.id).collect();
    assert!(crate::models3d::coordination_faces(&doc, ids(&doc)).is_none());
    doc.atoms.retain(|a| a.element != "H");
    let kept: HashSet<_> = ids(&doc);
    doc.bonds
        .retain(|b| kept.contains(&b.a) && kept.contains(&b.b));
    assert!(crate::models3d::coordination_topology(&doc, kept.clone()).is_none());
    let topology = crate::models3d::coordination_faces(&doc, kept).unwrap();
    assert_eq!(topology.ligands[0].tert_butyls.len(), 3);
    assert_eq!(topology.ligands[1].methyls.len(), 5);
}

#[test]
fn substituted_faces_do_not_collapse_onto_the_carbon_or_chloride_bridges() {
    for (chloride, count, total) in [
        (true, 2, 96),
        (true, 3, 97),
        (false, 2, 104),
        (false, 3, 106),
    ] {
        let mut doc = substituted_pair(["TTHTH"; 2]);
        let hs: Vec<_> = doc
            .atoms
            .iter()
            .filter(|a| a.element == "H")
            .map(|a| a.id)
            .collect();
        doc.atoms.retain(|a| !hs[count..].contains(&a.id));
        doc.bonds
            .retain(|b| !hs[count..].contains(&b.a) && !hs[count..].contains(&b.b));
        for (i, &id) in hs[..count].iter().enumerate() {
            if !chloride && i == 2 {
                continue;
            }
            let a = doc.atom_mut(id).unwrap();
            a.element = if chloride { "Cl" } else { "C" }.into();
            a.no_implicit = true;
            if !chloride {
                a.explicit_h = if i == 1 && count == 3 { 1 } else { 0 };
                let methyl = doc.add_atom("C", Point::new(0., 140. - 280. * i as f32));
                doc.add_bond(id, methyl, 1, "plain");
            }
        }
        let model = starting_model(&doc, &[]).unwrap().unwrap();
        assert_eq!(model.atoms.len() + model.hydrogens.len(), total);
        let coords = coordinates(&model);
        for &bridge in &hs[..count] {
            close(
                distance(coords[&1], coords[&bridge]),
                distance(coords[&2], coords[&bridge]),
            );
        }
        let xyz = model.frame_positions();
        for (i, p) in xyz.iter().enumerate() {
            for q in &xyz[..i] {
                assert!(
                    distance(p.map(f64::from), q.map(f64::from)) > 1.,
                    "collapsed pair {p:?} {q:?}"
                );
            }
        }
        doc.models.push(model);
        crate::models3d::require_version(&mut doc);
        doc.validate().unwrap();
    }
}

#[test]
fn terminal_chlorides_point_away_from_the_opposite_metal_and_its_ligands() {
    for (bridge, count, per_metal) in [("Cl", 2, 1), ("O", 1, 2), ("O", 1, 1)] {
        let mut doc = substituted_pair(["TTHTH"; 2]);
        let hs: Vec<_> = doc
            .atoms
            .iter()
            .filter(|a| a.element == "H")
            .map(|a| a.id)
            .collect();
        doc.atoms.retain(|a| !hs[count..].contains(&a.id));
        doc.bonds
            .retain(|b| !hs[count..].contains(&b.a) && !hs[count..].contains(&b.b));
        for id in &hs[..count] {
            let a = doc.atom_mut(*id).unwrap();
            a.element = bridge.into();
            a.no_implicit = true;
        }
        let mut terminals = Vec::new();
        for metal in [1, 2] {
            for i in 0..per_metal {
                let id = doc.add_atom(
                    "Cl",
                    Point::new(120. * metal as f32, 180. - 360. * i as f32),
                );
                doc.add_bond(metal, id, 1, "plain");
                terminals.push((metal, id));
            }
        }
        let model = starting_model(&doc, &[]).unwrap().unwrap();
        let xyz = coordinates(&model);
        for id in &hs[..count] {
            for m in [1, 2] {
                close(
                    distance(xyz[id], xyz[&m]),
                    if bridge == "Cl" { 2.45 } else { 1.85 },
                );
            }
        }
        for &(metal, id) in &terminals {
            close(distance(xyz[&id], xyz[&metal]), 2.38);
            for &(other, j) in &terminals {
                if metal != other {
                    assert!(distance(xyz[&id], xyz[&j]) > distance(xyz[&1], xyz[&2]));
                }
            }
        }
        doc.models.push(model);
        crate::models3d::require_version(&mut doc);
        doc.validate().unwrap();
    }
}
