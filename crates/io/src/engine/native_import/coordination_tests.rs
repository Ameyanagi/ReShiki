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
