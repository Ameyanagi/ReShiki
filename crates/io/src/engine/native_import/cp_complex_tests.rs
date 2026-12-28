use super::coordination_tests::{check_cp_lines, imported};
use crate::{
    document::Document,
    engine::{Request, native_cleanup},
    scene,
};

const ACETYL: &str = "[Fe+2]12345678(<-[c-]9(C(C)=O)c->1c->2c->3c->49)<-[cH-]9c->5c->6c->7c->89";
const DPPF: &str = "[Fe+2]%10%11%12%13%14%15%16%17(<-[c-]9(P(c1ccccc1)c1ccccc1)c->%10c->%11c->%12c->%139)<-[c-]9(P(c1ccccc1)c1ccccc1)c->%14c->%15c->%16c->%179";
const PD_DPPF: &str = "[Fe+2]%10%11%12%13%14%15%16%17(<-[c-]9(P->7(c1ccccc1)c1ccccc1)c->%10c->%11c->%12c->%139)<-[c-]9(P->8(c1ccccc1)c1ccccc1)c->%14c->%15c->%16c->%179.Cl[Pd]78Cl";

fn separated(doc: &Document, rings: usize) {
    check_cp_lines(doc, rings);
    assert_eq!(scene::grouped_cp_rings(doc).count(), rings);
    let length = doc.drawing_style.bond_length_world;
    for (i, atom) in doc.atoms.iter().enumerate() {
        for other in &doc.atoms[i + 1..] {
            let distance = atom.position.distance(other.position) / length;
            assert!(
                distance > 0.55,
                "atoms {} and {} only {distance} bonds apart",
                atom.id,
                other.id
            );
        }
    }
    let contacts = scene::contact_starts(doc);
    assert_eq!(contacts.len(), rings * 5);
    for (i, b) in doc.bonds.iter().enumerate() {
        let a = doc.atom(b.a).unwrap();
        let end = doc.atom(b.b).unwrap();
        if contacts.contains_key(&i) {
            assert!(b.is_dative());
            assert_eq!(a.element, "C");
            assert!(crate::joining::coordination_metal(end));
            continue;
        }
        if b.is_dative() {
            assert!(a.position.distance(end.position) > 1.4 * length);
        }
        // Carbonyl strokes must not run over unrelated ligand atoms.
        for atom in doc.atoms.iter().filter(|x| x.id != b.a && x.id != b.b) {
            let gap = crate::graphics::segment_distance(atom.position, a.position, end.position);
            assert!(
                gap > 0.4 * length,
                "atom {} on bond {}–{}",
                atom.id,
                b.a,
                b.b
            );
        }
    }
}

