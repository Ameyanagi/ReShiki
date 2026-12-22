use super::*;
use crate::{
    graphics::GraphicKind,
    models3d::{self, Background, Display, ForceField, Look, Model3d, Placed, Style},
    scene::Primitive,
};

fn add_model(doc: &mut Document, x: f32, display: Display, style: Style) {
    let c = doc.add_atom("C", Point::new(x, 0.));
    let o = doc.add_atom("O", Point::new(x + 42., 0.));
    doc.add_bond(c, o, 1, "plain");
    let mut model = Model3d::new(
        doc,
        vec![
            Placed {
                id: c,
                xyz: [-0.7, 0., -0.3],
            },
            Placed {
                id: o,
                xyz: [0.7, 0., 0.3],
            },
        ],
        vec![],
        ForceField::Mmff94s,
    );
    model.style = style;
    let index = doc.models.len();
    doc.models.push(model);
    models3d::set_display(doc, index, display);
    models3d::require_version(doc);
    doc.validate().unwrap();
}

fn z(node: roxmltree::Node<'_, '_>) -> usize {
    node.attribute("Z").unwrap().parse().unwrap()
}

#[tokio::test]
async fn fixed_views_follow_the_scene_and_reopen_as_ordinary_graphics() {
    for style in [
        Style::BallStick,
        Style::Stick,
        Style::Wireframe,
        Style::SpaceFilling,
    ] {
        let mut doc = Document::default();
        add_model(&mut doc, 0., Display::ThreeD, style);
        if style == Style::BallStick {
            doc.models[0].look = Look::Glossy;
        }
        let scene = models3d::primitives(&doc);
        let painted: Vec<_> = scene
            .iter()
            .filter(|p| !matches!(p, Primitive::Contour { .. }))
            .collect();
        assert!(!painted.is_empty());
        for format in ["cdxml", "cdx"] {
            let bytes = crate::formats::write(doc.clone(), format).await.unwrap();
            let xml = if format == "cdx" {
                crate::exchange::from_cdx(&bytes).unwrap()
            } else {
                String::from_utf8(bytes.clone()).unwrap()
            };
            let tree = roxmltree::Document::parse(&xml).unwrap();
            assert!(
                !tree
                    .descendants()
                    .any(|n| n.has_tag_name("n") || n.has_tag_name("b"))
            );
            let groups: Vec<_> = tree
                .descendants()
                .filter(|n| n.has_tag_name("group"))
                .collect();
            assert_eq!(groups.len(), 1, "{style:?} {format}");
            let shapes: Vec<_> = groups[0].children().filter(|n| n.is_element()).collect();
            assert_eq!(shapes.len(), painted.len(), "{style:?} {format}");
            assert!(shapes.windows(2).all(|pair| z(pair[0]) < z(pair[1])));
            let colors: Vec<_> = tree
                .descendants()
                .filter(|n| n.has_tag_name("color"))
                .map(|n| {
                    ["r", "g", "b"].map(|k| {
                        (n.attribute(k).unwrap().parse::<f64>().unwrap() * 255.).round() as u8
                    })
                })
                .collect();
            for (node, primitive) in shapes.iter().zip(&painted) {
                let rgb = colors[node.attribute("color").unwrap().parse::<usize>().unwrap() - 2];
                match primitive {
                    Primitive::Sphere { stops, .. } => {
                        assert_eq!(node.attribute("GraphicType"), Some("Oval"));
                        assert!(
                            node.attribute("OvalType")
                                .unwrap()
                                .split_whitespace()
                                .any(|v| v == "Shaded")
                        );
                        assert_eq!(rgb, stops[stops.len() - 2].1);
                    }
                    Primitive::Wire { color, .. } => {
                        assert_eq!(node.attribute("GraphicType"), Some("Line"));
                        assert_eq!(&rgb, color);
                    }
                    Primitive::ShadedQuad { .. } | Primitive::ShadedPolygon { .. } => {
                        assert!(node.has_tag_name("curve"));
                        assert_eq!(node.attribute("FillType"), Some("Solid"));
                        assert_eq!(node.attribute("Closed"), Some("yes"));
                    }
                    other => panic!("unexpected model primitive {other:?}"),
                }
            }
            let opened = crate::formats::read(bytes, format).await.unwrap();
            assert!(opened.atoms.is_empty() && opened.models.is_empty());
            assert_eq!(opened.graphics.len(), painted.len(), "{style:?} {format}");
            assert_eq!(opened.groups.len(), 1, "{style:?} {format}");
            assert!(
                opened
                    .graphics
                    .iter()
                    .filter(|g| g.kind == GraphicKind::Ellipse)
                    .all(|g| g.style.effects.shaded)
            );
        }
    }
}

