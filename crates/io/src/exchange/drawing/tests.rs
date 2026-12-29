use super::*;

#[tokio::test]
async fn bound_carbon_donor_charge_pairs_survive_editable_exchange()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::chemistry::{cdxml, document, smiles::write::write as smiles};

    for (text, pairs, contacts) in [
        (
            "[Ni](<-[C-]#[O+])(<-[C-]#[O+])(<-[C-]#[O+])<-[C-]#[O+]",
            4,
            4,
        ),
        ("C[N+]#[C-]->[Au]Cl", 1, 1),
        ("[Fe]<-[C-](#[O+])->[Fe]", 1, 2),
        ("[Rh]<-[C-](#[O+])(->[Rh])->[Rh]", 1, 3),
    ] {
        let doc = crate::formats::read(text.as_bytes().to_vec(), "smiles").await?;
        let expected = smiles(&document::prepare(&doc)?.state, Default::default())?.text;
        let file = write(&doc, Options::default())?;
        let (clipboard, notices) = write_clipboard(&doc)?;
        assert!(!notices.iter().any(|n| n.contains("hidden charge")));
        for xml in [file, clipboard] {
            let cdx = crate::exchange::to_cdx(&xml)?;
            for source in [xml, crate::exchange::from_cdx(&cdx)?] {
                let tree = roxmltree::Document::parse(&source)?;
                for symbol in ["Plus", "Minus"] {
                    assert_eq!(
                        tree.descendants()
                            .filter(|node| node.attribute("SymbolType") == Some(symbol)
                                && node.attribute("Visible") == Some("no"))
                            .count(),
                        pairs,
                        "{text} {symbol}"
                    );
                }
                let reopened = cdxml::import_cdxml(&source)?.document;
                assert_eq!(
                    smiles(&document::prepare(&reopened)?.state, Default::default())?.text,
                    expected
                );
                assert_eq!(
                    reopened.bonds.iter().filter(|b| b.is_dative()).count(),
                    contacts
                );
                assert_eq!(
                    reopened
                        .atoms
                        .iter()
                        .filter(|a| a.display.hide_charge)
                        .count(),
                    2 * pairs
                );
                assert!(
                    reopened
                        .atoms
                        .iter()
                        .all(|a| a.display.hide_charge == (a.charge != 0))
                );
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn unsupported_carbon_donor_charge_pairs_are_revealed_together_on_copy()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::scientific::{AtomMark, MarkKind};

    for marked in [None, Some("C"), Some("O")] {
        let text = if marked.is_some() {
            "[O+]#[C-]->[Ni]"
        } else {
            "[O+]#[C-].[Ni]"
        };
        let mut doc = crate::formats::read(text.as_bytes().to_vec(), "smiles").await?;
        for atom in doc.atoms.iter_mut().filter(|a| a.charge != 0) {
            atom.display.hide_charge = true;
            if marked == Some(atom.element.as_str()) {
                atom.marks.push(AtomMark {
                    id: None,
                    kind: MarkKind::CircledCharge,
                    offset: Point::new(0., -12.),
                    angle: 0.,
                    size_pt: None,
                });
            }
        }
        let error = write(&doc, Options::default()).unwrap_err();
        assert!(
            error.to_string().contains("hidden charge labels"),
            "{error}"
        );
        let (xml, notices) = write_clipboard(&doc)?;
        assert!(notices.iter().any(|n| n.contains("shows 2 hidden charge")));
        let reopened = crate::chemistry::cdxml::import_cdxml(&xml)?.document;
        assert!(reopened.atoms.iter().all(|a| !a.display.hide_charge));
        assert_eq!(reopened.atoms.iter().filter(|a| a.charge != 0).count(), 2);
    }
    Ok(())
}

#[tokio::test]
async fn multi_node_arrow_exports_all_control_triples_to_cdxml_and_cdx() {
    use crate::{
        arrows::{ArrowStyle, Preset},
        document::{Arrow, ArrowNode},
        graphics::PathNodeType,
    };

    let points = [
        Point::new(0., 0.),
        Point::new(0., 0.),
        Point::new(10., -15.),
        Point::new(20., -30.),
        Point::new(30., -25.),
        Point::new(40., -20.),
        Point::new(50., 5.),
        Point::new(60., 10.),
        Point::new(70., 15.),
        Point::new(80., -10.),
        Point::new(90., -5.),
        Point::new(100., 0.),
        Point::new(110., 15.),
        Point::new(120., 20.),
        Point::new(120., 20.),
    ];
    for (node_count, point_count) in [(2, 12), (3, 15)] {
        let mut arrow = Arrow::new(
            1,
            points[0],
            points[13],
            Preset::Curved,
            ArrowStyle::preset(Preset::Curved),
        );
        arrow.cubic = Some([points[2], points[12]]);
        arrow.nodes = points[3..12]
            .as_chunks::<3>()
            .0
            .iter()
            .take(node_count)
            .map(|&[arriving, point, leaving]| ArrowNode {
                point,
                controls: [arriving, leaving],
                kind: PathNodeType::Corner,
            })
            .collect();
        let document = Document {
            arrows: vec![arrow],
            ..Default::default()
        };
        let scale = f64::from(document.drawing_style.bond_length_pt)
            / f64::from(document.drawing_style.bond_length_world);
        let expected = points[..3 * (node_count + 1)].iter().chain(&points[12..]);
        for format in ["cdxml", "cdx"] {
            let bytes = crate::formats::write(document.clone(), format)
                .await
                .unwrap();
            let xml = if format == "cdx" {
                crate::exchange::from_cdx(&bytes).unwrap()
            } else {
                String::from_utf8(bytes).unwrap()
            };
            let tree = roxmltree::Document::parse(&xml).unwrap();
            assert!(!tree.descendants().any(|node| node.has_tag_name("arrow")));
            let curve = tree
                .descendants()
                .find(|node| node.has_tag_name("curve"))
                .unwrap();
            let coordinates: Vec<f64> = curve
                .attribute("CurvePoints")
                .unwrap()
                .split_whitespace()
                .map(|value| value.parse().unwrap())
                .collect();
            assert_eq!(coordinates.len(), 2 * point_count);
            assert_eq!(curve.attribute("Closed").unwrap_or("no"), "no");
            for (actual, expected) in coordinates.as_chunks::<2>().0.iter().zip(expected.clone()) {
                // Editable exchange translates the page and CDX quantizes points.
                assert!(
                    (actual[0] - coordinates[0] - f64::from(expected.x) * scale).abs() < 0.0001
                );
                assert!(
                    (actual[1] - coordinates[1] - f64::from(expected.y) * scale).abs() < 0.0001
                );
            }
        }
    }
}

#[tokio::test]
async fn short_terminal_node_arrow_keeps_head_size_after_cdxml_and_cdx_roundtrip() {
    use crate::{
        arrows::{ArrowStyle, Preset},
        document::{Arrow, ArrowNode},
        graphics::{PathCommand, PathNodeType},
        scene::Primitive,
    };

    fn head_length(document: &Document) -> f32 {
        let commands = crate::scene::primitives(document)
            .into_iter()
            .find_map(|part| match part {
                Primitive::Path {
                    commands,
                    filled: true,
                    ..
                } => Some(commands),
                _ => None,
            })
            .unwrap();
        let [
            PathCommand::Move(tip),
            PathCommand::Line(left),
            _,
            PathCommand::Line(right),
            PathCommand::Close,
        ] = commands.as_slice()
        else {
            panic!("Expected a full arrowhead polygon");
        };
        tip.distance(left.lerp(*right, 0.5))
    }

    let mut arrow = Arrow::new(
        1,
        Point::default(),
        Point::new(100., 0.),
        Preset::Forward,
        ArrowStyle::default(),
    );
    arrow.cubic = Some([Point::new(30., 40.), Point::new(97., 0.)]);
    arrow.nodes = vec![ArrowNode {
        point: Point::new(90., 0.),
        controls: [Point::new(60., 40.), Point::new(93., 0.)],
        kind: PathNodeType::Corner,
    }];
    let document = Document {
        arrows: vec![arrow],
        ..Default::default()
    };
    let expected = head_length(&document);
    assert!((expected - 17.5).abs() < 0.001);
    for format in ["cdxml", "cdx"] {
        let bytes = crate::formats::write(document.clone(), format)
            .await
            .unwrap();
        let restored = crate::formats::read(bytes, format).await.unwrap();
        assert!(restored.arrows.is_empty());
        assert_eq!(restored.graphics.len(), 1);
        assert!(restored.graphics[0].heads.is_some());
        // Allow 0.001 world units for exchange coordinate rounding and CDX quantization.
        assert!(
            (head_length(&restored) - expected).abs() < 0.001,
            "{format}"
        );
    }
}

#[tokio::test]
async fn retrosynthesis_arrows_roundtrip_through_cdxml_and_cdx() {
    use crate::{
        arrows::{ArrowStyle, Head, HeadShape, Preset},
        document::Arrow,
        graphics::LinePattern,
        grouping::Group,
        palette::Color,
    };

    for style in [
        None,
        Some(ArrowStyle {
            width_pt: 1.25,
            head_length_pt: 8.,
            head_width_pt: 3.,
            head_notch: 0.25,
            gap_pt: 3.25,
            pattern: LinePattern::Dashed,
            color: Color::Custom([32, 80, 145]),
            ..ArrowStyle::preset(Preset::Retro)
        }),
        Some(ArrowStyle {
            shape: HeadShape::Hollow,
            ..ArrowStyle::preset(Preset::Retro)
        }),
        Some(ArrowStyle {
            head: Head::Right,
            tail: Head::Full,
            shape: HeadShape::Solid,
            ..ArrowStyle::preset(Preset::Retro)
        }),
    ] {
        let mut document = Document::default();
        document.arrows.push(Arrow {
            arc: None,
            id: 1,
            kind: Preset::Retro.kind().into(),
            start: Point::new(-30., 20.),
            end: Point::new(150., -40.),
            start_anchor: None,
            end_anchor: None,
            control: None,
            cubic: None,
            nodes: Vec::new(),
            style,
            purpose: Default::default(),
        });
        document.arrows.push(Arrow {
            arc: None,
            id: 2,
            kind: "forward".into(),
            start: Point::new(-30., 80.),
            end: Point::new(150., 80.),
            style: None,
            ..document.arrows[0].clone()
        });
        document.groups.push(Group {
            id: 3,
            members: vec![1, 2],
            integral: true,
            layout: None,
        });
        for format in ["cdxml", "cdx"] {
            let bytes = crate::formats::write(document.clone(), format)
                .await
                .unwrap();
            let xml = if format == "cdx" {
                crate::exchange::from_cdx(&bytes).unwrap()
            } else {
                String::from_utf8(bytes.clone()).unwrap()
            };
            let tree = roxmltree::Document::parse(&xml).unwrap();
            let arrow = tree
                .descendants()
                .find(|n| n.has_tag_name("arrow"))
                .unwrap();
            if document.arrows[0].style.is_none() {
                assert_eq!(arrow.attribute("ArrowheadHead"), Some("Full"));
                assert_eq!(arrow.attribute("ArrowheadTail"), Some("None"));
                assert_eq!(arrow.attribute("ArrowheadType"), Some("Angle"));
            }
            assert_eq!(
                arrow.attribute("ArrowShaftSpacing"),
                Some(if document.arrows[0].appearance().gap_pt == 3.25 {
                    "325"
                } else {
                    "140"
                })
            );
            let legacy = tree
                .descendants()
                .find(|n| n.has_tag_name("graphic"))
                .unwrap();
            assert_eq!(legacy.attribute("GraphicType"), Some("Line"));
            assert_eq!(legacy.attribute("ArrowType"), Some("RetroSynthetic"));
            assert_eq!(legacy.attribute("SupersededBy"), arrow.attribute("id"));
            for attribute in ["Z", "HeadSize", "color"] {
                assert_eq!(legacy.attribute(attribute), arrow.attribute(attribute));
            }
            let head = arrow
                .attribute("Head3D")
                .unwrap()
                .split_whitespace()
                .take(2);
            let tail = arrow
                .attribute("Tail3D")
                .unwrap()
                .split_whitespace()
                .take(2);
            assert_eq!(
                legacy
                    .attribute("BoundingBox")
                    .unwrap()
                    .split_whitespace()
                    .collect::<Vec<_>>(),
                head.chain(tail).collect::<Vec<_>>()
            );
            assert_eq!(legacy.parent(), arrow.parent());

            let restored = crate::formats::read(bytes, format).await.unwrap();
            assert_eq!(restored.arrows.len(), 2);
            assert!(restored.graphics.is_empty());
            assert_eq!(restored.groups.len(), 1);
            assert_eq!(
                restored.groups[0].members,
                restored.arrows.iter().map(|a| a.id).collect::<Vec<_>>()
            );
            let actual = &restored.arrows[0];
            let expected = &document.arrows[0];
            assert_eq!(actual.kind, "retro");
            let mut actual_style = actual.appearance();
            let expected_style = expected.appearance();
            assert!((actual_style.width_pt - expected_style.width_pt).abs() < 1. / 65536.);
            actual_style.width_pt = expected_style.width_pt;
            // An angled head has no notch: ChemDraw reads its center size as
            // the head's half-width, which comes back exactly.
            if expected_style.shape == HeadShape::Open {
                actual_style.head_notch = expected_style.head_notch;
            }
            assert_eq!(actual_style, expected_style);
            // Editable exchange translates the page; preserve relative geometry.
            assert!((actual.end.x - actual.start.x - 180.).abs() < 0.001);
            assert!((actual.end.y - actual.start.y + 60.).abs() < 0.001);
            assert_eq!(actual.control, None);
            assert_eq!(actual.cubic, None);
        }
    }
}

#[test]
fn retrosynthesis_exchange_refuses_curves() {
    use crate::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
    };
    for (control, cubic) in [
        (Some(Point::new(60., -30.)), None),
        (Some(Point::new(180., 0.)), None),
        (None, Some([Point::new(30., -30.), Point::new(90., -30.)])),
        (None, Some([Point::new(40., 0.), Point::new(80., 0.)])),
    ] {
        let document = Document {
            arrows: vec![Arrow {
                arc: None,
                id: 1,
                kind: "retro".into(),
                start: Point::default(),
                end: Point::new(120., 0.),
                start_anchor: None,
                end_anchor: None,
                control,
                cubic,
                nodes: Vec::new(),
                style: Some(ArrowStyle::preset(Preset::Retro)),
                purpose: Default::default(),
            }],
            ..Default::default()
        };
        let message = write(&document, Options::default())
            .unwrap_err()
            .to_string();
        assert!(message.contains("Curved retrosynthesis"), "{message}");
    }
}

#[tokio::test]
async fn straightened_retrosynthesis_exports_as_a_straight_arrow() {
    use crate::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
    };
    let mut arrow = Arrow::new(
        1,
        Point::new(-30., 20.),
        Point::new(150., -40.),
        Preset::Retro,
        ArrowStyle::preset(Preset::Retro),
    );
    arrow.control = Some(Point::new(60., -80.));
    arrow.straighten();
    assert_eq!(arrow.control, Some(arrow.start.lerp(arrow.end, 0.5)));
    for control in [
        arrow.control.unwrap(),
        arrow.start.lerp(arrow.end, 0.3).offset(0., 0.0005),
    ] {
        arrow.control = Some(control);
        let document = Document {
            arrows: vec![arrow.clone()],
            ..Default::default()
        };
        for format in ["cdxml", "cdx"] {
            let bytes = crate::formats::write(document.clone(), format)
                .await
                .unwrap();
            let restored = crate::formats::read(bytes, format).await.unwrap();
            assert_eq!(restored.arrows.len(), 1);
            assert!(restored.graphics.is_empty());
            let actual = &restored.arrows[0];
            assert_eq!(actual.kind, "retro");
            assert_eq!(actual.control, None);
            assert_eq!(actual.cubic, None);
            assert!((actual.end.x - actual.start.x - 180.).abs() < 0.001);
            assert!((actual.end.y - actual.start.y + 60.).abs() < 0.001);
        }
    }
}

