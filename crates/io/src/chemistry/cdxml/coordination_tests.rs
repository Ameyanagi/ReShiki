use super::{assemble_cdxml, prepare_cdxml};
use crate::chemistry;
use crate::{
    bonds::BondPreset,
    document::{Document, Point},
    exchange::drawing,
    joining,
};

fn covalent_frame() -> Document {
    let mut doc = Document::default();
    let metal = doc.add_atom("Pt", Point::default());
    for (element, point, display) in [
        ("F", Point::new(42., 0.), "wedge"),
        ("Cl", Point::new(0., 42.), "hash"),
        ("Br", Point::new(-42., 0.), "plain"),
        ("I", Point::new(0., -42.), "plain"),
    ] {
        let ligand = doc.add_atom(element, point);
        doc.add_bond(metal, ligand, 1, display);
        doc.bonds.last_mut().unwrap().projection = display != "plain";
    }
    doc
}

fn assert_frame(doc: &Document, expected: &Document) {
    assert!(doc.atoms.iter().all(|a| a.stereo.is_none()));
    assert_eq!(doc.bonds.len(), expected.bonds.len());
    for (bond, source) in doc.bonds.iter().zip(&expected.bonds) {
        assert_eq!(bond.order, 1);
        assert_eq!(bond.display, source.display);
        assert_eq!(bond.projection, source.projection);
        assert_eq!(
            doc.atom(bond.a).unwrap().element,
            expected.atom(source.a).unwrap().element
        );
        assert!(bond.stereo.is_none());
    }
}

fn ruthenium_wedge_reporter(narrow_at_center: bool) -> Document {
    let mut doc = Document::default();
    let center = doc.add_atom("Ru", Point::default());
    // #1287: the two labelled chlorides must keep their tapered bond paint
    // beside a terminal double bond and the two plain carbon substituents.
    for (element, position, order, display) in [
        ("Cl", Point::new(-36., -21.), 1, "hash"),
        ("Cl", Point::new(42., 0.), 1, "wedge"),
        ("C", Point::new(0., -42.), 2, "plain"),
        ("C", Point::new(-21., 36.), 1, "plain"),
        ("C", Point::new(21., 36.), 1, "plain"),
    ] {
        let ligand = doc.add_atom(element, position);
        let (a, b) = if narrow_at_center || display == "plain" {
            (center, ligand)
        } else {
            (ligand, center)
        };
        doc.add_bond(a, b, order, display);
    }
    doc
}

fn silicon_wedge_drawing(display: &str, narrow_at_center: bool) -> Document {
    let mut doc = Document::default();
    let center = doc.add_atom("Si", Point::default());
    // Four different ligands give Si a valid tetrahedral configuration when
    // the marker narrows at Si; each marker is tested independently.
    for (element, position) in [
        ("Cl", Point::new(-36., -21.)),
        ("Br", Point::new(42., 0.)),
        ("F", Point::new(0., -42.)),
        ("I", Point::new(0., 42.)),
    ] {
        let ligand = doc.add_atom(element, position);
        let marker = element == "Cl";
        let (a, b) = if marker && !narrow_at_center {
            (ligand, center)
        } else {
            (center, ligand)
        };
        doc.add_bond(a, b, 1, if marker { display } else { "plain" });
    }
    doc
}

fn assert_wedge_drawing(doc: &Document, expected: &Document) {
    assert_eq!(
        doc.atoms
            .iter()
            .map(|atom| &atom.element)
            .collect::<Vec<_>>(),
        expected
            .atoms
            .iter()
            .map(|atom| &atom.element)
            .collect::<Vec<_>>()
    );
    assert_eq!(doc.bonds.len(), expected.bonds.len());
    let atom_index = |document: &Document, id| {
        document
            .atoms
            .iter()
            .position(|atom| atom.id == id)
            .unwrap()
    };
    for (actual, source) in doc.bonds.iter().zip(&expected.bonds) {
        assert_eq!(actual.order, source.order);
        assert_eq!(actual.display, source.display);
        // The first native endpoint is the narrow end for both wedge paints.
        // Compare atom ordinals so the two Cl and three C atoms stay distinct.
        assert_eq!(atom_index(doc, actual.a), atom_index(expected, source.a));
        assert_eq!(atom_index(doc, actual.b), atom_index(expected, source.b));
    }
}

#[test]
fn reporter_ruthenium_cdxml_and_cdx_keep_elements_wedges_and_narrow_ends()
-> Result<(), Box<dyn std::error::Error>> {
    for narrow_at_center in [true, false] {
        let doc = ruthenium_wedge_reporter(narrow_at_center);
        let xml = drawing::write(&doc, Default::default())?;
        assert!(xml.contains("Display=\"WedgedHashBegin\""));
        assert!(xml.contains("Display=\"WedgeBegin\""));
        for decoded in [
            xml.clone(),
            crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml)?)?,
        ] {
            let imported = assemble_cdxml(&prepare_cdxml(&decoded)?)?.into_document()?;
            assert_wedge_drawing(&imported.document, &doc);
        }
    }
    Ok(())
}

