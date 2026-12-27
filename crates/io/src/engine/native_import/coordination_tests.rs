use super::{Preparation, Request, molecular, prepare, smiles};
use crate::{cleanup, document::Document, engine::native_cleanup, scene};

const EN: &str = "[Co+3]123(<-NCCN->1)(<-NCCN->2)<-NCCN->3";
const AMMINE: &str = "[Co+3](<-N)(<-N)(<-N)(<-N)(<-N)<-N";
const FERROCENE: &str = "[Fe+2]12345678(<-[cH-]9c->1c->2c->3c->49)<-[cH-]1c->5c->6c->7c->81";

fn imported(text: &str) -> anyhow::Result<Document> {
    let Preparation::Complete(import) = prepare(Request::import_smiles(text))? else {
        anyhow::bail!("expected a molecular drawing");
    };
    let original = smiles::read(text)?.prepared.state;
    let readback = molecular::prepare(&import.document)?;
    assert_eq!(
        smiles::write::write(&readback.state, Default::default())?.text,
        smiles::write::write(&original, Default::default())?.text
    );
    Ok(import.document)
}

fn check_cobalt(doc: &Document) {
    let co = doc.atoms.iter().find(|a| a.element == "Co").unwrap();
    assert_eq!(co.charge, 3);
    let mut angles = Vec::new();
    for bond in doc.bonds.iter().filter(|b| b.is_dative()) {
        assert_eq!(bond.b, co.id);
        let n = doc.atom(bond.a).unwrap();
        assert_eq!(n.element, "N");
        assert!(n.position.distance(co.position) > 70.);
        angles.push((n.position.y - co.position.y).atan2(n.position.x - co.position.x));
    }
    assert_eq!(angles.len(), 6);
    angles.sort_by(f32::total_cmp);
    for pair in angles.windows(2) {
        assert!((pair[1] - pair[0] - std::f32::consts::FRAC_PI_3).abs() < 0.01);
    }
    assert_eq!(arrowheads(doc), 6);
    let labels: Vec<_> = doc
        .atoms
        .iter()
        .filter_map(|a| scene::atom_label_ink_bounds(a, doc))
        .collect();
    for (i, (lo, hi)) in labels.iter().enumerate() {
        for (other_lo, other_hi) in &labels[i + 1..] {
            assert!(
                hi.x <= other_lo.x
                    || other_hi.x <= lo.x
                    || hi.y <= other_lo.y
                    || other_hi.y <= lo.y,
                "overlapping labels at {lo:?} and {other_lo:?}"
            );
        }
    }
}

fn arrowheads(doc: &Document) -> usize {
    scene::primitives(doc)
        .into_iter()
        .filter(|p| matches!(p, scene::Primitive::Polygon(v) if v.len() == 3))
        .count()
}

#[test]
fn cobalt_complexes_clear_labels_and_keep_donors_on_import_and_cleanup() -> anyhow::Result<()> {
    for text in [
        EN,
        AMMINE,
        "C1C[NH2]->[Co+3]23(<-[NH2]1)(<-[NH2]CC[NH2]->2)<-[NH2]CC[NH2]->3",
    ] {
        let mut doc = imported(text)?;
        check_cobalt(&doc);
        for atom in &mut doc.atoms {
            atom.position.x *= 0.5;
            atom.position.y *= 0.5;
        }
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc))?;
        check_cobalt(&cleaned.document);
    }
    Ok(())
}

#[test]
fn separate_counterions_do_not_prevent_coordinated_layout() -> anyhow::Result<()> {
    let doc = imported(&format!("[Cl-].{EN}.[Cl-].[Cl-]"))?;
    check_cobalt(&doc);
    Ok(())
}