fn text_document(label: &str) -> Document {
    let mut document = Document::default();
    let left = document.add_atom("*", Point::default());
    document.atom_mut(left).unwrap().display.variable = Some(label.into());
    let right = document.add_atom("C", Point::new(42., 0.));
    document.add_bond(left, right, 1, "plain");
    document
}

#[test]
fn strict_text_label_refusal_names_the_label_without_calling_the_drawing_invalid() {
    let document = text_document("MeO");
    let before = document.clone();
    for preserving in [false, true] {
        let error = write_impl(&document, Options::default(), preserving, false).unwrap_err();
        assert!(matches!(error, Error::Unsupported(_)));
        let message = error.to_string();
        assert!(message.contains("text label “MeO”"), "{message}");
        assert!(message.ends_with(TEXT_LABEL_COPY_ADVICE));
        assert!(!message.contains("Invalid") && !message.contains("ring"));
    }
    let (xml, _) = write_clipboard(&document).unwrap();
    assert!(xml.contains("MeO"), "Ordinary Copy still retains atom text");
    assert_eq!(document, before);
}

#[test]
fn strict_ring_curve_refusal_does_not_claim_a_text_label_is_present() {
    let mut document = crate::rings::Preset::Benzene.document(42., true);
    let selected = document
        .atoms
        .iter()
        .take(3)
        .map(|a| a.id)
        .collect::<Vec<_>>();
    crate::ring_arcs::toggle(&mut document, &selected).unwrap();
    let before = document.clone();
    let error = write(&document, Options::default()).unwrap_err();
    assert!(matches!(error, Error::Unsupported(_)));
    let message = error.to_string();
    assert!(message.contains("inner ring curves"), "{message}");
    assert!(!message.contains("text label") && !message.contains("Invalid"));
    assert_eq!(document, before);
}