#[test]
fn silicon_cdxml_and_cdx_keep_wedge_and_hash_at_either_narrow_end()
-> Result<(), Box<dyn std::error::Error>> {
    for display in ["wedge", "hash"] {
        for narrow_at_center in [true, false] {
            let doc = silicon_wedge_drawing(display, narrow_at_center);
            let xml = drawing::write(&doc, Default::default())?;
            for decoded in [
                xml.clone(),
                crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml)?)?,
            ] {
                let imported = assemble_cdxml(&prepare_cdxml(&decoded)?)?.into_document()?;
                assert_wedge_drawing(&imported.document, &doc);
            }
        }
    }
    Ok(())
}

#[test]
fn hand_authored_ruthenium_chloride_begin_and_end_displays_keep_their_narrow_atom()
-> Result<(), Box<dyn std::error::Error>> {
    for (display, retained, narrow_at_center) in [
        ("WedgeBegin", "wedge", true),
        ("WedgeEnd", "wedge", false),
        ("WedgedHashBegin", "hash", true),
        ("WedgedHashEnd", "hash", false),
    ] {
        let xml = format!(
            "<CDXML BondLength='14.4'><page id='1'><fragment id='2'>\
             <n id='3' p='0 0' Element='44'/><n id='4' p='42 0' Element='17'/>\
             <b id='5' B='3' E='4' Order='1' Display='{display}'/>\
             </fragment></page></CDXML>"
        );
        for decoded in [
            xml.clone(),
            crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml)?)?,
        ] {
            let imported = assemble_cdxml(&prepare_cdxml(&decoded)?)?.into_document()?;
            let doc = &imported.document;
            let bond = &doc.bonds[0];
            assert_eq!(bond.display, retained, "{display}");
            assert_eq!(bond.order, 1);
            assert_eq!(
                doc.atom(bond.a).unwrap().element,
                if narrow_at_center { "Ru" } else { "Cl" },
                "{display}"
            );
            assert_eq!(
                doc.atom(bond.b).unwrap().element,
                if narrow_at_center { "Cl" } else { "Ru" },
                "{display}"
            );
            let rewritten = drawing::write(doc, Default::default())?;
            let tree = roxmltree::Document::parse(&rewritten)?;
            let written = tree.descendants().find(|n| n.has_tag_name("b")).unwrap();
            // Native covalent bonds canonicalize ...End by swapping endpoints.
            // Re-export uses ...Begin with the same physical narrow atom.
            assert_eq!(
                written.attribute("Display"),
                Some(if retained == "wedge" {
                    "WedgeBegin"
                } else {
                    "WedgedHashBegin"
                })
            );
            let reopened = assemble_cdxml(&prepare_cdxml(&rewritten)?)?.into_document()?;
            assert_wedge_drawing(&reopened.document, doc);
        }
    }
    Ok(())
}

#[test]
fn reporter_ruthenium_wedges_do_not_change_smiles_from_the_all_plain_drawing()
-> Result<(), Box<dyn std::error::Error>> {
    for narrow_at_center in [true, false] {
        let doc = ruthenium_wedge_reporter(narrow_at_center);
        let mut plain = doc.clone();
        for bond in &mut plain.bonds {
            bond.display = "plain".into();
        }
        let smiles = |drawing: &Document| -> Result<String, Box<dyn std::error::Error>> {
            let molecule = chemistry::document::prepare(drawing)?;
            Ok(chemistry::smiles::write::write(&molecule.state, Default::default())?.text)
        };
        assert_eq!(smiles(&doc)?, smiles(&plain)?);
    }
    Ok(())
}

#[tokio::test]
async fn placed_coordination_templates_export_and_analyze_without_tetrahedral_stereo()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::templates::{Connection, LIBRARY};

    let frames: Vec<_> = LIBRARY
        .iter()
        .filter(|template| template.group == "Coordination geometry")
        .collect();
    assert_eq!(frames.len(), 3);
    for template in frames {
        let (doc, _) = template.place(
            &Document::default(),
            Point::new(120., 84.),
            None,
            8.,
            template.anchor,
            Connection::Connect,
        )?;
        let molecule = chemistry::document::prepare(&doc)?;
        assert!(
            molecule
                .state
                .metadata
                .atoms
                .iter()
                .all(|a| a.chiral_tag == 0)
        );
        let smiles = chemistry::smiles::write::write(&molecule.state, Default::default())?.text;
        assert!(!smiles.contains('@'));
        let response = crate::engine::native_response::execute_with_config(
            crate::engine::Request::molecule("analyze", doc.clone()),
            Some(crate::engine::native_response::Config::in_process()),
        )
        .await?;
        assert_eq!(response.analysis.unwrap().smiles, smiles);
        assert!(
            response
                .document
                .unwrap()
                .atoms
                .iter()
                .all(|a| a.stereo.is_none())
        );
        let file = drawing::write(&doc, Default::default())?;
        let (clipboard, notices) = drawing::write_clipboard(&doc)?;
        assert!(!notices.iter().any(|n| n.contains("plain lines")));
        for xml in [file, clipboard] {
            assert_eq!(xml.matches("AS=\"N\"").count(), 1);
            assert_eq!(
                xml.matches("Display=\"WedgeBegin\"").count(),
                doc.bonds.iter().filter(|b| b.display == "wedge").count()
            );
            assert_eq!(
                xml.matches("Display=\"WedgedHashBegin\"").count(),
                doc.bonds.iter().filter(|b| b.display == "hash").count()
            );
            for decoded in [
                xml.clone(),
                crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml)?)?,
            ] {
                let imported = assemble_cdxml(&prepare_cdxml(&decoded)?)?.into_document()?;
                assert_frame(&imported.document, &doc);
                assert_eq!(
                    chemistry::smiles::write::write(&imported.molecule.state, Default::default())?
                        .text,
                    smiles
                );
            }
        }
        let mol = super::super::molfile::write_document(&doc)?;
        let imported = super::super::molfile::read(&mol)?;
        assert!(
            imported
                .molecule
                .state
                .metadata
                .atoms
                .iter()
                .all(|a| a.chiral_tag == 0)
        );
        assert_eq!(
            chemistry::smiles::write::write(&imported.molecule.state, Default::default())?.text,
            smiles
        );
    }
    Ok(())
}

