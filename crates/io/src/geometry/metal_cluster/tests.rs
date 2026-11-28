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
fn retained_depth_guides_the_metal_axis_and_bridge_assignments() {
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