#[test]
fn refusal_excerpts_are_bounded_and_cannot_inject_lines_quotes_or_direction_changes() {
    assert_eq!(label_excerpt("\t MeO\n  label\r"), "MeO label");
    assert_eq!(label_excerpt("“MeO”\u{202e}\"\u{0007}"), "'MeO''");
    assert_eq!(label_excerpt("\u{2067}\n\t"), "(empty)");
    let long = "酸".repeat(200);
    assert_eq!(label_excerpt(&long), format!("{}…", "酸".repeat(24)));
    let mut document = text_document(&"酸".repeat(32));
    for label in ["second", "third"] {
        let id = document.add_atom("*", Point::new(100., 0.));
        document.atom_mut(id).unwrap().display.variable = Some(label.into());
    }
    let message = write(&document, Options::default())
        .unwrap_err()
        .to_string();
    assert!(message.contains("and 2 more"), "{message}");
    assert!(message.chars().count() < 190, "{message}");
}

#[test]
fn malformed_documents_still_report_invalid() {
    let mut document = text_document("MeO");
    document.atoms[1].id = document.atoms[0].id;
    assert!(matches!(
        write(&document, Options::default()),
        Err(Error::Invalid(_))
    ));
}

#[test]
fn centered_aromatic_charge_export_retains_atom_charge_without_extra_center_text() {
    let mut doc = Document::default();
    let ids = crate::editing::ring(&mut doc, Point::default(), 7, false, 5.);
    doc.atom_mut(ids[0]).unwrap().charge = 1;
    for (i, bond) in doc.bonds.iter_mut().enumerate() {
        bond.order = if i % 2 == 1 { 2 } else { 1 };
    }
    let mut doc = crate::chemistry::document::aromatic_display(&doc, &ids)
        .unwrap()
        .finish()
        .unwrap()
        .document;
    assert!(crate::aromatic::toggle_center_charge(&mut doc, &ids).unwrap());
    let before = doc.clone();
    let xml = write(&doc, Options::default()).unwrap();
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let charges: Vec<_> = tree
        .descendants()
        .filter(|node| node.has_tag_name("n"))
        .filter_map(|node| node.attribute("Charge"))
        .collect();
    assert_eq!(charges, ["1"]);
    assert!(!tree.descendants().any(|node| node.has_tag_name("t")));
    assert_eq!(doc, before);
}