#[test]
fn ordinary_metal_wedges_keep_captured_and_drawn_stereo_in_editable_interchange()
-> Result<(), Box<dyn std::error::Error>> {
    let mut source = covalent_frame();
    for bond in &mut source.bonds {
        bond.projection = false;
    }
    source.bonds[1].display = "plain".into();
    for display in ["wedge", "hash", "hollow_wedge", "bold", "hashed"] {
        let mut drawn = source.clone();
        drawn.bonds[0].display = display.into();
        let expected = chemistry::document::prepare(&drawn)?;
        let tag = expected.state.metadata.atoms[0].chiral_tag;
        assert!(matches!(tag, 1 | 2));
        let smiles = chemistry::smiles::write::write(&expected.state, Default::default())?.text;
        assert!(smiles.contains('@'));
        for captured in [false, true] {
            let mut doc = drawn.clone();
            if captured {
                doc.atoms[0].stereo = Some(crate::document::AtomStereo {
                    winding: if tag == 1 { "cw" } else { "ccw" }.into(),
                    neighbors: doc.bonds.iter().map(|b| b.b).collect(),
                });
            }
            let before = doc.clone();
            let file = drawing::write(&doc, Default::default())?;
            let (clipboard, _) = drawing::write_clipboard(&doc)?;
            for xml in [file, clipboard] {
                for decoded in [
                    xml.clone(),
                    crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml)?)?,
                ] {
                    let imported = assemble_cdxml(&prepare_cdxml(&decoded)?)?.into_document()?;
                    assert!(imported.document.atoms[0].stereo.is_some());
                    assert!(imported.document.bonds.iter().all(|b| !b.projection));
                    assert_eq!(
                        chemistry::smiles::write::write(
                            &imported.molecule.state,
                            Default::default()
                        )?
                        .text,
                        smiles
                    );
                }
                assert!(!xml.contains("AS=\"N\""));
            }
            assert_eq!(doc, before);
        }
    }
    Ok(())
}

fn ordinary_metal_xml(stereo: &str) -> String {
    format!(
        "<CDXML BondLength='14.4'><page id='1'><fragment id='2'><n id='3' p='0 0' Element='78' {stereo}/><n id='4' p='40 0' Element='9'/><n id='5' p='0 40' Element='17'/><n id='6' p='-40 0' Element='35'/><n id='7' p='0 -40' Element='53'/><b id='8' B='3' E='4' Order='1' Display='WedgeBegin'/><b id='9' B='3' E='5' Order='1'/><b id='10' B='3' E='6' Order='1'/><b id='11' B='3' E='7' Order='1'/></fragment></page></CDXML>"
    )
}

#[test]
fn metal_wedges_without_a_no_stereocentre_marker_stay_tetrahedral()
-> Result<(), Box<dyn std::error::Error>> {
    for stereo in ["", "AS='R'", "AS='U'"] {
        let xml = ordinary_metal_xml(stereo);
        for decoded in [
            xml.clone(),
            crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml)?)?,
        ] {
            let prepared = prepare_cdxml(&decoded)?;
            assert!(matches!(
                prepared.molecule.state.metadata.atoms[0].chiral_tag,
                1 | 2
            ));
            let imported = assemble_cdxml(&prepared)?.into_document()?;
            assert!(imported.document.atoms[0].stereo.is_some());
            assert!(imported.document.bonds.iter().all(|b| !b.projection));
        }
    }
    Ok(())
}

