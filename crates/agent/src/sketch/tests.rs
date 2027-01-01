use super::*;

#[test]
fn sketch_bond_displays_use_the_partial_bond_presets() {
    use crate::bonds::BondPreset;

    for (order, display, preset) in [
        (7, "plain", BondPreset::DashedDouble),
        (7, "dashed", BondPreset::DoubleDashed),
        (2, "plain", BondPreset::Double),
    ] {
        let sketch: Sketch = serde_json::from_value(json!({
            "atoms": [
                {"element": "C", "x": 0, "y": 0, "charge": 0, "isotope": 0, "hydrogens": 0},
                {"element": "C", "x": 1, "y": 0, "charge": 0, "isotope": 0, "hydrogens": 0}
            ],
            "bonds": [{"a": 0, "b": 1, "order": order, "display": display}],
            "shapes": []
        }))
        .unwrap();
        let doc = sketch.render(&DrawingSettings::default()).unwrap();
        if preset == BondPreset::DashedDouble {
            let xml = crate::exchange::drawing::write(&doc, Default::default()).unwrap();
            assert!(xml.contains("Order=\"1.5\""), "{xml}");
            assert!(xml.contains("Display2=\"Dash\""), "{xml}");
            let reopened = crate::chemistry::cdxml::import_cdxml(&xml)
                .unwrap()
                .document;
            assert_eq!(reopened.bonds[0].order, 7);
            assert_eq!(BondPreset::of(&reopened.bonds[0]), Some(preset));
        }
        assert_eq!(
            BondPreset::of(&doc.bonds[0]),
            Some(preset),
            "order {order}, display {display}"
        );
    }
}

fn sandwich() -> Sketch {
    let mut atoms = vec![Atom {
        color: None,
        variable: None,
        lone_pairs: None,
        partial: None,
        show_carbon: None,
        element: "Fe".into(),
        x: 0.,
        y: 0.,
        charge: 0,
        isotope: 0,
        hydrogens: 0,
    }];
    let mut bonds = Vec::new();
    let mut shapes = Vec::new();
    for cy in [-1.5, 1.5] {
        let first = atoms.len();
        for i in 0..5 {
            let angle = (-90. + i as f32 * 72.).to_radians();
            atoms.push(Atom {
                color: None,
                variable: None,
                lone_pairs: None,
                partial: None,
                show_carbon: None,
                element: "C".into(),
                x: angle.cos(),
                y: cy + angle.sin() * 0.65,
                charge: 0,
                isotope: 0,
                hydrogens: 1,
            });
            bonds.push(Bond {
                ring_arc: false,
                a: first + i,
                b: first + (i + 1) % 5,
                order: 1,
                display: if i == 2 { "bold" } else { "plain" }.into(),
            });
        }
        shapes.push(Shape {
            kind: ShapeKind::Ellipse,
            start: Point::new(-0.6, cy - 0.35),
            end: Point::new(0.6, cy + 0.35),
            dashed: false,
        });
        shapes.push(Shape {
            kind: ShapeKind::Line,
            start: Point::new(0., cy),
            end: Point::new(0., cy.signum() * 0.35),
            dashed: true,
        });
    }
    Sketch {
        atoms,
        bonds,
        shapes,
        tilts: vec![],
        centroids: vec![],
        arrows: vec![],
        brackets: vec![],
        captions: vec![],
        abbreviations: vec![],
        ligands: vec![],
    }
}
#[test]
fn flat_scheme_keeps_variables_colors_arrows_and_ring_curves() {
    let mut sketch = sandwich();
    sketch.shapes.clear();
    sketch.atoms[0].element = "Cu".into();
    sketch.atoms[0].color = Some([0, 0, 255]);
    sketch.atoms[1].element = "*".into();
    sketch.atoms[1].variable = Some("E".into());
    sketch.atoms[1].color = Some([220, 40, 40]);
    sketch.bonds[0].ring_arc = true;
    sketch.bonds[1].ring_arc = true;
    sketch.arrows.push(Arrow::Forward {
        start: Point::new(2., 0.),
        end: Point::new(5., 0.),
    });
    sketch.captions.push(Caption {
        text: "Cu(acac)₂".into(),
        position: Point::new(2., -0.8),
        color: None,
    });
    let doc = sketch.render(&Default::default()).unwrap();
    assert!(doc.atoms.iter().all(|a| a.depth == 0.));
    assert_eq!(doc.arrows.len(), 1);
    assert_eq!(doc.annotations[0].text, "Cu(acac)2");
    assert_eq!(
        doc.annotations[0].format.at(8).script,
        crate::typography::Script::Subscript
    );
    assert_eq!(doc.atoms[1].element, "*");
    assert_eq!(doc.atoms[1].display.variable.as_deref(), Some("E"));
    assert_eq!(crate::ring_arcs::render(&doc).bonds.len(), 2);
    let svg = crate::scene::svg(&doc);
    assert!(svg.contains(">E</text>"));
    assert!(svg.contains("rgb(0,0,255)"));
    assert_eq!(
        serde_json::from_str::<Document>(&serde_json::to_string(&doc).unwrap()).unwrap(),
        doc
    );
    sketch.atoms[1].element = "O".into();
    assert!(sketch.validate().is_err());
}

