use crate::{
    chemistry::{document as molecular, smiles},
    document::Document,
    engine::{LocalEngine, Request},
};

async fn imported(text: &str) -> anyhow::Result<Document> {
    let doc = LocalEngine::in_process()
        .request(Request::import_smiles(text))
        .await
        .map_err(anyhow::Error::msg)?
        .document
        .unwrap();
    let source = smiles::read(text)?.prepared.state;
    let readback = molecular::prepare(&doc)?;
    assert_eq!(
        smiles::write::write(&readback.state, Default::default())?.text,
        smiles::write::write(&source, Default::default())?.text
    );
    let bond = doc.drawing_style.bond_length_world;
    for (i, a) in doc.atoms.iter().enumerate() {
        for b in &doc.atoms[i + 1..] {
            let distance = a.position.distance(b.position);
            assert!(
                distance > 0.64 * bond,
                "{text} atoms {} and {} at {distance}",
                a.id,
                b.id
            );
        }
    }
    Ok(doc)
}

#[tokio::test]
async fn projected_faces_and_alkenes_stay_clear_of_the_metal() -> anyhow::Result<()> {
    for (text, expected_counts, expected_groups) in [
        (
            "[Ni]%10%11%12%13%14%15(<-C1=C->%10CCC->%11=C->%12CC1)<-C1=C->%13CCC->%14=C->%15CC1",
            (4, 4),
            &[2usize, 2, 2, 2][..],
        ),
        (
            "[Ir+]%10%11%12(<-C1=C->%10CCC->%11=C->%12CC1)(<-P(C1CCCCC1)(C1CCCCC1)C1CCCCC1)<-n1ccccc1",
            (4, 2),
            &[2, 2],
        ),
        (
            "[Cr]%10%11%12%13%14%15%16%17%18%19(<-c1c->%10c->%11c->%12c->%13c->%141)<-c1c->%15c->%16c->%17c->%18c->%191",
            (6, 6),
            &[6, 6],
        ),
        (
            "[Cr]%10%11%12%13%14(<-c1c->%10c->%11c->%12c->%13c->%141)(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            (6, 3),
            &[6],
        ),
        (
            "[Pt+2]%10(<-[Cl-])(<-[Cl-])(<-[Cl-])<-C=C->%10",
            (2, 1),
            &[2],
        ),
        (
            "[Cl-]->[Pt+2]1(<-[Cl-])(<-[Cl-])<-[CH2]=[CH2]->1",
            (2, 1),
            &[2],
        ),
        ("[Cl-]->[Pd+2]12<-[CH2-]C->1=C->2", (3, 1), &[3]),
    ] {
        let doc = imported(text).await?;
        let metal = doc
            .atoms
            .iter()
            .find(|a| crate::joining::coordination_metal(a))
            .unwrap();
        let contacts = crate::scene::pi_contacts(&doc);
        assert_eq!(
            contacts.iter().map(|c| c.donors.len()).collect::<Vec<_>>(),
            expected_groups,
            "{text}"
        );
        let mut counts = (0, 0);
        for b in doc.bonds.iter().filter(|b| b.is_dative()) {
            let donor = doc.atom(b.a).unwrap().position;
            assert!(donor.distance(metal.position) > 1.1 * doc.drawing_style.bond_length_world);
            let dy = donor.y - metal.position.y;
            counts.0 += usize::from(dy < -0.01);
            counts.1 += usize::from(dy > 0.01);
        }
        assert_eq!(counts, expected_counts, "{text}");
        // Never infer an omitted edge, even if the old coordinates still
        // make a convincing sandwich or an alkene pair.
        let mut partial = doc;
        partial.bonds.remove(contacts[0].dative_bonds[0]);
        assert!(!super::layout(&mut partial), "{text}");
    }
    Ok(())
}

#[tokio::test]
async fn ordinary_co_ligands_and_bridges_keep_complete_pi_sites() -> anyhow::Result<()> {
    for (text, sites) in [
        ("Cl[Pt]234(Cl)<-C1=C->2CCC->3=C->4CC1", 2),
        ("Cl[Pt-]1(Cl)(Cl)<-C=C->1", 1),
        (
            "Cl[Ru]23456(Cl)(<-P(c1ccccc1)(c1ccccc1)c1ccccc1)<-c1c->2c->3(C(C)C)c->4c->5c->61C",
            1,
        ),
        (
            "[Rh+]1234(<-[Cl-]->[Rh+]567(<-[Cl-]->1)<-C8=C->5CCC->6=C->7CC8)<-C8=C->2CCC->3=C->4CC8",
            4,
        ),
        (
            "[Rh]1234(Cl->[Rh]567(Cl->1)<-C8=C->5CCC->6=C->7CC8)<-C8=C->2CCC->3=C->4CC8",
            4,
        ),
    ] {
        let mut doc = imported(text).await?;
        let contacts = crate::scene::pi_contacts(&doc);
        assert_eq!(contacts.len(), sites, "{text}");
        assert!(super::layout(&mut doc), "{text}");
        // Independently styled contacts cannot share one painted line.
        doc.bonds[contacts[0].dative_bonds[0]].display = "dashed".into();
        assert!(!super::layout(&mut doc), "{text}");
    }
    Ok(())
}

