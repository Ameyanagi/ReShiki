use super::{Preparation, Request, molecular, prepare, smiles};
use crate::{cleanup, document::Document, engine::native_cleanup, scene};

const BRIDGED_ZN: &str = "CN12->[Zn+2]34(<-[Cl-])(<-[Cl-])<-N5(C)CCN->3(CC1)CCN->4(CC2)CC5";
const BRIDGED_CD: &str = "[Cl-]->[Cd+2]123(<-[Cl-])<-N4CCCN->15CCN->2CCCN->3(CC4)CC5";
const CROWN: &str = "[Cl-]->[Sc+3]1234(<-[Cl-])<-O5CCOCCO->1CCO->2CCO->3CCO->4CC5";
const FUSED_CROWN: &str = "CC1=N2->[Cd+2]3456(<-[Br-])<-N(=C(C)c7cccc1n->37)CCS->4CCS->5CCS->6CC2";
const METHYL_TACN: &str = "CN12->[Sc+3]3(<-[Cl-])(<-[Cl-])(<-[Cl-])<-N(C)(CC1)CCN->3(C)CC2";
const CHARGED_TACN: &str = "[Cl-]->[Co+3]12<-N3(C)CCN->1(C)CCN->2(C)CC3";
const LARGER_TRIAMINE: &str = "[Br-]->[Cr+3]12(<-[Cl-])<-N3(C)CCCN->1(C)CCCN->2(C)CCC3";
const UNEVEN_TRIAMINE: &str = "[Br-]->[Cr+3]12(<-[Cl-])(<-[F-])<-N3(C)CCN->1(C)CCN->2(C)CCCCCCCC3";
const ORTHO_PHOSPHINES: &str =
    "O=Cc1ccccc1P(c1ccccc1)(c1ccccc1)->[Pd+2](<-[Cl-])(<-[Cl-])<-P(c1ccccc1)(c1ccccc1)c1ccccc1C=O";
const METHYL_TREN: &str = "CN1(C)CCN23CCN(C)(C)->[Cr+2]<-1<-2(<-[Cl-])<-N(C)(C)CC3";
const EN: &str = "[Co+3]123(<-NCCN->1)(<-NCCN->2)<-NCCN->3";
const AMMINE: &str = "[Co+3](<-N)(<-N)(<-N)(<-N)(<-N)<-N";
const FERROCENE: &str = "[Fe+2]12345678(<-[cH-]9c->1c->2c->3c->49)<-[cH-]1c->5c->6c->7c->81";
const PYRROLIDE: &str =
    "C[N-](C)->[Zr+4]1234(<-[I-])(<-[I-])<-c5c->1c->2(-c1ccccc1)[n-]->3c->45-c1ccccc1";
const FE_ACAC3: &str =
    "[Fe+3]123(<-O=C(C)C=C(C)[O-]->1)(<-O=C(C)C=C(C)[O-]->2)<-O=C(C)C=C(C)[O-]->3";