#[test]
fn native_ring_centroids_and_tilts_render_valid_contacts() -> Result<(), String> {
    for kind in [
        None,
        Some(crate::attachments::Kind::MultiCenter),
        Some(crate::attachments::Kind::Variable),
    ] {
        let mut sketch = sandwich();
        sketch
            .shapes
            .retain(|s| matches!(s.kind, ShapeKind::Ellipse));
        for (index, atoms) in [
            (0, (1..6).collect::<Vec<_>>()),
            (1, (6..11).collect::<Vec<_>>()),
        ] {
            sketch.tilts.push(Tilt {
                atoms: atoms.clone(),
                shapes: vec![index],
                x_degrees: 30.,
                y_degrees: 0.,
                depth_bonds: true,
            });
            sketch.centroids.push(Centroid {
                kind,
                atoms,
                contact: Some(0),
                contact_style: None,
            });
        }
        let doc = sketch.render(&Default::default())?;
        doc.validate()?;
        assert_eq!(doc.atoms.len(), 13);
        assert_eq!(doc.bonds.len(), 12);
        for centroid in doc.atoms.iter().filter(|a| !a.centroid.is_empty()) {
            assert_eq!(centroid.centroid.len(), 5);
            let contact = doc
                .bonds
                .iter()
                .find(|b| b.a == centroid.id || b.b == centroid.id)
                .ok_or("Missing ring contact")?;
            assert_eq!(centroid.attachment, kind);
            let (order, display) = if kind.is_some() {
                (1, "plain")
            } else {
                (5, "dashed")
            };
            assert_eq!(contact.display, display);
            assert_eq!(contact.order, order);
            assert!(contact.a == 1 || contact.b == 1);
        }
        assert!(super::super::canvas_tools::image(&doc).is_ok());
        assert!(
            crate::chemistry::document::prepare(&doc).is_err(),
            "No fabricated haptic molecular data"
        );
    }
    Ok(())
}