#[tokio::test]
async fn paired_metal_contacts_have_no_crossings_or_hidden_atoms() -> anyhow::Result<()> {
    for text in [
        "[Rh+2]1234[Rh+2](<-O=C(C)[O-]->1)(<-O=C(C)[O-]->2)(<-O=C(C)[O-]->3)<-O=C(C)[O-]->4",
        "[Rh]1234[Rh](<-O=C(C)O1)(<-O=C(C)O2)(<-O=C(C)O3)<-O=C(C)O4",
        "[Rh+2]1234[Rh+2](<-O=C[O-]->1)(<-O=C[O-]->2)(<-O=C[O-]->3)<-O=C[O-]->4",
        "[Rh+2]1234[Rh+2](<-O=C(C(F)(F)F)[O-]->1)(<-O=C(C(F)(F)F)[O-]->2)(<-O=C(C(F)(F)F)[O-]->3)<-O=C(C(F)(F)F)[O-]->4",
        "[Rh+2]1234[Rh+2](<-O=C(CC)[O-]->1)(<-O=C(CC)[O-]->2)(<-O=C(CC)[O-]->3)<-O=C(CC)[O-]->4",
        "[Mn](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])[Mn](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
        "[Pd]123(Cl->[Pd]56(Cl->1)CC->5=C->6)CC->2=C->3",
        "[Pd+2]123(<-[Cl-]->[Pd+2]56(<-[Cl-]->1)<-[CH2-]C->5=C->6)<-[CH2-]C->2=C->3",
    ] {
        let doc = imported(text).await?;
        let points = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
        assert_eq!(super::super::faults(&doc, &points), 0, "{text}");
        if text.contains("[Rh") {
            for edge in &doc.bonds {
                let a = doc.atom(edge.a).unwrap();
                let b = doc.atom(edge.b).unwrap();
                if matches!(
                    (a.element.as_str(), b.element.as_str()),
                    ("O", "C") | ("C", "O")
                ) {
                    let length =
                        a.position.distance(b.position) / doc.drawing_style.bond_length_world;
                    assert!((0.9..1.5).contains(&length), "{text} C–O {length}");
                }
            }
        }
        if text.contains("[Pd") {
            let groups = crate::scene::grouped_contacts(&doc);
            if text.contains("[CH2-]") {
                assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), [3, 3]);
                assert_eq!(crate::scene::label_view(&doc).bonds.len(), 10);
            } else {
                // A mixed single/dative allyl is not an explicit three-carbon donation.
                assert_eq!(groups.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
            }
        }
        assert!(
            doc.atoms
                .iter()
                .all(|a| a.display.hide_charge == (a.charge != 0))
        );
        if text.contains("+2") {
            let ion = imported(&text.replacen("+2", "+3", 1)).await?;
            assert!(ion.atoms.iter().all(|a| !a.display.hide_charge));
        }
    }
    Ok(())
}

// tmQMg examples WISVUS and ZIKYEZ. Each has a methyl group on an
// arm which can fold back across a donor line or the metal label.
#[tokio::test]
async fn chelate_arms_clear_the_projected_face_and_metal() -> anyhow::Result<()> {
    for (text, sites) in [
        (
            "CC1=NN(c2ccccc2)C(=O)C1=C(c1ccccc1)[N-]1Nc2ccccn2->[Ru+2]<-123456(<-[Cl-])<-c1c->2c->3(C(C)C)c->4c->5c->61C",
            1,
        ),
        (
            "Cc1cc(C)c(N2C=CN3Cc4cn(Cc5ccc([N+](=O)[O-])cc5)nn4->[Rh+]456(<-[C]32)<-C2=C->4CCC->5=C->6CC2)c(C)c1",
            2,
        ),
    ] {
        let mut doc = imported(text).await?;
        let faces = crate::scene::pi_contacts(&doc);
        assert_eq!(faces.len(), sites);
        // Test the ordinary bonds independently of the hidden spokes.
        doc.bonds
            .retain(|b| !b.is_dative() || !faces.iter().any(|face| face.donors.contains(&b.a)));
        let points = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
        assert_eq!(super::super::faults(&doc, &points), 0, "{text}");
    }
    Ok(())
}