pub(super) fn imported(text: &str) -> anyhow::Result<Document> {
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
    assert_eq!(arrowheads(doc), 0);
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
fn paired_counterion_clears_ammonium_label_beside_a_complex() -> anyhow::Result<()> {
    for text in [
        "CC[NH3+].[Br-]".to_owned(),
        format!("CC[NH3+].[Br-].{FERROCENE}"),
        format!("{FERROCENE}.[Br-].CC[NH3+]"),
    ] {
        let doc = imported(&text)?;
        let n = doc.atoms.iter().find(|a| a.element == "N").unwrap();
        let br = doc.atoms.iter().find(|a| a.element == "Br").unwrap();
        assert_eq!((n.charge, br.charge), (1, -1));
        assert!(!n.display.hide_charge && !br.display.hide_charge);
        let ammonium = scene::participant_label_ink_boxes(&doc, &[n.id]);
        let bromide = scene::participant_label_ink_boxes(&doc, &[br.id]);
        assert!(!ammonium.is_empty() && !bromide.is_empty());
        for (lo, hi) in ammonium {
            for (a, b) in &bromide {
                assert!(
                    hi.x <= a.x || b.x <= lo.x || hi.y <= a.y || b.y <= lo.y,
                    "overlapping ammonium and bromide labels for {text}"
                );
            }
        }
    }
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

pub(super) fn check_cp_lines(doc: &Document, count: usize) {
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
fn acac_chelate_rings_and_methyls_match_under_threefold_rotation() -> anyhow::Result<()> {
    let reversed = FE_ACAC3.replacen("O=C(C)C=C(C)[O-]", "[O-]C(C)=CC(C)=O", 1);
    for text in [FE_ACAC3, &reversed] {
        let doc = imported(text)?;
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?.document;
        for atom in &doc.atoms {
            let after = cleaned.atom(atom.id).unwrap();
            assert!(
                atom.position.distance(after.position) < 0.01,
                "cleanup moved atom {}",
                atom.id
            );
        }
        for drawing in [&doc, &cleaned] {
            let fe = drawing.atoms.iter().find(|a| a.element == "Fe").unwrap();
            let length = drawing.drawing_style.bond_length_world;
            assert_eq!(drawing.atoms.iter().filter(|a| a.label_h == 3).count(), 6);
            for atom in &drawing.atoms {
                let rotated = atom.position.turned(fe.position, 120.);
                assert!(
                    drawing.atoms.iter().any(|other| {
                        other.element == atom.element
                            && other.charge == atom.charge
                            && other.label_h == atom.label_h
                            && other.position.distance(rotated) < 0.01 * length
                    }),
                    "no rotated counterpart for {atom:?}"
                );
                if atom.label_h == 3 {
                    assert!(atom.position.distance(fe.position) > 3. * length);
                }
            }
            for bond in &drawing.bonds {
                let a = drawing.atom(bond.a).unwrap();
                let b = drawing.atom(bond.b).unwrap();
                if bond.is_dative() {
                    assert_eq!((a.element.as_str(), b.id), ("O", fe.id));
                } else {
                    assert!((a.position.distance(b.position) - length).abs() < 0.01 * length);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn dative_arrows_are_independent_of_charge_labels_and_survive_cleanup() -> anyhow::Result<()> {
    for (text, arrows, hidden) in [(FE_ACAC3, 6, 4), (EN, 6, 0), (FERROCENE, 0, 3)] {
        let mut request = Request::import_smiles(text);
        request.drawing_options = Some(molecular::DrawingOptions {
            dative_arrows: true,
            ..Default::default()
        });
        let Preparation::Complete(import) = prepare(request)? else {
            anyhow::bail!("expected a molecular drawing");
        };
        let doc = import.document;
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?.document;
        for drawing in [&doc, &cleaned] {
            assert_eq!(arrowheads(drawing), arrows);
            assert_eq!(
                drawing
                    .atoms
                    .iter()
                    .filter(|a| a.display.hide_charge)
                    .count(),
                hidden
            );
        }
    }
    Ok(())
}

#[test]
fn neutral_complex_charge_labels_are_an_editable_import_default() -> anyhow::Result<()> {
    let charges = |doc: &Document| {
        scene::primitives(doc)
            .into_iter()
            .filter(
                |p| matches!(p, scene::Primitive::Text { text, .. } if matches!(text.as_str(), "−" | "2+" | "3+")),
            )
            .count()
    };
    for (text, count) in [(FERROCENE, 3), (FE_ACAC3, 4)] {
        let doc = imported(text)?;
        assert_eq!(charges(&doc), 0);
        assert_eq!(arrowheads(&doc), 0);
        let mut reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
        assert_eq!(
            reopened
                .atoms
                .iter()
                .filter(|a| a.display.hide_charge)
                .count(),
            count
        );
        assert_eq!(charges(&reopened), 0);
        for a in &mut reopened.atoms {
            a.display.hide_charge = false;
        }
        assert_eq!(charges(&reopened), count);
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", reopened))?.document;
        assert_eq!(charges(&cleaned), count);
        assert_eq!(arrowheads(&cleaned), 0);
    }
    Ok(())
}

#[test]
fn coordination_styles_and_unspecified_alkenes_survive_editable_exchange() -> anyhow::Result<()> {
    use crate::exchange::{drawing, from_cdx, to_cdx};
    use smiles::write::write;

    for (text, expected, contacts, alkenes) in [
        (FERROCENE, &[-1, -1, 2][..], 10, 0),
        (FE_ACAC3, &[-1, -1, -1, 3][..], 6, 3),
        (
            "[Cu+2]12(<-O=C(C)C=C(C)[O-]->1)<-O=C(C)C=C(C)[O-]->2",
            &[-1, -1, 2][..],
            4,
            2,
        ),
    ] {
        let doc = imported(text)?;
        let smiles = write(&molecular::prepare(&doc)?.state, Default::default())?.text;
        let request = Request::molecule("export", doc.clone());
        let xml = drawing::write(&doc, (&request).into())?;
        let (clipboard, notices) = drawing::write_clipboard(&doc)?;
        assert!(notices.iter().all(|n| !n.contains("hidden charge")));
        let binary = to_cdx(&clipboard).map_err(anyhow::Error::msg)?;
        for input in [xml, from_cdx(&binary).map_err(anyhow::Error::msg)?] {
            let imported = crate::chemistry::cdxml::import_cdxml(&input)?;
            let reopened = imported.document;
            assert_eq!(
                write(&imported.molecule.state, Default::default())?.text,
                smiles
            );
            assert_eq!(
                write(&molecular::prepare(&reopened)?.state, Default::default())?.text,
                smiles
            );
            let unspecified = reopened.bonds.iter().filter(|b| b.stereo_authoritative);
            assert_eq!(unspecified.clone().count(), alkenes);
            for bond in unspecified {
                assert!(bond.order == 2 && bond.stereo.is_none() && bond.stereo_atoms.is_empty());
            }
            let mut charges: Vec<_> = reopened
                .atoms
                .iter()
                .filter(|a| a.charge != 0)
                .map(|a| {
                    assert!(a.display.hide_charge, "{}", a.element);
                    a.charge
                })
                .collect();
            charges.sort_unstable();
            assert_eq!(charges, expected);
            assert_eq!(arrowheads(&reopened), 0);
            assert_eq!(
                reopened.bonds.iter().filter(|b| b.is_dative()).count(),
                contacts
            );
        }
    }
    Ok(())
}

#[test]
fn ferrocene_centroid_lines_keep_their_crossing_order_in_cdxml_and_cdx() -> anyhow::Result<()> {
    use crate::exchange::{drawing, from_cdx, to_cdx};
    use crate::{document::Point, palette::Color, ring_fills};

    let check = |doc: &Document, expected: usize| {
        let starts = scene::contact_starts(doc);
        assert_eq!(starts.len(), 10);
        // A continuous stroke runs from the ring centroid past the ellipse
        // and the pentagon to the Fe label. A line behind the ring is split.
        let continuous = |a: Point, b: Point| {
            a.distance(b) > doc.drawing_style.bond_length_world
                && starts
                    .values()
                    .any(|p| p.distance(a).min(p.distance(b)) < 0.001)
        };
        let lines = scene::vector_primitives(doc)
            .iter()
            .filter(|p| match p {
                scene::Primitive::Line(a, b, _) => continuous(*a, *b),
                scene::Primitive::Polyline {
                    points,
                    closed: false,
                    ..
                } if points.len() == 2 => continuous(points[0], points[1]),
                _ => false,
            })
            .count();
        assert_eq!(lines, expected);
    };
    let original = imported(FERROCENE)?;
    for (layer, fill, crossing_depth, expected) in [
        (0, false, None, 2),
        (0, true, None, 2),
        (-2, false, None, 0),
        (-1, false, None, 0),
        (2, false, None, 2),
        (0, false, Some(5.), 1),
        (0, false, Some(-5.), 2),
    ] {
        let mut doc = original.clone();
        for bond in doc.bonds.iter_mut().filter(|b| b.is_dative()) {
            bond.z_order = layer;
        }
        if fill {
            let ring = scene::grouped_cp_rings(&doc).next().unwrap().ring;
            assert_eq!(
                ring_fills::apply(&mut doc, &ring, Some(Color::Custom([220, 230, 240]))),
                1
            );
        }
        if let Some(depth) = crossing_depth {
            // An unrelated bond across just the upper line can pass in front
            // of or behind it even when both are on the default layer.
            let fe = doc
                .atoms
                .iter()
                .find(|a| a.element == "Fe")
                .unwrap()
                .position;
            let a = doc.add_atom("C", fe.offset(-42., -25.));
            let b = doc.add_atom("C", fe.offset(42., -25.));
            doc.atom_mut(a).unwrap().depth = depth;
            doc.atom_mut(b).unwrap().depth = depth;
            doc.add_bond(a, b, 1, "plain");
        }
        check(&doc, expected);
        let xml = drawing::write(&doc, Default::default())?;
        // Neither a ring nor the extra bond crosses a real donor edge.
        // A centroid contact has no single bond ID to refer to.
        assert!(!xml.contains("CrossingBonds"));
        let cdx = to_cdx(&xml).map_err(anyhow::Error::msg)?;
        for input in [xml, from_cdx(&cdx).map_err(anyhow::Error::msg)?] {
            let reopened = crate::chemistry::cdxml::import_cdxml(&input)?.document;
            check(&reopened, expected);
            for contact in reopened.bonds.iter().filter(|b| b.is_dative()) {
                assert!(
                    reopened
                        .bonds
                        .iter()
                        .all(|b| b.is_dative() || b.z_order != contact.z_order)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn hidden_metallocene_labels_remain_exportable_after_edits() -> anyhow::Result<()> {
    use crate::exchange::drawing;
    let doc = imported(FERROCENE)?;
    let request = Request::molecule("export", doc.clone());
    // Styling a single contact separates its five donor lines on canvas.
    // The metal and ring charges are still exportable as invisible symbols.
    let mut styled = doc.clone();
    styled
        .bonds
        .iter_mut()
        .find(|b| b.is_dative())
        .unwrap()
        .display = "dashed".into();
    assert_eq!(scene::contact_starts(&styled).len(), 5);
    drawing::write(&styled, (&request).into())?;
    let mut rings = doc;
    rings.bonds.retain(|b| !b.is_dative());
    rings.atoms.retain(|a| a.element == "C");
    for b in &mut rings.bonds {
        b.order = 4;
    }
    drawing::write(&rings, (&request).into())?;
    Ok(())
}

#[test]
fn charges_must_balance_within_each_complex() -> anyhow::Result<()> {
    let mixed = "[Ti+3]123456789(<-[cH-]%10c->1c->2c->3c->4%10)(<-[cH-]%11c->5c->6c->7c->8%11)<-O=C(C)C=C(C)[O-]->9";
    let anion = FE_ACAC3.replace("[Fe+3]", "[Fe+2]");
    let cation = FERROCENE.replace("[Fe+2]", "[Fe+3]");
    for (text, expected_hidden, expected_visible) in [
        // Both Cp rings and the chelate contribute to the same balance.
        (mixed.to_owned(), &[-1, -1, -1, 3][..], &[][..]),
        (
            format!("{FE_ACAC3}.{anion}.[Na+]"),
            &[-1, -1, -1, 3][..],
            &[-1, -1, -1, 1, 2][..],
        ),
        (
            format!("{FERROCENE}.{cation}.[Cl-]"),
            &[-1, -1, 2][..],
            &[-1, -1, -1, 3][..],
        ),
    ] {
        let doc = imported(&text)?;
        let mut hidden = Vec::new();
        let mut visible = Vec::new();
        for atom in doc.atoms.iter().filter(|a| a.charge != 0) {
            if atom.display.hide_charge {
                hidden.push(atom.charge);
            } else {
                visible.push(atom.charge);
            }
        }
        hidden.sort_unstable();
        visible.sort_unstable();
        assert_eq!(hidden, expected_hidden);
        assert_eq!(visible, expected_visible);
    }
    Ok(())
}

#[test]
fn only_incoming_chelate_donors_can_balance_the_metal() -> anyhow::Result<()> {
    for covalent in [false, true] {
        let mut doc = imported(FE_ACAC3)?;
        for atom in &mut doc.atoms {
            atom.display.hide_charge = false;
        }
        let bond = doc.bonds.iter_mut().find(|b| b.is_dative()).unwrap();
        if covalent {
            bond.order = 1;
            bond.display = "plain".into();
        } else {
            std::mem::swap(&mut bond.a, &mut bond.b);
        }
        super::hide_neutral_complex_charges(&mut doc);
        assert!(doc.atoms.iter().all(|a| !a.display.hide_charge));
    }
    Ok(())
}

#[test]
fn metallocene_substituent_charges_stay_visible() -> anyhow::Result<()> {
    let doc =
        imported("[Fe+2]12345678(<-[c-]9([NH3+])c->1c->2c->3c->49)<-[c-]1([O-])c->5c->6c->7c->81")?;
    for atom in doc.atoms.iter().filter(|a| a.charge != 0) {
        assert_eq!(
            atom.display.hide_charge,
            matches!(atom.element.as_str(), "Fe" | "C")
        );
    }
    Ok(())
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
    assert!(ions.atoms.iter().all(|a| !a.display.hide_charge));
    Ok(())
}

#[test]
fn substituted_and_half_sandwiches_retain_substituents_and_terminal_ligands() -> anyhow::Result<()>
{
    for (text, element, contacts, rings) in [
        (
            "[Fe+2]12345678(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)<-[c-]1(C)c->5(C)c->6(C)c->7(C)c->81C",
            "Fe",
            10,
            2,
        ),
        (
            "[Ti+4]1234(<-[cH-]5c->1c->2c->3c->45)(<-[Cl-])(<-[Cl-])<-[Cl-]",
            "Ti",
            8,
            1,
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
        assert_eq!(arrowheads(&doc), 0);
        check_cp_lines(&doc, rings);
        assert!(
            doc.atoms
                .iter()
                .filter(|a| a.charge != 0)
                .all(|a| a.display.hide_charge)
        );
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
    assert!(
        doc.atoms
            .iter()
            .all(|a| a.display.hide_charge == (a.charge != 0))
    );
    check_cp_lines(&doc, 2);
    assert_eq!(arrowheads(&doc), 0);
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
    let ph = "P(c1ccccc1)(c1ccccc1)c1ccccc1";
    let palladium = format!("[Pd](<-{ph})(<-{ph})(<-{ph})<-{ph}");
    for (text, scale) in [
        (palladium.as_str(), 2.),
        (CROWN, 1.),
        (METHYL_TACN, 1.),
        (METHYL_TACN, 2.),
        (CHARGED_TACN, 1.),
        (CHARGED_TACN, 2.),
        (LARGER_TRIAMINE, 1.),
        (LARGER_TRIAMINE, 2.),
        (UNEVEN_TRIAMINE, 1.),
        (ORTHO_PHOSPHINES, 1.),
        (BRIDGED_ZN, 1.),
        (BRIDGED_ZN, 2.),
        (BRIDGED_CD, 2.),
        (
            "O=C1CC(=O)[N-]2->[Co+3]345(<-O)<-[CH-]6CN->3(CCCN->4(CC2)C6)CC[N-]->51",
            2.,
        ),
        ("[O-2]->[Re+5]123(<-[Cl-])<-[N-]4CCN->1CCN->2CCN->3CC4", 1.),
        (
            "[Cl-]->[Co+3]123(<-[Cl-])<-N4CCCN->1CCN->2(Cc1c2ccccc2cc2ccccc12)CCCN->3CC4",
            2.,
        ),
        (FUSED_CROWN, 2.),
        (METHYL_TREN, 1.),
        (METHYL_TREN, 2.),
        ("N->[Pt](Cl)(Cl)<-N", 1.),
        ("CN1(C)CCN(C)(C)->[Ni+2]<-1(<-[Cl-])<-[Cl-]", 1.),
        (
            "[Cr](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            1.,
        ),
        ("[Pt](Cl)(Cl)(Cl)->[BH2]", 1.),
        ("CCN1C=CN(C)[C]1->[Ag+]<-[C]1N(C)C=CN1CC", 1.),
        ("[Co+3]12<-[As-]3[As-]->1[As-]->23", 2.),
        ("[Fe+2]1234<-[n-]5c->1(C)c->2(C)c->3(C)c->45C", 2.),
        (PYRROLIDE, 2.),
        // Four other ligands or two faces use the rigid fallback. A
        // grouped ring must not pick up the scale for separate spokes.
        (
            "[Zr+4]1234(<-[Cl-])(<-[Cl-])(<-[Cl-])(<-N)<-c5c->1c->2c->3[n-]->45",
            1.,
        ),
        (
            "[Zr+4]12345678(<-[Cl-])(<-[Cl-])(<-c9c->1c->2c->3[n-]->49)<-c9c->5c->6c->7[n-]->89",
            2.,
        ),
        ("[Cr+3]1234<-[S]5C->1=C->2[N]->3=C->45", 2.),
        (
            "[Co+3]12(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[As-]3[As-]->1[As-]->23",
            1.,
        ),
        (
            "[Mn+]1234(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[n-]5c->1(C)c->2(C)c->3(C)c->45C",
            1.,
        ),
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
            assert!(
                crate::engine::coordination::layout(&mut doc, None),
                "{text}"
            );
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
    let contact = n.distance(place(&doc, "Fe").1);
    assert!(contact > 70.);
    let (carbon, c) = place(&doc, "C");
    doc.atom_mut(carbon).unwrap().position = n.lerp(c, 100. / 42.);
    let doc = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
    let (fe, center) = place(&doc, "Fe");
    for bond in doc.bonds.iter().filter(|b| b.a == fe || b.b == fe) {
        let other = if bond.a == fe { bond.b } else { bond.a };
        let length = doc.atom(other).unwrap().position.distance(center);
        assert!((length - contact).abs() < 0.5, "{length}");
    }
    Ok(())
}

#[test]
fn every_oxo_pair_survives_label_clipping() -> anyhow::Result<()> {
    for text in ["O=[Os](=O)(=O)=O", "[Os](=O)(=O)(=O)=O"] {
        let imported = imported(text)?;
        let cleaned =
            native_cleanup::prepare(&Request::molecule("clean", imported.clone()))?.document;
        for drawing in [&imported, &cleaned] {
            let ink = scene::vector_primitives(drawing);
            let strokes: Vec<_> = ink
                .iter()
                .filter_map(|p| match p {
                    scene::Primitive::Line(a, b, _) => Some((*a, *b)),
                    scene::Primitive::Polyline {
                        points,
                        closed: false,
                        ..
                    } if points.len() == 2 => Some((points[0], points[1])),
                    _ => None,
                })
                .collect();
            assert_eq!(strokes.len(), 8, "{text}: {strokes:?}");
            let os = drawing
                .atoms
                .iter()
                .find(|a| a.element == "Os")
                .unwrap()
                .position;
            for o in drawing.atoms.iter().filter(|a| a.element == "O") {
                let middle = o.position.lerp(os, 0.5);
                let visible = strokes
                    .iter()
                    .filter(|&&(a, b)| {
                        a.distance(b) > 0.4 * drawing.drawing_style.bond_length_world
                            && crate::graphics::segment_distance(middle, a, b)
                                < 0.15 * drawing.drawing_style.bond_length_world
                    })
                    .count();
                assert_eq!(visible, 2, "oxygen {} lacks two visible strokes", o.id);
            }
        }
    }
    Ok(())
}

#[test]
fn coordinated_carbonyls_and_cyanides_show_carbon_and_keep_the_charge_balance() -> anyhow::Result<()>
{
    for (metal, end, n, hidden) in [
        ("[Ni]", "[O+]", 4, true),
        ("[Fe]", "[O+]", 5, true),
        ("[Au+]", "N", 2, false),
        ("[Fe+2]", "N", 6, false),
    ] {
        let arm = format!("<-[C-]#{end}");
        let text = format!("{metal}{}{arm}", format!("({arm})").repeat(n - 1));
        let doc = imported(&text)?;
        let c = doc.atoms.iter().filter(|a| a.element == "C");
        assert_eq!(c.clone().count(), n);
        for atom in c {
            assert_eq!(atom.charge, -1);
            assert_eq!(atom.display.carbons, Some(crate::atom_labels::Carbons::All));
            assert!(scene::atom_label_ink_bounds(atom, &doc).is_some());
        }
        assert!(
            doc.atoms
                .iter()
                .filter(|a| a.charge != 0)
                .all(|a| a.display.hide_charge == hidden)
        );
        for b in &doc.bonds {
            assert!(
                doc.atom(b.a)
                    .unwrap()
                    .position
                    .distance(doc.atom(b.b).unwrap().position)
                    > 1.35 * doc.drawing_style.bond_length_world
            );
        }
    }
    for text in ["[C-]#[O+].[Fe]", "[C-]#[O+]", "[C-]#N.[Au+]"] {
        let doc = imported(text)?;
        assert!(
            doc.atoms
                .iter()
                .all(|a| !a.display.hide_charge && a.display.carbons.is_none())
        );
    }
    Ok(())
}

#[test]
fn a_bound_heterocumulene_reads_as_three_atoms() -> anyhow::Result<()> {
    for end in ["S", "O"] {
        let doc = imported(&format!("[Zn+2](<-[N-]=C={end})(<-N)<-N"))?;
        let carbon = doc.atoms.iter().find(|a| a.element == "C").unwrap();
        let n = doc.atoms.iter().find(|a| a.charge == -1).unwrap();
        let tip = doc.atoms.iter().find(|a| a.element == end).unwrap();
        assert!(scene::atom_label_ink_bounds(carbon, &doc).is_some());
        assert!(
            crate::graphics::segment_distance(carbon.position, n.position, tip.position) < 0.01
        );
        assert!(!n.display.hide_charge);
        let free = imported(&format!("[N-]=C={end}.[Zn+2]<-N"))?;
        assert!(free.atoms.iter().all(|a| a.display.carbons.is_none()));
    }
    Ok(())
}

#[test]
fn coordinated_ligands_show_every_internal_cumulene_carbon() -> anyhow::Result<()> {
    for (text, count) in [
        ("CSc1cc[c-]cc1N=C=C1C=CC=C(->[Cu+3](<-[Cl-])<-[Cl-])=N1", 1),
        (
            "Cc1ccc([C-](=C=C=C2C=C[CH-]C=C2)->[Mn+3]2345(<-[C-]#[O+])(<-[C-]#[O+])<-c6c->2[cH-]->3c->4(C)c->56)cc1",
            2,
        ),
    ] {
        let original = imported(text)?;
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", original.clone()))?;
        for doc in [&original, &cleaned.document] {
            let centers: Vec<_> = doc
                .atoms
                .iter()
                .filter(|a| {
                    a.element == "C"
                        && doc
                            .bonds
                            .iter()
                            .filter(|b| b.a == a.id || b.b == a.id)
                            .map(|b| b.order)
                            .eq([2, 2])
                })
                .collect();
            assert_eq!(centers.len(), count);
            for atom in centers {
                assert!(scene::atom_label_ink_bounds(atom, doc).is_some(), "{text}");
            }
        }
    }
    let free = imported("C=C=C.[Zn+2]<-N")?;
    assert!(free.atoms.iter().all(|a| a.display.carbons.is_none()));
    Ok(())
}

#[test]
fn organic_fragments_keep_their_charges_and_stereo_beside_a_complex() -> anyhow::Result<()> {
    for organic in [
        "[NH3+][C@@H](C)C(=O)[O-]",
        "[NH3+][C@H](C/C=C/C)C(=O)[O-]",
        "[Br-].CC[C@@H](C/C=C\\CO)[NH3+]",
        "Cl/C=C/F",
        "C[N+]#[C-]",
        "O=C=Nc1ccccc1",
        "[cH-]1cccc1.[Na+]",
        "O=[N+]([O-])c1ccccc1P(c1ccccc1)c1ccccc1F",
    ] {
        for companion in [
            "",
            ".[Pt+2](<-[Cl-])(<-[Cl-])(<-N)<-N",
            ".[Ni@SP1](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
        ] {
            let text = format!("{organic}{companion}");
            let Preparation::Complete(import) = prepare(Request::import_smiles(&text))? else {
                anyhow::bail!("{text}")
            };
            assert!(import.warnings.is_empty(), "{text}: {:?}", import.warnings);
            let original = import.document;
            let cleaned = native_cleanup::prepare(&Request::molecule("clean", original.clone()))?;
            let expected = smiles::read(&text)?.prepared.state;
            let canonical = smiles::write::write(&expected, Default::default())?.text;
            for doc in [&original, &cleaned.document] {
                let actual = molecular::prepare(doc)?.state;
                assert_eq!(
                    smiles::write::write(&actual, Default::default())?.text,
                    canonical,
                    "{text}"
                );
                let metals = doc
                    .atoms
                    .iter()
                    .filter(|a| crate::joining::coordination_metal(a))
                    .map(|a| a.id);
                let bound = crate::molecule_names::components(doc, metals)
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>();
                for atom in doc.atoms.iter().filter(|a| !bound.contains(&a.id)) {
                    assert!(!atom.display.hide_charge, "{text}: {}", atom.id);
                    assert!(atom.display.carbons.is_none(), "{text}: {}", atom.id);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn only_the_bound_neutral_unit_suppresses_charge_labels() -> anyhow::Result<()> {
    for (text, hidden) in [
        ("[Pt+2](<-[Cl-])(<-[Cl-])(<-N)<-N", 3),
        ("[Cl-]->[Pd+2]12<-[CH2-]C->1=C->2", 3),
        ("[Pd+2]12<-[CH2-]C->1=C->2", 0),
        (
            "[Ir+3]123(<-n4ccccc4-c4cccc[c-]->14)(<-n4ccccc4-c4cccc[c-]->24)<-n4ccccc4-c4cccc[c-]->34",
            4,
        ),
        (
            "[Fe+2]1234(<-[cH-]9c->1c->2c->3c->49)(<-[C-]#[O+])(<-[C-]#[O+])<-[I-]",
            7,
        ),
        (
            "[Rh+2]1234[Rh+2](<-O=C(C)[O-]->1)(<-O=C(C)[O-]->2)(<-O=C(C)[O-]->3)<-O=C(C)[O-]->4",
            6,
        ),
        // Formal charges on singly bound pseudohalides and on a
        // partially donated ring must remain visible on a dimer too.
        (
            "[Rh+2]12[Rh+2](<-O=C(C)[O-]->1)(<-O=C(C)[O-]->2)(<-[N-]=C=S)<-[N-]=C=S",
            0,
        ),
        (
            "[Ru+3]1234567(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)<-[H-]->[Ru+3](<-[c-]9(C)c(C)c(C)c(C)c9C)(<-[H-]->5)(<-[H-]->6)<-[H-]->7",
            0,
        ),
        // Each full Cp* balances its own Ru in this representation
        // with mixed single and dative chloride contacts.
        (
            "[Ru+]12345(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)(Cl)Cl->[Ru+]1234(<-[c-]9(C)c->1(C)c->2(C)c->3(C)c->49C)(Cl)Cl->5",
            4,
        ),
        // Neutral metals can participate in a bridge, but two NCS
        // ligands joined only through Pd are still separate ligands.
        ("[Fe+2](<-[Cl-])<-[Cl-]->[Fe]", 3),
        ("[Cu+](<-P(C)(C)C)<-[O-]C(C)=O->[Pd](Cl)(Cl)<-P(C)(C)C", 2),
        ("[Rh+2](<-[N-]=C=S->7)(<-[N-]=C=S->8).Cl[Pd]78Cl", 0),
        ("[Fe+](<-N)[Pd]<-[Cl-]", 0),
        (
            "[Fe+2](<-[Cl-])(<-[c-]1(P->7(C)C)cccc1)<-P(C)(C)CCP->8(C)C.Cl[Pd]78Cl",
            0,
        ),
        ("[Cu+](<-P(C)(C)C)<-O=C(C)[O-]->[Pd](Cl)(Cl)<-P(C)(C)C", 2),
        // Each shared donor counts once, including hydroxide with
        // bracket H or a separate isotope. Terminal ligands, radicals,
        // net-charged complexes and remote anions stay explicit.
        ("[Ir+]12(<-C=C->1)<-[OH-]->[Ir+]1(<-C=C->1)<-[OH-]->2", 4),
        ("[Ir+]12(<-C=C->1)<-[SH-]->[Ir+]1(<-C=C->1)<-[SH-]->2", 4),
        (
            "[Ir+]12(<-C=C->1)<-[O-]([2H])->[Ir+]1(<-C=C->1)<-[O-]([2H])->2",
            4,
        ),
        ("[Ir+2]12(<-C=C->1)<-[OH-]->[Ir+]1(<-C=C->1)<-[OH-]->2", 0),
        ("[Ir+]12(<-C=C->1)<-[O-]->[Ir+]1(<-C=C->1)<-[O-]->2", 0),
        ("[Ir+](<-N)<-[OH-]", 0),
        (
            "[Ir+]12(<-C=C->1)<-[O-](C)->[Ir+]1(<-C=C->1)<-[O-](C)->2",
            4,
        ),
        (
            "[Ir+]1234(<-[S-](CC)->[Ir+]567(<-[S-](CC)->1)<-[CH]1=[CH]->5CC[CH]->6=[CH]->7CC1)<-[CH]1=[CH]->2CC[CH]->3=[CH]->4CC1",
            4,
        ),
        ("[Re+](<-N)<-[O-]C", 0),
        ("[Cu+]<-s1cccc1[S-]->[Pd](Cl)(Cl)<-N", 0),
        ("[Cu+]<-S1C=CC=C1[S-]->[Pd](Cl)(Cl)<-N", 0),
        ("[Cu+]<-o1cccc1[O-]->[Pd](Cl)(Cl)<-N", 0),
        ("[Cu+]<-n1(C)cccc1[NH-]->[Pd](Cl)(Cl)<-N", 0),
        // The charged site on the shared end of a chelating ligand
        // must not depend on the resonance spelling.
        ("[Cu+]1<-NCC(=O->1)[O-]->[Pd](Cl)(Cl)<-N", 2),
        ("[Cu+]1<-NCC([O-]->1)=O->[Pd](Cl)(Cl)<-N", 2),
        (
            "[Cu+2]1(<-O=C(C(=O->1)[O-]->[Pd](Cl)Cl)[O-]->[Pd](Cl)Cl)",
            3,
        ),
        ("[Cu+]<-n1cc[n-](->[Pd](Cl)(Cl)<-N)c1", 2),
        ("[Cu+]<-[n-]1ccn(->[Pd](Cl)(Cl)<-N)c1", 2),
        ("[Cu+]<-N=C(C)[NH-]->[Pd](Cl)(Cl)<-N", 2),
        ("[Cu+]<-n1ccccc1[NH-]->[Pd](Cl)(Cl)<-N", 2),
        ("[Cu+]<-[N-]1C=CC=CC1=N->[Pd](Cl)(Cl)<-N", 2),
        // Separated amines and a distant anion do not share a charge.
        ("[Cu+]<-NCC[NH-]->[Pd](Cl)(Cl)<-N", 0),
        // A cyanide is not a neutral carbonyl, even at a dinuclear center.
        (
            "N#[C-]->[Rh+2]12[Rh+2](<-O=C(C)[O-]->1)(<-O=C(C)[O-]->2)<-[C-]#N",
            0,
        ),
    ] {
        let doc = imported(text)?;
        let mut suppressed = doc.atoms.iter().filter(|a| a.display.hide_charge);
        assert_eq!(suppressed.clone().count(), hidden, "{text}");
        assert!(suppressed.all(|a| a.charge != 0));
    }
    Ok(())
}

#[test]
fn bound_acetonitrile_stays_linear_and_clears_the_neighbouring_ring() -> anyhow::Result<()> {
    for text in [
        "CC#N->[Nb+5]1(<-[O-2])(<-[Cl-])(<-[Cl-])<-[O-]c2c(-c3oc4c5ccccc5c5ccccc5c4n->13)cc(C(C)(C)C)cc2C(C)(C)C",
        "CC#N->[Co+3]12345(<-[c-]6c(CN(C)C)cccc6CN->1(C)C)<-c1c->2c->3[cH-]->4c->51",
    ] {
        let doc = imported(text)?;
        let metal = doc.atom(4).unwrap().position;
        let methyl = doc.atom(1).unwrap().position;
        for id in [2, 3] {
            let atom = doc.atom(id).unwrap();
            assert!(crate::graphics::segment_distance(atom.position, metal, methyl) < 0.01);
            assert!(atom.display.carbons.is_none() && !atom.display.hide_charge);
        }
        let donor = doc.atom(3).unwrap().position;
        for a in &doc.atoms[4..] {
            assert!(
                crate::graphics::segment_distance(a.position, metal, donor)
                    > 0.25 * doc.drawing_style.bond_length_world,
                "{text} atom {} lies on the nitrile contact",
                a.id
            );
        }
    }
    Ok(())
}

#[test]
fn isocyanides_and_tagged_carbonyls_keep_the_donor_label_on_the_axis() -> anyhow::Result<()> {
    for text in [
        "C[N+]#[C-]->[Au]Cl",
        "[Pd](<-[C-]#[N+]c1c(C)cccc1C)(<-[C-]#[N+]c1c(C)cccc1C)(<-[C-]#[N+]c1c(C)cccc1C)<-[C-]#[N+]c1c(C)cccc1C",
        "[Ni@SP1](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
    ] {
        let doc = imported(text)?;
        assert!(doc.bonds.iter().any(|b| b.is_dative()));
        for b in doc.bonds.iter().filter(|b| b.is_dative()) {
            let m = doc.atom(b.b).unwrap();
            let c = doc.atom(b.a).unwrap();
            let other = doc
                .bonds
                .iter()
                .find(|edge| edge.order == 3 && (c.id == edge.a || c.id == edge.b))
                .unwrap();
            let end = doc
                .atom(if other.a == c.id { other.b } else { other.a })
                .unwrap();
            assert_eq!(c.display.carbons, Some(crate::atom_labels::Carbons::All));
            assert!(c.display.hide_charge && end.display.hide_charge);
            assert_eq!((c.charge, end.charge), (-1, 1));
            assert!(crate::graphics::segment_distance(c.position, m.position, end.position) < 0.01);
            let length = c.position.distance(end.position);
            assert!(
                (length
                    - (0.8 * doc.drawing_style.bond_length_world + doc.drawing_style.font_size()))
                .abs()
                    < 0.01
            );
            if end.element == "N" {
                let branch = doc
                    .atoms
                    .iter()
                    .find(|a| a.id != c.id && doc.bond_between(a.id, end.id).is_some())
                    .unwrap();
                assert!(
                    crate::graphics::segment_distance(end.position, c.position, branch.position)
                        < 0.01
                );
            }
            if m.element == "Ni" {
                assert!(molecular::coordination_matches(&doc, m.id));
            }
        }
    }
    Ok(())
}

#[test]
fn free_chloride_stays_outside_a_charged_piano_stool() -> anyhow::Result<()> {
    let doc = imported("[Fe+2]1234(<-[cH-]5c->1c->2c->3c->45)(<-[C-]#[O+])(<-[C-]#[O+])<-N.[Cl-]")?;
    let iron = doc.atoms.iter().find(|a| a.element == "Fe").unwrap();
    let chloride = doc.atoms.iter().find(|a| a.element == "Cl").unwrap();
    assert!(!iron.display.hide_charge && !chloride.display.hide_charge);
    assert_eq!(
        doc.atoms.iter().filter(|a| a.display.hide_charge).count(),
        4
    );
    let distance = iron.position.distance(chloride.position);
    for b in doc.bonds.iter().filter(|b| b.b == iron.id) {
        assert!(distance > iron.position.distance(doc.atom(b.a).unwrap().position));
    }
    Ok(())
}

#[test]
fn disconnected_fragments_do_not_create_metal_contacts_or_look_bound() -> anyhow::Result<()> {
    for (text, notice) in [
        ("[Fe+2].[cH-]1cccc1.[cH-]1cccc1", true),
        ("[Mn+3].CC([O-])=O.[Cl-]", true),
        ("Cl[Pd]Cl.P(c1ccccc1)(c1ccccc1)c1ccccc1", true),
        ("Cl[Au].P(c1ccccc1)(c1ccccc1)c1ccccc1", true),
        ("Cl[Pd]Cl.O=P(c1ccccc1)(c1ccccc1)c1ccccc1", false),
        ("[Pt+2](<-N)(<-N)(<-N)<-N.CC(=O)[O-].CC(=O)[O-]", false),
        (
            "[Co+3](<-N)(<-N)(<-N)(<-N)(<-N)<-N.[Cl-].[Cl-].[Cl-]",
            false,
        ),
        ("[Na+].[O-]C=O", false),
        (FERROCENE, false),
    ] {
        let Preparation::Complete(prepared) = prepare(Request::import_smiles(text))? else {
            anyhow::bail!("{text}")
        };
        let notices: Vec<_> = prepared
            .warnings
            .iter()
            .filter(|w| w.contains("separate components"))
            .collect();
        assert_eq!(notices.len(), usize::from(notice), "{text}");
        assert!(notices.iter().all(|w| !super::is_partial_import_warning(w)));
        if notice {
            let doc = &prepared.document;
            assert!(doc.atoms.iter().all(|a| !a.display.hide_charge));
            assert!(doc.bonds.iter().all(|b| !b.is_dative()));
            if let Some(au) = doc.atoms.iter().find(|a| a.element == "Au") {
                let cl = doc.atoms.iter().find(|a| a.element == "Cl").unwrap();
                assert!(
                    au.position.distance(cl.position) > 1.3 * doc.drawing_style.bond_length_world
                );
            }
            if let Some(m) = doc
                .atoms
                .iter()
                .find(|a| matches!(a.element.as_str(), "Fe" | "Mn"))
            {
                assert!(
                    doc.atoms
                        .iter()
                        .filter(|a| a.id != m.id)
                        .all(|a| m.position.distance(a.position)
                            > doc.drawing_style.bond_length_world)
                );
            }
        }
    }
    Ok(())
}

#[test]
fn only_a_complete_pyrrolide_face_shares_a_contact() -> anyhow::Result<()> {
    let doc = imported(PYRROLIDE)?;
    let clean = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?;
    for d in [&doc, &clean.document] {
        let faces = scene::pi_contacts(d);
        let [face] = faces.as_slice() else {
            panic!("expected one donated ring")
        };
        assert!(face.cyclic);
        assert_eq!(face.donors.len(), 5);
        assert_eq!(d.bonds.iter().filter(|b| b.is_dative()).count(), 8);
        let n = *face
            .donors
            .iter()
            .find(|&&id| d.atom(id).unwrap().element == "N")
            .unwrap();
        assert_eq!(d.atom(n).unwrap().charge, -1);
        let indices = scene::ring_contacts(d, n, face.metal).unwrap();
        assert_eq!(indices.len(), 5);
        let view = scene::label_view(d);
        assert_eq!(view.bonds.iter().filter(|b| b.is_dative()).count(), 4);
        let positions = d.atoms.iter().map(|a| (a.id, a.position)).collect();
        assert_eq!(crate::engine::coordination::faults(&view, &positions), 0);
        for &i in &indices {
            let mut partial = d.clone();
            partial.bonds.remove(i);
            assert!(
                scene::grouped_contacts(&partial).is_empty(),
                "missing bond {i}"
            );
        }
        let mut styled = d.clone();
        styled.bonds[indices[0]].display = "dashed".into();
        assert!(scene::grouped_contacts(&styled).is_empty());
        let mut shared = d.clone();
        let other = shared.add_atom("Cu", crate::document::Point::default());
        shared.add_bond(n, other, 5, "plain");
        assert!(scene::grouped_contacts(&shared).is_empty());
        let mut detached = d.clone();
        detached.delete_bonds(
            &indices
                .iter()
                .map(|&i| (d.bonds[i].a, d.bonds[i].b))
                .collect::<Vec<_>>(),
        );
        assert_eq!(detached.bonds.iter().filter(|b| b.is_dative()).count(), 3);
        assert_eq!(detached.atom(n).unwrap().charge, -1);
    }
    // An adjacent amido donor does not close a ring.
    let pendant = imported("[Pt+2]12<-[N-](C)C->1=C->2")?;
    let groups = scene::grouped_contacts(&pendant);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].len(), 2);
    let mixed = imported("[Fe+2]12345678(<-[cH-]9c->1c->2c->3c->49)<-c9c->5c->6c->7[n-]->89")?;
    assert_eq!(scene::grouped_contacts(&mixed).len(), 2);
    for b in mixed.bonds.iter().filter(|b| b.is_covalent()) {
        let a = mixed.atom(b.a).unwrap().position;
        let z = mixed.atom(b.b).unwrap().position;
        assert!(a.distance(z) < 1.05 * mixed.drawing_style.bond_length_world);
    }
    Ok(())
}

#[test]
fn fully_donated_heterocycle_surrounds_its_only_metal() -> anyhow::Result<()> {
    for text in [
        "[Cr+3]1234<-[S]5C->1=C->2C->3=C->45",
        "[Cr+3]1234<-[S]5C->1=C->2[N]->3=C->45",
        "[Fe+2]123<-[P]4[P]->1C->2=C->34",
    ] {
        let doc = imported(text)?;
        assert!(scene::grouped_contacts(&doc).is_empty(), "{text}");
        let metal = doc
            .atoms
            .iter()
            .find(|a| crate::joining::coordination_metal(a))
            .unwrap();
        for atom in doc.atoms.iter().filter(|a| a.id != metal.id) {
            let distance =
                atom.position.distance(metal.position) / doc.drawing_style.bond_length_world;
            assert!((distance - 1.8).abs() < 0.01, "{text}: {distance}");
        }
        let positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
        assert_eq!(
            crate::engine::coordination::faults(&doc, &positions),
            0,
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn drawn_ring_templates_use_the_document_bond_scale() -> anyhow::Result<()> {
    let doc = imported("[O-2]->[Tc+5]123(<-[O-]C4C5CCC(C5)C4[O-]->1)<-N1CCN->2CCN->3CC1")?;
    for b in &doc.bonds {
        let length = doc
            .atom(b.a)
            .unwrap()
            .position
            .distance(doc.atom(b.b).unwrap().position)
            / doc.drawing_style.bond_length_world;
        if b.is_dative() {
            assert!(length > 1.35, "{length}");
        } else {
            assert!((0.85..1.15).contains(&length), "{length}");
        }
    }
    Ok(())
}

#[test]
fn interconnected_chelate_arms_turn_without_stretching_the_ligand() -> anyhow::Result<()> {
    let doc = imported(
        "C1=CC2C3c4ccccc4C4N5=Cc6c([O-]->[Ti+4]<-578(<-[O-]c5ccc9ccccc9c5C=N->7C5C(=C1)C2=CC5[O-]->8)<-[O-]C34)ccc1ccccc61",
    )?;
    let positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    assert_eq!(crate::engine::coordination::faults(&doc, &positions), 0);
    for b in &doc.bonds {
        let length = doc
            .atom(b.a)
            .unwrap()
            .position
            .distance(doc.atom(b.b).unwrap().position)
            / doc.drawing_style.bond_length_world;
        if b.is_dative() {
            assert!((1.3..5.5).contains(&length), "{length}");
        } else {
            assert!((0.95..1.05).contains(&length), "{length}");
        }
    }
    Ok(())
}

#[test]
fn carbene_radical_labels_leave_room_for_the_ring_bonds() -> anyhow::Result<()> {
    let doc = imported("CCN1C=CN(C)[C]1->[Ag+]<-[C]1N(C)C=CN1CC")?;
    let mut count = 0;
    for bond in doc.bonds.iter().filter(|b| b.order == 1) {
        let a = doc.atom(bond.a).unwrap();
        let b = doc.atom(bond.b).unwrap();
        if a.radical_electrons != 0 || b.radical_electrons != 0 {
            count += 1;
            assert!(a.position.distance(b.position) > 1.7 * doc.drawing_style.font_size());
        }
    }
    assert_eq!(count, 4);
    Ok(())
}

#[test]
fn rigid_contacts_clear_nearby_hydrogens_charges_and_donor_labels() -> anyhow::Result<()> {
    for text in [
        "CC1=C(C)[N-]2NC(=O)NN3=C(C)C(C)=N(O)->[Co+3]<-3<-2(<-[Cl-])(<-[Cl-])<-N1=O",
        "c1ccn2->[Y+3]34567(<-[O-]N->3(CCc2c1)CCc1ccccn->41)<-[O-]N->5(CCc1ccccn->61)CCc1ccccn->71",
        "[O+]#[C-]->[Cr+4]123456(<-[C-]#[O+])(<-c7c->1c->2[cH-]->3c->47)<-[As-]1[As-]->5[As-]->61",
        "ON12->[La]3456789%10(<-OCCO->3CCO->4CCO->5CCO->6)(<-N(O)(O7)O8)(<-N(O)(O9)O%10)(O1)O2",
    ] {
        let doc = imported(text)?;
        let view = scene::label_view(&doc);
        for contact in view.bonds.iter().filter(|b| b.is_dative()) {
            let a = view.atom(contact.a).unwrap();
            let b = view.atom(contact.b).unwrap();
            for atom in view.atoms.iter().filter(|x| x.id != a.id && x.id != b.id) {
                for (lo, hi) in scene::atom_label_ink_boxes(atom, &view) {
                    assert!(
                        !crate::atom_labels::segment_hits_rect(a.position, b.position, lo, hi),
                        "{text}: contact {}–{} runs through label {}",
                        a.id,
                        b.id,
                        atom.id
                    );
                }
            }
        }
    }
    Ok(())
}

#[test]
fn crowded_ligands_keep_distinct_sites_and_uncrossed_ordinary_bonds() -> anyhow::Result<()> {
    let ph = "P(c1ccccc1)(c1ccccc1)c1ccccc1";
    let cases = [
        format!("[Pd](<-{ph})(<-{ph})(<-{ph})<-{ph}"),
        format!("[Rh](Cl)(<-{ph})(<-{ph})<-{ph}"),
        format!("[Ru](Cl)(Cl)(<-{ph})(<-{ph})<-{ph}"),
        "Cl[Ru](Cl)(=Cc1ccccc1)(<-n1cc(Br)ccc1)(<-n1cc(Br)ccc1)=C1N(c2c(C)cc(C)cc2C)CCN1c2c(C)cc(C)cc2C".into(),
        "[Pt]1(Cl)(Cl)<-P(c2ccccc2)(c2ccccc2)CCCCP->1(c2ccccc2)c2ccccc2".into(),
        "[Fe+2]%10%11%12%13(<-n1ccccc1-c1cccc(-c2ccccn->%102)n->%111)<-n1ccccc1-c1cccc(-c2ccccn->%122)n->%131".into(),
        "Cl[Ru]89([H])(<-[C-]#[O+])<-P(c1ccccc1)(c1ccccc1)CCN->8CCP->9(c1ccccc1)c1ccccc1".into(),
        "CC(C)P1(Nc2cccc3NP(C(C)C)(C(C)C)->[Mo]<-1(<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-n23)C(C)C".into(),
        "CC(C)(C)P1(Cc2cccc3CP(->[IrH4+]<-1<-[c-]23)(C(C)(C)C)C(C)(C)C)C(C)(C)C".into(),
        // Terminal oxygen donors must face the metal, clear of both CF3 groups.
        "CC(C)c1cccc(C(C)C)c1[N-2]->[Mo+4]123<-[O-]C(c4ccccc4C[CH+]->1C[CH-]->2Cc1ccccc1C([O-]->3)(C(F)(F)F)C(F)(F)F)(C(F)(F)F)C(F)(F)F".into(),
        "Cl[Pd]9(<-P(C1CCCCC1)(C1CCCCC1)c1ccccc1-c1c(C(C)C)cc(C(C)C)cc1C(C)C)c1ccccc1-c1ccccc1N->9".into(),
        // A different atom order reverses which ortho side needs the extra space.
        "c1c[c]2c(-c3ccccc3[NH2]->[Pd]2(<-[P](C2CCCCC2)(C2CCCCC2)c2c(cccc2)-c2c(cccc2OC)OC)[Cl])cc1".into(),
        "[Pd]1([Cl])(<-[P](c2c(-c3c(cc(cc3C(C)C)C(C)C)C(C)C)cccc2)(C2CCCCC2)C2CCCCC2)<-[NH2]c2c(-c3cccc[c]13)cccc2".into(),
        "Cl[Au]=C1N(c2c(C(c3ccccc3)c3ccccc3)cc(C)cc2C(c3ccccc3)c3ccccc3)C=CN1c2c(C(c3ccccc3)c3ccccc3)cc(C)cc2C(c3ccccc3)c3ccccc3".into(),
        "C(c1ccccc1)(c1ccccc1)c1c(-n2[c](n(cc2)-c2c(cc(cc2C(c2ccccc2)c2ccccc2)C)C(c2ccccc2)c2ccccc2)=[Au][Cl])c(cc(C)c1)C(c1ccccc1)c1ccccc1".into(),
        "Cl[Ru]89(Cl)(<-N[C@@H](c1ccccc1)[C@H](c1ccccc1)N->8)<-P(c3ccccc3)(c3ccccc3)c1ccc2ccccc2c1-c1c(P->9(c3ccccc3)c3ccccc3)ccc2ccccc12".into(),
    ];
    for text in cases {
        let doc = imported(&text)?;
        let positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
        assert_eq!(
            crate::engine::coordination::faults(&doc, &positions),
            0,
            "{text}"
        );
        for b in &doc.bonds {
            let a = doc.atom(b.a).unwrap();
            let end = doc.atom(b.b).unwrap();
            if crate::joining::coordination_metal(a) || crate::joining::coordination_metal(end) {
                assert!(
                    a.position.distance(end.position) > 1.3 * doc.drawing_style.bond_length_world,
                    "{text}: {}–{}",
                    b.a,
                    b.b
                );
            }
        }
    }
    Ok(())
}

#[test]
fn crowded_donor_branches_clear_the_other_ligands() -> anyhow::Result<()> {
    for text in [
        // A halide can land inside a ring of an ortho-substituted phosphine.
        ORTHO_PHOSPHINES,
        // Terminal donors with bulky substituents on an open chelate.
        "CC(C)(C)P1(C=C2C=Cc3ccc4c5cc(C(F)(F)F)ccc5o5->[Pd+2]<-1(<-[c-]1c(F)c(F)c(F)c(F)c1F)<-[N-]2c3c45)C(C)(C)C",
        "CC(C)(C)P1(CC2=Cc3ccccc3C=C3CP(C(C)(C)C)(C(C)(C)C)->[RuH+]<-1(<-[C-]#[O+])(<-[C-]#[O+])<-[CH-]23)C(C)(C)C",
        "[O+]#[C-]->[Fe]12(<-[C-]#[O+])(<-[C-]#[O+])<-C(c3ccccc3P->1(c1ccccc1)c1ccccc1)=N->2c1ccc(Cl)cc1",
        // The chelate shares space with a projected face and a carbonyl or isocyanide.
        "COC(=O)C1=C(C(=O)OC)P(c2ccccc2)(c2ccccc2)->[Mo+2]2345(<-[C-]#[O+])(<-[C-]#[O+])(<-c6c->2c->3[cH-]->4c->56)<-[P-]1c1c(C)cc(C)cc1C",
        "CC1CP(c2ccccc2)(c2ccccc2)->[Fe+2]2345(<-[C-]#[N+]C6CCCCC6)(<-c6c->2c->3[cH-]->4c->56)<-P1(c1ccccc1)c1ccccc1",
        "[O+]#[C-]->[W+2]12345(<-[C-]#[O+])(<-[CH2-]CCP->1(c1ccccc1)c1ccccc1)<-c1c->2c->3[cH-]->4c->51",
    ] {
        let doc = imported(text)?;
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?;
        for (stage, drawing) in [("import", &doc), ("cleanup", &cleaned.document)] {
            let view = scene::label_view(drawing);
            if text == ORTHO_PHOSPHINES {
                let center = view
                    .atoms
                    .iter()
                    .find(|a| a.element == "Pd")
                    .unwrap()
                    .position;
                let mut lengths = view
                    .atoms
                    .iter()
                    .filter(|a| a.element == "P")
                    .map(|a| center.distance(a.position));
                assert!(
                    (lengths.next().unwrap() - lengths.next().unwrap()).abs() < 0.01,
                    "{stage}"
                );
            }
            let points = drawing.atoms.iter().map(|a| (a.id, a.position)).collect();
            assert_eq!(
                crate::engine::coordination::faults(&view, &points),
                0,
                "{stage} {text}"
            );
            for cl in view.atoms.iter().filter(|a| a.element == "Cl") {
                for (lo, hi) in scene::atom_label_ink_boxes(cl, &view) {
                    for bond in view.bonds.iter().filter(|b| b.a != cl.id && b.b != cl.id) {
                        let a = view.atom(bond.a).unwrap().position;
                        let b = view.atom(bond.b).unwrap().position;
                        assert!(
                            !crate::atom_labels::segment_hits_rect(a, b, lo, hi),
                            "{stage} {text}"
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn a_benzyl_ligand_keeps_its_methylene_corner() -> anyhow::Result<()> {
    let doc = imported(
        "Cc12->[Mo+4]3456(<-[CH2-]c7ccccc7)(<-[CH2-]c->37ccccc7)(<-[N-]=O)<-c1(C)c->4(C)[c-]->5(C)c->62C",
    )?;
    let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?;
    for drawing in [&doc, &cleaned.document] {
        let mut count = 0;
        for atom in drawing
            .atoms
            .iter()
            .filter(|a| a.element == "C" && a.charge == -1)
        {
            let neighbours: Vec<_> = drawing
                .bonds
                .iter()
                .filter_map(|b| {
                    let id = if b.a == atom.id {
                        b.b
                    } else if b.b == atom.id {
                        b.a
                    } else {
                        return None;
                    };
                    Some(drawing.atom(id)?.position)
                })
                .collect();
            if let [a, b] = neighbours.as_slice() {
                count += 1;
                let height = crate::graphics::segment_distance(atom.position, *a, *b);
                assert!(height >= 0.25 * drawing.drawing_style.bond_length_world);
            }
        }
        assert_eq!(count, 2);
    }
    Ok(())
}

#[test]
fn substituted_tripods_keep_their_arms_clear_of_one_another() -> anyhow::Result<()> {
    for text in [
        "[N-3]->[Mo+6]123<-[N-](CP->1(C[N-]->2c1ccccc1)C[N-]->3c1ccccc1)c1ccccc1",
        METHYL_TREN,
        "[N]123CC[N](C)(C)->[Ni+2]<-1(<-[O](CC2)C(C)C)(<-[S](CC3)C(C)C)<-[Cl-]",
        "C1[N]23CC[N](C)(C)->[Ni+2]<-2(<-[O](C1)C(C)C)(<-[S](CC3)C(C)C)<-[Cl-]",
        "C1C[N](C)(->[Cr+2]23(<-[N]1(CC[N]->3(C)C)CC[N]->2(C)C)<-[Cl-])C",
        "COc1cccc(-c2cccc3CN45Cc6ccccn6->[Fe+2]<-4(<-[O-]S(=O)(=O)C(F)(F)F)(<-[O-]S(=O)(=O)C(F)(F)F)(<-n4ccccc4C5)<-n32)c1",
        "CN1(C)CCN23Cc4cc(F)cc(F)c4[O-]->[Mo+6]<-1<-2(<-[O-2])(<-[O-2])<-[O-]c1c(F)cc(F)cc1C3",
        "C[Si](C)(C)[N-]1CCN23CC[N-]([Si](C)(C)C)->[W+6]<-1<-2(<-[P-3])<-[N-](CC3)[Si](C)(C)C",
    ] {
        let doc = imported(text)?;
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?;
        for drawing in [&doc, &cleaned.document] {
            let metal = drawing
                .atoms
                .iter()
                .find(|a| crate::joining::coordination_metal(a))
                .unwrap();
            let all = drawing.atoms.iter().map(|a| (a.id, a.position)).collect();
            // At most one contact passes behind a front arm. It cannot
            // disappear into another label, or split two ligand bonds.
            assert!(
                crate::engine::coordination::faults(drawing, &all) <= 1,
                "{text}"
            );
            let mut arms = all;
            arms.remove(&metal.id);
            assert_eq!(
                crate::engine::coordination::faults(drawing, &arms),
                0,
                "{text}"
            );
            let ink = scene::LabelInk::new(drawing);
            for b in drawing.bonds.iter().filter(|b| !b.is_dative()) {
                let length = drawing
                    .atom(b.a)
                    .unwrap()
                    .position
                    .distance(drawing.atom(b.b).unwrap().position);
                assert!(
                    (0.9..=1.21).contains(&(length / drawing.drawing_style.bond_length_world)),
                    "{text}: {length}"
                );
            }
            let body = ink.ink_boxes(metal);
            for b in drawing.bonds.iter().filter(|b| b.b == metal.id) {
                let donor = drawing.atom(b.a).unwrap();
                let free =
                    scene::label_free_span(drawing, metal, donor, &body, &ink.ink_boxes(donor));
                assert!(
                    free >= 0.18 * drawing.drawing_style.bond_length_world,
                    "{text}: {free}"
                );
            }
        }
    }
    Ok(())
}

fn cyclic_contacts(doc: &Document, metal: u64) -> Vec<u64> {
    let p = doc.atom(metal).unwrap().position;
    let mut rays: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| {
            let id = if b.a == metal {
                b.b
            } else if b.b == metal {
                b.a
            } else {
                return None;
            };
            let q = doc.atom(id).unwrap().position;
            Some(((q.y - p.y).atan2(q.x - p.x), id))
        })
        .collect();
    rays.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ids: Vec<_> = rays.iter().map(|r| r.1).collect();
    let start = ids.iter().enumerate().min_by_key(|(_, x)| *x).unwrap().0;
    ids.rotate_left(start);
    ids
}

#[test]
fn cleanup_keeps_user_assigned_axial_positions_on_a_bridge() -> anyhow::Result<()> {
    for text in [
        "CN12->[Co+3]34(<-[Cl-])(<-O)<-N5(C)CCN->3(CCC1)CCN->4(CC2)CC5",
        "CN12->[Zn+2]34(<-[Cl-])(<-[Br-])<-N5(C)CCN->3(CC1)CCN->4(CC2)CC5",
        "CN12->[Pd+2]34(<-[Cl-])<-N5(C)CCCN->3(CC1)CCN->4(CCC2)CC5",
    ] {
        let mut doc = imported(text)?;
        let metal = doc
            .atoms
            .iter()
            .find(|a| crate::joining::coordination_metal(a))
            .unwrap();
        let center = metal.position;
        let id = metal.id;
        let previous = cyclic_contacts(&doc, id);
        // The projection may already have turned to clear the water label.
        // Exchange the actual slots, then rotate the whole drawing.
        let mut axial = doc
            .atoms
            .iter_mut()
            .filter(|a| matches!(a.element.as_str(), "Cl" | "O" | "Br"));
        let first = axial.next().unwrap();
        if let Some(second) = axial.next() {
            std::mem::swap(&mut first.position, &mut second.position);
        } else {
            first.position.x = 2. * center.x - first.position.x;
        }
        for atom in &mut doc.atoms {
            atom.position = atom.position.turned(center, 35.);
        }
        let chosen = cyclic_contacts(&doc, id);
        assert_ne!(previous, chosen, "{text}");
        let clean = native_cleanup::prepare(&Request::molecule("clean", doc))?;
        assert_eq!(cyclic_contacts(&clean.document, id), chosen, "{text}");
    }
    Ok(())
}

#[test]
fn empty_macrocycle_cavities_preserve_the_document_bond_length() -> anyhow::Result<()> {
    let doc = imported("C1CCN2->[Ni+2]34<-N1CCN->3CCCN->4CC2")?;
    let clean = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?;
    for d in [&doc, &clean.document] {
        for b in d.bonds.iter().filter(|b| !b.is_dative()) {
            let distance = d
                .atom(b.a)
                .unwrap()
                .position
                .distance(d.atom(b.b).unwrap().position);
            assert!(
                (0.9..=1.1).contains(&(distance / d.drawing_style.bond_length_world)),
                "{distance}"
            );
        }
    }
    Ok(())
}

#[test]
fn arm_order_accounts_for_anionic_and_neutral_oxygen() -> anyhow::Result<()> {
    let mut first = None;
    for text in [
        "[N]123CC[O-]->[Ti+4]<-1(<-[OH]CC2)(<-[OH]CC3)<-[Cl-]",
        "[N]123CC[OH]->[Ti+4]<-1(<-[O-]CC2)(<-[OH]CC3)<-[Cl-]",
        "[N]123CC[OH]->[Ti+4]<-1(<-[OH]CC2)(<-[O-]CC3)<-[Cl-]",
    ] {
        let d = imported(text)?;
        let p = d.atoms.iter().find(|a| a.element == "Ti").unwrap().position;
        let q = d
            .atoms
            .iter()
            .find(|a| a.element == "O" && a.charge < 0)
            .unwrap()
            .position;
        let vector = q.offset(-p.x, -p.y);
        assert!(
            vector.distance(*first.get_or_insert(vector)) < 0.1,
            "{text}"
        );
    }
    Ok(())
}

#[test]
fn three_bridges_keep_their_carbon_skeleton_and_metal_contacts() -> anyhow::Result<()> {
    for (text, contacts, crossings) in [
        (
            "O=C1CC(=O)[N-]2->[Co+3]345(<-O)<-[CH-]6CN->3(CCCN->4(CC2)C6)CC[N-]->51",
            6,
            0,
        ),
        ("[I-]->[Ni+2]123<-S4CCOCCS->1CCN->21CCCN->3(CCC1)CC4", 5, 0),
        (BRIDGED_ZN, 6, 1),
        // The same ligand with the donors encountered in a different order.
        (
            "[N]123CC[N]4(->[Zn+2]5<-3(<-[N](CC4)(CC[N]->5(CC2)C)CC1)(<-[Cl-])<-[Cl-])C",
            6,
            1,
        ),
        (
            "CN12->[Zn+2]34(<-[Cl-])(<-[Cl-])<-N5(C)CCN->3(CC1)CCN->4(CC2)C(=O)C5=O",
            6,
            1,
        ),
        (
            "CN12->[Pd+2]34(<-[Cl-])<-N5(C)CCCN->3(CC1)CCN->4(CCC2)CC5",
            5,
            1,
        ),
        (BRIDGED_CD, 6, 1),
        (
            "CN12->[Co+3]34(<-[Cl-])(<-[Cl-])<-N5(C)CCN->3(CCC1)CCN->4(CC2)CC5",
            6,
            1,
        ),
        (
            "C=CCN12->[Fe+2]34(<-[Cl-])(<-[Cl-])<-N5(C)CCN->3(CC1)CCN->4(CC5)CC2",
            6,
            1,
        ),
    ] {
        let mut doc = imported(text)?;
        let metal = doc
            .atoms
            .iter()
            .find(|a| crate::joining::coordination_metal(a))
            .unwrap()
            .id;
        let check = |d: &Document| {
            let site = d.atom(metal).unwrap();
            let mut points = d.atoms.iter().map(|a| (a.id, a.position)).collect();
            assert_eq!(
                crate::engine::coordination::faults(d, &points),
                crossings,
                "{text}"
            );
            points.remove(&metal);
            assert_eq!(crate::engine::coordination::faults(d, &points), 0, "{text}");
            let ink = scene::LabelInk::new(d);
            let body = ink.ink_boxes(site);
            let order = cyclic_contacts(d, metal);
            assert_eq!(order.len(), contacts, "{text}");
            for &id in &order {
                let donor = d.atom(id).unwrap();
                let span = scene::label_free_span(d, site, donor, &body, &ink.ink_boxes(donor));
                assert!(
                    span >= 0.18 * d.drawing_style.bond_length_world,
                    "{text}: {span}"
                );
            }
            order
        };
        for a in &mut doc.atoms {
            a.position.x = -a.position.x;
        }
        let order = check(&doc);
        for _ in 0..2 {
            doc = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
            assert_eq!(check(&doc), order, "{text}");
        }
    }
    Ok(())
}

#[test]
fn distinct_arms_keep_their_order_after_reflection() -> anyhow::Result<()> {
    for text in [
        "[N]123CC[NH2]->[Ni+2]<-1(<-[OH]CC2)(<-[SH]CC3)<-[Cl-]",
        "[SH]1CC[N]23CC[NH2]->[Ni+2]<-2<-1(<-[OH]CC3)<-[Cl-]",
        "[N]123CC[N](C)(C)->[Ni+2]<-1(<-[O](CC2)C(C)C)(<-[S](CC3)C(C)C)<-[Cl-]",
        "C1[N]23CC[N](C)(C)->[Ni+2]<-2(<-[O](C1)C(C)C)(<-[S](CC3)C(C)C)<-[Cl-]",
        "COc1cccc(-c2cccc3CN45Cc6ccccn6->[Fe+2]<-4(<-[O-]S(=O)(=O)C(F)(F)F)(<-[O-]S(=O)(=O)C(F)(F)F)(<-n4ccccc4C5)<-n32)c1",
        "O(c1cccc(-c2cccc3C[N]45->[Fe+2](<-[O-]S(=O)(C(F)(F)F)=O)(<-[n]6ccccc6C4)(<-[n]4c(C5)cccc4)(<-[n]32)<-[O-]S(C(F)(F)F)(=O)=O)c1)C",
        "COc1cccc(-c2[n]3->[Fe+2]45(<-[O-]S(C(F)(F)F)(=O)=O)(<-[O-]S(=O)(=O)C(F)(F)F)<-[N](Cc6[n]->4cccc6)(Cc3ccc2)Cc2cccc[n]->52)c1",
    ] {
        let mut doc = imported(text)?;
        for atom in &mut doc.atoms {
            atom.position.x = -atom.position.x;
        }
        let metal = doc
            .atoms
            .iter()
            .find(|a| crate::joining::coordination_metal(a))
            .unwrap()
            .id;
        let original = cyclic_contacts(&doc, metal);
        let clean = native_cleanup::prepare(&Request::molecule("clean", doc))?;
        assert_eq!(cyclic_contacts(&clean.document, metal), original, "{text}");
    }
    Ok(())
}

#[test]
fn three_ring_donors_leave_distinct_gaps_for_terminal_ligands() -> anyhow::Result<()> {
    for text in [
        METHYL_TACN,
        UNEVEN_TRIAMINE,
        "[Br-]->[Cr+3]12(<-[Cl-])(<-[F-])<-N3(C)CCN->1(C)CCN->2(C)CC3",
    ] {
        let mut doc = imported(text)?;
        let metal = doc
            .atoms
            .iter()
            .find(|a| crate::joining::coordination_metal(a))
            .unwrap()
            .id;
        for atom in &mut doc.atoms {
            atom.position.x = -atom.position.x;
        }
        let order = cyclic_contacts(&doc, metal);
        assert_eq!(order.len(), 6);
        for pass in 0..=2 {
            if pass > 0 {
                doc = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
            }
            assert_eq!(cyclic_contacts(&doc, metal), order, "{text}");
            if text == UNEVEN_TRIAMINE {
                // This 15-membered ring already has room at the normal scale.
                for bond in doc.bonds.iter().filter(|b| b.order == 1) {
                    let a = doc.atom(bond.a).unwrap().position;
                    let b = doc.atom(bond.b).unwrap().position;
                    assert!((a.distance(b) - doc.drawing_style.bond_length_world).abs() < 0.1);
                }
            }
            let ink = scene::LabelInk::new(&doc);
            let site = doc.atom(metal).unwrap();
            let body = ink.ink_boxes(site);
            for (&a, &b) in order.iter().zip(order.iter().cycle().skip(1)) {
                let donor = doc.atom(a).unwrap();
                assert_ne!(
                    donor.element == "N",
                    doc.atom(b).unwrap().element == "N",
                    "{text}"
                );
                let span = scene::label_free_span(&doc, site, donor, &body, &ink.ink_boxes(donor));
                assert!(
                    span >= 0.18 * doc.drawing_style.bond_length_world,
                    "{text}: {span}"
                );
            }
            let points = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
            assert_eq!(
                crate::engine::coordination::faults(&doc, &points),
                0,
                "{text}"
            );
        }
    }
    Ok(())
}

#[test]
fn cleanup_preserves_the_winding_of_crowded_halides() -> anyhow::Result<()> {
    let mut doc = imported("[Br-]->[Cr+3]12(<-[Cl-])(<-[F-])<-N3(C)CCN->1(C)CCN->2(C)CC3")?;
    let metal = doc.atoms.iter().find(|a| a.element == "Cr").unwrap();
    let (id, center) = (metal.id, metal.position);
    let halides: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| (b.b == id && doc.atom(b.a)?.element != "N").then_some(b.a))
        .collect();
    // Two halides now point towards the same gap. Greedily taking the
    // closest one for the second halide would swap it with the third.
    let first = doc.atom(halides[0]).unwrap().position;
    for (&atom, angle) in halides.iter().zip([0., 205., 255.]) {
        doc.atom_mut(atom).unwrap().position = first.turned(center, angle);
    }
    let order = |drawing: &Document| {
        let mut ids = cyclic_contacts(drawing, id);
        ids.retain(|i| halides.contains(i));
        let start = ids.iter().position(|&i| i == halides[0]).unwrap();
        ids.rotate_left(start);
        ids
    };
    assert_eq!(order(&doc), halides);
    for _ in 0..2 {
        let expected = order(&doc);
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", doc.clone()))?;
        assert_eq!(order(&cleaned.document), expected);
        for atom in &mut doc.atoms {
            atom.position.x = -atom.position.x;
        }
    }
    Ok(())
}

#[test]
fn crowded_macrocycles_keep_their_donor_order_and_axial_bonds() -> anyhow::Result<()> {
    for text in [
        CHARGED_TACN,
        LARGER_TRIAMINE,
        "C1CN2->[Cu+]34<-N(CCCS->3CC2)CCS->4C1",
        "CC1(C)C2=N3->[Zn+4]45(<-[Cl-])<-[n-]6c(ccc6C(c6ccccc6)=c6ccc([n-]->46)=C(c4ccccc4)c4ccc1[n-]->54)C(c1ccccc1)=C3C=C2",
        "CN12->[Ni+2]34(<-[Cl-])<-N(C)(CCCN->3(C)CCN->4(C)CCC1)CC2",
        "CN12->[Ni+2]34(Cl)<-N(C)(CCCN->3(C)CCN->4(C)CCC1)CC2",
        FUSED_CROWN,
        CROWN,
        "[Cl-]->[Co+3]123(<-[Cl-])<-N4CCCN->1CCN->2(Cc1c2ccccc2cc2ccccc12)CCCN->3CC4",
        "[O-2]->[Re+5]123(<-[Cl-])<-[N-]4CCN->1CCN->2CCN->3CC4",
        "[Cl-]->[Zn+2]123<-N4=Cc5ccccc5N->1CCN->2=Cc1ccccc1N->3CC4",
        "O1CC[O]2->[Sc+3]345(<-[Cl-])(<-[Cl-])<-[O](CC1)CC[O]->3CC[O]->4CC[O]->5c1c2cc2ccccc2c1",
        "[O]12->[Sc+3]345(<-[Cl-])(<-[Cl-])<-[O](CCOCC[O]->3CC[O]->4CC[O]->5CC1)c1c2c2c(cc1)cccc2",
        "[Cl-]->[Sc+3]1234(<-[Cl-])<-O5CCOCCO->1CCO->2CCO->3CCO->4c6c5ccc7ccccc67",
        "[Cl-]->[Sc+3]1234(<-[Cl-])<-O5CCN(C)CCO->1CCO->2CCO->3CCO->4CC5",
        "c1cc2[n]3->[Cd+2]4567(<-[n]8c9c3c1ccc9ccc8C(C)=[N]->4CC[O]->5CC[O]->6CC[N]->7=C2C)<-[Br-]",
        "c12ccc3ccc4[n]5->[Cd+2]6789(<-[n](c1c53)c(cc2)C(C)=[N]->6CC[O]->7CC[O]->8CC[N]->9=C4C)<-[Br-]",
        "C1C[O]2->[Sc+3]345(<-[Cl-])(<-[Cl-])<-[O](CCO1)CC[O]->3CC[O]->4CC[O]->5CC2",
        "c1cc2[n]3->[Cd+2]4567(<-[N](=C(C)c3c1)CC[S]->4CC[S]->5CC[S]->6CC[N]->7=C2C)<-[Br-]",
    ] {
        let mut doc = imported(text)?;
        let metal = doc
            .atoms
            .iter()
            .find(|a| crate::joining::coordination_metal(a))
            .unwrap()
            .id;
        let order = |drawing: &Document| {
            let site = drawing.atom(metal).unwrap();
            let p = site.position;
            let length = drawing.drawing_style.bond_length_world;
            let mut center = crate::document::Point::default();
            let mut n = 0.;
            let order = cyclic_contacts(drawing, metal);
            let ink = scene::LabelInk::new(drawing);
            let body = ink.ink_boxes(site);
            for b in &drawing.bonds {
                let id = if b.a == metal {
                    b.b
                } else if b.b == metal {
                    b.a
                } else {
                    continue;
                };
                let donor = drawing.atom(id).unwrap();
                let q = donor.position;
                // Only atoms connected to the ligand count towards its centre.
                if drawing.bonds.iter().any(|edge| {
                    (edge.a == id && edge.b != metal) || (edge.b == id && edge.a != metal)
                }) {
                    center = center.offset(q.x, q.y);
                    n += 1.;
                }
                let visible =
                    scene::label_free_span(drawing, site, donor, &body, &ink.ink_boxes(donor));
                assert!(
                    visible >= 0.18 * length,
                    "{text}: {} {visible}",
                    donor.element
                );
            }
            // One of the six crown donors has no metal bond. Its
            // position still counts towards the centre of the cavity.
            if site.element == "Sc" {
                assert_eq!(n, 5.);
                let free = drawing
                    .atoms
                    .iter()
                    .find(|atom| {
                        matches!(atom.element.as_str(), "O" | "N")
                            && drawing.bond_between(metal, atom.id).is_none()
                    })
                    .unwrap();
                if free.element == "N" {
                    for b in &drawing.bonds {
                        if b.a == free.id || b.b == free.id {
                            let id = if b.a == free.id { b.b } else { b.a };
                            assert!(
                                drawing.atom(id).unwrap().position.distance(p)
                                    > free.position.distance(p),
                                "{text}"
                            );
                        }
                    }
                }
                center = center.offset(free.position.x, free.position.y);
                n += 1.;
            }
            if matches!(site.element.as_str(), "Sc" | "Cd") {
                assert_eq!(n, 6.);
                assert_eq!(order.len(), 7);
                let mut lengths = Vec::new();
                for bond in &drawing.bonds {
                    if bond.a != metal && bond.b != metal {
                        let a = drawing.atom(bond.a).unwrap().position;
                        let b = drawing.atom(bond.b).unwrap().position;
                        lengths.push(a.distance(b));
                    }
                }
                let low = lengths.iter().copied().reduce(f32::min).unwrap();
                let high = lengths.iter().copied().reduce(f32::max).unwrap();
                assert!(
                    high <= 1.1 * low && high < 1.4 * length,
                    "{text}: {low} .. {high}"
                );
                for a in drawing.atoms.iter().filter(|a| a.element == "C") {
                    let neighbours: Vec<_> = drawing
                        .bonds
                        .iter()
                        .filter_map(|b| {
                            let id = if b.a == a.id {
                                b.b
                            } else if b.b == a.id {
                                b.a
                            } else {
                                return None;
                            };
                            Some(drawing.atom(id)?.position)
                        })
                        .collect();
                    if let [p, q, r] = neighbours.as_slice()
                        && site.element == "Cd"
                    {
                        // At a substituted trigonal carbon, the three vectors sum to zero.
                        let centroid = p.lerp(*q, 0.5).lerp(*r, 1. / 3.);
                        assert!(
                            centroid.distance(a.position) < 0.03 * low,
                            "{text}: skewed substituent at {}",
                            a.id
                        );
                    }
                    if let [p, q] = neighbours.as_slice() {
                        let bend = crate::graphics::segment_distance(a.position, *p, *q);
                        assert!(bend > 0.4 * low, "{text}: shallow corner at {}", a.id);
                    }
                }
            }
            center.x /= n;
            center.y /= n;
            assert!(p.distance(center) < 0.1 * length, "{text}");
            let points = drawing.atoms.iter().map(|a| (a.id, a.position)).collect();
            assert_eq!(
                crate::engine::coordination::faults(drawing, &points),
                0,
                "{text}"
            );
            order
        };
        // A fresh template must not undo the user's reflection or switch
        // the axial ligand to another equally wide gap in a symmetric ring.
        for atom in &mut doc.atoms {
            atom.position.x = -atom.position.x;
        }
        let original = order(&doc);
        for _ in 0..2 {
            doc = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
            assert_eq!(order(&doc), original, "{text}");
        }
    }
    Ok(())
}

#[test]
fn bulky_monodentate_ligands_stay_compact_on_import_and_cleanup() -> anyhow::Result<()> {
    let ph = "P(c1ccccc1)(c1ccccc1)c1ccccc1";
    let ortho = "P(c1ccccc1)(c1ccccc1)c1ccccc1C";
    let perfluoroaryl = "c1c(F)c(F)c(F)c(F)c1F";
    let fluorinated = format!("P({perfluoroaryl})({perfluoroaryl}){perfluoroaryl}");
    for (text, maximum) in [
        (format!("[Pd](<-{ph})(<-{ph})(<-{ph})<-{ph}"), 3.3),
        (format!("[Pd](<-{ortho})(<-{ortho})(<-{ortho})<-{ortho}"), 3.3),
        (format!("[Rh+](<-[Cl-])(<-{ortho})(<-{ortho})<-{ortho}"), 3.3),
        // A fluorine on both sides of every ring can cross the next
        // ring when a compressed bond regains its normal length.
        (format!("[Pd+2](<-[Cl-])(<-[Cl-])(<-{fluorinated})<-{fluorinated}"), 4.75),
        // A different traversal can turn two ortho methyls into the same
        // corner. Give both fans equal clearance without stretching P–C.
        ("c1ccccc1[P](c1ccccc1)(c1ccccc1C)->[Rh+](<-[P](c1ccccc1)(c1c(cccc1)C)c1ccccc1)(<-[Cl-])<-[P](c1ccccc1)(c1ccccc1)c1ccccc1C".into(), 4.25),
        ("c1ccccc1[P](->[Pd](<-[P](c1ccccc1)(c1ccccc1)c1ccccc1C)(<-[P](c1ccccc1)(c1ccccc1)c1ccccc1C)<-[P](c1ccccc1)(c1c(C)cccc1)c1ccccc1)(c1ccccc1)c1ccccc1C".into(), 4.25),
        // The same corner needs extra clearance for printed halogens.
        ("c1ccccc1[P](c1ccccc1)(c1ccccc1F)->[Rh+](<-[P](c1ccccc1)(c1c(cccc1)F)c1ccccc1)(<-[Cl-])<-[P](c1ccccc1)(c1ccccc1)c1ccccc1F".into(), 4.75),
        ("c1ccccc1[P](->[Pd](<-[P](c1ccccc1)(c1ccccc1)c1ccccc1Cl)(<-[P](c1ccccc1)(c1ccccc1)c1ccccc1Cl)<-[P](c1ccccc1)(c1c(Cl)cccc1)c1ccccc1)(c1ccccc1)c1ccccc1Cl".into(), 4.75),
        ("Cl[Ru](Cl)(=Cc1ccccc1)(<-P(C1CCCCC1)(C1CCCCC1)C1CCCCC1)=C1N(c2c(C)cc(C)cc2C)CCN1c2c(C)cc(C)cc2C".into(), 2.35),
        // Starting on the NHC changes the initial tilt of the benzylidene ring.
        ("Cc1cc(C)c(N2CCN(c3c(C)cc(C)cc3C)[C]2=[Ru]([Cl])([Cl])(=[CH]c2ccccc2)<-[P](C2CCCCC2)(C2CCCCC2)C2CCCCC2)c(C)c1".into(), 2.35),
    ] {
        let imported = imported(&text)?;
        let cleaned = native_cleanup::prepare(&Request::molecule("clean", imported.clone()))?;
        let mut nature = imported.clone();
        nature.drawing_style.set_bond_length(10.8);
        nature.drawing_style.font_size_pt = 6.;
        let scale = nature.drawing_style.bond_length_world / imported.drawing_style.bond_length_world;
        for a in &mut nature.atoms {
            a.position.x *= scale;
            a.position.y *= scale;
        }
        assert!(crate::engine::coordination::layout(&mut nature, None));
        for (stage, doc) in [("import",&imported),("cleanup",&cleaned.document),("Nature",&nature)] {
            let positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
            assert_eq!(crate::engine::coordination::faults(doc, &positions), 0, "{stage} {text}");
            for bond in &doc.bonds {
                let a = doc.atom(bond.a).unwrap();
                let b = doc.atom(bond.b).unwrap();
                let length = a.position.distance(b.position) / doc.drawing_style.bond_length_world;
                let range = if crate::joining::coordination_metal(a) || crate::joining::coordination_metal(b) {
                    1.3..maximum
                } else {
                    // Avoid simply transferring the extra length to a pendant bond.
                    0.95..1.45
                };
                assert!(range.contains(&length), "{stage} {text}: {}–{} length {length}", a.id, b.id);
            }
        }
    }
    Ok(())
}

#[test]
fn repeated_layout_keeps_clearance_for_already_straight_ortho_bonds() -> anyhow::Result<()> {
    for ligand in [
        "P(c1ccccc1)(c1ccccc1)c1c(F)cccc1F",
        "P(c1ccccc1F)(c1ccccc1F)c1ccccc1F",
        "P(c1ccccc1C)(c1ccccc1C)c1ccccc1C",
    ] {
        let text = format!("[Pd+2](<-[Cl-])(<-[Cl-])(<-{ligand})<-{ligand}");
        let original = imported(&text)?;
        let metal = original.atoms.iter().find(|a| a.element == "Pd").unwrap();
        let mut drawing = original.clone();
        for _ in 0..2 {
            assert!(crate::engine::coordination::layout(&mut drawing, None));
            let center = drawing.atom(metal.id).unwrap().position;
            for atom in &original.atoms {
                let before = atom.position.distance(metal.position);
                let after = drawing.atom(atom.id).unwrap().position.distance(center);
                assert!((before - after).abs() < 0.01, "{text}: {}", atom.id);
            }
        }
    }
    Ok(())
}

#[test]
fn cleanup_keeps_explicit_alkene_geometry_in_metal_complexes() -> anyhow::Result<()> {
    let mut assignments = Vec::new();
    for text in ["Cl[Pt](Cl)(<-N)<-N/C=C/F", r"Cl[Pt](Cl)(<-N)<-N/C=C\F"] {
        let doc = imported(text)?;
        let expected =
            smiles::write::write(&molecular::prepare(&doc)?.state, Default::default())?.text;
        let clean = native_cleanup::prepare(&Request::molecule("clean", doc))?.document;
        let actual =
            smiles::write::write(&molecular::prepare(&clean)?.state, Default::default())?.text;
        assert_eq!(expected, actual);
        assignments.push(actual);
    }
    assert_ne!(assignments[0], assignments[1]);
    Ok(())
}

#[test]
fn adjacent_phosphines_clear_each_other_without_changing_square_planar_axes() -> anyhow::Result<()>
{
    let ph = "P(c1ccccc1)(c1ccccc1)c1ccccc1";
    let ortho = "P(c1ccccc1)(c1ccccc1)c1ccccc1C";
    for n in 1..=3 {
        for (text, trans) in [
            (format!("[Ir@SP{n}](Cl)(<-{ph})(<-[C-]#[O+])<-{ph}"), 1),
            (
                format!("[Pd@SP{n}+2](<-[Cl-])(<-[Cl-])(<-{ortho})<-{ortho}"),
                2,
            ),
        ] {
            let original = imported(&text)?;
            let cleaned = native_cleanup::prepare(&Request::molecule("clean", original.clone()))?;
            for doc in [&original, &cleaned.document] {
                let metal = doc
                    .atoms
                    .iter()
                    .find(|a| crate::joining::coordination_metal(a))
                    .unwrap();
                assert!(molecular::coordination_matches(doc, metal.id), "{text}");
                let positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
                assert_eq!(
                    crate::engine::coordination::faults(doc, &positions),
                    0,
                    "{text}"
                );
                let mut donors = doc.atoms.iter().filter(|a| a.element == "P");
                let a = donors.next().unwrap().position;
                let b = donors.next().unwrap().position;
                let opposite = a.lerp(b, 0.5).distance(metal.position) < 0.01;
                assert_eq!(opposite, n == trans, "{text}");
            }
        }
    }
    Ok(())
}

#[test]
fn tagged_organic_ligands_keep_their_clearance_during_cleanup() -> anyhow::Result<()> {
    let mut doc = imported("CC[Co@OH1](CC)(Cl)(Br)(I)F")?;
    let metal = doc.atoms.iter().find(|a| a.element == "Co").unwrap().id;
    for _ in 0..2 {
        let next = native_cleanup::prepare(&Request::molecule("clean", doc))?;
        doc = next.document;
        assert!(molecular::coordination_matches(&doc, metal));
        let center = doc.atom(metal).unwrap().position;
        let sphere = doc.atom(metal).unwrap().stereo.as_ref().unwrap();
        for &id in &sphere.neighbors {
            assert!(
                center.distance(doc.atom(id).unwrap().position)
                    > 1.6 * doc.drawing_style.bond_length_world
            );
        }
    }
    let terminal = doc
        .atoms
        .iter()
        .find(|a| a.element == "C" && !doc.bonds.iter().any(|b| b.connects(a.id, metal)))
        .unwrap()
        .id;
    let mut request = Request::molecule("clean", doc.clone());
    request.cleanup = Some(cleanup::Options {
        scope: cleanup::Scope::SelectedAtoms,
        ..Default::default()
    });
    request.selected_ids = Some(vec![terminal]);
    let after = native_cleanup::prepare(&request)?.document;
    assert!(molecular::coordination_matches(&after, metal));
    for (a, b) in doc.bonds.iter().zip(&after.bonds) {
        if a.a == metal || a.b == metal {
            assert_eq!(a, b);
        }
    }
    Ok(())
}

#[test]
fn an_ambiguous_oxo_projection_keeps_its_warning_and_configuration() -> anyhow::Result<()> {
    let input = "[Mo@OH1](=O)(=O)(Cl)(Br)(F)I";
    let Preparation::Complete(import) = prepare(Request::import_smiles(input))? else {
        anyhow::bail!("expected complex")
    };
    let center = import
        .document
        .atoms
        .iter()
        .find(|a| a.element == "Mo")
        .unwrap();
    let stereo = center.stereo.clone().unwrap();
    let id = center.id;
    let cleaned = native_cleanup::prepare(&Request::molecule("clean", import.document))?;
    assert_eq!(cleaned.document.atom(id).unwrap().stereo, Some(stereo));
    assert!(cleaned.warnings.iter().any(|w| w.contains("unambiguously")));
    Ok(())
}

#[test]
fn pi_contacts_round_trip_drawing_formats() -> anyhow::Result<()> {
    use crate::exchange::{drawing, from_cdx, to_cdx};
    for (input, sizes) in [
        (
            "[Ni]%10%11%12%13%14%15(<-C1=C->%10CCC->%11=C->%12CC1)<-C1=C->%13CCC->%14=C->%15CC1",
            vec![2, 2, 2, 2],
        ),
        (
            "[Fe]123(<-C4=C->1C->2=C->3CC4)(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            vec![4],
        ),
        (
            "[O+]#[C-]->[Mn+]1234(<-[C-]#[O+])(<-[C-]#[O+])<-C5=C->1[CH-]->2C->3=C->4C5",
            vec![5],
        ),
        (
            "[Cr]%10%11%12%13%14(<-c1c->%10c->%11c->%12c->%13c->%141)(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            vec![6],
        ),
    ] {
        let doc = imported(input)?;
        let xml = drawing::write(&doc, Default::default())?;
        let cdx = to_cdx(&xml).map_err(anyhow::Error::msg)?;
        for markup in [xml, from_cdx(&cdx).map_err(anyhow::Error::msg)?] {
            let reopened = crate::chemistry::cdxml::import_cdxml(&markup)?.document;
            assert_eq!(
                reopened
                    .atoms
                    .iter()
                    .filter(|a| a.display.hide_charge)
                    .count(),
                doc.atoms.iter().filter(|a| a.display.hide_charge).count(),
                "{input}"
            );
            assert_eq!(
                reopened.bonds.iter().filter(|b| b.is_dative()).count(),
                doc.bonds.iter().filter(|b| b.is_dative()).count()
            );
            assert_eq!(
                scene::grouped_contacts(&reopened)
                    .iter()
                    .map(Vec::len)
                    .collect::<Vec<_>>(),
                sizes
            );
        }
    }
    Ok(())
}