#[test]
fn bridged_half_sandwiches_keep_separate_faces_and_all_bridge_contacts() -> anyhow::Result<()> {
    let cp = "(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)";
    let chloride = format!("[Ru+3]12345{cp}(<-[Cl-])<-[Cl-]->[Ru+3]1234{cp}(<-[Cl-])<-[Cl-]->5");
    let hydride = format!("[Ru+3]1234567{cp}<-[H-]->[Ru+3]1234{cp}(<-[H-]->5)(<-[H-]->6)<-[H-]->7");
    for (text, bridges) in [
        (chloride.replace("Ru", "Rh"), 2),
        (chloride, 2),
        (hydride, 4),
    ] {
        let doc = imported(&text)?;
        let clean = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?.document;
        for doc in [&doc, &clean] {
            separated(doc, 2);
            let faces = crate::attachments::cp::recognize(doc);
            let (a, b) = (faces[0].metal, faces[1].metal);
            assert_ne!(a, b);
            assert!(doc.bond_between(a, b).is_none());
            let mid = doc
                .atom(a)
                .unwrap()
                .position
                .lerp(doc.atom(b).unwrap().position, 0.5);
            let mut count = 0;
            for atom in &doc.atoms {
                if atom.charge != 0 {
                    assert!(atom.display.hide_charge);
                }
                if matches!(atom.element.as_str(), "H" | "Cl")
                    && doc.bond_between(atom.id, a).is_some()
                    && doc.bond_between(atom.id, b).is_some()
                {
                    assert!((atom.position.x - mid.x).abs() < 0.01);
                    count += 1;
                }
            }
            assert_eq!(count, bridges);
            for face in faces {
                for (id, branch) in face.ring.into_iter().zip(&face.substituents) {
                    assert_eq!(branch.len(), 1);
                    let methyl = doc.atom(branch[0]).unwrap().position;
                    let len = methyl.distance(doc.atom(id).unwrap().position);
                    assert!((len / doc.drawing_style.bond_length_world - 1.).abs() < 0.01);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn substituted_sandwiches_keep_their_faces_and_branches() -> anyhow::Result<()> {
    for (text, size) in [(ACETYL, 3), (DPPF, 13), (PD_DPPF, 13)] {
        let doc = imported(text)?;
        separated(&doc, 2);
        let face = scene::grouped_cp_rings(&doc)
            .find(|cp| cp.substituents.iter().any(|s| !s.is_empty()))
            .unwrap();
        let branch = face.substituents.iter().find(|s| !s.is_empty()).unwrap();
        let picked = scene::ring_line_atoms(&doc, &[face.ring[0], face.metal]).unwrap();
        assert_eq!(picked.len(), 6 + size);
        assert!(branch.iter().all(|id| picked.contains(id)));
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
        separated(&cleaned, 2);
    }
    Ok(())
}

#[test]
fn the_second_metal_in_a_sandwich_chelate_has_four_distinct_contacts() -> anyhow::Result<()> {
    // Start at a secondary ligand to exercise recognition independently
    // of metal order and of the SMILES ring closures across the dot.
    let doc = imported(
        "[Cl][Pd]1([Cl])<-[P](c2ccccc2)(c2ccccc2)[c-]23->[Fe+2]456789%10(<-[cH]([cH]->4[cH]->52)[cH]->63)<-[cH]2[cH]->7[cH]->8[c-]->9([P]->1(c1ccccc1)c1ccccc1)[cH]->%102",
    )?;
    separated(&doc, 2);
    let pd = doc.atoms.iter().find(|a| a.element == "Pd").unwrap();
    let mut directions = Vec::new();
    let mut donors = Vec::new();
    for b in &doc.bonds {
        let id = if b.a == pd.id {
            b.b
        } else if b.b == pd.id {
            b.a
        } else {
            continue;
        };
        let atom = doc.atom(id).unwrap();
        assert_eq!(b.is_dative(), atom.element == "P");
        if b.is_dative() {
            assert_eq!(b.b, pd.id);
        }
        donors.push(atom.element.as_str());
        let p = atom.position;
        assert!(p.distance(pd.position) > 1.4 * doc.drawing_style.bond_length_world);
        directions.push((p.y - pd.position.y).atan2(p.x - pd.position.x));
    }
    donors.sort_unstable();
    assert_eq!(donors, ["Cl", "Cl", "P", "P"]);
    directions.sort_by(f32::total_cmp);
    for pair in directions.windows(2) {
        assert!((pair[1] - pair[0] - std::f32::consts::FRAC_PI_2).abs() < 0.01);
    }
    Ok(())
}

#[test]
fn conventional_phosphine_bonds_stop_selection_at_the_second_metal() -> anyhow::Result<()> {
    let mut doc = imported(&PD_DPPF.replace("P->", "[P]"))?;
    separated(&doc, 2);
    let pd = doc.atoms.iter().find(|a| a.element == "Pd").unwrap().id;
    let mut contacts = Vec::new();
    for face in scene::grouped_cp_rings(&doc) {
        let picked = scene::ring_line_atoms(&doc, &[face.ring[0], face.metal]).unwrap();
        assert_eq!(picked.len(), 19);
        assert!(!picked.contains(&pd));
        let donor = picked
            .into_iter()
            .find(|&id| doc.atom(id).unwrap().element == "P")
            .unwrap();
        let (i, edge) = doc.bond_between(donor, pd).unwrap();
        assert_eq!(edge.order, 1);
        contacts.push(i);
    }
    // A lone P–Pd link does not establish an inter-ring chelate.
    doc.bonds.remove(contacts[0]);
    assert_eq!(scene::grouped_cp_rings(&doc).count(), 1);
    Ok(())
}

#[test]
fn chelating_and_independent_ligands_fit_opposite_the_phosphines() -> anyhow::Result<()> {
    for (tail, count) in [("[Pt+2]781<-NCCN->1", 2), ("Cl[Rh]78(Cl)Cl", 3)] {
        let doc = imported(&PD_DPPF.replace("Cl[Pd]78Cl", tail))?;
        separated(&doc, 2);
        let metal = doc
            .atoms
            .iter()
            .find(|a| matches!(a.element.as_str(), "Pt" | "Rh"))
            .unwrap();
        let donors: Vec<_> = doc
            .atoms
            .iter()
            .filter(|a| doc.bond_between(a.id, metal.id).is_some())
            .collect();
        assert_eq!(donors.len(), count + 2);
        for donor in donors {
            assert_eq!(donor.position.x < metal.position.x, donor.element == "P");
        }
    }
    Ok(())
}

#[test]
fn bulky_monodentate_arms_stay_clear_of_the_chlorides() -> anyhow::Result<()> {
    for ligand in ["[C]1N(C)C=CN1C", "P(c1ccccc1)(c1ccccc1)c1ccccc1"] {
        let text = format!(
            "[Ir+3]1234(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)(<-[Cl-])(<-[Cl-])<-{ligand}"
        );
        let doc = imported(&text)?;
        separated(&doc, 1);
    }
    Ok(())
}

#[test]
fn piano_stool_keeps_an_intact_pyridine_and_both_chlorides_outside_the_face() -> anyhow::Result<()>
{
    let doc =
        imported("[Ir+3]1234(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)(<-[Cl-])(<-[Cl-])<-n1ccccc1")?;
    separated(&doc, 1);
    let ir = doc.atoms.iter().find(|a| a.element == "Ir").unwrap();
    let length = doc.drawing_style.bond_length_world;
    let n = doc.atoms.iter().find(|a| a.element == "N").unwrap();
    assert!((n.position.x - ir.position.x).abs() < 0.01);
    for a in doc
        .atoms
        .iter()
        .filter(|a| matches!(a.element.as_str(), "N" | "Cl"))
    {
        assert!(a.position.y > ir.position.y);
        assert!(a.position.distance(ir.position) > 1.5 * length);
    }
    let pyridine: Vec<_> = doc
        .atoms
        .iter()
        .filter(|a| a.position.y > ir.position.y && a.element != "Cl")
        .collect();
    assert_eq!(pyridine.len(), 6);
    for a in &pyridine {
        assert_eq!(
            pyridine
                .iter()
                .filter(|b| (a.position.distance(b.position) / length - 1.).abs() < 0.05)
                .count(),
            2
        );
    }
    Ok(())
}

#[test]
fn a_substituent_that_reconnects_to_the_face_is_not_pendant() -> anyhow::Result<()> {
    let mut doc = imported(ACETYL)?;
    let face = scene::grouped_cp_rings(&doc)
        .find(|f| f.substituents.iter().any(|branch| !branch.is_empty()))
        .unwrap();
    let methyl = doc.atoms.iter().find(|a| a.label_h == 3).unwrap().id;
    // Close a second cycle through the methyl and carbonyl carbons.
    doc.add_bond(methyl, face.ring[1], 1, "plain");
    // A larger π system may still use a centroid, but must retain its
    // own ring bonds instead of being painted as an isolated Cp circle.
    let mut ordinary = scene::grouped_cp_rings(&doc);
    assert_ne!(ordinary.next().unwrap().ring, face.ring);
    assert!(ordinary.next().is_none());
    Ok(())
}

// Selected tmQMg examples (Hannes Kneiding, 2024, MIT). These include
// chelating N–N and N–S pairs, pendant amines and silyl substituents.
#[test]
fn bulky_substituents_and_chelates_leave_room_for_the_cp_faces() -> anyhow::Result<()> {
    for (text, rings) in [
        (
            "CN1(C)[N-](P(c2ccccc2)c2ccccc2)->[Ti+4]<-12345(<-[Cl-])(<-[Cl-])<-c1c->2c->3[cH-]->4c->51",
            1,
        ),
        (
            "CC1CCC(C(C)C)C([c-]23->[Ti+4]456789%10(<-[Cl-])(<-[Cl-])(<-c%11c->4c->5[cH-]->6c->7%11)<-c(c->8c->92)c->%103)C1",
            2,
        ),
        (
            "CC(C)(CC#N)[c-]12->[Hf+4]3456789(<-[Cl-])(<-[Cl-])(<-c(c->3c->41)c->52)<-c1c->6c->7[c-]->8(C(C)(C)CC#N)c->91",
            2,
        ),
        (
            "[O+]#[C-]->[Cr+2]12345(<-[C-]#[O+])(<-c6c->1c->2[cH-]->3c->46)<-[N-]1C(c2ccccc2)=NC(C(F)(F)F)=NS->51",
            1,
        ),
        (
            "O=C1C(Br)=C(Br)C(=O)[N-]1->[Fe+2]1234(<-[C-]#[O+])(<-[C-]#[O+])<-c5c->1c->2[cH-]->3c->45",
            1,
        ),
        (
            "c1ccc(P2(CCP(c3ccccc3)(c3ccccc3)->[FeH+]<-23456<-c2c->3c->4[cH-]->5c->62)c2ccccc2)cc1",
            1,
        ),
        (
            "CC#N->[Co+3]12345(<-[c-]6c(CN(C)C)cccc6CN->1(C)C)<-c1c->2c->3[cH-]->4c->51",
            1,
        ),
        (
            "Cc1cccc(C)c1[N+]#[C-]->[Nb+5]1234(<-[Cl-])(<-[Cl-])(<-[Cl-])(<-[Cl-])<-c5c->1[c-]->2([Si](C)(C)Cl)c->3c->45[Si](C)(C)C",
            1,
        ),
        (
            "CN1N->[Rh+3]2345(<-[Cl-])(<-[c-]6cc(C#N)ccc61)<-c1(C)c->2(C)c->3(C)[c-]->4(C)c->51C",
            1,
        ),
        (
            "Cc12->[Hf+2]3456789%10(<-C(#C->3[Si](C)(C)C)[Si](C)(C)C)(<-c1(C)c->4(C)[c-]->5(C)c->62C)<-c1(C)c->7(C)c->8(C)[c-]->9(C)c->%101C",
            2,
        ),
        (
            "CC(C)c1cc(C(C)C)c(C2=N([Si](C)(C)C)->[Ta+5]3456(<-[Cl-])(<-[Cl-])(<-[Cl-])(<-c7c->3c->4[cH-]->5c->67)<-[N-]2[Si](C)(C)C)c(C(C)C)c1",
            1,
        ),
        (
            "C[C]1N(C)C(C)(C)[O-]->[W+2]<-12345(<-[C-]#[O+])(<-[C-]#[O+])<-c1c->2c->3[cH-]->4c->51",
            1,
        ),
        (
            "[O+]#[C-]->[Ir+]1234(<-c5c->1c->2[cH-]->3c->45)<-P(c1ccccc1)(c1ccccc1)c1ccccc1",
            1,
        ),
        (
            "Cc12->[Ir+3]3456(<-[O-]C(=O)c7c(C(=O)O)ccc[c-]->37)(<-c1(C)c->4(C)[c-]->5(C)c->62C)<-P(C)(C)C",
            1,
        ),
    ] {
        let doc = imported(text)?;
        separated(&doc, rings);
    }
    Ok(())
}