#[test]
fn sandwich_stays_editable_grouped_and_requires_chemical_review() {
    let sketch = sandwich();
    let doc = sketch.render(&Default::default()).unwrap();
    assert_eq!(doc.atoms.len(), 11);
    assert_eq!(doc.bonds.len(), 10);
    assert_eq!(doc.graphics.len(), 4);
    assert!(
        doc.bonds.iter().all(|b| b.a != 1 && b.b != 1),
        "No invented Fe-carbon sigma bonds"
    );
    assert!(doc.graphics.iter().all(|g| g.picture.is_none()));
    let targets = super::super::review::targets(&doc);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].kind, "diagram");
    let moved = super::super::review::apply(
        &doc,
        &[super::super::review::Edit::Move {
            target: targets[0].name.clone(),
            dx_pt: 18.,
            dy_pt: 0.,
        }],
        false,
    )
    .unwrap();
    let dx = moved.atoms[0].position.x - doc.atoms[0].position.x;
    assert!(dx > 0.);
    assert!((moved.graphics[0].origin.x - doc.graphics[0].origin.x - dx).abs() < 0.001);
    let mut straightened = doc.clone();
    assert_eq!(
        super::super::composition::straighten_all(&mut straightened),
        0
    );
    assert_eq!(doc, straightened);
    let roundtrip: Document = serde_json::from_str(&serde_json::to_string(&doc).unwrap()).unwrap();
    assert_eq!(doc, roundtrip);
    assert!(super::super::review::quality(&doc, &Default::default()).contains(&REVIEW_NOTE.into()));
    assert!(
        super::super::canvas_tools::image(&doc)
            .unwrap()
            .starts_with(b"\x89PNG")
    );
}
#[test]
fn malformed_diagrams_are_rejected_without_panics() {
    let mut s = sandwich();
    s.atoms[0].charge = i32::MIN;
    assert!(s.validate().is_err());
    s = sandwich();
    s.atoms[0].x = f32::NAN;
    assert!(s.validate().is_err());
    s = sandwich();
    s.bonds[0].b = usize::MAX;
    assert!(s.validate().is_err());
    s = sandwich();
    s.bonds.push(s.bonds[0].clone());
    assert!(s.validate().is_err());
    s = sandwich();
    s.shapes[0].end = s.shapes[0].start;
    assert!(s.validate().is_err());
    let proposal = super::super::Proposal {
        sketch: Some(sandwich()),
        molecules: vec![super::super::Molecule {
            smiles: "O".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(proposal.validate().is_err());
}

#[test]
fn two_sided_abbreviations_preserve_both_sketch_attachment_indices() {
    let mut sketch = sandwich();
    sketch.atoms.truncate(4);
    sketch.bonds.clear();
    sketch.shapes.clear();
    for index in 0..3 {
        sketch.bonds.push(Bond {
            a: index,
            b: index + 1,
            order: 1,
            display: "plain".into(),
            ring_arc: false,
        });
    }
    sketch.abbreviations.push(Abbreviation {
        label: "Link".into(),
        anchor: 1,
        exit: Some(2),
        atoms: vec![1, 2],
    });
    let document = sketch.render(&Default::default()).unwrap();
    let group = &document.abbreviations[0];
    assert_eq!(group.anchor, 2);
    assert_eq!(group.exit, Some(3));
    assert_eq!(document.file_version(), crate::document::MULTI_NODE_ARROWS);
    for exit in [1, 3, 4] {
        sketch.abbreviations[0].exit = Some(exit);
        assert!(sketch.validate().is_err(), "exit {exit}");
    }
}

#[test]
fn sn2_sketch_resolves_both_arrows_through_the_charged_transition_state() {
    use crate::{arrow_anchors::Target, atom_labels::Carbons, reactions, scientific::MarkKind};

    let proposal: crate::Proposal = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/agent-api/sn2-mechanism.json"
    ))
    .unwrap();
    proposal.validate().unwrap();
    let sketch = proposal.sketch.unwrap();
    let doc = sketch.render(&Default::default()).unwrap();
    assert_eq!(doc.atoms[0].marks.len(), 4);
    assert_eq!(doc.atoms[1].display.carbons, Some(Carbons::All));
    assert_eq!(doc.atoms[3].marks[0].kind, MarkKind::PartialNegative);
    assert_eq!(doc.atoms[4].marks[0].kind, MarkKind::PartialPositive);
    assert!(doc.atoms[3..6].iter().all(|a| a.charge == 0));
    assert_eq!(doc.arrows[0].id, 10);
    assert_eq!(doc.arrows[1].id, 11);
    assert!(doc.arrows[0].style.is_none());
    let attack = &doc.arrows[2];
    assert!(attack.cubic.is_some());
    assert!(matches!(
        attack.start_anchor.as_ref().unwrap().target,
        Target::LonePair { atom: 1, .. }
    ));
    assert_eq!(
        attack.end_anchor.as_ref().unwrap().target,
        Target::Atom { atom: 2 }
    );
    assert_eq!(
        doc.arrows[3].start_anchor.as_ref().unwrap().target,
        Target::Bond {
            a: 2,
            b: 3,
            fraction: 0.5
        }
    );
    let reopened = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(doc.arrows, reopened.arrows);
    let previews = reactions::Previews::new(&reopened);
    let step = previews.resolve(10).unwrap();
    assert_eq!(step, previews.resolve(11).unwrap());
    assert_eq!(step.reaction.reactants.len(), 2);
    assert!(step.reaction.reactants.iter().any(|r| r.atoms == [1]));
    assert_eq!(step.reaction.products.len(), 2);
    let ts = step.transition_state.unwrap();
    assert_eq!(ts.formula, "CH3BrCl");
    assert_eq!(ts.charge, -1);
    assert_eq!(ts.atoms, [4, 5, 6]);
    assert_eq!(ts.partial_bonds.len(), 2);
}

#[test]
fn mechanism_arrows_follow_attached_marks_and_allow_clear() {
    use crate::{arrow_anchors::Target, arrows::Head};
    let sketch: Sketch = serde_json::from_value(json!({
        "atoms":[
            {"element":"O","x":0,"y":0,"isotope":0,"charge":0,"hydrogens":0,"lone_pairs":2},
            {"element":"C","x":4,"y":0,"isotope":0,"charge":0,"hydrogens":0,"partial":"+","show_carbon":true},
            {"element":"C","x":6,"y":0,"isotope":0,"charge":0,"hydrogens":0}
        ],
        "bonds":[{"a":1,"b":2,"order":2,"display":"plain"}],
        "shapes":[],
        "arrows":[
            {"kind":"fishhook","from":{"atom":1},"to":{"lone_pair":{"atom":0,"side":"top"}}},
            {"kind":"curved","from":{"atom":0},"to":{"bond":0}}
        ],
        "brackets":[{"start":{"x":-1,"y":-1},"end":{"x":1,"y":1},"superscript":"‡"}]
    })).unwrap();
    let settings = DrawingSettings::default();
    let mut doc = sketch.render(&settings).unwrap();
    assert_eq!(doc.atoms[0].marks.len(), 2);
    assert_eq!(doc.arrows[0].kind, "fishhook");
    assert_eq!(doc.arrows[0].appearance().head, Head::Left);
    assert!(doc.arrows.iter().all(|a| a.cubic.is_some()));
    assert!(matches!(
        doc.arrows[1].end_anchor.as_ref().unwrap().target,
        Target::Bond { a: 2, b: 3, .. }
    ));
    assert_eq!(
        doc.graphics[0].origin,
        Point::new(-settings.bond_length, -settings.bond_length)
    );
    let anchor = doc.arrows[0].end_anchor.clone();
    place_marks(
        &mut doc,
        1,
        Some(&LonePairs::Sides(vec![Side::Top])),
        None,
        None,
    )
    .unwrap();
    assert_eq!(doc.arrows[0].end_anchor, anchor);
    let end = doc.arrows[0].end;
    doc.atoms[0].position.x -= 20.;
    crate::arrow_anchors::reconcile(&mut doc);
    assert!(doc.arrows[0].end.distance(end.offset(-20., 0.)) < 0.01);
    place_marks(&mut doc, 1, Some(&LonePairs::Count(0)), None, None).unwrap();
    assert!(doc.arrows[0].end_anchor.is_none());
    assert!(doc.arrows[0].start_anchor.is_some());
    place_marks(&mut doc, 2, None, Some(PartialCharge::Clear), Some(false)).unwrap();
    assert!(doc.atoms[1].marks.is_empty());
    assert!(doc.atoms[1].display.carbons.is_none());
    doc.validate().unwrap();
}

#[test]
fn setting_the_same_partial_charge_keeps_the_placed_mark_and_attached_arrow() {
    use crate::{arrow_anchors::Pick, scientific::MarkKind};

    let mut doc = Document::default();
    let atom = doc.add_atom("O", Point::new(0., 0.));
    let target = doc.add_atom("N", Point::new(120., 0.));
    let pairs = LonePairs::Sides(vec![Side::Right]);
    place_marks(&mut doc, atom, Some(&pairs), None, None).unwrap();
    let from = lone_pair_pick(&doc, atom, Side::Right).unwrap();
    add_mechanism_arrow(&mut doc, MechanismKind::Curved, from, Pick::Atom(target)).unwrap();
    for (sign, kind) in [
        (PartialCharge::Positive, MarkKind::PartialPositive),
        (PartialCharge::Negative, MarkKind::PartialNegative),
    ] {
        place_marks(&mut doc, atom, None, Some(sign), None).unwrap();
        let marks = &mut doc.atoms[0].marks;
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[1].kind, kind);
        marks[1].offset = Point::new(-12., 15.);
        let before = doc.clone();
        place_marks(&mut doc, atom, Some(&pairs), Some(sign), None).unwrap();
        assert_eq!(doc, before);
    }
}