#[test]
fn covalent_coordination_frames_keep_projection_in_editable_interchange()
-> Result<(), Box<dyn std::error::Error>> {
    let doc = covalent_frame();
    let before = doc.clone();
    let expected = chemistry::document::prepare(&doc)?;
    assert!(
        expected
            .state
            .metadata
            .atoms
            .iter()
            .all(|a| a.chiral_tag == 0)
    );
    let smiles = chemistry::smiles::write::write(&expected.state, Default::default())?.text;
    assert!(!smiles.contains('@'));
    let file = drawing::write(&doc, Default::default())?;
    let (clipboard, notices) = drawing::write_clipboard(&doc)?;
    assert!(!notices.iter().any(|n| n.contains("plain lines")));
    for xml in [file, clipboard] {
        assert_eq!(xml.matches("AS=\"N\"").count(), 1);
        assert!(xml.contains("Order=\"1\" Display=\"WedgeBegin\""));
        assert!(xml.contains("Order=\"1\" Display=\"WedgedHashBegin\""));
        for decoded in [
            xml.clone(),
            crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml)?)?,
        ] {
            let prepared = prepare_cdxml(&decoded)?;
            assert!(
                prepared
                    .molecule
                    .state
                    .metadata
                    .atoms
                    .iter()
                    .all(|a| a.chiral_tag == 0)
            );
            let imported = assemble_cdxml(&prepared)?.into_document()?;
            assert_frame(&imported.document, &doc);
            assert_eq!(
                chemistry::smiles::write::write(&imported.molecule.state, Default::default())?.text,
                smiles
            );
        }
    }
    let mol = super::super::molfile::write_document(&doc)?;
    let reparsed = super::super::molfile::read(&mol)?;
    assert!(
        reparsed
            .molecule
            .state
            .metadata
            .atoms
            .iter()
            .all(|a| a.chiral_tag == 0)
    );
    assert_eq!(
        chemistry::smiles::write::write(&reparsed.molecule.state, Default::default())?.text,
        smiles
    );
    assert_eq!(doc, before);
    Ok(())
}

#[tokio::test]
async fn coordination_stereo_keeps_frame_depth_and_warns_on_editable_export()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::{engine::LocalEngine, formats};

    let engine = LocalEngine::default();
    for (text, pairs) in [
        ("F[Co@OH1](Cl)(Br)(I)(N)O", 2),
        ("F[Fe@TB1](Cl)(Br)(I)N", 1),
        ("[P@TB5](F)(Cl)(Br)(I)N", 1),
        ("[Pt@SP1](F)(Cl)(Br)I", 0),
    ] {
        let doc = formats::read(text.as_bytes().to_vec(), "smiles").await?;
        for format in ["cdxml", "cdx", "clipboard"] {
            let (xml, notices) = if format == "clipboard" {
                drawing::write_clipboard(&doc)?
            } else {
                let (bytes, notices) = formats::write_with_details(
                    doc.clone(),
                    format,
                    &engine,
                    formats::SvgText::Live,
                )
                .await?;
                let xml = if format == "cdx" {
                    crate::exchange::from_cdx(&bytes)?
                } else {
                    String::from_utf8(bytes)?
                };
                (xml, notices)
            };
            assert!(
                notices
                    .iter()
                    .any(|n| n.contains("omits explicit coordination")),
                "{text} {format}: {notices:?}"
            );
            assert!(!notices.iter().any(|n| n.contains("plain lines")));
            assert_eq!(xml.matches("AS=\"N\"").count(), usize::from(pairs > 0));
            assert_eq!(xml.matches("Display=\"WedgeBegin\"").count(), pairs);
            assert_eq!(xml.matches("Display=\"WedgedHashBegin\"").count(), pairs);
            let imported = assemble_cdxml(&prepare_cdxml(&xml)?)?.into_document()?;
            assert_frame(&imported.document, &doc);
        }
    }
    Ok(())
}

#[test]
fn four_coordinate_frame_requires_a_metal_or_coordination_assignment_at_the_narrow_end()
-> Result<(), Box<dyn std::error::Error>> {
    for display in ["wedge", "hash", "hollow_wedge", "bold", "hashed"] {
        let mut doc = covalent_frame();
        doc.bonds[0].display = display.into();
        for boundary in ["nonmetal", "wide_metal"] {
            let mut source = doc.clone();
            if boundary == "nonmetal" {
                source.atoms[0].element = "C".into();
            } else {
                let bond = &mut source.bonds[0];
                std::mem::swap(&mut bond.a, &mut bond.b);
            }
            let error = drawing::write(&source, Default::default()).unwrap_err();
            assert!(
                error.to_string().contains("projected wedge styles"),
                "{error}"
            );
            let (clipboard, notices) = drawing::write_clipboard(&source)?;
            assert!(notices.iter().any(|n| n.contains("plain lines")));
            let imported = assemble_cdxml(&prepare_cdxml(&clipboard)?)?.into_document()?;
            assert_eq!(imported.document.bonds[0].display, "plain");
        }
    }
    let mut doc = covalent_frame();
    doc.atoms[0].stereo = Some(crate::document::AtomStereo {
        winding: "cw".into(),
        neighbors: doc.bonds.iter().map(|b| b.b).collect(),
    });
    let error = drawing::write(&doc, Default::default()).unwrap_err();
    assert!(
        error.to_string().contains("projected wedge styles"),
        "{error}"
    );
    let error = drawing::write_clipboard(&doc).unwrap_err();
    assert!(
        error.to_string().contains("assigned stereocenter"),
        "{error}"
    );
    Ok(())
}