#[test]
fn clipboard_keeps_both_views_and_groups_each_model_separately() {
    let mut doc = Document::default();
    add_model(&mut doc, 0., Display::ThreeD, Style::Wireframe);
    add_model(&mut doc, 300., Display::Both, Style::SpaceFilling);
    doc.groups.push(crate::grouping::Group {
        id: doc.next_id(),
        members: vec![doc.atoms[0].id, doc.atoms[1].id],
        integral: true,
        layout: None,
    });
    let before = doc.file_json().unwrap();
    let (xml, notices) = write_clipboard(&doc).unwrap();
    assert!(notices.contains(&model_export_notice(&doc).unwrap()));
    let binary = crate::exchange::to_cdx(&xml).unwrap();
    for xml in [xml, crate::exchange::from_cdx(&binary).unwrap()] {
        let tree = roxmltree::Document::parse(&xml).unwrap();
        assert_eq!(
            tree.descendants().filter(|n| n.has_tag_name("n")).count(),
            2
        );
        assert_eq!(
            tree.descendants().filter(|n| n.has_tag_name("b")).count(),
            1
        );
        let groups: Vec<_> = tree
            .descendants()
            .filter(|n| n.has_tag_name("group"))
            .collect();
        assert_eq!(groups.len(), 2);
        for (group, kind) in groups.iter().zip(["Line", "Oval"]) {
            let children: Vec<_> = group.children().filter(|n| n.is_element()).collect();
            assert!(!children.is_empty());
            assert!(
                children
                    .iter()
                    .all(|n| n.attribute("GraphicType") == Some(kind))
            );
        }
        assert!(z(groups[0]) < z(groups[1]));
    }
    assert_eq!(doc.file_json().unwrap(), before);
}

#[test]
fn hidden_models_leave_ordinary_chemdraw_bytes_unchanged() {
    let mut doc = Document::default();
    add_model(&mut doc, 0., Display::TwoD, Style::BallStick);
    let mut plain = doc.clone();
    plain.models.clear();
    assert!(model_export_notice(&doc).is_none());
    let xml = write(&plain, Options::default()).unwrap();
    let hidden = write(&doc, Options::default()).unwrap();
    assert_eq!(xml, hidden);
    assert_eq!(
        crate::exchange::to_cdx(&xml).unwrap(),
        crate::exchange::to_cdx(&hidden).unwrap()
    );
    assert_eq!(
        write_clipboard(&doc).unwrap(),
        write_clipboard(&plain).unwrap()
    );
}

#[test]
fn unsupported_model_features_explain_how_to_keep_the_appearance() {
    let mut doc = Document::default();
    add_model(&mut doc, 0., Display::ThreeD, Style::BallStick);
    doc.models[0].background = Background::Card;
    models3d::require_version(&mut doc);
    let err = write(&doc, Options::default()).unwrap_err();
    assert!(matches!(err, Error::Unsupported(message) if message.contains("SVG or PDF")));
}