#[test]
fn diagonal_lone_pairs_choose_one_side_clockwise_and_keep_their_ids() {
    use crate::scientific::{SymbolKind, attach};

    let mut doc = Document::default();
    let atom = doc.add_atom("Cl", Point::new(0., 0.));
    let sides = [Side::Right, Side::Bottom, Side::Left, Side::Top];
    for (expected, (x, y)) in
        sides
            .into_iter()
            .zip([(10., -10.), (10., 10.), (-10., 10.), (-10., -10.)])
    {
        doc.atoms[0].marks.clear();
        attach(&mut doc.atoms[0], SymbolKind::LonePair, Point::new(x, y)).unwrap();
        for side in sides {
            assert_eq!(lone_pair_pick(&doc, atom, side).is_ok(), side == expected);
        }
        let before = doc.clone();
        place_marks(
            &mut doc,
            atom,
            Some(&LonePairs::Sides(vec![expected])),
            None,
            None,
        )
        .unwrap();
        assert_eq!(doc, before);
    }
}

#[test]
fn mechanism_sketch_contract_preserves_legacy_arrows_and_rejects_ambiguous_targets() {
    let old = schema();
    let new = mechanism_schema();
    assert!(old.pointer("/anyOf/1/properties/brackets").is_none());
    assert_eq!(
        old["anyOf"][1]["properties"]["arrows"]["items"],
        new["properties"]["arrows"]["items"]["anyOf"][0]
    );
    assert!(
        new.pointer("/properties/atoms/items/properties/lone_pairs")
            .is_some()
    );
    assert!(new.pointer("/properties/brackets").is_some());
    let original = json!({
        "atoms":[{"element":"O","x":0,"y":0,"isotope":0,"charge":0,"hydrogens":0}],
        "bonds":[], "shapes":[],
        "arrows":[{"start":{"x":1.0,"y":0.0},"end":{"x":3.0,"y":0.0}}]
    });
    let legacy: Sketch = serde_json::from_value(original.clone()).unwrap();
    let encoded = serde_json::to_value(&legacy).unwrap();
    assert!(encoded.get("brackets").is_none());
    assert_eq!(encoded["arrows"], original["arrows"]);
    for key in ["lone_pairs", "partial", "show_carbon"] {
        assert!(encoded["atoms"][0].get(key).is_none());
    }
    for (field, value) in [
        (
            "arrows",
            json!({"kind":"curved","from":{"atom":0},"to":{"atom":0}}),
        ),
        (
            "arrows",
            json!({"kind":"curved","from":{"bond":0},"to":{"atom":0}}),
        ),
        (
            "arrows",
            json!({"kind":"fishhook","from":{"atom":0,"bond":0},"to":{"atom":0}}),
        ),
        (
            "arrows",
            json!({"kind":"curved","from":{"lone_pair":{"atom":0,"side":"right"}},"to":{"atom":0}}),
        ),
        (
            "arrows",
            json!({"kind":"curved","start":{"x":0,"y":0},"end":{"x":1,"y":1}}),
        ),
        ("brackets", json!({"atoms":[0,0],"superscript":"‡"})),
        ("brackets", json!({"atoms":[1],"superscript":"‡"})),
        ("brackets", json!({"atoms":[0],"superscript":" "})),
        (
            "brackets",
            json!({"start":{"x":0,"y":0},"end":{"x":1,"y":1},"superscript":"‡\n"}),
        ),
        (
            "brackets",
            json!({"atoms":[0],"start":{"x":0,"y":0},"end":{"x":1,"y":1},"superscript":"‡"}),
        ),
        (
            "brackets",
            json!({"start":{"x":0,"y":0},"end":{"x":0,"y":1},"superscript":"‡"}),
        ),
    ] {
        let mut input = original.clone();
        input[field] = json!([value]);
        assert!(
            !serde_json::from_value::<Sketch>(input.clone()).is_ok_and(|s| s.validate().is_ok()),
            "{input}"
        );
    }
    for (field, value) in [
        ("lone_pairs", json!(5)),
        ("lone_pairs", json!(["left", "left"])),
        ("partial", json!("++")),
        ("show_carbon", json!(true)),
    ] {
        let mut input = original.clone();
        input["atoms"][0][field] = value;
        assert!(
            !serde_json::from_value::<Sketch>(input.clone()).is_ok_and(|s| s.validate().is_ok()),
            "{input}"
        );
    }
}