#[test]
fn pinned_donor_and_explicit_native_layout_are_respected() -> anyhow::Result<()> {
    let doc = imported(AMMINE)?;
    let mut request = Request::molecule("clean", doc.clone());
    request.cleanup = Some(cleanup::Options {
        layout: cleanup::Layout::Native,
        style_bond_length: true,
        ..Default::default()
    });
    let native = native_cleanup::prepare(&request)?.document;
    let co = native.atoms.iter().find(|a| a.element == "Co").unwrap();
    assert!(
        native
            .atoms
            .iter()
            .all(|a| a.position.distance(co.position) < 50.)
    );
    request.cleanup = Some(cleanup::Options {
        scope: cleanup::Scope::SelectedAtoms,
        ..Default::default()
    });
    request.selected_ids = Some(vec![doc.atoms[1].id]);
    let cleaned = native_cleanup::prepare(&request)?.document;
    for a in &doc.atoms[2..] {
        assert_eq!(cleaned.atom(a.id).unwrap().position, a.position);
    }
    Ok(())
}

fn check_cp_lines(doc: &Document, count: usize) {
    // Vector strokes expose their centerlines before expansion into filled paths.
    let ink = scene::vector_primitives(doc);
    let faces = crate::attachments::cp::recognize(doc);
    assert_eq!(faces.len(), count);
    for face in faces {
        let mut center = crate::document::Point::default();
        for id in face.ring {
            let p = doc.atom(id).unwrap().position;
            center = center.offset(p.x, p.y);
        }
        center.x /= 5.;
        center.y /= 5.;
        // A projected ring is flattened towards the metal and clear of it.
        let metal = doc.atom(face.metal).unwrap().position;
        let reach = center.distance(metal);
        assert!(reach > 1.4 * doc.drawing_style.bond_length_world, "{reach}");
        let axis = ((center.x - metal.x) / reach, (center.y - metal.y) / reach);
        let extent = |x: f32, y: f32| {
            let along = face.ring.map(|id| {
                let p = doc.atom(id).unwrap().position;
                p.x * x + p.y * y
            });
            along.iter().fold(f32::MIN, |m, v| m.max(*v))
                - along.iter().fold(f32::MAX, |m, v| m.min(*v))
        };
        let ratio = extent(axis.0, axis.1) / extent(-axis.1, axis.0);
        assert!((0.5..0.65).contains(&ratio), "{ratio}");
        let touches_center = ink.iter().any(|p| match p {
            scene::Primitive::Line(a, b, _) => a.distance(center).min(b.distance(center)) < 0.001,
            scene::Primitive::Polyline {
                points,
                closed: false,
                ..
            } => points.len() == 2 && points.iter().any(|p| p.distance(center) < 0.001),
            _ => false,
        });
        assert!(touches_center, "no contact ends at {center:?}");
    }
}

#[test]
fn ferrocene_keeps_ten_directed_edges_but_paints_two_centered_lines() -> anyhow::Result<()> {
    let doc = imported(FERROCENE)?;
    let fe = doc.atoms[0].position;
    assert_eq!(
        doc.bonds
            .iter()
            .filter(|b| b.is_dative() && b.b == doc.atoms[0].id)
            .count(),
        10
    );
    for ring in [&doc.atoms[1..6], &doc.atoms[6..11]] {
        assert!(ring.iter().all(|c| (c.position.y - fe.y).abs() > 25.));
        assert_eq!(ring.iter().map(|c| c.label_h).sum::<u32>(), 5);
    }
    assert!((doc.atoms[1].position.y - fe.y) * (doc.atoms[6].position.y - fe.y) < 0.);
    check_cp_lines(&doc, 2);
    assert_eq!(arrowheads(&doc), 0);
    let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
    check_cp_lines(&cleaned, 2);
    assert_eq!(arrowheads(&cleaned), 0);
    assert_eq!(cleaned.bonds.iter().filter(|b| b.is_dative()).count(), 10);
    // Rings that lose their metal keep their look and stay cyclopentadienide.
    let mut released = cleaned;
    released.delete(&[released.atoms[0].id]);
    assert!(released.bonds.iter().all(|b| b.order == 4));
    let expected = smiles::read("[cH-]1cccc1.[cH-]1cccc1")?.prepared.state;
    assert_eq!(
        smiles::write::write(&molecular::prepare(&released)?.state, Default::default())?.text,
        smiles::write::write(&expected, Default::default())?.text
    );
    let ions = imported("[Fe+2].[cH-]1cccc1.[cH-]1cccc1")?;
    assert!(!ions.bonds.iter().any(|b| b.is_dative()));
    Ok(())
}