#[test]
fn metal_frame_normalization_preserves_other_equivalent_stereo_displays()
-> Result<(), Box<dyn std::error::Error>> {
    for (display, expected, ordinary) in [
        ("WedgeBegin", "Solid", "WedgeBegin"),
        ("WedgedHashBegin", "Solid", "WedgedHashBegin"),
        ("HollowWedgeBegin", "WedgeBegin", "WedgeBegin"),
        ("Bold", "WedgeBegin", "WedgeBegin"),
        ("Hash", "WedgedHashBegin", "WedgedHashBegin"),
    ] {
        let xml = format!(
            "<CDXML><page><fragment><n id='3' Element='78' AS='N'/><n id='4' Element='9'/><b B='3' E='4' Order='1' Display='{display}'/></fragment><fragment><n id='3' Element='6' AS='N'/><n id='4' Element='9'/><b B='3' E='4' Order='1' Display='{display}'/></fragment><fragment><n id='3' Element='78' AS='N'/><n id='4' Element='9'/><b B='4' E='3' Order='1' Display='{display}'/></fragment></page></CDXML>"
        );
        let chemical = super::chemistry_xml(&xml)?;
        let parsed = roxmltree::Document::parse(&chemical)?;
        let displays: Vec<_> = parsed
            .descendants()
            .filter(|n| n.has_tag_name("b"))
            .map(|n| n.attribute("Display").unwrap())
            .collect();
        assert_eq!(displays, [expected, ordinary, ordinary]);
    }
    Ok(())
}

#[test]
fn external_covalent_metal_wedges_restore_projection_at_either_xml_endpoint()
-> Result<(), Box<dyn std::error::Error>> {
    for (display, begin, end, retained) in [
        ("WedgeBegin", 3, 4, "wedge"),
        ("WedgeEnd", 4, 3, "wedge"),
        ("WedgedHashBegin", 3, 4, "hash"),
        ("WedgedHashEnd", 4, 3, "hash"),
    ] {
        let xml = format!(
            "<CDXML BondLength='14.4'><page id='1'><fragment id='2'><n id='3' p='0 0' Element='78' AS='N'/><n id='4' p='40 0' Element='9'/><n id='5' p='0 40' Element='17'/><n id='6' p='-40 0' Element='35'/><n id='7' p='0 -40' Element='53'/><b id='8' B='{begin}' E='{end}' Order='1' Display='{display}'/><b id='9' B='3' E='5' Order='1'/><b id='10' B='3' E='6' Order='1'/><b id='11' B='3' E='7' Order='1'/></fragment></page></CDXML>"
        );
        for decoded in [
            xml.clone(),
            crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml)?)?,
        ] {
            let prepared = prepare_cdxml(&decoded)?;
            assert!(
                prepared
                    .molecule
                    .state
                    .metadata
                    .atoms
                    .iter()
                    .all(|a| a.chiral_tag == 0)
            );
            let imported = assemble_cdxml(&prepared)?.into_document()?;
            let bond = imported.document.bonds.first().unwrap();
            assert_eq!(bond.order, 1);
            assert_eq!(bond.display, retained);
            assert!(bond.projection, "{display}");
            assert_eq!(imported.document.atom(bond.a).unwrap().element, "Pt");
            assert!(imported.document.atoms.iter().all(|a| a.stereo.is_none()));
        }
    }
    Ok(())
}

#[test]
fn frame_projection_ignores_ligand_stereo_and_never_masks_ordinary_metal_wedges()
-> Result<(), Box<dyn std::error::Error>> {
    // A chiral ligand carbon at the wide end keeps the metal's wedge projected.
    let mut doc = covalent_frame();
    let carbon = doc.bonds[0].b;
    doc.atom_mut(carbon).unwrap().element = "C".into();
    let position = doc.atom(carbon).unwrap().position;
    let mut neighbors = vec![doc.bonds[0].a];
    for (element, dx, dy) in [("F", 36., -21.), ("Cl", 36., 21.), ("Br", 0., 42.)] {
        let id = doc.add_atom(element, Point::new(position.x + dx, position.y + dy));
        doc.add_bond(carbon, id, 1, "plain");
        neighbors.push(id);
    }
    doc.atom_mut(carbon).unwrap().stereo = Some(crate::document::AtomStereo {
        winding: "cw".into(),
        neighbors,
    });
    let xml = drawing::write(&doc, Default::default())?;
    assert_eq!(xml.matches("AS=\"N\"").count(), 1);
    let imported = assemble_cdxml(&prepare_cdxml(&xml)?)?.into_document()?;
    assert!(imported.document.atoms[0].stereo.is_none());
    assert!(imported.document.bonds[..2].iter().all(|b| b.projection));

    // An ordinary wedge beside a projected hash keeps the metal unflagged.
    let mut doc = covalent_frame();
    doc.bonds[0].projection = false;
    let expected = chemistry::document::prepare(&doc)?;
    assert!(matches!(expected.state.metadata.atoms[0].chiral_tag, 1 | 2));
    let xml = drawing::write(&doc, Default::default())?;
    assert!(!xml.contains("AS=\"N\""));
    let imported = assemble_cdxml(&prepare_cdxml(&xml)?)?.into_document()?;
    assert!(imported.document.atoms[0].stereo.is_some());
    Ok(())
}