#[test]
fn model_groups_follow_their_own_table_cells() {
    use crate::graphics::{
        Graphic,
        table::{Cell, Table},
    };
    let mut doc = Document::default();
    add_model(&mut doc, 0., Display::ThreeD, Style::Wireframe);
    add_model(&mut doc, 600., Display::Both, Style::SpaceFilling);
    let mut table = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Table,
        Point::new(-200., -200.),
        Point::new(1200., 200.),
        Default::default(),
        Default::default(),
        false,
    );
    table.table = Some(Box::new(Table {
        cells: vec![
            Cell {
                id: 1,
                lo: Point::default(),
                hi: Point::new(0.5, 1.),
                members: doc.models[0].linked_atoms.clone(),
                borders: vec![],
            },
            Cell {
                id: 2,
                lo: Point::new(0.5, 0.),
                hi: Point::new(1., 1.),
                members: doc.models[1].linked_atoms.clone(),
                borders: vec![],
            },
        ],
    }));
    doc.graphics.push(table);
    doc.validate().unwrap();
    let xml = write(&doc, Default::default()).unwrap();
    let binary = crate::exchange::to_cdx(&xml).unwrap();
    for xml in [xml, crate::exchange::from_cdx(&binary).unwrap()] {
        let tree = roxmltree::Document::parse(&xml).unwrap();
        let cells: Vec<_> = tree
            .descendants()
            .find(|n| n.has_tag_name("table"))
            .unwrap()
            .children()
            .filter(|n| n.has_tag_name("page"))
            .collect();
        assert_eq!(cells.len(), 2);
        for (cell, kind, atoms) in [(cells[0], "Line", 0), (cells[1], "Oval", 2)] {
            assert_eq!(
                cell.descendants().filter(|n| n.has_tag_name("n")).count(),
                atoms
            );
            let group = cell.children().find(|n| n.has_tag_name("group")).unwrap();
            assert!(
                group
                    .children()
                    .any(|n| n.attribute("GraphicType") == Some(kind))
            );
        }
    }
}

#[test]
fn a_hidden_part_retains_the_cycle_drawing_without_an_incomplete_scheme() {
    let mut doc = Document::default();
    add_model(&mut doc, 0., Display::TwoD, Style::BallStick);
    doc.add_atom("N", Point::new(420., 0.));
    doc.add_atom("S", Point::new(200., 350.));
    let parts = doc.all_ids();
    crate::cycles::make(&mut doc, &parts).unwrap();
    assert!(write(&doc, Default::default()).unwrap().contains("<step "));
    models3d::set_display(&mut doc, 0, Display::ThreeD);
    doc.validate().unwrap();
    let (xml, notices) = write_clipboard(&doc).unwrap();
    assert!(notices.iter().any(|s| s.contains("cycle links")));
    assert!(xml.contains("<arrow"));
    assert!(!xml.contains("<step "));
    assert!(crate::exchange::cycles::take_cdxml(&xml).1.is_none());
}

#[test]
fn hidden_reactant_never_turns_a_two_reactant_step_into_a_single_reactant_step() {
    use crate::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
        engine::export_notices::REACTION_ROLES_NOTICE,
        reactions::{Participant, Reaction},
    };
    let mut doc = Document::default();
    add_model(&mut doc, -300., Display::Both, Style::BallStick);
    let other = doc.add_atom("N", Point::new(-100., 0.));
    let product = doc.add_atom("O", Point::new(230., 0.));
    let id = doc.next_id();
    doc.arrows.push(Arrow::new(
        id,
        Point::default(),
        Point::new(120., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    ));
    let mut step = Reaction::new(id);
    step.reactants.push(Participant {
        atoms: doc.models[0].linked_atoms.clone(),
        coefficient: 1,
    });
    step.reactants.push(Participant {
        atoms: vec![other],
        coefficient: 1,
    });
    step.products.push(Participant {
        atoms: vec![product],
        coefficient: 1,
    });
    doc.reactions.push(step);
    assert!(write(&doc, Default::default()).unwrap().contains("<step "));
    assert!(!has_unwritten_reactions(&doc));
    models3d::set_display(&mut doc, 0, Display::ThreeD);
    for format in ["cdxml", "cdx"] {
        let notices = crate::formats::chemdraw_save_notices(&doc, format).unwrap();
        assert!(notices.iter().any(|s| s == REACTION_ROLES_NOTICE));
    }
    let (xml, notices) = write_clipboard(&doc).unwrap();
    assert!(notices.iter().any(|s| s == REACTION_ROLES_NOTICE));
    assert!(!xml.contains("<step "));
    assert!(xml.contains("<arrow"));
}