#[test]
fn substituted_and_half_sandwiches_retain_substituents_and_terminal_ligands() -> anyhow::Result<()>
{
    for (text, element, contacts, arrows) in [
        (
            "[Fe+2]12345678(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)<-[c-]1(C)c->5(C)c->6(C)c->7(C)c->81C",
            "Fe",
            10,
            0,
        ),
        (
            "[Ti+4]1234(<-[cH-]5c->1c->2c->3c->45)(<-[Cl-])(<-[Cl-])<-[Cl-]",
            "Ti",
            8,
            3,
        ),
    ] {
        let doc = imported(text)?;
        let m = doc.atoms.iter().find(|a| a.element == element).unwrap();
        assert_eq!(
            doc.bonds
                .iter()
                .filter(|b| b.is_dative() && b.b == m.id)
                .count(),
            contacts
        );
        assert_eq!(arrowheads(&doc), arrows);
        check_cp_lines(&doc, (contacts - arrows) / 5);
        if element == "Fe" {
            assert_eq!(doc.atoms.iter().filter(|a| a.label_h == 3).count(), 10);
        } else {
            assert!(
                doc.atoms
                    .iter()
                    .filter(|a| a.element == "Cl")
                    .all(|a| a.position.y > m.position.y)
            );
        }
    }
    Ok(())
}

#[test]
fn four_coordinate_bipyridine_keeps_both_ring_nitrogens_on_one_side() -> anyhow::Result<()> {
    let doc = imported("c1cccn->2c1-c1ccccn1->[Cu]2(Cl)Cl")?;
    let cu = doc.atoms.iter().find(|a| a.element == "Cu").unwrap();
    let donors: Vec<_> = doc.atoms.iter().filter(|a| a.element == "N").collect();
    assert_eq!(donors.len(), 2);
    for n in donors {
        assert!(n.position.distance(cu.position) > 55.);
        assert!(n.position.x < cu.position.x);
        assert!(
            doc.bonds
                .iter()
                .any(|b| b.a == n.id && b.b == cu.id && b.is_dative())
        );
    }
    Ok(())
}

#[test]
fn bent_cp_star_methyl_groups_stay_separate() -> anyhow::Result<()> {
    let doc = imported(
        "[Ti+4]12345678(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)(<-[c-]1(C)c->5(C)c->6(C)c->7(C)c->81C)(<-[Cl-])<-[Cl-]",
    )?;
    let methyls: Vec<_> = doc.atoms.iter().filter(|a| a.label_h == 3).collect();
    check_cp_lines(&doc, 2);
    assert_eq!(arrowheads(&doc), 2);
    assert_eq!(methyls.len(), 10);
    for (i, a) in methyls.iter().enumerate() {
        assert!(
            methyls[i + 1..].iter().all(
                |b| a.position.distance(b.position) > 0.5 * doc.drawing_style.bond_length_world
            )
        );
    }
    Ok(())
}

#[test]
fn cleanup_respects_enlarged_covalent_bonds_without_repeated_growth() -> anyhow::Result<()> {
    let mut doc = imported(EN)?;
    for atom in &mut doc.atoms {
        atom.position.x *= 2.;
        atom.position.y *= 2.;
    }
    for _ in 0..2 {
        doc = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
        for bond in doc.bonds.iter().filter(|b| b.order == 1) {
            let length = doc
                .atom(bond.a)
                .unwrap()
                .position
                .distance(doc.atom(bond.b).unwrap().position);
            assert!((length - 84.).abs() < 0.1, "{length}");
        }
    }
    Ok(())
}

#[test]
fn repeated_cleanup_keeps_complexes_the_same_size() -> anyhow::Result<()> {
    for (text, scale) in [
        ("N->[Pt](Cl)(Cl)<-N", 1.),
        (
            "[Cr](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            1.,
        ),
        ("[Pt](Cl)(Cl)(Cl)->[BH2]", 1.),
        (FERROCENE, 1.),
        (FERROCENE, 2.),
    ] {
        let mut doc = imported(text)?;
        let lengths = |doc: &Document| -> Vec<f32> {
            let at = |id| doc.atom(id).unwrap().position;
            doc.bonds
                .iter()
                .map(|b| at(b.a).distance(at(b.b)))
                .collect()
        };
        let first = lengths(&doc);
        for atom in &mut doc.atoms {
            atom.position.x *= scale;
            atom.position.y *= scale;
        }
        for _ in 0..3 {
            doc = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
            for (a, b) in first.iter().zip(lengths(&doc)) {
                let a = a * scale;
                assert!((a - b).abs() < 0.5, "{text}: {a} became {b}");
            }
        }
    }
    Ok(())
}