fn chelate() -> (Document, u64, Vec<u64>) {
    let mut doc = Document::default();
    let co = doc.add_atom("Co", Point::default());
    doc.atom_mut(co).unwrap().charge = 3;
    let mut donors = vec![];
    for angle in [0_f32, 120., 240.] {
        let point = |radius: f32, offset: f32| {
            let a = (angle + offset).to_radians();
            Point::new(radius * a.cos(), radius * a.sin())
        };
        let n = doc.add_atom("N", point(60., -25.));
        let c = doc.add_atom("C", point(96., -18.));
        let c2 = doc.add_atom("C", point(96., 18.));
        let n2 = doc.add_atom("N", point(60., 25.));
        for (a, b) in [(n, c), (c, c2), (c2, n2)] {
            doc.add_bond(a, b, 1, "plain");
        }
        donors.extend([n, n2]);
    }
    for donor in &donors {
        doc = joining::coordinate_atoms(&doc, *donor, co)
            .unwrap()
            .into_document(&doc);
    }
    (doc, co, donors)
}

#[test]
fn coordination_projection_cdxml_and_mol_keep_direction_charge_and_donor_hydrogens()
-> Result<(), Box<dyn std::error::Error>> {
    let (source, co, donors) = chelate();
    let identity = |doc: &Document| -> Result<String, Box<dyn std::error::Error>> {
        let m = chemistry::document::prepare(doc)?;
        for id in &donors {
            let index = m.ids.iter().position(|x| x == id).unwrap();
            assert_eq!(m.state.valences[index].implicit_hydrogens, 2);
            assert_eq!(m.state.metadata.atoms[index].chiral_tag, 0);
        }
        Ok(chemistry::smiles::write::write(&m.state, Default::default())?.text)
    };
    let expected = identity(&source)?;
    for (preset, narrow_at_metal) in [
        (BondPreset::Dative, false),
        (BondPreset::SolidDative, false),
        (BondPreset::Dashed, false),
        (BondPreset::Wedge, false),
        (BondPreset::Wedge, true),
        (BondPreset::HashedWedge, false),
        (BondPreset::HashedWedge, true),
        (BondPreset::HollowWedge, false),
        (BondPreset::HollowWedge, true),
    ] {
        let mut doc = source.clone();
        for bond in doc.bonds.iter_mut().filter(|b| b.order == 5) {
            preset.apply(bond);
        }
        assert_eq!(identity(&doc)?, expected);
        if narrow_at_metal {
            for bond in doc.bonds.iter_mut().filter(|b| b.order == 5) {
                assert!(bond.reverse_projection());
            }
        }
        let xml = drawing::write(&doc, Default::default())?;
        assert_eq!(xml.matches("Order=\"dative\"").count(), 6);
        let solid = preset == BondPreset::SolidDative;
        assert_eq!(
            xml.matches("ReShikiSolidDative").count(),
            if solid { 6 } else { 0 }
        );
        let (clipboard_xml, clipboard_notices) = drawing::write_clipboard(&doc)?;
        assert_eq!(clipboard_xml.matches("Order=\"dative\"").count(), 6);
        assert_eq!(
            clipboard_notices
                .iter()
                .any(|n| n.contains("solid coordination lines")),
            solid
        );
        if solid {
            let reopened = Document::from_json(&doc.file_json()?)?;
            assert_eq!(reopened.bonds, doc.bonds);
            assert_eq!(identity(&reopened)?, expected);
            use crate::engine::export_notices::{Route, notices};
            let route = Route::Prepared {
                source: &doc,
                figure_only: false,
            };
            assert!(
                notices(&doc, "mol", route)
                    .iter()
                    .any(|n| n.contains("solid coordination"))
            );
        }
        assert!(!clipboard_notices.iter().any(|n| n.contains("plain lines")));
        if doc.bonds.iter().any(|b| b.order == 5 && b.projection) {
            assert!(clipboard_notices.iter().any(|n| n.contains("ChemDraw 26")));
        }
        let clipboard = assemble_cdxml(&prepare_cdxml(&clipboard_xml)?)?.into_document()?;
        assert_eq!(
            clipboard
                .document
                .bonds
                .iter()
                .find(|b| b.order == 5)
                .unwrap()
                .display,
            doc.bonds.iter().find(|b| b.order == 5).unwrap().display
        );
        let cdx = crate::exchange::to_cdx(&xml)?;
        let decoded = crate::exchange::from_cdx(&cdx)?;
        let prepared = prepare_cdxml(&decoded)?;
        let imported = assemble_cdxml(&prepared)?.into_document()?;
        let received = &imported.document;
        assert_eq!(
            received
                .atoms
                .iter()
                .find(|a| a.element == "Co")
                .unwrap()
                .charge,
            3
        );
        assert_eq!(received.bonds.iter().filter(|b| b.order == 5).count(), 6);
        for bond in received.bonds.iter().filter(|b| b.order == 5) {
            assert_eq!(received.atom(bond.a).unwrap().element, "N");
            assert_eq!(received.atom(bond.b).unwrap().element, "Co");
            assert_eq!(
                bond.display,
                doc.bonds.iter().find(|b| b.order == 5).unwrap().display
            );
            assert_eq!(
                bond.projection,
                !matches!(bond.display.as_str(), "plain" | "solid" | "dashed")
            );
            assert!(received.atom(bond.a).unwrap().stereo.is_none());
            let index = imported
                .molecule
                .ids
                .iter()
                .position(|id| *id == bond.a)
                .unwrap();
            assert_eq!(
                u32::from(imported.molecule.state.graph.atoms[index].explicit_hydrogens)
                    + imported.molecule.state.valences[index].implicit_hydrogens,
                2
            );
        }
        assert_eq!(
            chemistry::smiles::write::write(&imported.molecule.state, Default::default())?.text,
            expected
        );
        let mol = super::super::molfile::write_document(&doc)?;
        assert!(mol.contains("V3000"));
        let reparsed = super::super::molfile::read(&mol)?;
        assert_eq!(
            reparsed
                .molecule
                .state
                .graph
                .bonds
                .iter()
                .filter(|b| b.order == 5)
                .count(),
            6
        );
        for bond in reparsed
            .molecule
            .state
            .graph
            .bonds
            .iter()
            .filter(|b| b.order == 5)
        {
            assert_eq!(reparsed.molecule.state.graph.atoms[bond.a].atomic_number, 7);
            assert_eq!(
                reparsed.molecule.state.graph.atoms[bond.b].atomic_number,
                27
            );
            assert_eq!(reparsed.molecule.state.graph.atoms[bond.b].charge, 3);
        }
        assert_eq!(doc.atom(co).unwrap().charge, 3);
    }
    if let Some(dir) = std::env::var_os("RESHIKI_COORDINATION_FIXTURES") {
        let dir = std::path::PathBuf::from(dir);
        let mut projected = source.clone();
        for (i, bond) in projected
            .bonds
            .iter_mut()
            .filter(|b| b.order == 5)
            .enumerate()
        {
            match i {
                0 | 1 => BondPreset::Wedge.apply(bond),
                2 | 3 => BondPreset::HashedWedge.apply(bond),
                _ => {}
            }
            if matches!(i, 1 | 3) {
                assert!(bond.reverse_projection());
            }
        }
        let prepared = chemistry::document::prepare(&projected)?;
        for (&id, valence) in prepared.ids.iter().zip(&prepared.state.valences) {
            projected.atom_mut(id).unwrap().label_h = valence.implicit_hydrogens;
        }
        let xml = drawing::write(&projected, Default::default())?;
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("co-en3-both-tips.cdxml"), &xml)?;
        std::fs::write(
            dir.join("co-en3-both-tips.cdx"),
            crate::exchange::to_cdx(&xml)?,
        )?;
        std::fs::write(dir.join("co-en3-both-tips.rsk"), projected.file_json()?)?;
        std::fs::write(
            dir.join("co-en3-both-tips.svg"),
            crate::scene::svg(&projected),
        )?;
    }
    Ok(())
}