#[tokio::test]
async fn metal_clusters_preserve_contacts_and_leave_labels_clear() -> anyhow::Result<()> {
    use crate::{atom_labels::Carbons, engine::native_cleanup, scene};

    // A line crossing in a projected cage is fine. A metal contact
    // running through a third atom's label is not.
    for (name, text, contacts, edges, charge) in [
        (
            "[Cp*₂Ir₂(μ-H)₃]⁺",
            concat!(
                "[Ir+3]123456(<-[c-]7(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->47C)<-[H-]->[Ir+3]1234(",
                "<-[c-]7(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->47C)(<-[H-]->5)<-[H-]->6",
            ),
            16,
            0,
            1,
        ),
        (
            "Cp*₃Ru₃(μ-H)₃(μ₃-H)₂",
            concat!(
                "[Ru+3]123456789(<-[c-]%10(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->4%10C)<-[H-]->",
                "[Ru+3]51234%10%11%12(<-[c-]5(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->45C)<-[H-]->[Ru+2]6%101234(",
                "<-[c-]5(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->45C)(<-[H-]->7)(<-[H-]->8->%11)<-[H-]->9->%12",
            ),
            27,
            3,
            0,
        ),
        (
            "Cp*₃Ru₃(μ-H)₃(μ₃-S)",
            concat!(
                "[Ru+3]12345678(<-[c-]9(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->49C)<-[H-]->[Ru+3]512349%10(",
                "<-[c-]5(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->45C)<-[H-]->[Ru+2]691234(",
                "<-[c-]5(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->45C)(<-[H-]->7)<-[S-2]->8->%10",
            ),
            24,
            3,
            0,
        ),
        (
            "Co₂(CO)₈ · bridged",
            concat!(
                "[Co]12([Co](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]->1#[O+])<-[C-]->2#[O+])(",
                "<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            ),
            10,
            1,
            0,
        ),
        (
            "Fe₂(CO)₉ · with Fe–Fe edge",
            concat!(
                "[Fe]123([Fe](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]->1#[O+])(<-[C-]->2#[O+])",
                "<-[C-]->3#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            ),
            12,
            1,
            0,
        ),
        (
            "Fe₂(CO)₉ · bridges only",
            concat!(
                "[Fe]12(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-](->[Fe](<-[C-]#[O+])(<-[C-]#[O+])(",
                "<-[C-]#[O+])(<-[C-]->1#[O+])<-[C-]->2#[O+])#[O+]",
            ),
            12,
            0,
            0,
        ),
        (
            "Ru₃(CO)₁₂",
            concat!(
                "[Ru]1(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])[Ru](<-[C-]#[O+])(<-[C-]#[O+])(",
                "<-[C-]#[O+])(<-[C-]#[O+])[Ru]1(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            ),
            12,
            3,
            0,
        ),
        (
            "Co₄(CO)₁₂",
            concat!(
                "[Co]1234(<-[C-]#[O+])(<-[C-]#[O+])<-[C-](->[Co]156(<-[C-]#[O+])(<-[C-]#[O+])<-[C-](->[Co]25",
                "(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]->3#[O+])[Co]46(<-[C-]#[O+])(<-[C-]#[O+])",
                "<-[C-]#[O+])#[O+])#[O+]",
            ),
            15,
            6,
            0,
        ),
        (
            "Rh₆(CO)₁₆",
            concat!(
                "[Rh]12345(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]6(->[Rh]1789(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]1(->",
                "[Rh]7%10%11%12(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]7(->[Rh]2%10%13(<-[C-]#[O+])(<-[C-]#[O+])(",
                "<-[C-]->3(->[Rh]<-14%118%13(<-[C-]#[O+])<-[C-]#[O+])#[O+])[Rh]<-6<-75%129(<-[C-]#[O+])",
                "<-[C-]#[O+])#[O+])#[O+])#[O+]",
            ),
            24,
            12,
            0,
        ),
        (
            "[Fe₄S₄Cl₄]²⁻",
            concat!(
                "[Fe+2]12(<-[S-2]3->[Fe+2]4(<-[S-2]->1->[Fe+3]1(<-[S-2]->2->[Fe+3]<-3(<-[S-2]->4->1)<-[Cl-])",
                "<-[Cl-])<-[Cl-])<-[Cl-]",
            ),
            16,
            0,
            -2,
        ),
        (
            "[Fe₄S₄(SPh)₄]²⁻",
            concat!(
                "[Fe+2]12(<-[S-2]3->[Fe+2]4(<-[S-2]->1->[Fe+3]1(<-[S-2]->2->[Fe+3]<-3(<-[S-2]->4->1)",
                "<-[S-]c1ccccc1)<-[S-]c1ccccc1)<-[S-]c1ccccc1)<-[S-]c1ccccc1",
            ),
            16,
            0,
            -2,
        ),
        (
            "[Mo₆Cl₁₄]²⁻",
            concat!(
                "[Mo+2]1234567(<-[Cl-]8->[Mo+2]19%10%11%12%13(<-[Cl-]->2->[Mo+2]3912%14%15(<-[Cl-]->4->",
                "[Mo+2]51349%16(<-[Cl-]->6->[Mo+2]<-87%10315(<-[Cl-]->%11->[Mo+2]%12412(<-[Cl-]->%13->%14)(",
                "<-[Cl-]->9->5)(<-[Cl-]->%16->%15)<-[Cl-])<-[Cl-])<-[Cl-])<-[Cl-])<-[Cl-])<-[Cl-]",
            ),
            30,
            12,
            -2,
        ),
        (
            "[(MeCp)RhCl₂]₂",
            concat!(
                "[Rh+3]12345(<-[c-]9(C)c->1c->2c->3c->49)(<-[Cl-])<-[Cl-]->[Rh+3]1234(<-[c-]9(C)c->1c->2c->3c->49)",
                "(<-[Cl-])<-[Cl-]->5",
            ),
            16,
            0,
            0,
        ),
        (
            "[CpFe(CO)₂]₂ · bridged",
            concat!(
                "[Fe+]123456([Fe+]789%10(<-[cH-]%11[cH]->7[cH]->8[cH]->9[cH]->%10%11)(<-[C-]#[O+])(<-[C-]->1#[O+])",
                "<-[C-]->2#[O+])(<-[cH-]1[cH]->3[cH]->4[cH]->5[cH]->61)<-[C-]#[O+]",
            ),
            16,
            1,
            0,
        ),
        (
            "[CpMo(CO)₃]₂",
            concat!(
                "[Mo+]1234([Mo+]5678(<-[cH-]9[cH]->5[cH]->6[cH]->7[cH]->89)(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+])(",
                "<-[cH-]5[cH]->1[cH]->2[cH]->3[cH]->45)(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            ),
            16,
            1,
            0,
        ),
        (
            "[Cp*RuCl]₄",
            concat!(
                "[Ru+2]123456(<-[c-]7(C)[c]->1(C)[c]->2(C)[c]->3(C)[c]->47C)<-[Cl-]1->[Ru+2]23478(<-[c-]9(C)[c]",
                "->2(C)[c]->3(C)[c]->4(C)[c]->79C)<-[Cl-]->5->[Ru+2]23457(<-[c-]9(C)[c]->2(C)[c]->3(C)[c]->4(C)[c]",
                "->59C)<-[Cl-]->6->[Ru+2]<-12345(<-[c-]1(C)[c]->2(C)[c]->3(C)[c]->4(C)[c]->51C)<-[Cl-]->8->7",
            ),
            32,
            0,
            0,
        ),
        (
            "[Re₃Cl₁₂]³⁻ · double bonds",
            concat!(
                "[Re+3]123(<-[Cl-]->[Re+3]=14(<-[Cl-]->[Re+3]=2=4(<-[Cl-]->3)(<-[Cl-])(<-[Cl-])<-[Cl-])(<-[Cl-])(",
                "<-[Cl-])<-[Cl-])(<-[Cl-])(<-[Cl-])<-[Cl-]",
            ),
            15,
            3,
            -3,
        ),
    ] {
        let doc = imported(text).await?;
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?.document;
        for trial in [&doc, &cleaned] {
            let is_metal = |id| crate::joining::coordination_metal(trial.atom(id).unwrap());
            assert_eq!(
                trial.bonds.iter().filter(|b| b.is_dative()).count(),
                contacts,
                "{name}"
            );
            assert_eq!(
                trial
                    .bonds
                    .iter()
                    .filter(|b| is_metal(b.a) && is_metal(b.b))
                    .count(),
                edges,
                "{name}"
            );
            assert_eq!(trial.atoms.iter().map(|a| a.charge).sum::<i32>(), charge);
            for a in &trial.atoms {
                assert_eq!(
                    a.display.hide_charge,
                    charge == 0 && a.charge != 0,
                    "{name} {}",
                    a.id
                );
                // The charged carbon of a Kekulé Cp face remains skeletal.
                // Every carbonyl, terminal or bridging, needs a C label.
                if a.element == "C"
                    && trial
                        .bonds
                        .iter()
                        .any(|b| b.order == 3 && (b.a == a.id || b.b == a.id))
                {
                    assert_eq!(a.display.carbons, Some(Carbons::All), "{name}");
                }
            }
            let view = scene::label_view(trial);
            let ink = scene::LabelInk::new(&view);
            for a in &view.atoms {
                for (lo, hi) in ink.ink_boxes(a) {
                    for b in view.bonds.iter().filter(|b| b.a != a.id && b.b != a.id) {
                        assert!(
                            !crate::atom_labels::segment_hits_rect(
                                view.atom(b.a).unwrap().position,
                                view.atom(b.b).unwrap().position,
                                lo,
                                hi,
                            ),
                            "{name} label {} on bond {}–{}",
                            a.id,
                            b.a,
                            b.b
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_missing_cubane_contact_leaves_an_irregular_core() -> anyhow::Result<()> {
    let mut doc = imported(
        "[Fe+2]12(<-[S-2]3->[Fe+2]4(<-[S-2]->1->[Fe+3]1(<-[S-2]->2->[Fe+3]<-3(<-[S-2]->4->1)<-[Cl-])<-[Cl-])<-[Cl-])<-[Cl-]"
    ).await?;
    let index = doc
        .bonds
        .iter()
        .position(|b| doc.atom(b.a).unwrap().element == "S")
        .unwrap();
    let removed = doc.bonds.remove(index);
    let original = doc.bonds.clone();
    assert!(super::layout(&mut doc));
    assert_eq!(doc.bonds, original);
    assert!(doc.bond_between(removed.a, removed.b).is_none());
    // The missing bridge cannot act as a third corner of a cube.
    let sulfurs = doc.atoms.iter().filter(|a| a.element == "S");
    assert_eq!(
        sulfurs
            .filter(|s| doc.bonds.iter().filter(|b| b.a == s.id).count() == 2)
            .count(),
        1
    );
    Ok(())
}

#[tokio::test]
async fn cubane_crossings_keep_one_square_in_front_for_different_spellings() -> anyhow::Result<()> {
    use super::super::in_order;
    for text in [
        "[Fe+2]12(<-[S-2]3->[Fe+2]4(<-[S-2]->1->[Fe+3]1(<-[S-2]->2->[Fe+3]<-3(<-[S-2]->4->1)<-[Cl-])<-[Cl-])<-[Cl-])<-[Cl-]",
        "[S-2]12->[Fe+2]3(<-[S-2]4->[Fe+2]<-2(<-[S-2]2->[Fe+3]<-4(<-[S-2]->3->[Fe+3]<-2<-1<-[Cl-])<-[Cl-])<-[Cl-])<-[Cl-]",
    ] {
        let doc = imported(text).await?;
        let mut front = Vec::new();
        let atom = |id| doc.atom(id).unwrap();
        let core = || {
            doc.bonds
                .iter()
                .enumerate()
                .filter(|(_, e)| atom(e.a).element == "S")
        };
        for (i, b) in core() {
            for (j, d) in core().filter(|(j, d)| *j < i && d.a != b.a && d.b != b.b) {
                let (p, q) = (atom(b.a).position, atom(b.b).position);
                let (r, s) = (atom(d.a).position, atom(d.b).position);
                if in_order(p, q, r) != in_order(p, q, s) && in_order(r, s, p) != in_order(r, s, q)
                {
                    let over = crate::crossings::bond_over(&doc, i, 0.5, j, 0.5);
                    front.push(if over { b.b } else { d.b });
                }
            }
        }
        assert_eq!(front.len(), 2);
        assert_eq!(front[0], front[1], "{text}");
    }
    Ok(())
}

#[tokio::test]
async fn a_cyanide_between_metals_is_not_two_terminal_ligands() -> anyhow::Result<()> {
    let co = "(<-[C-]#[O+])".repeat(4);
    for direct in [false, true] {
        let link = if direct { "" } else { "." };
        let text = format!("[Mn]1{co}{link}[Mn]{co}<-[C-]#N->1");
        let doc = imported(&text).await?;
        let score = super::super::quality::measure(&doc);
        assert!(score.clear(), "{text} {score:?}");
        let metals: Vec<_> = doc.atoms.iter().filter(|a| a.element == "Mn").collect();
        assert_eq!(
            doc.bond_between(metals[0].id, metals[1].id).is_some(),
            direct
        );
        let donor = doc
            .atoms
            .iter()
            .find(|a| {
                a.element == "C"
                    && doc.bonds.iter().any(|b| {
                        b.order == 3
                            && ((b.a == a.id && doc.atom(b.b).unwrap().element == "N")
                                || (b.b == a.id && doc.atom(b.a).unwrap().element == "N"))
                    })
            })
            .unwrap();
        assert_eq!(donor.charge, -1);
        assert!(!donor.display.hide_charge);
        assert_eq!(
            donor.display.carbons,
            Some(crate::atom_labels::Carbons::All)
        );
    }
    Ok(())
}

#[tokio::test]
async fn chain_and_cycle_sizes_follow_the_bridges_without_adding_metal_bonds() -> anyhow::Result<()>
{
    // Use the same test for a path and a closed ring. Change both the
    // terminal ligands and the bridge count without changing the rule.
    for n in 3..=7 {
        for cycle in [false, true] {
            let mut text = String::from(if cycle { "[Fe]1(<-N)" } else { "[Fe](<-N)" });
            for i in 1..n {
                text.push_str(if i % 2 == 1 {
                    "<-[Cl-]->[Co](<-N)(<-[Br-])"
                } else {
                    "<-[H-]->[Fe](<-N)"
                });
            }
            if cycle {
                text.push_str("<-[H-]->1");
            }
            let doc = imported(&text).await?;
            assert!(doc.bonds.iter().all(|b| b.is_dative()), "{text}");
            let score = super::super::quality::measure(&doc);
            assert!(score.clear(), "{text} {score:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn branched_core_with_unequal_terminal_groups_keeps_its_links() -> anyhow::Result<()> {
    let text = "[Ni]([Pt]<-[C-]#[O+])([Fe](<-P(C)(C)C)<-[Cl-])([Co](<-[Cl-])<-[Br-])<-[Br-]";
    let mut doc = imported(text).await?;
    let bonds = doc.bonds.clone();
    assert!(super::super::layout(&mut doc, None));
    assert_eq!(doc.bonds, bonds);
    let score = super::super::quality::measure(&doc);
    assert!(score.clear(), "{score:?}");
    Ok(())
}

#[tokio::test]
async fn a_complete_eight_membered_dianion_is_one_site() -> anyhow::Result<()> {
    let mut doc =
        imported("[Y+3]1234567(<-c8c->1c->2[cH-]->3c->4c->5[cH-]->6c->78)<-[Cl-]").await?;
    let contacts = crate::scene::pi_contacts(&doc);
    let [face] = contacts.as_slice() else {
        panic!("expected one face")
    };
    assert_eq!(face.donors.len(), 8);
    assert_eq!(face.dative_bonds.len(), 8);
    assert_eq!(
        doc.atoms.iter().filter(|a| a.display.hide_charge).count(),
        4
    );
    assert_eq!(doc.atoms.iter().map(|a| a.charge).sum::<i32>(), 0);
    let cleaned =
        crate::engine::native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?.document;
    for trial in [&doc, &cleaned] {
        let max = trial
            .bonds
            .iter()
            .filter(|b| face.donors.contains(&b.a) && face.donors.contains(&b.b))
            .map(|b| {
                trial
                    .atom(b.a)
                    .unwrap()
                    .position
                    .distance(trial.atom(b.b).unwrap().position)
            })
            .fold(0., f32::max);
        assert!(
            (max / trial.drawing_style.bond_length_world - 1.).abs() < 0.03,
            "{max}"
        );
    }
    doc.bonds.remove(face.dative_bonds[0]);
    assert!(crate::scene::pi_contacts(&doc).is_empty());
    Ok(())
}

#[tokio::test]
async fn capped_paths_and_repeated_bridges_leave_room_for_the_interior() -> anyhow::Result<()> {
    for text in [
        "[Fe]1(<-[Cl-])[Fe]2(<-[Cl-])[Fe](<-[Cl-])<-[S-2]->1->2",
        "[Re]124(<-[Cl-])<-[H-]->[Re]3(<-[Cl-])(<-[H-]->1)<-[H-]->[Re](<-[Cl-])(<-[H-]->3)(<-[H-]->2)<-[H-]->4",
        "[Co]1(<-[Cl-])[Co](<-[Cl-])<-[S-2]->1(->[Co]2<-[Cl-])->[Co]2<-[Cl-]",
        "[Fe]12(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])[Fe](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[S-](C)->1)<-[S-](C)->2",
        "[Ru+2]123456(<-c7c->1c->2c->3c->4c->57)(<-[Cl-])<-[Cl-]->[Ru+2]12345(<-c7c->1c->2c->3c->4c->57)(<-[Cl-])<-[Cl-]->6",
        "[Cu+2]1234(<-O).O->[Cu+2](<-O=C(C)[O-]->1)(<-O=C(C)[O-]->2)(<-O=C(C)[O-]->3)<-O=C(C)[O-]->4",
        "O=[Mo]12(<-[Cl-])[Mo](=O)(<-[Cl-])(<-[O-2]->1)<-[O-2]->2",
        "[Rh]123([Rh]45(<-[C-]->1#[O+])(<-[C-]->2#[O+])[Rh]16([Rh]3(<-[C-]->1#[O+])<-[C-]->6#[O+])<-[Cl-]->4)<-[Cl-]->5",
        "[Pd]12(<-C=C->1)(<-[C-]#[O+])<-[Cl-]->[Rh]1(<-C=C->1)(<-[C-]#[O+])<-[Cl-]->2",
    ] {
        let doc = imported(text).await?;
        let score = super::super::quality::measure(&doc);
        assert!(score.readable(), "{text} {score:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_bridge_cannot_disappear_into_a_straight_metal_bond() -> anyhow::Result<()> {
    for text in [
        "[Re](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])CC[Re](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
        "[Co+2](<-N)<-[O-][O-]->[Co+2]<-N",
        "[Pt](<-[Cl-])C=C[Pt]<-[Cl-]",
        "[Pt](<-[Cl-])CCC[Pt]<-[Cl-]",
        "[Co](Cl)<-NCCN->[Co]Cl",
    ] {
        let doc = imported(text).await?;
        let metals: Vec<_> = doc
            .atoms
            .iter()
            .filter(|a| crate::joining::coordination_metal(a))
            .collect();
        assert_eq!(metals.len(), 2);
        assert!(doc.bond_between(metals[0].id, metals[1].id).is_none());
        let score = super::super::quality::measure(&doc);
        assert!(score.clear(), "{text} {score:?}");
        if text.contains("CC[Re]") || text.contains("C=C[Pt]") || text.contains("[O-][O-]") {
            let middle = doc
                .bonds
                .iter()
                .find(|b| {
                    (1..=2).contains(&b.order)
                        && [b.a, b.b]
                            .iter()
                            .all(|&id| !crate::joining::coordination_metal(doc.atom(id).unwrap()))
                })
                .unwrap();
            let mut flattened = doc.clone();
            for (id, f) in [(middle.a, 0.33), (middle.b, 0.67)] {
                let a = doc.atom(id).unwrap();
                assert!(
                    crate::graphics::segment_distance(
                        a.position,
                        metals[0].position,
                        metals[1].position
                    ) > 0.45 * doc.drawing_style.bond_length_world
                );
                flattened.atom_mut(id).unwrap().position =
                    metals[0].position.lerp(metals[1].position, f);
            }
            if doc.atom(middle.a).unwrap().element == "C" {
                assert!(!super::super::quality::measure(&flattened).readable());
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn carbons_at_ambiguous_bridge_sites_keep_a_label() -> anyhow::Result<()> {
    for text in [
        "[Pt](<-[Cl-])C[Pt]<-[Cl-]",
        "[Cu+](<-[Cl-])<-[N-]=C=S->[Cu+]<-[Cl-]",
        "[Cu+](<-[Cl-])<-[N-]=C=O->[Cu+]<-[Cl-]",
        "[Cu+](<-[Cl-])<-S=C=[N-]->[Cu+]<-[Cl-]",
        "[O+]#[C-]->[Ru]1234(<-[C-]#[O+])<-[C-4]5678->[Ru]9%10%11(<-[C-]#[O+])(<-[C-]#[O+])[Ru]<-51%12(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])[Ru]<-629(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])[Ru]<-73%10(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])[Ru]<-84%11%12(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
    ] {
        let doc = imported(text).await?;
        let c = doc
            .atoms
            .iter()
            .find(|a| a.element == "C" && a.charge != -1)
            .unwrap();
        assert!(crate::atom_labels::visible(c, &doc), "{text}");
        if text.contains("C[Pt]") {
            assert_eq!(c.label_h, 2);
        }
        let score = super::super::quality::measure(&doc);
        assert!(score.readable(), "{text} {score:?}");
    }
    Ok(())
}

#[tokio::test]
async fn each_linker_and_chelate_moves_as_a_whole() -> anyhow::Result<()> {
    for text in [
        "[Au+](<-[Cl-])<-P(c1ccccc1)(c1ccccc1)CP(c1ccccc1)(c1ccccc1)->[Au+]<-[Cl-]",
        "[Ag+](<-[Cl-])<-n1ccn(->[Ag+]<-[Cl-])cc1",
        "[Ag+](<-[Cl-])<-n1ccc(-c2ccn(->[Ag+]<-[Cl-])cc2)cc1",
        "[Ni]1(Cl)<-NCCN->[Ni](Cl)<-NCCN->1",
        "[Cu+](<-N)<-[O-]C(=O)C(=O)[O-]->[Cu+]<-N",
        "[Cu+2]12(<-NCCN->1)(<-[Cl-])<-[Cl-]->[Cu+2]1(<-NCCN->1)(<-[Cl-])<-[Cl-]->2",
        "[Cu+2]12(<-n3ccccc3-c3ccccn->13)(<-[Cl-])<-[Cl-]->[Cu+2]1(<-n3ccccc3-c3ccccn->13)(<-[Cl-])<-[Cl-]->2",
        "[Cu+2]12(<-O=C(C)C=C(C)[O-]->1)<-[Cl-]->[Cu+2]1(<-O=C(C)C=C(C)[O-]->1)<-[Cl-]->2",
    ] {
        let doc = imported(text).await?;
        let score = super::super::quality::measure(&doc);
        assert!(score.clear(), "{text} {score:?}");
        for b in &doc.bonds {
            let a = doc.atom(b.a).unwrap();
            let c = doc.atom(b.b).unwrap();
            if !crate::joining::coordination_metal(a) && !crate::joining::coordination_metal(c) {
                let length = a.position.distance(c.position) / doc.drawing_style.bond_length_world;
                assert!((0.79..1.6).contains(&length), "{text} {length}");
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn acetate_substituents_face_out_on_both_sides_and_around_cycles() -> anyhow::Result<()> {
    for text in [
        "[Cu+2]12(<-[Cl-]).[Cu+2](<-[Cl-])(<-O=C(C)[O-]->1)<-O=C(C)[O-]->2",
        "[Cu+2]12(<-[Cl-]).[Cu+2](<-[Cl-])(<-O=C(C)[O-]->1)<-[O-]C(C)=O->2",
        "[Cu+]1<-O=C(C)[O-]->[Cu+]<-O=C(C)[O-]->[Cu+]<-O=C(C)[O-]->1",
    ] {
        let doc = imported(text).await?;
        let mut center = crate::document::Point::default();
        let mut count = 0;
        for a in doc.atoms.iter().filter(|a| a.element == "Cu") {
            count += 1;
            center = center.lerp(a.position, 1. / count as f32);
        }
        let mut arms = 0;
        for bond in &doc.bonds {
            let a = doc.atom(bond.a).unwrap();
            let b = doc.atom(bond.b).unwrap();
            if a.element == "C" && b.element == "C" {
                let (methyl, carbon) = if a.label_h == 3 { (a, b) } else { (b, a) };
                assert_eq!(methyl.label_h, 3);
                assert!(
                    methyl.position.distance(center) > carbon.position.distance(center),
                    "{text}"
                );
                arms += 1;
            }
        }
        assert_eq!(arms, count);
    }
    Ok(())
}

#[tokio::test]
async fn layered_bridges_clear_the_inner_ligands() -> anyhow::Result<()> {
    // The same acetate triangle with and without direct metal bonds,
    // stacked benzoates and two-sided phosphines.
    for text in [
        "[Pd+2]123<-O=C(C)[O-]->[Pd+2]4(<-[O-]C(=O->1)C)<-O=C(C)[O-]->[Pd+2](<-[O-]C(=O->4)C)(<-O=C(C)[O-]->2)<-O=C(C)[O-]->3",
        "[Pd+2]12345<-O=C(C)[O-]->[Pd+2]167(<-[O-]C(=O->2)C)<-O=C(C)[O-]->[Pd+2]36(<-[O-]C(=O->7)C)(<-O=C(C)[O-]->4)<-O=C(C)[O-]->5",
        "[Cu+2]123(<-O=C(c4ccccc4)[O-]->[Cu+2](<-[O-]C(=O->1)c1ccccc1)(<-[O-]C(=O->2)c1ccccc1)(<-[O-]C(=O->3)c1ccccc1)<-[Cl-])<-[Cl-]",
        "[Pd+2]123<-P(C)(C)CP(->[Pd+2]4(<-P(CP->1(C)C)(C)C)<-P(C)(C)CP(->[Pd+2](<-P(CP->4(C)C)(C)C)(<-P(C)(C)CP->2(C)C)<-P(C)(C)CP->3(C)C)(C)C)(C)C",
    ] {
        let doc = imported(text).await?;
        let score = super::super::quality::measure(&doc);
        assert!(score.clear(), "{text} {score:?}");
    }
    Ok(())
}

#[tokio::test]
async fn bridges_clear_both_their_own_contacts_and_the_neighbouring_edges() -> anyhow::Result<()> {
    // Four two-sided linkers, diamines of two spans, a second inward
    // layer on a triangle, and inward phenyls surrounding a cap.
    for text in [
        "[Cu+2]123<-P(c4ccccc4)(c4ccccc4)CP(->[Cu+2](<-P(CP->1(c1ccccc1)c1ccccc1)(c1ccccc1)c1ccccc1)(<-P(CP->2(c1ccccc1)c1ccccc1)(c1ccccc1)c1ccccc1)<-P(CP->3(c1ccccc1)c1ccccc1)(c1ccccc1)c1ccccc1)(c1ccccc1)c1ccccc1",
        "[Pd+2]123<-NCCCN->[Pd+2]4(<-NCCCN->1)<-NCCCN->[Pd+2](<-NCCCN->4)(<-NCCCN->2)<-NCCCN->3",
        "[Pd+2]123<-NCCCCCN->[Pd+2]4(<-NCCCCCN->1)<-NCCCCCN->[Pd+2](<-NCCCCCN->4)(<-NCCCCCN->2)<-NCCCCCN->3",
        "[Pd+2]1234567<-O=C(C)[O-]->[Pd+2]89%10(<-[O-]C(=O->1)C)(<-[O-]C(=O->2)C)(<-[O-]C(=O->3)C)<-O=C(C)[O-]->[Pd+2](<-[O-]C(=O->8)C)(<-[O-]C(=O->9)C)(<-[O-]C(=O->%10)C)(<-O=C(C)[O-]->4)(<-O=C(C)[O-]->5)(<-O=C(C)[O-]->6)<-O=C(C)[O-]->7",
        "[Pd+2]12<-P(c3ccccc3)(c3ccccc3)CP(->[Pd+2]3<-P(c4ccccc4)(c4ccccc4)CP(->[Pd+2](<-P(c4ccccc4)(c4ccccc4)CP->1(c1ccccc1)c1ccccc1)<-[Cl-]->2->3)(c1ccccc1)c1ccccc1)(c1ccccc1)c1ccccc1",
    ] {
        let doc = imported(text).await?;
        let score = super::super::quality::measure(&doc);
        assert!(score.clear(), "{text} {score:?}");
    }
    Ok(())
}

#[tokio::test]
async fn paired_bridges_clear_inner_branches_without_overstretching_contacts() -> anyhow::Result<()>
{
    // A diphosphine with acetate, two bulky benzoates, then a
    // narrow and a wide benzoate that reach equally far outward.
    for (text, limit) in [
        (
            "[Pd+2]123<-P(CC)(CC)CP(->[Pd+2]4(<-[O-]C(=O->1)C)<-P(CC)(CC)CP(->[Pd+2](<-[O-]C(=O->4)C)(<-P(CC)(CC)CP->2(CC)CC)<-O=C(C)[O-]->3)(CC)CC)(CC)CC",
            6.,
        ),
        (
            "[Cu+2]123<-O=C(c4cc(C)cc(C)c4)[O-]->[Cu+2]4(<-[O-]C(=O->1)c1cc(C)cc(C)c1)<-O=C(c1cc(C)cc(C)c1)[O-]->[Cu+2]1(<-[O-]C(=O->4)c4cc(C)cc(C)c4)<-O=C(c4cc(C)cc(C)c4)[O-]->[Cu+2](<-[O-]C(=O->1)c1cc(C)cc(C)c1)(<-O=C(c1cc(C)cc(C)c1)[O-]->2)<-O=C(c1cc(C)cc(C)c1)[O-]->3",
            8.,
        ),
        (
            "[Cu+2]123<-O=C(c4ccccc4)[O-]->[Cu+2]4(<-[O-]C(=O->1)c1cc(C)ccc1)<-O=C(c1ccccc1)[O-]->[Cu+2]1(<-[O-]C(=O->4)c4cc(C)ccc4)<-O=C(c4ccccc4)[O-]->[Cu+2](<-[O-]C(=O->1)c1cc(C)ccc1)(<-O=C(c1ccccc1)[O-]->2)<-O=C(c1cc(C)ccc1)[O-]->3",
            5.,
        ),
    ] {
        let doc = imported(text).await?;
        let score = super::super::quality::measure(&doc);
        assert!(score.clear(), "{text} {score:?}");
        for contact in doc.bonds.iter().filter(|b| b.is_dative()) {
            let a = doc.atom(contact.a).unwrap().position;
            let b = doc.atom(contact.b).unwrap().position;
            let span = a.distance(b) / doc.drawing_style.bond_length_world;
            assert!(span < limit, "{text} contact spans {span} bond lengths");
        }
    }
    Ok(())
}

#[tokio::test]
async fn equivalent_edges_keep_the_same_bridge_order_after_rotation() -> anyhow::Result<()> {
    // Each edge of this triangle has two diphosphines and one acetate.
    // All six Pd–O contacts should land in the same layer.
    let doc = imported("[Pd+2]12345<-P(C)(C)CP(->[Pd+2]67(<-P(CP->1(C)C)(C)C)(<-[O-]C(=O->2)C)<-P(C)(C)CP(->[Pd+2](<-P(CP->6(C)C)(C)C)(<-[O-]C(=O->7)C)(<-P(C)(C)CP->3(C)C)(<-P(C)(C)CP->4(C)C)<-O=C(C)[O-]->5)(C)C)(C)C").await?;
    let spans: Vec<_> = doc
        .bonds
        .iter()
        .filter(|b| b.is_dative())
        .filter_map(|b| {
            let donor = doc.atom(b.a).unwrap();
            (donor.element == "O").then(|| donor.position.distance(doc.atom(b.b).unwrap().position))
        })
        .collect();
    assert_eq!(spans.len(), 6);
    let tolerance = 0.01 * doc.drawing_style.bond_length_world;
    assert!(
        spans.iter().all(|s| (s - spans[0]).abs() < tolerance),
        "{spans:?}"
    );
    // The last methyl in this input lies beyond the first 24 arms.
    assert_methyl_clearance(&doc, 24);
    Ok(())
}

#[tokio::test]
async fn a_methyl_bond_stays_visibly_separate_from_the_metal_contact() -> anyhow::Result<()> {
    let doc = imported("[Au+](<-[Cl-])<-P(C)(C)CP(C)(C)->[Au+]<-[Cl-]").await?;
    assert_methyl_clearance(&doc, 4);
    Ok(())
}

fn assert_methyl_clearance(doc: &Document, expected: usize) {
    let mut methyls = 0;
    for contact in doc.bonds.iter().filter(|b| b.is_dative()) {
        let a = doc.atom(contact.a).unwrap().position;
        let b = doc.atom(contact.b).unwrap().position;
        for atom in &doc.atoms {
            if atom.element == "C"
                && atom.label_h == 3
                && doc.bond_between(contact.a, atom.id).is_some()
            {
                let gap = crate::graphics::segment_distance(atom.position, a, b);
                assert!(gap > 0.65 * doc.drawing_style.bond_length_world);
                methyls += 1;
            }
        }
    }
    assert_eq!(methyls, expected);
}

#[tokio::test]
async fn mirrored_bridges_keep_the_configuration_shown_by_the_wedges() -> anyhow::Result<()> {
    for text in [
        "[Cu+2]1(<-[O-]C(=O->[Cu+2](<-[O-]C(=O->1)[C@@H](O)C)<-[Cl-])[C@@H](O)C)<-[Cl-]",
        "[Pd+2]123<-O=C([C@@H](O)C)[O-]->[Pd+2]4(<-[O-]C(=O->1)[C@@H](O)C)<-O=C([C@@H](O)C)[O-]->[Pd+2](<-[O-]C(=O->4)[C@@H](O)C)(<-O=C([C@@H](O)C)[O-]->2)<-O=C([C@@H](O)C)[O-]->3",
    ] {
        let doc = imported(text).await?;
        let cleaned =
            crate::engine::native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?
                .document;
        let source = smiles::read(text)?.prepared.state;
        let expected = smiles::write::write(&source, Default::default())?.text;
        for mut visible in [doc, cleaned] {
            // Recover each lactate centre from its wedge and coordinates.
            // The stored winding could conceal a reflected projection.
            for atom in &mut visible.atoms {
                atom.stereo = None;
            }
            let drawn = molecular::prepare(&visible)?;
            assert_eq!(
                smiles::write::write(&drawn.state, Default::default())?.text,
                expected
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn substituted_pi_chains_and_dienes_keep_their_contact_groups() -> anyhow::Result<()> {
    for (text, groups) in [
        ("[Cl-]->[Pd+2]12<-[CH-](c3ccccc3)C->1=C->2c3ccccc3", vec![3]),
        ("[Cl-]->[Pd+2]12<-[CH-](C)C->1=C->2C", vec![3]),
        (
            "[Fe]123(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-C(c4ccccc4)=C->1C->2=C->3c4ccccc4",
            vec![4],
        ),
        (
            "[Pd+2]123(<-[CH-](C)C->1=C->2C)<-[Cl-]->[Pd+2]12(<-[CH-](C)C->1=C->2C)<-[Cl-]->3",
            vec![3, 3],
        ),
        ("[Cl-]->[Pd+2]12<-[CH-](C(=O)C)C->1=C->2C", vec![3]),
        (
            "[Ir+]1234(<-[O-](C)->[Ir+]567(<-[O-](C)->1)<-[CH]1=[CH]->5CC[CH]->6=[CH]->7CC1)<-[CH]1=[CH]->2CC[CH]->3=[CH]->4CC1",
            vec![2, 2, 2, 2],
        ),
        (
            "[Ir+]1234(<-[S-](CC)->[Ir+]567(<-[S-](CC)->1)<-[CH]1=[CH]->5CC[CH]->6=[CH]->7CC1)<-[CH]1=[CH]->2CC[CH]->3=[CH]->4CC1",
            vec![2, 2, 2, 2],
        ),
        (
            "[Ir+]1234(<-[S-](c8ccccc8)->[Ir+]567(<-[S-](c8ccccc8)->1)<-[CH]1=[CH]->5CC[CH]->6=[CH]->7CC1)<-[CH]1=[CH]->2CC[CH]->3=[CH]->4CC1",
            vec![2, 2, 2, 2],
        ),
    ] {
        let doc = imported(text).await?;
        assert_eq!(
            crate::scene::grouped_contacts(&doc)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            groups,
            "{text}"
        );
        assert!(
            doc.atoms
                .iter()
                .all(|a| a.charge == 0 || a.display.hide_charge),
            "{text}"
        );
        let score = super::super::quality::measure(&doc);
        assert!(score.clear(), "{text} {score:?}");
    }
    Ok(())
}