#[test]
fn bond_list_order_does_not_turn_cis_donors_into_trans() -> anyhow::Result<()> {
    use crate::document::Point;
    for text in [
        "[Pt+2]12(<-NCC[S-]->1)<-NCC[S-]->2",
        "[Pt+2]12(<-n3ccccc3C(=O)[O-]->1)<-n3ccccc3C(=O)[O-]->2",
    ] {
        let mut doc = imported(text)?;
        let metal = doc.atoms.iter().find(|a| a.element == "Pt").unwrap().id;
        let contacts: Vec<_> = (0..doc.bonds.len())
            .filter(|&i| doc.bonds[i].is_dative())
            .collect();
        let mut donors: Vec<_> = contacts.iter().map(|&i| doc.bonds[i].a).collect();
        donors.sort_unstable();
        for (i, atom) in doc.atoms.iter_mut().enumerate() {
            atom.position = Point::new(400. + 50. * i as f32, 400.);
        }
        doc.atom_mut(metal).unwrap().position = Point::default();
        // One ligand on each side of the metal, both nitrogens above it.
        for (&id, (x, y)) in donors
            .iter()
            .zip([(-60., -40.), (-60., 40.), (60., -40.), (60., 40.)])
        {
            doc.atom_mut(id).unwrap().position = Point::new(x, y);
        }
        for (i, j) in [(0, 0), (0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            let mut doc = doc.clone();
            doc.bonds.swap(contacts[i], contacts[j]);
            assert!(crate::engine::coordination::layout(&mut doc), "{text}");
            let n: Vec<_> = doc
                .atoms
                .iter()
                .filter(|a| a.element == "N")
                .map(|a| a.position)
                .collect();
            let (a, b) = (n[0], n[1]);
            let cos = (a.x * b.x + a.y * b.y) / (a.x.hypot(a.y) * b.x.hypot(b.y));
            assert!(cos > -0.5, "{text}: contacts {i} and {j} swapped: {cos}");
        }
    }
    Ok(())
}

#[test]
fn shrunken_complex_returns_to_one_bond_length_in_a_single_cleanup() -> anyhow::Result<()> {
    let mut doc = imported("c1cccn->2c1-c1ccccn1->[Cu]2(C#N)C#N")?;
    for atom in &mut doc.atoms {
        atom.position.x *= 0.5;
        atom.position.y *= 0.5;
    }
    let doc = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
    let cu = doc.atoms.iter().find(|a| a.element == "Cu").unwrap().id;
    for bond in doc.bonds.iter().filter(|b| b.a != cu && b.b != cu) {
        let at = |id| doc.atom(id).unwrap().position;
        let length = at(bond.a).distance(at(bond.b));
        assert!((length - 42.).abs() < 2., "{length}");
    }
    Ok(())
}

#[test]
fn stretched_bond_beside_a_five_coordinate_centre_does_not_set_the_size() -> anyhow::Result<()> {
    let mut doc = imported("CN->[Fe](Cl)(Cl)(Cl)Cl")?;
    let place = |doc: &Document, element: &str| {
        let atom = doc.atoms.iter().find(|a| a.element == element).unwrap();
        (atom.id, atom.position)
    };
    let (_, n) = place(&doc, "N");
    let (carbon, c) = place(&doc, "C");
    doc.atom_mut(carbon).unwrap().position = n.lerp(c, 100. / 42.);
    let doc = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
    let (fe, center) = place(&doc, "Fe");
    for bond in doc.bonds.iter().filter(|b| b.a == fe || b.b == fe) {
        let other = if bond.a == fe { bond.b } else { bond.a };
        let length = doc.atom(other).unwrap().position.distance(center);
        assert!((length - 42.).abs() < 5., "{length}");
    }
    Ok(())
}