#[test]
fn only_an_empty_solid_dative_marker_on_its_own_bond_changes_an_arrow()
-> Result<(), Box<dyn std::error::Error>> {
    let input = "<CDXML BondLength='14.4'><page id='1'><fragment id='2'>
        <n id='3' p='0 0' Element='7'/><n id='4' p='40 0' Element='27' Charge='3'/>
        <b id='5' B='3' E='4' Order='dative' Display='Solid'></b>
        </fragment></page></CDXML>";
    let read = |xml: &str| -> Result<Document, Box<dyn std::error::Error>> {
        Ok(assemble_cdxml(&prepare_cdxml(xml)?)?
            .into_document()?
            .document)
    };
    let tag = "<objecttag Name='ReShikiSolidDative'/>";
    let marked = input.replace("</b>", &format!("{tag}</b>"));
    for xml in [input.to_owned(), input.replace(" Display='Solid'", "")] {
        let doc = read(&xml)?;
        assert_eq!(doc.bonds[0].display, "plain");
        assert!(doc.bonds[0].is_dative());
    }
    let binary = crate::exchange::to_cdx(&marked)?;
    for xml in [&marked, &crate::exchange::from_cdx_tolerant(&binary)?] {
        let doc = read(xml)?;
        assert_eq!(doc.bonds[0].display, "solid");
        assert!(!doc.bonds[0].projection);
    }
    for xml in [
        marked.replace("Order='dative'", "Order='1'"),
        marked.replace("Display='Solid'", "Display='Dash'"),
        marked.replace("Display='Solid'", "Display='Solid' Display2='Dash'"),
        marked.replace("ReShikiSolidDative", "UnknownLabel"),
        marked.replace(tag, &tag.repeat(2)),
        marked.replace(tag, &format!("{tag}<objecttag Name='Another'/>")),
        marked.replace(tag, "<objecttag Name='ReShikiSolidDative' Visible='yes'/>"),
        marked.replace(tag, "<objecttag Name='ReShikiSolidDative'>text</objecttag>"),
        marked.replace(tag, "<objecttag Name='ReShikiSolidDative'><t/></objecttag>"),
        input.replace("Element='7'/>", &format!("Element='7'>{tag}</n>")),
    ] {
        assert!(read(&xml).is_err(), "unexpectedly accepted {xml}");
    }
    Ok(())
}