#[test]
fn unrelated_caption_and_crystal_charge_survive_a_three_d_only_model() {
    use crate::linked_properties::{self, Property};
    let mut doc = Document::default();
    add_model(&mut doc, 0., Display::ThreeD, Style::BallStick);
    add_model(&mut doc, 400., Display::Both, Style::Wireframe);
    let visible = doc.models[1].linked_atoms.clone();
    linked_properties::toggle(
        &mut doc,
        &visible,
        Property::Weight,
        Default::default(),
        true,
    )
    .unwrap();
    add_model(&mut doc, 900., Display::TwoD, Style::Wireframe);
    let cell = models3d::Cell {
        vectors: [[5., 0., 0.], [0., 5., 0.], [0., 0., 5.]],
        crossing: vec![],
    };
    doc.atoms[5].charge = -1;
    doc.models[2] = doc.models[2].clone().with_cell(&doc, Some(cell), vec![]);
    doc.models[2].charges = false;
    models3d::require_version(&mut doc);
    doc.validate().unwrap();
    let xml = write_preserving(&doc, Default::default()).unwrap();
    let tree = roxmltree::Document::parse(&xml).unwrap();
    assert_eq!(
        tree.descendants()
            .filter(|n| n.has_tag_name("chemicalproperty"))
            .count(),
        1
    );
    assert!(
        tree.descendants()
            .any(|n| n.has_tag_name("n") && n.attribute("Charge") == Some("-1"))
    );
}

#[test]
fn clipboard_and_save_check_fischer_stereo_only_for_visible_structures() {
    let mut doc = crate::fischer::document(crate::fischer::Compound::LAlanine, 42.).unwrap();
    let sites = doc
        .atoms
        .iter()
        .map(|a| Placed {
            id: a.id,
            xyz: [a.position.x / 30., a.position.y / 30., 0.],
        })
        .collect();
    doc.models
        .push(Model3d::new(&doc, sites, vec![], ForceField::Mmff94s));
    models3d::require_version(&mut doc);
    models3d::set_display(&mut doc, 0, Display::ThreeD);
    assert!(crate::formats::chemdraw_save_notices(&doc, "cdxml").is_ok());
    let (xml, _) = write_clipboard(&doc).unwrap();
    assert!(xml.contains("<group "));
    assert!(!xml.contains("<n "));
    models3d::set_display(&mut doc, 0, Display::Both);
    assert!(
        write_clipboard(&doc)
            .unwrap_err()
            .to_string()
            .contains(FISCHER_EXPORT_ADVICE)
    );
    assert!(
        crate::formats::chemdraw_save_notices(&doc, "cdxml")
            .unwrap_err()
            .contains(FISCHER_EXPORT_ADVICE)
    );
}

#[test]
fn a_model_still_linked_after_a_join_cannot_silently_cut_a_bond() {
    let mut doc = Document::default();
    add_model(&mut doc, 0., Display::ThreeD, Style::BallStick);
    let next = doc.add_atom("C", Point::new(84., 0.));
    doc.add_bond(doc.atoms[1].id, next, 1, "plain");
    doc.validate().unwrap();
    assert!(
        matches!(write(&doc, Default::default()), Err(Error::Unsupported(e)) if e.contains("Show both views"))
    );
    models3d::set_display(&mut doc, 0, Display::Both);
    let xml = write(&doc, Default::default()).unwrap();
    assert_eq!(xml.matches("<b ").count(), 2);
}