/// Pd(PPh3)2 with each PPh3 contracted as ReShiki's Contract makes it: a
/// label and a reverse spelling the catalog does not know.
fn bis_phosphine_palladium() -> Document {
    let mut doc = Document::default();
    let pd = doc.add_atom("Pd", Point::default());
    for side in [-1., 1.] {
        let p = doc.add_atom("P", Point::new(side * 42., 0.));
        doc.add_bond(p, pd, 1, "plain");
        let mut members = vec![p];
        for (dx, dy) in [(1., -1.), (1., 1.), (2., 0.)] {
            let ring = crate::editing::ring(
                &mut doc,
                Point::new(side * (42. + dx * 30.), dy * 30.),
                6,
                true,
                14.,
            );
            doc.add_bond(p, ring[0], 1, "plain");
            members.extend(ring);
        }
        doc.contract(&members, "PPh3", "Ph3P").unwrap();
    }
    doc.validate().unwrap();
    doc
}

/// The PPh3 left of Pd reads Ph3P and the right one PPh3, so neither label
/// prints over the metal.
fn phosphine_labels(doc: &Document) -> Vec<(&str, &str)> {
    let mut groups: Vec<_> = doc.abbreviations.iter().collect();
    groups.sort_by(|a, b| {
        let x = |g: &crate::abbreviations::Abbreviation| doc.atom(g.anchor).unwrap().position.x;
        x(a).total_cmp(&x(b))
    });
    groups
        .iter()
        .map(|g| (g.reverse_label.as_str(), g.text(doc)))
        .collect()
}