#[test]
fn unspecified_marker_respects_explicit_stereo_and_independent_alkenes() -> anyhow::Result<()> {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 36.));
    let b = doc.add_atom("C", Point::new(21., 0.));
    let c = doc.add_atom("C", Point::new(63., 0.));
    let d = doc.add_atom("N", Point::new(84., -36.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 2, "plain");
    doc.add_bond(c, d, 1, "plain");
    doc.bonds[1].stereo_authoritative = true;
    let xml = drawing::write(&doc, Default::default())?;
    assert!(!xml.contains(crate::exchange::UNSPECIFIED_STEREO_TAG));
    let unmarked = super::import_cdxml(&xml)?;
    assert!(unmarked.document.bonds[1].stereo.is_some());
    assert!(!unmarked.document.bonds[1].stereo_authoritative);

    let metal = doc.add_atom("Cu", Point::new(126., -36.));
    doc.atom_mut(metal).unwrap().charge = 2;
    doc.add_bond(d, metal, 5, "solid");
    doc.bonds[1].stereo_authoritative = true;
    doc.bonds[1].stereo = Some("e".into());
    doc.bonds[1].stereo_atoms = vec![a, d];
    let xml = drawing::write(&doc, Default::default())?;
    assert!(!xml.contains(crate::exchange::UNSPECIFIED_STEREO_TAG));
    let explicit = super::import_cdxml(&xml)?;
    assert_eq!(explicit.document.bonds[1].cip_label.as_deref(), Some("E"));
    assert!(explicit.document.bonds[1].stereo.is_some());
    Ok(())
}

#[test]
fn unspecified_stereo_marker_rejects_conflicting_or_malformed_tags() {
    let tag = "<objecttag Name='ReShikiUnspecifiedStereo'/>";
    let xml = format!(
        "<CDXML BondLength='14.4'><page id='1'><fragment id='2'>
        <n id='3' p='0 0'/><n id='4' p='40 0'/>
        <b id='5' B='3' E='4' Order='2' Display='Solid'>{tag}</b>
        </fragment></page></CDXML>"
    );
    for invalid in [
        xml.replace("Order='2'", "Order='1'"),
        xml.replace("Order='2'", "Order='2' BS='E'"),
        xml.replace("Display='Solid'", "Display='Wavy'"),
        xml.replace(tag, &tag.repeat(2)),
        xml.replace(
            tag,
            "<objecttag Name='ReShikiUnspecifiedStereo' Visible='yes'/>",
        ),
        xml.replace(
            tag,
            "<objecttag Name='ReShikiUnspecifiedStereo'>text</objecttag>",
        ),
    ] {
        assert!(super::import_cdxml(&invalid).is_err(), "accepted {invalid}");
    }
}

#[test]
fn explicit_external_end_projection_retains_donor_metal_direction()
-> Result<(), Box<dyn std::error::Error>> {
    for (display, retained) in [
        ("WedgeEnd", "wedge_end"),
        ("WedgedHashEnd", "hash_end"),
        ("HollowWedgeEnd", "hollow_wedge_end"),
    ] {
        let xml = format!(
            "<CDXML BondLength='14.4'><page id='1'><fragment id='2'><n id='3' p='0 0' Element='7'/><n id='4' p='40 0' Element='27' Charge='3'/><b id='5' B='3' E='4' Order='dative' Display='{display}'/></fragment></page></CDXML>"
        );
        let prepared = prepare_cdxml(&xml)?;
        let imported = assemble_cdxml(&prepared)?.into_document()?;
        let bond = imported.document.bonds.first().unwrap();
        assert_eq!(bond.display, retained);
        assert_eq!(imported.document.atom(bond.a).unwrap().element, "N");
        assert_eq!(imported.document.atom(bond.b).unwrap().element, "Co");
        assert_eq!(bond.order, 5);
        assert!(bond.projection);
        assert!(imported.document.atoms.iter().all(|a| a.stereo.is_none()));
    }
    Ok(())
}

#[test]
fn actual_chemdraw_roundtrip_retains_complete_complexes_but_omits_projection_paint()
-> Result<(), Box<dyn std::error::Error>> {
    let xml = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/coordination/co-en3-chemdraw-roundtrip.cdxml"
    ));
    let prepared = prepare_cdxml(xml)?;
    let imported = assemble_cdxml(&prepared)?.into_document()?;
    let doc = &imported.document;
    assert_eq!(doc.atoms.len(), 26);
    assert_eq!(doc.bonds.len(), 30);
    let metals: Vec<_> = doc.atoms.iter().filter(|a| a.element == "Co").collect();
    assert_eq!(metals.len(), 2);
    for metal in metals {
        assert_eq!(metal.charge, 3);
        assert_eq!(
            doc.bonds
                .iter()
                .filter(|b| b.order == 5 && b.b == metal.id)
                .count(),
            6
        );
    }
    assert_eq!(doc.bonds.iter().filter(|b| b.order == 1).count(), 18);
    for bond in doc.bonds.iter().filter(|b| b.order == 5) {
        let donor = doc.atom(bond.a).unwrap();
        assert_eq!(donor.element, "N");
        assert_eq!(doc.atom(bond.b).unwrap().element, "Co");
        assert_eq!(bond.display, "plain");
        assert!(!bond.projection);
        assert!(donor.stereo.is_none());
        let index = imported
            .molecule
            .ids
            .iter()
            .position(|id| *id == donor.id)
            .unwrap();
        assert_eq!(
            u32::from(imported.molecule.state.graph.atoms[index].explicit_hydrogens)
                + imported.molecule.state.valences[index].implicit_hydrogens,
            2
        );
    }
    Ok(())
}