#[test]
fn contracted_labels_keep_their_side_through_cdxml_and_cdx() {
    let doc = bis_phosphine_palladium();
    let expected = [("Ph3P", "Ph3P"), ("Ph3P", "PPh3")];
    assert_eq!(phosphine_labels(&doc), expected);
    let xml = write(&doc, Options::default()).unwrap();
    // ChemDraw saves the same labels flush right and flush left.
    let resaved = xml
        .replace(
            r#"LabelAlignment="Right""#,
            r#"LabelJustification="Right" Justification="Right" LabelAlignment="Right""#,
        )
        .replace(
            r#"LabelAlignment="Left""#,
            r#"LabelJustification="Left" LabelAlignment="Left""#,
        );
    assert_ne!(resaved, xml);
    // The left one typed as it reads there.
    let at = resaved.find(r#"LabelAlignment="Right""#).unwrap();
    let at = at + resaved[at..].find("PPh3").unwrap();
    let typed = format!("{}Ph3P{}", &resaved[..at], &resaved[at + 4..]);
    let decoded = crate::exchange::from_cdx(&crate::exchange::to_cdx(&xml).unwrap()).unwrap();
    for xml in [&xml, &decoded, &resaved, &typed] {
        let imported = crate::chemistry::cdxml::import_cdxml(xml).unwrap().document;
        assert_eq!(phosphine_labels(&imported), expected);
        // Reopened twice, the labels still read the same.
        let again = write(&imported, Options::default()).unwrap();
        let again = crate::chemistry::cdxml::import_cdxml(&again)
            .unwrap()
            .document;
        assert_eq!(phosphine_labels(&again), expected);
    }
}
