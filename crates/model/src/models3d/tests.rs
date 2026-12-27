use super::*;
use crate::canvas_theme::{CanvasTheme, ColorTheme};
use crate::document::{History, MODELS_3D};
use crate::{editing, scene, transaction};

#[test]
fn cube_legend_labels_fit_without_colliding() {
    for (width, limit, one_row) in [(180., 0.049, true), (56., 0.049, false), (28., 2e-6, false)] {
        let ink = cube_legend_ink(width, limit, surface::volume::EspUnits::Atomic, [24; 3]);
        let boxes: Vec<_> = ink
            .iter()
            .filter_map(|item| {
                let Primitive::Text {
                    position,
                    text,
                    size,
                    style,
                    ..
                } = item
                else {
                    return None;
                };
                // Test label boxes without the export padding applied by scene::bounds.
                let width = crate::style::styled_text_width(text, *size, style);
                Some((*position, position.offset(width, *size * 1.1)))
            })
            .collect();
        assert!(
            (3..=4).contains(&boxes.len()),
            "show the scale and its unit"
        );
        assert_eq!(boxes.iter().all(|(lo, _)| lo.y == boxes[0].0.y), one_row);
        for (i, (lo, hi)) in boxes.iter().enumerate() {
            assert!(
                lo.x >= -width / 2. - 0.001 && hi.x <= width / 2. + 0.001,
                "label {lo:?} to {hi:?} exceeds legend width {width}"
            );
            for (other_lo, other_hi) in boxes.iter().skip(i + 1) {
                let separate = hi.x < other_lo.x
                    || other_hi.x < lo.x
                    || hi.y < other_lo.y
                    || other_hi.y < lo.y;
                assert!(separate, "overlapping ESP labels at width {width}");
            }
        }
    }
    // Narrow standalone ESP panels keep −50.0, 0 and +50.0 on one row, moving
    // the unit onto the second row instead of dropping 0 alone.
    let narrow = cube_legend_ink(
        96.,
        50. / 627.509_5,
        surface::volume::EspUnits::KcalPerMol,
        [24; 3],
    );
    let rows: Vec<_> = narrow
        .iter()
        .filter_map(|item| match item {
            Primitive::Text { position, text, .. } => Some((text.as_str(), position.y)),
            _ => None,
        })
        .collect();
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0].1, rows[1].1);
    assert_eq!(rows[1].1, rows[2].1);
    assert!(rows[3].0 == "kcal/mol" && rows[3].1 > rows[0].1);
}

/// Ethanol (C–C–O) and a separate methane, with a fixed conformer for ethanol.
fn drawing() -> (Document, Vec<u64>, u64) {
    let mut doc = Document::default();
    let c1 = doc.add_atom("C", Point::new(0., 0.));
    let c2 = doc.add_atom("C", Point::new(36., -21.));
    let o = doc.add_atom("O", Point::new(72., 0.));
    doc.add_bond(c1, c2, 1, "plain");
    doc.add_bond(c2, o, 1, "plain");
    let methane = doc.add_atom("C", Point::new(200., 0.));
    let atoms = vec![
        Placed {
            id: c1,
            xyz: [-1.2, -0.2, 0.1],
        },
        Placed {
            id: c2,
            xyz: [0.1, 0.5, -0.1],
        },
        Placed {
            id: o,
            xyz: [1.2, -0.3, 0.2],
        },
    ];
    let hydrogens = vec![
        Hydrogen {
            parent: c1,
            xyz: [-2.0, 0.4, 0.5],
        },
        Hydrogen {
            parent: o,
            xyz: [1.9, 0.3, 0.1],
        },
    ];
    let model = Model3d::new(&doc, atoms, hydrogens, ForceField::Mmff94s);
    doc.models.push(model);
    require_version(&mut doc);
    (doc, vec![c1, c2, o], methane)
}

fn shown(display: Display) -> (Document, Vec<u64>, u64) {
    let (mut doc, atoms, methane) = drawing();
    assert!(set_display(&mut doc, 0, display));
    (doc, atoms, methane)
}

fn placement_scheme() -> (Document, Vec<u64>, u64) {
    let (mut doc, atoms, methane) = drawing();
    let id = doc.next_id();
    let preset = crate::arrows::Preset::Forward;
    doc.arrows.push(crate::document::Arrow::new(
        id,
        Point::new(110., 0.),
        Point::new(170., 0.),
        preset,
        crate::arrows::ArrowStyle::preset(preset),
    ));
    (doc, atoms, methane)
}

fn placement_overlaps(a: (Point, Point), b: (Point, Point), margin: f32) -> bool {
    a.0.x - margin < b.1.x
        && a.1.x + margin > b.0.x
        && a.0.y - margin < b.1.y
        && a.1.y + margin > b.0.y
}

#[test]
fn both_placement_keeps_a_lone_molecule_to_the_right() {
    let (mut doc, atoms, methane) = drawing();
    doc.delete(&[methane]);
    let before = doc.atoms.clone();
    let right = scene::selection_bounds(&doc, &atoms).unwrap().1.x;
    assert!(right > doc.atom(atoms[2]).unwrap().position.x);
    assert!(set_display(&mut doc, 0, Display::Both));
    let (lo, _) = frame(&doc, &doc.models[0]).unwrap();
    assert!((lo.x - right - doc.drawing_style.bond_length_world).abs() < 1e-3);
    assert_eq!(doc.models[0].offset.y, 0.);
    assert_eq!(doc.atoms, before);
    assert!(!set_display(&mut doc, 0, Display::Both));
}

#[test]
fn both_placement_moves_below_a_scheme_without_overlapping_its_arrow_or_molecule() {
    let (mut doc, atoms, methane) = placement_scheme();
    let ink = scene::selection_bounds(&doc, &atoms).unwrap();
    let other = scene::selection_bounds(&doc, &[methane]).unwrap();
    let arrow = doc.arrows[0].bounds();
    let bond = doc.drawing_style.bond_length_world;
    assert!(set_display(&mut doc, 0, Display::Both));
    let placed = frame(&doc, &doc.models[0]).unwrap();
    assert!(doc.models[0].offset.x.abs() < 1e-3);
    assert!((placed.0.y - ink.1.y - bond).abs() < 1e-3, "{placed:?}");
    for obstacle in [ink, other, arrow] {
        assert!(!placement_overlaps(placed, obstacle, bond / 4.));
    }
}

#[test]
fn both_placement_moves_farther_down_past_an_obstacle_below_the_scheme() {
    let (mut doc, atoms, _) = placement_scheme();
    let ink = scene::selection_bounds(&doc, &atoms).unwrap();
    let bond = doc.drawing_style.bond_length_world;
    let id = doc.next_id();
    let note = crate::document::Annotation {
        background: None,
        id,
        position: Point::new(10., ink.1.y + bond + 20.),
        text: "Reaction conditions".into(),
        format: Default::default(),
        angle: 0.,
    };
    let obstacle = note.bounds();
    doc.annotations.push(note);
    assert!(set_display(&mut doc, 0, Display::Both));
    let placed = frame(&doc, &doc.models[0]).unwrap();
    assert!(doc.models[0].offset.x.abs() < 1e-3);
    assert!(
        (placed.0.y - obstacle.1.y - bond).abs() < 1e-3,
        "{placed:?}"
    );
    assert!(!placement_overlaps(placed, obstacle, bond / 4.));
}

#[test]
fn both_placement_clears_more_than_32_staggered_obstacles() {
    let (mut doc, atoms, _) = placement_scheme();
    let ink = scene::selection_bounds(&doc, &atoms).unwrap();
    let centered = frame(&doc, &doc.models[0]).unwrap();
    let height = centered.1.y - centered.0.y;
    let bond = doc.drawing_style.bond_length_world;
    let mut top = ink.1.y + bond;
    let mut obstacles = Vec::new();
    for _ in 0..40 {
        let note = crate::document::Annotation {
            background: None,
            id: doc.next_id(),
            position: Point::new(10., top + height / 2.),
            text: "Conditions".into(),
            format: Default::default(),
            angle: 0.,
        };
        let bounds = note.bounds();
        assert!(placement_overlaps(
            (
                Point::new(centered.0.x, top),
                Point::new(centered.1.x, top + height),
            ),
            bounds,
            bond / 4.,
        ));
        top = bounds.1.y + bond;
        obstacles.push(bounds);
        doc.annotations.push(note);
    }
    assert!(set_display(&mut doc, 0, Display::Both));
    let placed = frame(&doc, &doc.models[0]).unwrap();
    assert!(doc.models[0].offset.x.abs() < 1e-3);
    assert!((placed.0.y - top).abs() < 1e-3, "{placed:?}");
    assert!(
        obstacles
            .into_iter()
            .all(|bounds| !placement_overlaps(placed, bounds, bond / 4.))
    );
}

#[test]
fn both_placement_avoids_a_disconnected_neighbors_visible_crystal_repeat() {
    let (mut doc, _, methane) = drawing();
    doc.delete(&[methane]);
    let na = doc.add_atom("Na", Point::new(-200., 50.));
    let cl = doc.add_atom("Cl", Point::new(-170., 50.));
    let mut crystal = Model3d::new(
        &doc,
        vec![
            Placed {
                id: na,
                xyz: [0.; 3],
            },
            Placed {
                id: cl,
                xyz: [1., 0., 0.],
            },
        ],
        vec![],
        ForceField::Mmff94s,
    )
    .with_cell(
        &doc,
        Some(Cell {
            vectors: [[4., 0., 0.], [0., 4., 0.], [0., 0., 4.]],
            crossing: vec![],
        }),
        vec![],
    );
    crystal.rotation = [1., 0., 0., 0.];
    crystal.repeat = [4, 1, 1];
    doc.models.push(crystal);
    let cells = flat_cells(&doc.models[1..], &doc);
    let ink = scene::bounds(&[cells.behind, cells.front, cells.above].concat());
    let centered = frame(&doc, &doc.models[0]).unwrap();
    let bond = doc.drawing_style.bond_length_world;
    let right = layout_bounds(&doc, &doc.models[0]).unwrap().1.x + bond;
    let candidate = (
        Point::new(right, centered.0.y),
        Point::new(right + centered.1.x - centered.0.x, centered.1.y),
    );
    assert!(placement_overlaps(candidate, ink, bond / 4.));
    for id in [na, cl] {
        let atom = scene::selection_bounds(&doc, &[id]).unwrap();
        assert!(!placement_overlaps(candidate, atom, bond / 4.));
    }
    assert!(set_display(&mut doc, 0, Display::Both));
    let placed = frame(&doc, &doc.models[0]).unwrap();
    assert!(doc.models[0].offset.x.abs() < 1e-3);
    assert!(!placement_overlaps(placed, ink, bond / 4.));
}

#[test]
fn both_placement_keeps_its_own_crystal_repeat_and_cell_labels_to_the_left() {
    for display in [Display::TwoD, Display::ThreeD] {
        let (mut doc, atoms) = crystal();
        doc.models[0].display = Display::TwoD;
        doc.models[0].repeat = [2, 3, 1];
        let ink = scene::selection_bounds(&doc, &atoms).unwrap();
        doc.models[0].display = display;
        assert!(set_display(&mut doc, 0, Display::Both));
        let placed = frame(&doc, &doc.models[0]).unwrap();
        let bond = doc.drawing_style.bond_length_world;
        assert!((placed.0.x - ink.1.x - bond).abs() < 1e-3, "{placed:?}");
        assert_eq!(doc.models[0].offset.y, 0.);
        assert!(!placement_overlaps(placed, ink, bond / 4.));
        assert!(!set_display(&mut doc, 0, Display::Both));
    }
}

#[test]
fn both_placement_avoids_each_kind_of_neighboring_ink_and_visible_model_frame() {
    for kind in [
        "molecule", "arrow", "graphic", "text", "name", "caption", "model",
    ] {
        let (mut doc, _, methane) = drawing();
        doc.delete(&[methane]);
        match kind {
            "molecule" => {
                doc.add_atom("Cl", Point::new(160., 0.));
            }
            "arrow" => {
                let id = doc.next_id();
                let preset = crate::arrows::Preset::Forward;
                doc.arrows.push(crate::document::Arrow::new(
                    id,
                    Point::new(130., 0.),
                    Point::new(170., 0.),
                    preset,
                    crate::arrows::ArrowStyle::preset(preset),
                ));
            }
            "graphic" => {
                doc.graphics.push(crate::graphics::Graphic::dragged(
                    doc.next_id(),
                    crate::graphics::GraphicKind::Rectangle,
                    Point::new(130., -15.),
                    Point::new(170., 15.),
                    Default::default(),
                    Default::default(),
                    false,
                ));
            }
            "model" => {
                let id = doc.add_atom("C", Point::new(500., 0.));
                let mut model = Model3d::new(
                    &doc,
                    vec![Placed { id, xyz: [0.; 3] }],
                    vec![],
                    ForceField::Mmff94s,
                );
                model.offset = Point::new(-340., 0.);
                model.display = Display::ThreeD;
                model.size = 80.;
                doc.models.push(model);
            }
            _ => {
                let other = doc.add_atom("C", Point::new(500., 0.));
                let id = doc.next_id();
                let text = "Nearby caption".to_owned();
                doc.annotations.push(crate::document::Annotation {
                    background: None,
                    id,
                    position: Point::new(130., -10.),
                    text: text.clone(),
                    format: Default::default(),
                    angle: 0.,
                });
                if kind == "name" {
                    doc.molecule_names
                        .push(crate::molecule_names::MoleculeName {
                            annotation: id,
                            atoms: vec![other],
                            smiles: "C".into(),
                            text,
                        });
                } else if kind == "caption" {
                    doc.property_captions
                        .push(crate::linked_properties::PropertyCaption {
                            annotation: Some(id),
                            atoms: vec![other],
                            text,
                            ..Default::default()
                        });
                }
            }
        }
        assert!(set_display(&mut doc, 0, Display::Both), "{kind}");
        assert!(doc.models[0].offset.x.abs() < 1e-3, "{kind}");
        assert!(doc.models[0].offset.y > 0., "{kind}");
    }
}

#[test]
fn both_placement_excludes_its_own_linked_captions_and_hidden_model_frames() {
    let (mut doc, atoms, methane) = drawing();
    doc.atom_mut(methane).unwrap().position = Point::new(500., 0.);
    let id = doc.next_id();
    doc.annotations.push(crate::document::Annotation {
        background: None,
        id,
        position: Point::new(130., -10.),
        text: "Ethanol".into(),
        format: Default::default(),
        angle: 0.,
    });
    doc.property_captions
        .push(crate::linked_properties::PropertyCaption {
            annotation: Some(id),
            atoms,
            text: "Ethanol".into(),
            ..Default::default()
        });
    let mut hidden = Model3d::new(
        &doc,
        vec![Placed {
            id: methane,
            xyz: [0.; 3],
        }],
        vec![],
        ForceField::Mmff94s,
    );
    hidden.offset = Point::new(-340., 0.);
    hidden.size = 80.;
    doc.models.push(hidden);
    assert!(set_display(&mut doc, 0, Display::Both));
    assert!(doc.models[0].offset.x > 0.);
    assert_eq!(doc.models[0].offset.y, 0.);
}

#[test]
fn both_placement_starts_right_of_its_own_linked_annotation_ink() {
    for kind in ["name", "caption", "number"] {
        for display in [Display::TwoD, Display::ThreeD] {
            let (mut doc, atoms, methane) = drawing();
            doc.delete(&[methane]);
            let id = doc.next_id();
            let text = "A long linked annotation across the right candidate".to_owned();
            doc.annotations.push(crate::document::Annotation {
                background: None,
                id,
                position: Point::new(130., -10.),
                text: text.clone(),
                format: Default::default(),
                angle: 0.,
            });
            match kind {
                "name" => doc
                    .molecule_names
                    .push(crate::molecule_names::MoleculeName {
                        annotation: id,
                        atoms: atoms.clone(),
                        smiles: "CCO".into(),
                        text,
                    }),
                "caption" => {
                    doc.property_captions
                        .push(crate::linked_properties::PropertyCaption {
                            annotation: Some(id),
                            atoms: atoms.clone(),
                            text,
                            ..Default::default()
                        });
                }
                _ => doc
                    .compound_numbers
                    .push(crate::compound_numbers::CompoundNumber {
                        annotation: id,
                        atoms: atoms.clone(),
                        text,
                        fixed: true,
                        reference: None,
                    }),
            }
            let own = crate::molecule_names::include_annotations(&doc, &atoms);
            let ink = scene::selection_bounds(&doc, &own).unwrap();
            doc.models[0].display = display;
            assert!(
                set_display(&mut doc, 0, Display::Both),
                "{kind} {display:?}"
            );
            let placed = frame(&doc, &doc.models[0]).unwrap();
            let bond = doc.drawing_style.bond_length_world;
            assert!(
                (placed.0.x - ink.1.x - bond).abs() < 1e-3,
                "{kind} {display:?}: {placed:?} {ink:?}",
            );
            assert_eq!(doc.models[0].offset.y, 0., "{kind} {display:?}");
            assert!(!placement_overlaps(placed, ink, bond / 4.));
            assert!(!set_display(&mut doc, 0, Display::Both));
        }
    }
}

#[test]
fn both_placement_keeps_clear_space_between_another_molecule_and_its_model() {
    let (mut doc, _, methane) = drawing();
    doc.atom_mut(methane).unwrap().position = Point::new(500., 0.);
    let mut other = Model3d::new(
        &doc,
        vec![Placed {
            id: methane,
            xyz: [0.; 3],
        }],
        vec![],
        ForceField::Mmff94s,
    );
    other.display = Display::Both;
    other.offset = Point::new(-800., 0.);
    other.size = 80.;
    doc.models.push(other);
    assert!(set_display(&mut doc, 0, Display::Both));
    assert!(doc.models[0].offset.x > 0.);
    assert_eq!(doc.models[0].offset.y, 0.);
}

#[test]
fn mixed_displays_preserve_selection_order_and_hide_only_the_3d_sources() {
    let (mut doc, ids, other) = shown(Display::ThreeD);
    let mut second = Model3d::unfitted(
        vec![Placed {
            id: other,
            xyz: [0.; 3],
        }],
        vec![],
        ForceField::default(),
    );
    second.display = Display::Both;
    doc.models.push(second);
    assert_eq!(hidden_atom_ids(&doc), ids.iter().copied().collect());
    assert_eq!(whole_molecule(&doc, &[other]), Some(vec![other]));
    assert_eq!(whole_molecule(&doc, &[other, ids[0]]), None);
    assert_eq!(whole_molecule(&doc, &[ids[1]]), None);
    let reversed = [ids[2], ids[1], ids[0], ids[0]];
    assert_eq!(whole_molecule(&doc, &reversed), Some(ids.clone()));
    assert_eq!(whole_molecule(&doc, &ids), Some(ids.clone()));
    doc.models[0].display = Display::Both;
    assert!(hidden_atom_ids(&doc).is_empty());
}

#[test]
fn large_model_membership_preserves_drawing_order_and_excludes_unlinked_positions() {
    let mut doc = Document::default();
    let outside = doc.add_atom("O", Point::new(-500., -500.));
    let sites: Vec<_> = (0..128)
        .map(|i| {
            let p = Point::new((i % 16) as f32 * 30., (i / 16) as f32 * 30.);
            Placed {
                id: doc.add_atom("C", p),
                xyz: [p.x, p.y, 0.],
            }
        })
        .collect();
    let mut model = Model3d::unfitted(sites, vec![], ForceField::default());
    model.display = Display::ThreeD;
    let mut selection = model.linked_atoms.clone();
    selection.reverse();
    doc.models.push(model);
    let last = doc.add_atom("N", Point::new(900., 900.));
    assert_eq!(
        layout_bounds(&doc, &doc.models[0]),
        Some((Point::default(), Point::new(450., 210.)))
    );
    assert!(only_shown(&doc, &selection));
    selection.extend([last, outside, last]);
    assert!(!only_shown(&doc, &selection));
    assert_eq!(without_hidden(&doc, &selection), [last, outside, last]);
    doc.models[0].display = Display::Both;
    assert_eq!(without_hidden(&doc, &selection), selection);
}

#[test]
fn large_drawing_moves_and_frame_moves_reach_only_their_selected_objects() {
    let (mut doc, atoms, _) = shown(Display::Both);
    let start = doc.atom(atoms[0]).unwrap().position;
    let mut picked: Vec<_> = (0..128)
        .map(|i| doc.add_atom("O", Point::new(i as f32, 500.)))
        .collect();
    let frame = doc.models[0].clone();
    assert!(!shows_3d(&doc, &picked));
    translate(&mut doc, &picked, Point::new(15., 30.));
    resize(&mut doc, &picked, Point::default(), 2.);
    assert_eq!(doc.models[0], frame);
    picked.push(picked[0]);
    doc.translate(&picked, 15., 30.);
    assert_eq!(doc.atom(atoms[0]).unwrap().position, start);
    assert_eq!(doc.atom(picked[0]).unwrap().position, Point::new(15., 530.));
    assert_eq!(
        doc.atom(picked[127]).unwrap().position,
        Point::new(142., 530.)
    );

    picked.push(atoms[0]);
    assert!(shows_3d(&doc, &picked));
    translate(&mut doc, &picked, Point::new(20., 30.));
    assert_eq!(doc.models[0].offset, frame.offset.offset(20., 30.));
    resize(&mut doc, &picked, Point::default(), 2.);
    assert_eq!(doc.models[0].size, frame.size * 2.);
    assert_eq!(doc.atom(atoms[0]).unwrap().position, start);
}

#[test]
fn selected_molecule_preserves_document_order_groups_and_ignored_nonatoms() {
    let (mut doc, atoms, other) = drawing();
    let note = doc.next_id();
    doc.annotations.push(crate::document::Annotation {
        background: None,
        angle: 0.,
        id: note,
        position: Point::new(0., 80.),
        text: "Ethanol".into(),
        format: Default::default(),
    });
    for modeled in [true, false] {
        if !modeled {
            doc.models.clear();
        }
        let before = doc.clone();
        assert_eq!(selected_molecule(&doc, &[]), None);
        assert_eq!(selected_molecule(&doc, &[note, u64::MAX]), None);
        assert_eq!(
            selected_molecule(&doc, &[note, atoms[2], u64::MAX, atoms[0], atoms[2]]),
            Some(atoms.clone())
        );
        assert_eq!(selected_molecule(&doc, &[atoms[0], other]), None);
        assert_eq!(selected_molecule(&doc, &[other, atoms[0]]), None);
        assert_eq!(doc, before);
    }
    doc.contract(&[atoms[2], atoms[1], atoms[0]], "EtOH", "HOEt")
        .unwrap();
    assert_eq!(selected_molecule(&doc, &[atoms[1]]), Some(atoms));
}

fn commit(doc: &mut Document, before: Document) {
    transaction::apply(doc, &mut History::default(), before, false).unwrap();
}

#[test]
fn native_files_round_trip_models_and_omit_the_key_without_one() {
    let (mut doc, ..) = shown(Display::Both);
    doc.drawing_style = crate::style::DrawingStyle::legacy_default();
    let bytes = doc.file_json().unwrap();
    let read = Document::from_json(&bytes).unwrap();
    assert_eq!(read.version, crate::document::MODEL_POLISH);
    assert_eq!(read.models, doc.models);
    assert_eq!(read.file_json().unwrap(), bytes);

    let mut plain = doc.clone();
    plain.models.clear();
    let json: serde_json::Value = serde_json::from_slice(&plain.file_json().unwrap()).unwrap();
    assert!(json.get("models").is_none());
    assert_eq!(json["version"], crate::document::DISTANCE_BONDS);
}

/// A build that reads up to main's newest version refuses a file with an
/// encounter complex by its version number, instead of meeting the unknown
/// field.
#[test]
fn an_encounter_complex_saves_above_every_older_version() {
    use crate::document::{ENCOUNTER_COMPLEXES, INDEPENDENT_ENDPOINTS};
    let (mut doc, ..) = shown(Display::Both);
    assert!(doc.file_version() < ENCOUNTER_COMPLEXES);
    doc.models[0].encounter = Some(EncounterComplex {
        form: vec![[0, 2]],
        break_: vec![[1, 2]],
        hydrogen_moves: vec![],
        method: reshiki_qcdata::XtbMethod::Gfn2Xtb,
        solvent: Some("water".into()),
        free_energy: false,
    });
    let bytes = doc.file_json().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["version"], ENCOUNTER_COMPLEXES);
    assert!(json["version"].as_u64() > Some(INDEPENDENT_ENDPOINTS.into()));
    let read = Document::from_json(&bytes).unwrap();
    assert_eq!(read.models[0].encounter, doc.models[0].encounter);
}

/// A file whose encounter complex names an atom outside the model, or the
/// same pair or hydrogen twice, is refused at load.
#[test]
fn an_encounter_complex_with_bad_indices_is_refused() {
    let (mut doc, ..) = shown(Display::Both);
    let count = doc.models[0].atoms.len() + doc.models[0].hydrogens.len();
    let complex = EncounterComplex {
        form: vec![[0, 2]],
        break_: vec![[1, 2]],
        hydrogen_moves: vec![[2, 3, 0]],
        method: reshiki_qcdata::XtbMethod::Gfn2Xtb,
        solvent: None,
        free_energy: false,
    };
    doc.models[0].encounter = Some(complex.clone());
    doc.validate().unwrap();
    let broken: [&dyn Fn(&mut EncounterComplex); 5] = [
        &|c| c.hydrogen_moves[0][1] = 999,
        &|c| c.hydrogen_moves.push([2, 3, 1]),
        &|c| c.form = vec![[0, 2], [0, 2]],
        &|c| c.break_ = vec![[2, 1]],
        &|c| c.form = vec![[0, count]],
    ];
    for (i, edit) in broken.iter().enumerate() {
        let mut bad = doc.clone();
        edit(bad.models[0].encounter.as_mut().unwrap());
        assert!(bad.validate().is_err(), "case {i}");
        let bytes = serde_json::to_vec(&bad.current()).unwrap();
        assert!(Document::from_json(&bytes).is_err(), "case {i} at load");
    }
}

#[test]
fn studio_numbering_is_optional_and_independent_of_calculation_order() {
    let (mut doc, ..) = drawing();
    let version = doc.file_version();
    let frames = doc.models[0].frame_positions();
    let sources = doc.models[0].frame_sources();
    let legacy = doc.file_json().unwrap();
    assert!(
        !std::str::from_utf8(&legacy)
            .unwrap()
            .contains("studio_atom_order")
    );
    assert!(
        Document::from_native_file(&legacy).unwrap().models[0]
            .studio_atom_order
            .is_empty()
    );
    doc.models[0].studio_geometry = true;
    doc.models[0].studio_atom_order = vec![0, 3, 4, 1, 2];
    let saved = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(saved.file_version(), version);
    assert_eq!(saved.models[0].studio_atom_order, [0, 3, 4, 1, 2]);
    assert_eq!(saved.models[0].frame_positions(), frames);
    assert_eq!(saved.models[0].frame_sources(), sources);
    for bad in [vec![0, 1], vec![0, 1, 2, 3, 3], vec![0, 1, 2, 3, 5]] {
        doc.models[0].studio_atom_order = bad;
        let bytes = serde_json::to_vec(&doc.current()).unwrap();
        assert!(Document::from_json(&bytes).is_err());
    }
}

#[test]
fn validation_rejects_malformed_models_and_older_versions() {
    let (doc, atoms, methane) = drawing();
    doc.validate().unwrap();
    let broken: [&dyn Fn(&mut Document); 10] = [
        &|d| d.version = MODELS_3D - 1,
        &|d| d.models[0].rotation = [0.5, 0., 0., 0.],
        &|d| d.models[0].atoms[0].xyz[1] = f32::NAN,
        &|d| d.models[0].hydrogens[0].parent = methane,
        &|d| {
            let first = d.models[0].atoms[0];
            d.models[0].atoms.push(first);
        },
        &|d| d.models[0].size = 0.,
        &|d| d.models[0].depth_fade = 2.,
        &|d| d.models[0].drawing_seeds = vec![true; d.models[0].atoms.len() + 1],
        &|d| d.models[0].drawing_seed_positions.push([0.; 3]),
        &|d| {
            let model = &mut d.models[0];
            model.drawing_seeds = vec![true; model.atoms.len()];
            model.drawing_seed_positions = model.atoms.iter().map(|a| a.xyz).collect();
            model.drawing_seed_positions[0][0] = f32::NAN;
        },
    ];
    for (i, edit) in broken.iter().enumerate() {
        let mut bad = doc.clone();
        edit(&mut bad);
        assert!(bad.validate().is_err(), "case {i}");
    }
    let mut twice = doc.clone();
    twice.models.push(twice.models[0].clone());
    twice.validate().unwrap(); // Joined updates may retain overlapping views.
    // Raw serde paths keep the version check.
    let mut old = serde_json::to_value(&doc).unwrap();
    old["version"] = (MODELS_3D - 1).into();
    assert!(Document::from_json(&serde_json::to_vec(&old).unwrap()).is_err());
    assert_eq!(atoms.len(), doc.models[0].atoms.len());
}

#[test]
fn deleting_an_atom_keeps_the_stale_model_and_other_edits_keep_it_current() {
    let (doc, atoms, methane) = shown(Display::ThreeD);
    let mut other = doc.clone();
    other.delete(&[methane]);
    assert_eq!(other.models, doc.models);
    let mut cut = doc.clone();
    cut.delete(&[atoms[2]]);
    assert_eq!(cut.models.len(), 1);
    assert!(cut.models[0].is_stale(&cut));
    cut.validate().unwrap();

    // Moving the molecule carries the frame with it.
    let mut moved = doc.clone();
    let before = moved.clone();
    let (lo, _) = frame(&moved, &moved.models[0]).unwrap();
    moved.translate(&atoms, 10., 5.);
    commit(&mut moved, before);
    assert_eq!(moved.models, doc.models);
    let (after, _) = frame(&moved, &moved.models[0]).unwrap();
    assert!((after.x - lo.x - 10.).abs() < 1e-3 && (after.y - lo.y - 5.).abs() < 1e-3);
}

#[test]
fn chemical_edits_and_joined_components_preserve_stale_geometry() {
    let (doc, atoms, methane) = shown(Display::Both);
    let mut element = doc.clone();
    let before = element.clone();
    element.atom_mut(atoms[2]).unwrap().element = "N".into();
    commit(&mut element, before);
    assert_eq!(element.models.len(), 1);
    assert!(element.models[0].is_stale(&element));

    let mut joined = doc.clone();
    let before = joined.clone();
    joined.add_bond(atoms[2], methane, 1, "plain");
    commit(&mut joined, before);
    assert_eq!(joined.models.len(), 1);
    assert!(joined.models[0].is_stale(&joined));

    let mut order = doc.clone();
    let before = order.clone();
    order.bonds[0].order = 2;
    commit(&mut order, before);
    assert_eq!(order.models.len(), 1);
    assert!(order.models[0].is_stale(&order));

    // Presentation is not chemistry.
    let mut color = doc.clone();
    let before = color.clone();
    color.bonds[0].color = crate::palette::Color::Custom([200, 0, 0]);
    commit(&mut color, before);
    assert_eq!(color.models, doc.models);
}

#[test]
fn generated_bonds_follow_geometry_order_and_expand_only_fixed_anchors() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("N", Point::new(20., 0.));
    let metal = doc.add_atom("Ru", Point::new(10., 20.));
    let other = doc.add_atom("O", Point::new(100., 0.));
    let h = doc.add_atom("H", Point::new(120., 0.));
    doc.add_bond(b, a, 1, "plain");
    doc.add_bond(other, h, 1, "plain");
    let sites = [metal, a, b]
        .into_iter()
        .enumerate()
        .map(|(i, id)| Placed {
            id,
            xyz: [i as f32, 0., 0.],
        })
        .collect();
    let mut model = Model3d::unfitted(sites, vec![], ForceField::default());
    model.freeze_generated(&doc);
    let generated = model.generated.as_ref().unwrap();
    assert_eq!(generated.elements, ["Ru", "C", "N"]);
    assert_eq!(generated.bonds, [[2, 1]]);
    let anchor =
        crate::attachments::add(&mut doc, &[a, b], crate::attachments::Kind::MultiCenter).unwrap();
    doc.add_bond(metal, anchor, 1, "plain");
    model.sync_generated_chemistry(&doc);
    assert_eq!(model.geometry_bonds(&doc), [[2, 1], [0, 1], [0, 2]]);
}

#[test]
fn generated_haptic_models_keep_drawing_anchors_out_of_geometry_sources() {
    let mut doc = Document::default();
    let metal = doc.add_atom("Ru", Point::default());
    let ring: Vec<_> = (0..5)
        .map(|i| doc.add_atom("C", Point::new(i as f32 * 20., 40.)))
        .collect();
    for i in 0..5 {
        doc.add_bond(ring[i], ring[(i + 1) % 5], 1, "plain");
    }
    let anchor =
        crate::attachments::add(&mut doc, &ring, crate::attachments::Kind::MultiCenter).unwrap();
    doc.add_bond(anchor, metal, 1, "plain");
    let physical: Vec<_> = std::iter::once(metal)
        .chain(ring)
        .enumerate()
        .map(|(i, id)| Placed {
            id,
            xyz: [i as f32, (i % 2) as f32, 0.],
        })
        .collect();
    let mut model = Model3d::new(&doc, physical, vec![], ForceField::default());
    model.linked_atoms.push(anchor);
    doc.models.push(model);
    require_version(&mut doc);
    assert!(!doc.models[0].is_stale(&doc));
    assert_eq!(doc.models[0].geometry_sources().len(), 6);
    assert_eq!(doc.models[0].chemistry_ids(&doc).len(), 7);
    let launch = crate::science::launch(&doc, metal, 0, 1).unwrap();
    let frame_ids: Vec<_> = launch.atoms.iter().copied().flatten().collect();

    let mut reordered = doc.clone();
    reordered.atom_mut(anchor).unwrap().centroid.reverse();
    assert!(!reordered.models[0].is_stale(&reordered));

    let mut hapticity = doc.clone();
    hapticity.atom_mut(anchor).unwrap().centroid.pop();
    assert!(hapticity.models[0].is_stale(&hapticity));
    assert_ne!(
        crate::science::baseline(&hapticity, &frame_ids),
        launch.baseline,
        "η5 to η4 changes the calculation's chemistry"
    );

    let mut changed = doc.clone();
    changed.atom_mut(metal).unwrap().charge = 1;
    assert!(changed.models[0].is_stale(&changed));

    let mut added = doc.clone();
    let outside = added.add_atom("C", Point::new(100., 100.));
    added.atom_mut(anchor).unwrap().centroid.push(outside);
    assert!(added.models[0].is_stale(&added));

    let mut missing = doc.clone();
    missing.models[0].generated.as_mut().unwrap().sources[0] = None;
    assert!(missing.models[0].is_stale(&missing));
}

#[test]
fn validation_rejects_duplicate_links_and_unlinked_geometry_or_drawing_atoms() {
    let (mut doc, atoms, outside) = drawing();
    doc.models[0].drawn = Some(Drawn::of(&doc, &doc.models[0]));
    require_version(&mut doc);
    validate(&doc).unwrap();

    let mut duplicate = doc.clone();
    duplicate.models[0].linked_atoms.push(atoms[0]);
    assert!(validate(&duplicate).is_err());

    let mut geometry = doc.clone();
    geometry.models[0].generated.as_mut().unwrap().sources[0] = Some(outside);
    assert!(validate(&geometry).is_err());

    doc.models[0].drawn.as_mut().unwrap().atoms[0].0 = outside;
    assert!(validate(&doc).is_err());
}

#[test]
fn copy_and_paste_remap_the_model_with_its_molecule() {
    let (doc, atoms, methane) = shown(Display::ThreeD);
    let part = editing::selection(&doc, &atoms);
    assert_eq!(part.models, doc.models);
    assert!(editing::selection(&doc, &atoms[..2]).models.is_empty());
    assert!(editing::selection(&doc, &[methane]).models.is_empty());

    let mut pasted = doc.clone();
    let ids = editing::append(&mut pasted, &part, Point::new(0., 120.));
    assert_eq!(pasted.models.len(), 2);
    let copy = &pasted.models[1];
    assert!(
        copy.geometry_sources()
            .iter()
            .flatten()
            .all(|id| ids.contains(id))
    );
    assert!(
        copy.hydrogens
            .iter()
            .all(|h| (h.parent as usize) < copy.atoms.len())
    );
    assert_eq!(copy.atoms, doc.models[0].atoms);
    assert_eq!(copy.rotation, doc.models[0].rotation);
    pasted.validate().unwrap();

    // A drawing that never had a model gains one at the model version.
    let mut fresh = Document::default();
    editing::append(&mut fresh, &part, Point::default());
    assert_eq!(fresh.version, crate::document::MODEL_POLISH);
    fresh.validate().unwrap();
}

/// `doc` with model 0's molecule "flattened": its atoms moved and squashed
/// off the drawn layout, which the model keeps.
fn flattened() -> (Document, Vec<u64>, Document) {
    let (mut doc, atoms, _) = shown(Display::Both);
    let original = doc.clone();
    let drawn = Drawn::of(&doc, &doc.models[0]);
    for atom in &mut doc.atoms[..3] {
        atom.position = Point::new(atom.position.x * 0.8 + 5., atom.position.y * 0.5 - 3.);
        atom.depth = 2.;
    }
    doc.models[0].drawn = Some(drawn.kept(&doc, &doc.models[0]));
    doc.validate().unwrap();
    (doc, atoms, original)
}

/// The drawn atoms' places, which `restored` must show moved by `by`.
fn assert_restored(restored: &Document, ids: &[u64], original: &Document, by: Point) {
    for (id, source) in ids.iter().zip(&original.atoms[..3]) {
        let atom = restored.atom(*id).unwrap();
        let want = source.position.offset(by.x, by.y);
        assert!(
            atom.position.distance(want) < 1e-3,
            "{atom:?} not at {want:?}"
        );
        assert_eq!((atom.depth, &atom.stereo), (source.depth, &source.stereo));
    }
}

fn molecule_center(doc: &Document, index: usize) -> Point {
    layout_center(doc, &doc.models[index]).unwrap()
}

#[test]
fn a_kept_drawn_layout_comes_back_where_the_molecule_is() {
    // Unmoved, the drawing comes back exactly.
    let (mut doc, atoms, original) = flattened();
    assert!(restore_drawing(&mut doc, 0));
    assert_restored(&doc, &atoms, &original, Point::default());
    assert_eq!(doc.models[0].drawn, None);
    assert!(!restore_drawing(&mut doc, 0));

    // Moved, it comes back where the molecule went.
    let (mut doc, atoms, original) = flattened();
    doc.translate(&atoms, 40., 25.);
    assert!(restore_drawing(&mut doc, 0));
    assert_restored(&doc, &atoms, &original, Point::new(40., 25.));

    // Turned, flipped or scaled, it comes back centred where the molecule is
    // now, as drawn.
    let changes: [fn(&mut Document, &[u64]); 3] = [
        |doc, atoms| editing::transform(doc, atoms, editing::Transform::Rotate(90.)),
        |doc, atoms| editing::transform(doc, atoms, editing::Transform::FlipHorizontal),
        |doc, atoms| editing::transform_about(doc, atoms, Point::new(300., 200.), 2., 30.),
    ];
    for change in changes {
        let (mut doc, atoms, original) = flattened();
        let flat = molecule_center(&doc, 0);
        change(&mut doc, &atoms);
        let now = molecule_center(&doc, 0);
        assert!(restore_drawing(&mut doc, 0));
        let moved = Point::new(now.x - flat.x, now.y - flat.y);
        assert_restored(&doc, &atoms, &original, moved);
        let drawn = molecule_center(&original, 0);
        assert!(molecule_center(&doc, 0).distance(drawn.offset(moved.x, moved.y)) < 1e-3);
    }
}

fn snapshot_models() -> (Document, Vec<u64>, u64) {
    let (mut doc, atoms, methane) = shown(Display::Both);
    let model = Model3d::new(
        &doc,
        vec![Placed {
            id: methane,
            xyz: [4., 1., 0.5],
        }],
        vec![],
        ForceField::Mmff94s,
    );
    doc.models.push(model);
    (doc, atoms, methane)
}

fn flatten_with_kept_snapshot(doc: &mut Document, index: usize) {
    let model = doc.models[index].clone();
    let drawn = model
        .drawn
        .clone()
        .unwrap_or_else(|| Drawn::of(doc, &model));
    let center = layout_center(doc, &model).unwrap();
    lay_out_flat(doc, &model);
    let flat = layout_center(doc, &model).unwrap();
    doc.translate(&model.linked_ids(doc), center.x - flat.x, center.y - flat.y);
    doc.models[index].drawn = Some(drawn.kept(doc, &model));
    doc.models[index].layout = Layout::View;
}

fn combine_snapshot_models(doc: &mut Document) {
    let atoms = doc
        .atoms
        .iter()
        .enumerate()
        .map(|(index, atom)| Placed {
            id: atom.id,
            xyz: [index as f32 * 1.4, (index % 2) as f32 * 0.8, 0.],
        })
        .collect();
    let mut model = Model3d::new(doc, atoms, vec![], ForceField::Mmff94s);
    model.drawn = Drawn::combined(doc, &model, &doc.models);
    doc.models = vec![model];
}

#[test]
fn combined_drawn_layouts_follow_independent_source_moves_and_a_later_joined_move() {
    let (mut doc, atoms, methane) = snapshot_models();
    let original = doc.clone();
    flatten_with_kept_snapshot(&mut doc, 0);
    flatten_with_kept_snapshot(&mut doc, 1);
    let moves = [Point::new(40., 25.), Point::new(-30., 55.)];
    doc.translate(&atoms, moves[0].x, moves[0].y);
    doc.translate(&[methane], moves[1].x, moves[1].y);
    doc.add_bond(atoms[2], methane, 1, "plain");
    combine_snapshot_models(&mut doc);
    doc.validate().unwrap();

    let joined_move = Point::new(15., -18.);
    let linked = doc.models[0].linked_ids(&doc);
    doc.translate(&linked, joined_move.x, joined_move.y);
    assert!(restore_drawing(&mut doc, 0));
    for atom in &original.atoms {
        let by = moves[usize::from(atom.id == methane)];
        let expected = atom
            .position
            .offset(by.x + joined_move.x, by.y + joined_move.y);
        let restored = doc.atom(atom.id).unwrap();
        assert!(
            restored.position.distance(expected) < 1e-3,
            "atom {}: {:?} != {expected:?}",
            atom.id,
            restored.position
        );
        assert_eq!(restored.depth, atom.depth);
    }
    doc.validate().unwrap();
}

#[test]
fn combined_drawn_layout_completes_unsaved_sources_before_another_flatten() {
    let (mut doc, atoms, methane) = snapshot_models();
    let mut original = doc.clone();
    flatten_with_kept_snapshot(&mut doc, 0);
    assert!(doc.models[1].drawn.is_none());
    let added = doc.add_atom("F", Point::new(240., 30.));
    original.atoms.push(doc.atom(added).unwrap().clone());
    doc.add_bond(methane, added, 1, "plain");
    doc.add_bond(atoms[2], methane, 1, "plain");
    combine_snapshot_models(&mut doc);
    doc.validate().unwrap();

    flatten_with_kept_snapshot(&mut doc, 0);
    for id in [methane, added] {
        assert!(
            doc.atom(id)
                .unwrap()
                .position
                .distance(original.atom(id).unwrap().position)
                > 1.,
            "atom {id} must actually move during the joined flatten"
        );
    }
    assert!(restore_drawing(&mut doc, 0));
    for atom in &original.atoms {
        let restored = doc.atom(atom.id).unwrap();
        assert!(
            restored.position.distance(atom.position) < 1e-3,
            "atom {}: {:?} != {:?}",
            atom.id,
            restored.position,
            atom.position
        );
        assert_eq!(restored.depth, atom.depth);
    }
    doc.validate().unwrap();
}

#[test]
fn a_kept_drawn_layout_is_pasted_with_its_model_and_restores_on_the_copy() {
    let (doc, atoms, original) = flattened();
    let part = editing::selection(&doc, &atoms);
    let mut pasted = doc.clone();
    let ids = editing::append(&mut pasted, &part, Point::new(0., 120.));
    let drawn = pasted.models[1].drawn.as_ref().unwrap();
    assert!(drawn.atoms.iter().all(|a| ids.contains(&a.0)));
    assert!(
        drawn
            .bonds
            .iter()
            .all(|b| ids.contains(&b.0) && ids.contains(&b.1))
    );
    pasted.validate().unwrap();

    // The copy comes back where it was pasted, clear of its source.
    let copy = pasted.models[1].linked_ids(&pasted);
    let (to, from) = (molecule_center(&pasted, 1), molecule_center(&doc, 0));
    let by = Point::new(to.x - from.x, to.y - from.y);
    assert!(by.distance(Point::default()) > 1.);
    assert!(restore_drawing(&mut pasted, 1));
    assert_restored(&pasted, &copy, &original, by);
    assert!(pasted.models[0].drawn.is_some());
    assert!(restore_drawing(&mut pasted, 0));
    assert_restored(&pasted, &atoms, &original, Point::default());
}

#[test]
fn initial_view_shows_the_prototype_face_as_a_proper_rotation() {
    let points = [
        [1.4, 0.2, -0.3],
        [-0.9, 1.1, 0.4],
        [0.3, -1.6, 0.2],
        [-0.8, 0.3, -0.3],
    ];
    let q = initial_rotation(&points);
    let norm: f32 = q.iter().map(|v| v * v).sum();
    assert!((norm - 1.).abs() < 1e-5);
    // The prototype's rows were [a0, −a1, a0×a1], a reflection; the third
    // row is now a0×(−a1), so the face shown before the tilt is the same.
    let axes = principal_axes(&points);
    let y = axes[1].map(|v| -v);
    for p in points {
        let r = rotate(q, p);
        let expected = prototype_tilt([dot3(axes[0], p), dot3(y, p), dot3(cross3(axes[0], y), p)]);
        assert!(r.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-4));
    }
    // Linear and one-atom molecules use fixed axes, deterministically.
    for degenerate in [&[[0., 0., 0.]][..], &[[-1., 0., 0.], [1., 0., 0.]], &[]] {
        let q = initial_rotation(degenerate);
        assert!(q.iter().all(|v| v.is_finite()));
        assert_eq!(q, initial_rotation(degenerate));
        assert!((q.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-5);
    }
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
/// The prototype's power iteration (template.html `initialView`).
fn principal_axes(points: &[[f32; 3]]) -> [[f32; 3]; 2] {
    let mut c = [[0f32; 3]; 3];
    for p in points {
        for i in 0..3 {
            for j in 0..3 {
                c[i][j] += p[i] * p[j];
            }
        }
    }
    let mut axes: Vec<[f32; 3]> = vec![];
    for start in [[1., 0.3, 0.2], [0.2, 1., 0.3]] {
        let mut v: [f32; 3] = start;
        for _ in 0..60 {
            v = c.map(|row| dot3(row, v));
            for a in &axes {
                let d = dot3(v, *a);
                v = [v[0] - d * a[0], v[1] - d * a[1], v[2] - d * a[2]];
            }
            let n = length(v);
            v = v.map(|x| x / n);
        }
        axes.push(v);
    }
    [axes[0], axes[1]]
}
fn prototype_tilt(p: [f32; 3]) -> [f32; 3] {
    let (sy, cy) = 0.3f32.sin_cos();
    let p = [cy * p[0] + sy * p[2], p[1], -sy * p[0] + cy * p[2]];
    let (sx, cx) = (-0.35f32).sin_cos();
    [p[0], cx * p[1] - sx * p[2], sx * p[1] + cx * p[2]]
}

#[test]
fn ball_and_stick_primitives_are_back_to_front_in_exact_colors() {
    let (doc, ..) = shown(Display::ThreeD);
    let parts = primitives(&doc);
    let spheres = parts
        .iter()
        .filter(|p| matches!(p, Primitive::Sphere { .. }))
        .count();
    let quads = parts
        .iter()
        .filter(|p| matches!(p, Primitive::ShadedQuad { .. }))
        .count();
    // Three atoms and two hydrogens; four bonds, each in two halves.
    assert_eq!((spheres, quads), (5, 8));
    assert_eq!(parts.len(), 13);
    // Oxygen keeps the prototype's flat-look stops, in the Presentation
    // colour the Publication theme shows, faded toward the paper.
    let model = &doc.models[0];
    let c = heavy_center(&model.points(&doc).unwrap());
    let z = rotate(model.rotation, sub(model.atoms[2].xyz, c))[2];
    let reach = reach(&model.points(&doc).unwrap(), c, Style::BallStick);
    let oxygen = ColorTheme::Presentation.element_swatch("O", CanvasTheme::Light);
    let base = mix(
        float(oxygen.unwrap()),
        WHITE,
        0.35 * ((reach - z) / (2. * reach)).clamp(0., 1.),
    );
    assert!(parts.iter().any(|p| matches!(p,
        Primitive::Sphere { stops, outline: Some(o), .. }
            if stops[1] == (0.6, rgb(base))
                && stops[0] == (0., rgb(mix(base, WHITE, 0.45)))
                && o.color == [30, 34, 38] && o.alpha == 0.85)));
}

/// The model's colours follow the drawing's colour theme and canvas: the
/// theme's element swatches, Presentation's for Publication, a user theme's
/// own, and a light grey hydrogen where the theme greys it like carbon.
#[test]
fn model_colours_follow_the_colour_theme_and_canvas() {
    let (mut doc, ..) = shown(Display::ThreeD);
    for canvas in CanvasTheme::ALL {
        doc.canvas_theme = canvas;
        for theme in ColorTheme::ALL {
            doc.color_theme = theme;
            let shown = if theme == ColorTheme::Publication {
                ColorTheme::Presentation
            } else {
                theme
            };
            for element in ["C", "N", "O", "S"] {
                assert_eq!(
                    Some(element_color(&doc, element)),
                    shown.element_swatch(element, canvas),
                    "{canvas:?} {theme:?} {element}"
                );
            }
            let (h, c) = (element_color(&doc, "H"), element_color(&doc, "C"));
            let light = |rgb: [u8; 3]| rgb.iter().map(|v| u32::from(*v)).sum::<u32>();
            assert!(light(h) > light(c), "{canvas:?} {theme:?} {h:?} {c:?}");
            if theme == ColorTheme::Jmol {
                assert_eq!(h, [255; 3], "Jmol's own white");
            } else if theme == ColorTheme::Vesta {
                assert_eq!(h, [255, 204, 204], "VESTA's own pale pink");
            } else {
                let grey = if canvas.is_dark() {
                    HYDROGEN_DARK
                } else {
                    HYDROGEN
                };
                assert_eq!(h, grey);
            }
        }
    }
    // The primitives use them, faded toward the dark canvas.
    doc.color_theme = ColorTheme::Jmol;
    doc.models[0].depth_fade = 0.;
    let red = ColorTheme::Jmol
        .element_swatch("O", CanvasTheme::Dark)
        .unwrap();
    assert!(primitives(&doc).iter().any(|p| matches!(p,
        Primitive::Sphere { stops, .. } if stops[1].1 == red)));
    doc.models[0].depth_fade = 1.;
    assert!(!primitives(&doc).iter().any(|p| matches!(p,
        Primitive::Sphere { stops, .. } if stops[1].1 == red)));
    // An element without a swatch keeps the prototype's table.
    assert_eq!(element_color(&doc, "Xx"), element("Xx").0);
    // A user theme's own swatches count.
    let mut theme = crate::theme_files::ThemeFile::capture(&doc);
    let blue = crate::theme_files::ColorValue::Rgb([0x12, 0x34, 0xff]);
    theme.dark.tile_seeds.insert("O".into(), blue);
    doc.custom_theme = Some(Box::new(theme));
    assert_eq!(element_color(&doc, "O"), [0x12, 0x34, 0xff]);
}

/// The flat look's outline comes from the canvas: dark on a light canvas, a
/// soft light rim on a dark one; a soft card there is the paper lightened a
/// little, and depth fade mixes toward it.
#[test]
fn outlines_and_the_card_follow_the_canvas() {
    let outlines = |doc: &Document| -> Vec<Outline> {
        primitives(doc)
            .iter()
            .filter_map(|p| match p {
                Primitive::Sphere { outline, .. } | Primitive::ShadedQuad { outline, .. } => {
                    *outline
                }
                Primitive::Contour { outline, .. } => Some(*outline),
                _ => None,
            })
            .collect()
    };
    for style in [Style::BallStick, Style::Stick] {
        let (mut doc, _) = styled(|m| m.style = style);
        let light = outlines(&doc);
        assert!(!light.is_empty());
        assert!(light.iter().all(|o| (o.color, o.alpha) == OUTLINE));
        doc.canvas_theme = CanvasTheme::Dark;
        let dark = outlines(&doc);
        assert_eq!(dark.len(), light.len());
        assert!(dark.iter().all(|o| (o.color, o.alpha) == RIM), "{style:?}");
    }
    let (mut doc, _) = styled(|m| {
        m.background = Background::Card;
        m.depth_fade = 1.;
    });
    doc.canvas_theme = CanvasTheme::Dark;
    let parts = primitives(&doc);
    let Some(Primitive::Card { fill, outline, .. }) = parts.first() else {
        panic!("the card comes first");
    };
    let paper = CanvasTheme::Dark.background();
    let sum = |rgb: [u8; 3]| rgb.iter().map(|v| u32::from(*v)).sum::<u32>();
    assert!(sum(paper) < sum(*fill) && sum(*fill) < sum(outline.color));
    assert!(sum(*fill) < sum(CARD) / 4, "a dark card: {fill:?}");
    // Depth fade mixes toward the dark card, not the black paper.
    let mids = |doc: &Document| -> Vec<u32> {
        primitives(doc)
            .iter()
            .filter_map(|p| match p {
                Primitive::Sphere { stops, .. } => Some(sum(stops[1].1)),
                _ => None,
            })
            .collect()
    };
    let on_card = mids(&doc);
    doc.models[0].background = Background::None;
    let on_paper = mids(&doc);
    assert_eq!(on_card.len(), on_paper.len());
    assert!(on_card.iter().zip(&on_paper).all(|(c, p)| c >= p));
    assert_ne!(on_card, on_paper);
}

#[test]
fn spheres_are_sorted_by_depth() {
    let (mut doc, atoms, _) = shown(Display::ThreeD);
    doc.models[0].rotation = [1., 0., 0., 0.];
    doc.models[0].hydrogens.clear();
    doc.models[0].atoms[0].xyz = [0., 0., 1.];
    doc.models[0].atoms[1].xyz = [1., 0., -1.];
    doc.models[0].atoms[2].xyz = [2., 0., 0.];
    let order: Vec<_> = primitives(&doc)
        .into_iter()
        .filter_map(|p| match p {
            Primitive::Sphere { center, .. } => Some(center.x),
            _ => None,
        })
        .collect();
    // Back (z = −1) to front (z = 1): x of atoms 1, 2, 0.
    assert!(
        order[0] > order[2] && order[1] > order[0],
        "{order:?} {atoms:?}"
    );
}

#[test]
fn a_3d_molecule_leaves_the_2d_pass_and_a_2d_model_changes_nothing() {
    let (doc, atoms, _) = shown(Display::ThreeD);
    let mut without = doc.clone();
    without.models.clear();
    let flat = |doc: &Document| -> Vec<String> {
        scene::primitives(doc)
            .iter()
            .filter(|p| !matches!(p, Primitive::Sphere { .. } | Primitive::ShadedQuad { .. }))
            .map(|p| format!("{p:?}"))
            .collect()
    };
    let mut removed = without.clone();
    removed.delete(&atoms);
    assert_eq!(flat(&doc), flat(&removed));
    assert!(scene::svg(&doc).contains("<radialGradient"));

    let (two_d, ..) = drawing();
    assert_eq!(scene::svg(&two_d), scene::svg(&without));
    assert_eq!(
        format!("{:?}", scene::primitives(&two_d)),
        format!("{:?}", scene::primitives(&without))
    );
}

#[test]
fn hidden_atoms_are_not_picked_and_the_frame_selects_the_molecule() {
    let (doc, atoms, methane) = shown(Display::ThreeD);
    assert!(!doc.atom_drawn(atoms[0]) && doc.atom_drawn(methane));
    let (flo, fhi) = frame(&doc, &doc.models[0]).unwrap();
    let center = Point::new((flo.x + fhi.x) / 2., (flo.y + fhi.y) / 2.);
    assert_eq!(doc.nearest(doc.atom(atoms[0]).unwrap().position, 5.), None);
    assert_eq!(editing::nearest_bond(&doc, Point::new(18., -10.), 5.), None);
    assert_eq!(frame_hit(&doc, center), Some(atoms.clone()));
    assert_eq!(frame_hit(&doc, fhi.offset(1., 0.)), None);
    let (lo, hi) = scene::selection_bounds(&doc, &atoms).unwrap();
    assert!(lo.x <= flo.x && hi.x >= fhi.x);
    let lasso = [
        lo.offset(-1., -1.),
        Point::new(hi.x + 1., lo.y - 1.),
        hi.offset(1., 1.),
        Point::new(lo.x - 1., hi.y + 1.),
    ];
    let region = crate::selection_region::objects(&doc, &lasso);
    assert!(atoms.iter().all(|id| region.contains(id)));
    assert!(shows_3d(&doc, &atoms) && !shows_3d(&doc, &[methane]));

    // Beside a lone drawing, the frame sits right of its visible label ink.
    let (mut both, _, methane) = drawing();
    both.delete(&[methane]);
    let right = scene::selection_bounds(&both, &atoms).unwrap().1.x;
    assert!(set_display(&mut both, 0, Display::Both));
    assert!(shows_3d(&both, &atoms));
    assert!(!shows_3d(&drawing().0, &atoms));
    let (lo, _) = frame(&both, &both.models[0]).unwrap();
    let bond = both.drawing_style.bond_length_world;
    assert!((lo.x - (right + bond)).abs() < 1e-3, "{lo:?}");
    assert!(both.atom_drawn(atoms[0]));
}

/// Give every atom of `doc`, one molecule, a model shown as `display`.
fn model_all(doc: &mut Document, display: Display) {
    let atoms = doc
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| Placed {
            id: a.id,
            xyz: [i as f32, (i % 2) as f32, 0.1 * i as f32],
        })
        .collect();
    let model = Model3d::new(doc, atoms, vec![], ForceField::Mmff94s);
    doc.models.push(model);
    require_version(doc);
    set_display(doc, 0, display);
}

fn moved(doc: &Document, moves: &[(u64, Point)]) -> Document {
    let mut edited = doc.clone();
    let before = edited.clone();
    for (id, p) in moves {
        edited.atom_mut(*id).unwrap().position = *p;
    }
    commit(&mut edited, before);
    edited
}

#[test]
fn moving_atoms_that_flip_drawn_stereo_marks_the_model_stale() {
    // (E)-1,2-difluoroethene.
    let mut doc = Document::default();
    let c1 = doc.add_atom("C", Point::new(0., 0.));
    let c2 = doc.add_atom("C", Point::new(36., 0.));
    let f1 = doc.add_atom("F", Point::new(-18., -30.));
    let f2 = doc.add_atom("F", Point::new(54., 30.));
    doc.add_bond(c1, c2, 2, "plain");
    doc.add_bond(c1, f1, 1, "plain");
    doc.add_bond(c2, f2, 1, "plain");
    model_all(&mut doc, Display::Both);
    assert_eq!(moved(&doc, &[(f2, Point::new(60., 34.))]).models.len(), 1);
    assert!(
        moved(&doc, &[(f2, Point::new(54., -30.))]).models[0]
            .is_stale(&moved(&doc, &[(f2, Point::new(54., -30.))]))
    );

    // A wedged centre whose plain neighbours swap places is inverted.
    let mut doc = Document::default();
    let c = doc.add_atom("C", Point::default());
    let f = doc.add_atom("F", Point::new(0., -36.));
    let cl = doc.add_atom("Cl", Point::new(31., 18.));
    let br = doc.add_atom("Br", Point::new(-31., 18.));
    doc.add_bond(c, f, 1, "wedge");
    doc.add_bond(c, cl, 1, "plain");
    doc.add_bond(c, br, 1, "plain");
    model_all(&mut doc, Display::Both);
    assert_eq!(moved(&doc, &[(cl, Point::new(35., 20.))]).models.len(), 1);
    let swapped = moved(
        &doc,
        &[(cl, Point::new(-31., 18.)), (br, Point::new(31., 18.))],
    );
    assert!(swapped.models[0].is_stale(&swapped));
}

#[test]
fn bond_styles_and_label_display_are_presentation() {
    let (doc, atoms, _) = shown(Display::ThreeD);
    let edits: [&dyn Fn(&mut Document); 3] = [
        &|d| d.bonds[0].display = "bold".into(),
        &|d| d.bonds[1].display = "hashed".into(),
        &|d| d.atom_mut(atoms[2]).unwrap().display.hydrogens = Some(false),
    ];
    for edit in edits {
        let mut edited = doc.clone();
        let before = edited.clone();
        edit(&mut edited);
        commit(&mut edited, before);
        assert_eq!(edited.models, doc.models);
    }
}

#[test]
fn loading_keeps_generated_views_but_drops_imported_views_with_partial_sources() {
    let (doc, atoms, methane) = shown(Display::ThreeD);
    let mut joined = doc.clone();
    joined.add_bond(atoms[2], methane, 1, "plain");
    let read = Document::from_json(&joined.file_json().unwrap()).unwrap();
    assert_eq!(read.models, joined.models);
    assert!(read.models[0].is_stale(&read));

    let mut imported = doc.clone();
    imported.models[0] = imported.models[0]
        .clone()
        .with_cell(&imported, None, vec![]);
    imported.add_bond(atoms[2], methane, 1, "plain");
    let read = Document::from_json(&imported.file_json().unwrap()).unwrap();
    assert!(read.models.is_empty());
}

#[test]
fn hidden_ink_is_not_measured_or_targeted() {
    let (mut doc, atoms, _) = shown(Display::ThreeD);
    let bounds = scene::selection_bounds(&doc, &atoms);
    doc.atom_mut(atoms[0]).unwrap().display.number = Some(crate::atom_labels::Number {
        text: "1".into(),
        offset: Some(Point::new(0., 500.)),
        style: crate::atom_labels::number_style(),
    });
    doc.bonds[0].highlight = Some(crate::palette::Color::Custom([255, 220, 0]));
    assert_eq!(scene::selection_bounds(&doc, &atoms), bounds);
    for id in &atoms {
        let p = doc.atom(*id).unwrap().position;
        assert!(crate::arrow_anchors::pick(&doc, p, 5.).is_none());
    }

    // A ring shown in 3D has no 2D interior.
    let mut ring = Document::default();
    let ids = [(0., 0.), (36., 0.), (18., 31.)].map(|(x, y)| ring.add_atom("C", Point::new(x, y)));
    for (a, b) in [(0, 1), (1, 2), (2, 0)] {
        ring.add_bond(ids[a], ids[b], 1, "plain");
    }
    let inside = Point::new(18., 10.);
    assert!(editing::ring_at(&ring, inside).is_some());
    model_all(&mut ring, Display::ThreeD);
    assert_eq!(editing::ring_at(&ring, inside), None);
}

#[test]
fn sphere_svg_writes_the_prototype_gradient() {
    let (doc, ..) = shown(Display::ThreeD);
    let svg = scene::svg(&doc);
    let radial = svg
        .split("<radialGradient ")
        .nth(1)
        .and_then(|s| s.split("</radialGradient>").next())
        .unwrap();
    assert!(radial.contains("gradientUnits=\"userSpaceOnUse\""));
    assert!(radial.contains(" fr=\""));
    assert_eq!(radial.matches("<stop ").count(), 3);
    assert!(radial.contains("offset=\"0.6\""));
}

#[test]
fn chemistry_and_reaction_roles_keep_a_drawing_with_a_model_valid() {
    let (mut doc, atoms, methane) = shown(Display::Both);
    let molecule = crate::chemistry::document::prepare(&doc).unwrap();
    let drawing = crate::chemistry::document::for_drawing(&molecule, &doc).unwrap();
    let labels = drawing.labels().unwrap();
    let output = drawing.finish(labels).unwrap();
    assert_eq!(output.models, doc.models);
    assert!(output.version >= MODELS_3D);

    let arrow = doc.next_id();
    doc.arrows.push(crate::document::Arrow::new(
        arrow,
        Point::new(100., 40.),
        Point::new(180., 40.),
        Default::default(),
        Default::default(),
    ));
    let role = crate::reactions::Role::Reactant;
    crate::reactions::assign(&mut doc, arrow, &atoms[..1], role).unwrap();
    crate::reactions::assign(&mut doc, arrow, &[methane], crate::reactions::Role::Product).unwrap();
    assert_eq!(doc.version, crate::document::MODEL_POLISH);
    assert_eq!(doc.models.len(), 1);
}

#[test]
fn a_half_bond_toward_the_viewer_is_drawn_over_its_own_ball() {
    let (mut doc, ..) = shown(Display::ThreeD);
    doc.models[0].rotation = [1., 0., 0., 0.];
    doc.models[0].hydrogens.clear();
    // C1 sits behind C2, whose half-bond to O points toward the viewer; O is
    // in front of both.
    doc.models[0].atoms[0].xyz = [-1.2, 0., -1.5];
    doc.models[0].atoms[1].xyz = [0., 0., 0.];
    doc.models[0].atoms[2].xyz = [1.2, 0., 1.];
    let view = View::new(&doc, &doc.models[0]).unwrap();
    let parts = primitives(&doc);
    let (balls, halves) = paint_order(&view, &parts);
    assert_eq!(balls.len(), 3);
    assert_eq!(halves.len(), 4);

    for (s, o) in [(1, 0), (2, 1)] {
        let half = &halves[&(s, o)];
        let [a, _, _, d] = *half.corners.unwrap();
        assert!(
            half.order < balls[&s],
            "half {s}→{o} must be behind its own ball"
        );
        assert!(half.cap.is_empty(), "half {s}→{o} must have a flat start");
        assert!(a.lerp(d, 0.5).distance(view.project(view.rotated[s]).0) < 1e-3);
    }

    let half = &halves[&(1, 2)];
    assert!(
        half.order > balls[&1],
        "C2→O must be drawn after C2's ball (half at {}, ball at {})",
        half.order,
        balls[&1]
    );
    let [a, _, _, d] = *half.corners.unwrap();
    let start = a.lerp(d, 0.5);
    let (carbon, oxygen) = (view.rotated[1], view.rotated[2]);
    let radius = Style::BallStick.atom_radius("C");
    let t = (radius * radius - BOND_RADIUS * BOND_RADIUS).sqrt();
    let exit = view
        .project(mix(carbon, oxygen, t / length(sub(oxygen, carbon))))
        .0;
    assert!(
        start.distance(exit) < 1e-3,
        "start {start:?}, exit {exit:?}"
    );
    let middle = view.project(mix(carbon, oxygen, 0.5)).0;
    assert!(!half.cap.is_empty());
    assert!(
        half.cap
            .iter()
            .all(|p| screen_dot(screen_sub(*p, start), screen_sub(middle, start)) < 0.)
    );
    assert!(
        halves[&(2, 1)].order > balls[&0],
        "O→C2 must be in front of C1"
    );
}

#[test]
fn an_atom_label_is_drawn_after_its_own_half_bonds() {
    for style in [Style::BallStick, Style::Stick] {
        let doc = lone(&[("O", [0., 0., 0.]), ("C", [1.2, 0., 1.])], &[], |m| {
            m.style = style;
            m.rotation = [1., 0., 0., 0.];
            m.perspective = 0.;
            m.labels = Labels::Heteroatoms;
        });
        let view = View::new(&doc, &doc.models[0]).unwrap();
        let parts = primitives(&doc);
        let (_, halves) = paint_order(&view, &parts);
        let label = parts
            .iter()
            .position(|p| matches!(p, Primitive::Text { text, .. } if text == "O"))
            .unwrap();
        assert!(label > halves[&(0, 1)].order, "{style:?}");
        assert!(
            label < halves[&(1, 0)].order,
            "{style:?}: C's half is nearer"
        );
    }
}

#[test]
fn a_perspective_cap_uses_the_camera_direction_from_the_exit() {
    let doc = lone(&[("O", [0., 0., 0.]), ("C", [1.2, 0., 1.])], &[], |m| {
        m.style = Style::BallStick;
        m.rotation = [1., 0., 0., 0.];
        m.perspective = 1.;
    });
    let view = View::new(&doc, &doc.models[0]).unwrap();
    let parts = primitives(&doc);
    let (_, halves) = paint_order(&view, &parts);
    let half = &halves[&(0, 1)];
    let [a, _, _, d] = *half.corners.unwrap();
    let axis = sub(view.rotated[1], view.rotated[0]);
    let u = axis.map(|v| v / length(axis));
    let ball = Style::BallStick.atom_radius("O");
    let trim = (ball * ball - BOND_RADIUS * BOND_RADIUS).sqrt();
    let exit = mix(view.rotated[0], view.rotated[1], trim / length(axis));
    let [x, _, z] = exit;
    let camera_z = view.camera - z;
    let cosine = (-x * u[0] + camera_z * u[2]).abs() / x.hypot(camera_z);
    let (center, factor) = view.project(exit);
    let radius = BOND_RADIUS * view.scale * factor;
    assert!(a.lerp(d, 0.5).distance(center) < 1e-3);
    assert!((cosine - u[2].abs()).abs() > 0.05);
    assert_eq!(half.cap.len(), 15);
    let across = screen_sub(a, d);
    for (k, p) in (1..).zip(half.cap) {
        let angle = k as f32 * ARC_STEP - std::f32::consts::FRAC_PI_2;
        let expected = center.offset(-radius * cosine * angle.cos(), across.y / 2. * angle.sin());
        assert!(p.distance(expected) < 1e-3, "{p:?} vs {expected:?}");
    }
}

struct PaintedHalf<'a> {
    order: usize,
    corners: Option<&'a [Point; 4]>,
    cap: &'a [Point],
}

type PaintedHalves<'a> = HashMap<(usize, usize), PaintedHalf<'a>>;

fn paint_order<'a>(
    view: &View<'_>,
    parts: &'a [Primitive],
) -> (HashMap<usize, usize>, PaintedHalves<'a>) {
    let centers: Vec<_> = view.rotated.iter().map(|&p| view.project(p).0).collect();
    let middles: Vec<_> = view
        .bonds
        .iter()
        .map(|&(s, o)| {
            (
                (s, o),
                view.project(mix(view.rotated[s], view.rotated[o], 0.5)).0,
            )
        })
        .collect();
    let mut balls = HashMap::new();
    let mut halves = HashMap::new();
    for (order, part) in parts.iter().enumerate() {
        let (middle, corners, cap, vertices) = match part {
            Primitive::Sphere { center, .. } => {
                let i = centers
                    .iter()
                    .position(|p| p.distance(*center) < 1e-3)
                    .unwrap();
                assert!(balls.insert(i, order).is_none(), "duplicate ball {i}");
                continue;
            }
            Primitive::ShadedQuad {
                corners,
                cap,
                from,
                to,
                ..
            } => (from.lerp(*to, 0.5), Some(corners), cap.as_slice(), &[][..]),
            Primitive::ShadedPolygon {
                points, from, to, ..
            } => (from.lerp(*to, 0.5), None, &[][..], points.as_slice()),
            Primitive::Contour { .. } | Primitive::Text { .. } | Primitive::Card { .. } => continue,
            _ => panic!("unexpected primitive {part:?}"),
        };
        let &((s, o), expected) = middles
            .iter()
            .min_by(|(_, a), (_, b)| a.distance(middle).total_cmp(&b.distance(middle)))
            .unwrap();
        assert!(
            middle.distance(expected) < 1e-3,
            "unmapped bond middle {middle:?}"
        );
        let to_start = |center: Point| match corners {
            Some([a, _, _, d]) => a.lerp(*d, 0.5).distance(center),
            None => vertices
                .iter()
                .map(|p| p.distance(center))
                .fold(f32::INFINITY, f32::min),
        };
        let key = if to_start(centers[s]) < to_start(centers[o]) {
            (s, o)
        } else {
            (o, s)
        };
        let half = PaintedHalf {
            order,
            corners,
            cap,
        };
        assert!(halves.insert(key, half).is_none(), "duplicate half {key:?}");
    }
    (balls, halves)
}

fn screen_sub(a: Point, b: Point) -> Point {
    Point::new(a.x - b.x, a.y - b.y)
}

fn screen_dot(a: Point, b: Point) -> f32 {
    a.x * b.x + a.y * b.y
}

// C16H26
const CARBONS: [[f32; 3]; 16] = [
    [3.405, -0.304, -0.393],
    [2.459, -1.039, -1.336],
    [1.006, -1.152, -0.849],
    [0.723, -2.358, 0.041],
    [-0.794, -2.569, 0.173],
    [-1.626, -1.275, 0.339],
    [-2.521, -0.983, -0.868],
    [-3.367, 0.263, -0.616],
    [-2.496, 1.485, -0.349],
    [-1.498, 1.278, 0.806],
    [-0.508, 2.474, 0.859],
    [0.907, 2.127, 1.352],
    [1.507, 0.841, 0.735],
    [2.841, 1.052, 0.028],
    [0.490, 0.132, -0.183],
    [-0.755, -0.070, 0.707],
];
const CC_BONDS: [(usize, usize); 19] = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 4),
    (4, 5),
    (5, 6),
    (6, 7),
    (7, 8),
    (8, 9),
    (9, 10),
    (10, 11),
    (11, 12),
    (12, 13),
    (12, 14),
    (14, 15),
    (13, 0),
    (14, 2),
    (15, 5),
    (15, 9),
];
/// Each hydrogen's carbon (index into CARBONS) and position.
const HYDROGENS: [(usize, [f32; 3]); 26] = [
    (0, [3.591, -0.922, 0.494]),
    (0, [4.372, -0.159, -0.887]),
    (1, [2.451, -0.490, -2.288]),
    (1, [2.863, -2.032, -1.566]),
    (2, [0.413, -1.312, -1.761]),
    (3, [1.170, -2.217, 1.033]),
    (3, [1.171, -3.267, -0.378]),
    (4, [-0.969, -3.222, 1.038]),
    (4, [-1.153, -3.132, -0.699]),
    (5, [-2.309, -1.453, 1.184]),
    (6, [-3.186, -1.834, -1.054]),
    (6, [-1.920, -0.844, -1.774]),
    (7, [-4.006, 0.453, -1.486]),
    (7, [-4.034, 0.093, 0.238]),
    (8, [-3.136, 2.348, -0.129]),
    (8, [-1.957, 1.728, -1.274]),
    (9, [-2.072, 1.265, 1.743]),
    (10, [-0.404, 2.918, -0.140]),
    (10, [-0.931, 3.265, 1.489]),
    (11, [1.567, 2.986, 1.182]),
    (11, [0.863, 1.996, 2.441]),
    (12, [1.727, 0.176, 1.584]),
    (13, [3.552, 1.545, 0.701]),
    (13, [2.715, 1.701, -0.847]),
    (14, [0.254, 0.808, -1.017]),
    (15, [-0.407, -0.299, 1.727]),
];

fn perhydropyrene() -> Document {
    let mut doc = Document::default();
    let atoms: Vec<_> = CARBONS
        .into_iter()
        .map(|xyz| Placed {
            id: doc.add_atom("C", Point::new(36. * xyz[0], 36. * xyz[1])),
            xyz,
        })
        .collect();
    for (s, o) in CC_BONDS {
        doc.add_bond(atoms[s].id, atoms[o].id, 1, "plain");
    }
    let hydrogens = HYDROGENS
        .into_iter()
        .map(|(s, xyz)| Hydrogen {
            parent: atoms[s].id,
            xyz,
        })
        .collect();
    let model = Model3d::new(&doc, atoms, hydrogens, ForceField::Mmff94s);
    doc.models.push(model);
    require_version(&mut doc);
    assert!(set_display(&mut doc, 0, Display::ThreeD));
    doc
}

struct HalfAxis {
    atoms: (usize, usize),
    start: Point,
    middle: Point,
    factors: [f32; 2],
    start_z: f32,
    delta: f32,
}

impl HalfAxis {
    fn new(view: &View<'_>, atoms: (usize, usize)) -> Self {
        let (a, b) = (view.rotated[atoms.0], view.rotated[atoms.1]);
        let (start, fa) = view.project(a);
        let (middle, fm) = view.project(mix(a, b, 0.5));
        Self {
            atoms,
            start,
            middle,
            factors: [fa, fm],
            start_z: a[2],
            delta: b[2] - a[2],
        }
    }

    fn depth_at(&self, p: f32) -> f32 {
        // Undo perspective's stretch along the projected line before interpolating depth.
        let [fa, fm] = self.factors;
        let t = p * fm / ((1. - p) * fa + p * fm);
        self.start_z + t * self.delta / 2.
    }
}

fn axis_crossing(a: &HalfAxis, b: &HalfAxis) -> Option<(f32, f32)> {
    let cross = |a: Point, b: Point| a.x * b.y - a.y * b.x;
    let x = screen_sub(a.middle, a.start);
    let y = screen_sub(b.middle, b.start);
    let d = screen_sub(b.start, a.start);
    let det = cross(x, y);
    let (p, q) = (cross(d, y) / det, cross(d, x) / det);
    ((0. ..1.).contains(&p) && (0. ..1.).contains(&q)).then_some((p, q))
}

fn check_half_crossings(axes: &[HalfAxis], halves: &PaintedHalves<'_>, case: &str) -> usize {
    let mut checked = 0;
    for (i, a) in axes.iter().enumerate() {
        for b in &axes[i + 1..] {
            let (s, o) = b.atoms;
            if [a.atoms.0, a.atoms.1].iter().any(|&j| j == s || j == o) {
                continue;
            }
            let Some((p, q)) = axis_crossing(a, b) else {
                continue;
            };
            let gap = a.depth_at(p) - b.depth_at(q);
            // Each half's centre is at most a quarter of its bond's depth span
            // from any point on its axis. The two depth biases cancel.
            let slack = (a.delta.abs() + b.delta.abs()) / 4. + 1e-3;
            if gap.abs() > slack {
                let (x, y) = (halves[&a.atoms].order, halves[&b.atoms].order);
                assert!(
                    (x > y) == (gap > 0.),
                    "{case}: crossed halves {:?} and {:?} out of depth order (gap {gap:.4}, slack {slack:.4}, paint indices {x} and {y})",
                    a.atoms,
                    b.atoms
                );
                checked += 1;
            }
        }
    }
    checked
}

fn check_ball_crossings(
    view: &View<'_>,
    axes: &[HalfAxis],
    balls: &HashMap<usize, usize>,
    halves: &PaintedHalves<'_>,
    case: &str,
) -> usize {
    let mut checked = 0;
    for (i, center, radius) in view.balls() {
        let z = view.rotated[i][2];
        let (_, factor) = view.project(view.rotated[i]);
        let r = radius / (view.scale * factor);
        for axis in axes.iter().filter(|a| a.atoms.0 != i && a.atoms.1 != i) {
            for k in 0..=8 {
                let p = k as f32 / 8.;
                let point = axis.start.lerp(axis.middle, p);
                let rho = center.distance(point) / (view.scale * factor);
                if rho >= r {
                    continue;
                }
                let depth = axis.depth_at(p);
                let slack = axis.delta.abs() / 4. + 1e-3;
                let surface = if view.perspective == 0. {
                    z + (r * r - rho * rho).sqrt()
                } else {
                    // Intersect the viewing ray with the sphere. Its screen
                    // offset at the ball's depth is rho in model units.
                    let offset = screen_sub(point, center);
                    let offset = Point::new(
                        offset.x / (view.scale * factor),
                        offset.y / (view.scale * factor),
                    );
                    let slope = screen_sub(point, view.origin);
                    let slope = Point::new(
                        slope.x / (view.scale * view.camera),
                        slope.y / (view.scale * view.camera),
                    );
                    let a = 1. + screen_dot(slope, slope);
                    let b = screen_dot(offset, slope);
                    z + (b + (b * b + a * (r * r - rho * rho)).sqrt()) / a
                };
                let (half, ball) = (halves[&axis.atoms].order, balls[&i]);
                if z - depth > slack {
                    assert!(
                        half < ball,
                        "{case}: half {:?} must be behind ball {i} at sample {k}",
                        axis.atoms
                    );
                    checked += 1;
                } else if depth - surface > slack {
                    assert!(
                        half > ball,
                        "{case}: half {:?} must be in front of ball {i} at sample {k}",
                        axis.atoms
                    );
                    checked += 1;
                }
            }
        }
    }
    checked
}

#[test]
fn draw_order_follows_depth_in_a_saturated_polycycle() {
    let mut doc = perhydropyrene();
    let default_perspective = doc.models[0].perspective;
    let bond_count = CC_BONDS.len() + HYDROGENS.len();
    let ball_count = CARBONS.len() + HYDROGENS.len();
    for style in [Style::BallStick, Style::Stick] {
        for perspective in [0., default_perspective] {
            let (mut rotations, mut half_checks, mut ball_checks) = (0, 0, 0);
            for rotation in 0..128 {
                // Evenly spaced viewing directions on a Fibonacci sphere.
                let yaw = (2. * (rotation as f32 + 0.5) / 128. - 1.).asin();
                let pitch = (rotation as f32 * 2.3999631).rem_euclid(std::f32::consts::TAU);
                let model = &mut doc.models[0];
                model.rotation = turn([1., 0., 0., 0.], yaw * 100., pitch * 100., false);
                model.style = style;
                model.perspective = perspective;
                let model = &doc.models[0];
                let view = View::new(&doc, model).unwrap();
                assert_eq!(view.bonds.len(), bond_count);
                let axes: Vec<_> = view
                    .bonds
                    .iter()
                    .flat_map(|&(s, o)| [(s, o), (o, s)])
                    .map(|atoms| HalfAxis::new(&view, atoms))
                    .collect();
                // Leave out views where a half can disappear end-on. For
                // these bonds even the largest trim stays within 30%.
                let line = (model.size / 400.).clamp(0.6, 1.1);
                if axes.iter().any(|axis| {
                    let (s, o) = axis.atoms;
                    let past_trim = view.project(mix(view.rotated[s], view.rotated[o], 0.3)).0;
                    axis.middle.distance(past_trim) < line * 0.5
                        || axis.middle.distance(axis.start)
                            < STICK_RADIUS * view.scale * axis.factors[0] * END_ON
                }) {
                    continue;
                }
                rotations += 1;
                let case = format!("{style:?}, perspective {perspective}, rotation {rotation}");
                let parts = primitives(&doc);
                let (balls, halves) = paint_order(&view, &parts);
                assert_eq!(halves.len(), 2 * bond_count, "{case}");
                half_checks += check_half_crossings(&axes, &halves, &case);
                if style == Style::BallStick {
                    assert_eq!(balls.len(), ball_count, "{case}");
                    ball_checks += check_ball_crossings(&view, &axes, &balls, &halves, &case);
                    for axis in axes.iter().filter(|a| a.delta.abs() > 0.2) {
                        let half = &halves[&axis.atoms];
                        let front = axis.delta > 0.;
                        assert_eq!(
                            half.order > balls[&axis.atoms.0],
                            front,
                            "{case}: half {:?} has the wrong order relative to its own ball",
                            axis.atoms
                        );
                        assert_eq!(
                            !half.cap.is_empty(),
                            front,
                            "{case}: half {:?} has the wrong cap",
                            axis.atoms
                        );
                    }
                } else {
                    let mut last_joint = HashMap::<usize, usize>::new();
                    for axis in &axes {
                        let half = &halves[&axis.atoms];
                        if axis.delta > 0.2 {
                            assert!(
                                matches!(
                                    &parts[half.order],
                                    Primitive::ShadedPolygon { points, outline: Some(_), .. }
                                        if matches!(points.as_slice(), [_, a, cap @ .., d, _]
                                            if !cap.is_empty() && a.lerp(*d, 0.5).distance(axis.start) < 1e-3)
                                ),
                                "{case}: {:?} should be a capped polygon",
                                axis.atoms
                            );
                        } else {
                            assert!(
                                matches!(
                                    &parts[half.order],
                                    Primitive::ShadedPolygon {
                                        outline: Some(_),
                                        ..
                                    }
                                ),
                                "{case}: {:?} should be an outlined joint half",
                                axis.atoms
                            );
                            let last = last_joint.entry(axis.atoms.0).or_default();
                            *last = (*last).max(half.order);
                        }
                    }
                    for i in 0..ball_count {
                        assert_ne!(
                            balls.contains_key(&i),
                            last_joint.contains_key(&i),
                            "{case}: atom {i} should have a disc exactly when it has no joint"
                        );
                    }
                    for axis in axes.iter().filter(|axis| axis.delta > 0.2) {
                        let s = axis.atoms.0;
                        let last = last_joint.get(&s).or_else(|| balls.get(&s)).unwrap();
                        assert!(
                            halves[&axis.atoms].order > *last,
                            "{case}: {:?} should be drawn after its joint or disc",
                            axis.atoms
                        );
                    }
                }
            }
            assert!(
                rotations >= 48,
                "{style:?}, perspective {perspective}: only {rotations} rotations"
            );
            assert!(half_checks > 0);
            if style == Style::BallStick {
                assert!(ball_checks > 0);
            }
        }
    }
}

#[test]
fn frame_queries_match_rendered_molecules_and_repeated_crystals() {
    for mut doc in [shown(Display::ThreeD).0, crystal().0] {
        if doc.models[0].cell.is_some() {
            doc.models[0].repeat = [3, 2, 2];
        }
        for style in Style::ALL {
            for perspective in [0., 0.43, 1.] {
                let model = &mut doc.models[0];
                model.style = style;
                model.perspective = perspective;
                model.offset = Point::new(-93., 57.);
                model.size = 257.;
                let model = &doc.models[0];
                let rendered = View::new(&doc, model).unwrap().bounds();
                let measured = frame(&doc, model).unwrap();
                for (a, b) in [(rendered.0, measured.0), (rendered.1, measured.1)] {
                    assert!(
                        a.distance(b) < 0.0002,
                        "{style:?}, {perspective}: {a:?} {b:?}"
                    );
                }
                let edge = Point::new(rendered.1.x, (rendered.0.y + rendered.1.y) / 2.);
                assert!(frame_hit(&doc, edge.offset(-0.01, 0.)).is_some());
                assert!(frame_hit(&doc, edge.offset(0.01, 0.)).is_none());
                assert!(model_at(&doc, edge.offset(-4.01, 0.), 4.).is_some());
                assert!(model_at(&doc, edge.offset(-3.99, 0.), 4.).is_none());
            }
        }
    }
}

#[test]
fn picking_across_many_frames_tracks_moves_visibility_and_drawing_order() {
    let mut doc = Document::default();
    for i in 0..INDEX_ATOMS + 2 {
        let id = doc.add_atom("He", Point::new(i as f32 * 160., 0.));
        let mut model = Model3d::unfitted(
            vec![Placed { id, xyz: [0.; 3] }],
            vec![],
            ForceField::default(),
        );
        model.display = Display::ThreeD;
        model.size = 80.;
        doc.models.push(model);
    }
    require_version(&mut doc);
    doc.validate().unwrap();
    let bottom = doc.models[0].linked_atoms.clone();
    let second = doc.models[1].linked_atoms.clone();
    let moved = Point::new(15., 120.);
    doc.models[0].offset = moved;
    assert!(frame_hit(&doc, Point::default()).is_none());
    assert_eq!(frame_hit(&doc, moved), Some(bottom.clone()));
    assert_eq!(model_at(&doc, moved, 1.), Some(&doc.models[0]));
    doc.models[1].offset = moved.offset(-160., 0.);
    assert_eq!(frame_hit(&doc, moved), Some(second));
    assert_eq!(model_at(&doc, moved, 1.), Some(&doc.models[1]));
    doc.models[1].display = Display::TwoD;
    assert_eq!(frame_hit(&doc, moved), Some(bottom));
    assert_eq!(model_at(&doc, moved, 1.), Some(&doc.models[0]));
}

#[test]
fn switching_to_both_from_3d_measures_the_same_drawing_as_from_2d() {
    let (mut doc, _, other) = shown(Display::ThreeD);
    let mut neighbor = Model3d::new(
        &doc,
        vec![Placed {
            id: other,
            xyz: [0.; 3],
        }],
        vec![],
        ForceField::default(),
    );
    neighbor.display = Display::ThreeD;
    doc.models.push(neighbor);
    let mut expected = doc.clone();
    expected.models[0].display = Display::TwoD;
    assert!(set_display(&mut expected, 0, Display::Both));
    // A change of display still counts when the frame was already in place.
    doc.models[0].offset = expected.models[0].offset;
    assert!(set_display(&mut doc, 0, Display::Both));
    assert_eq!(doc, expected);
    assert!(!set_display(&mut doc, 0, Display::Both));
}

#[test]
fn the_frame_is_a_square_that_holds_the_model_in_every_rotation() {
    for style in Style::ALL {
        let (mut doc, atoms, _) = shown(Display::ThreeD);
        doc.models[0].style = style;
        // A resized frame keeps its size while the model turns.
        resize(&mut doc, &atoms, Point::default(), 1.3);
        let (lo, hi) = frame(&doc, &doc.models[0]).unwrap();
        assert!(
            ((hi.x - lo.x) - (hi.y - lo.y)).abs() < 1e-3,
            "{style:?} {lo:?} {hi:?}"
        );
        let mut rotation = doc.models[0].rotation;
        for step in 0..60 {
            rotation = turn(rotation, 13., -7. + step as f32 * 0.5, step % 5 == 0);
            doc.models[0].rotation = rotation;
            assert_eq!(frame(&doc, &doc.models[0]), Some((lo, hi)), "{style:?}");
            for p in primitives(&doc) {
                if let Primitive::Sphere { center, radius, .. } = p {
                    assert!(
                        center.x - radius >= lo.x
                            && center.y - radius >= lo.y
                            && center.x + radius <= hi.x
                            && center.y + radius <= hi.y,
                        "{style:?} {step}: {center:?} {radius} outside {lo:?} {hi:?}"
                    );
                }
            }
        }
        // Without perspective the square is as tight as the bounding sphere.
        doc.models[0].perspective = 0.;
        let (a, b) = frame(&doc, &doc.models[0]).unwrap();
        assert!(b.x - a.x < hi.x - lo.x);
        if style != Style::Wireframe {
            assert!((b.x - a.x - 0.88 * doc.models[0].size).abs() < 1e-2);
        }
    }
}

#[test]
fn the_frame_holds_the_model_at_full_perspective() {
    for style in Style::ALL {
        let (mut doc, _, _) = shown(Display::ThreeD);
        doc.models[0].style = style;
        doc.models[0].perspective = 0.;
        let (a, b) = frame(&doc, &doc.models[0]).unwrap();
        doc.models[0].perspective = 1.;
        let (lo, hi) = frame(&doc, &doc.models[0]).unwrap();
        // Larger than without perspective, but not so large it leaves the view.
        let (flat, full) = (b.x - a.x, hi.x - lo.x);
        assert!(
            full.is_finite() && full > flat && full < 2. * flat,
            "{style:?} {flat} {full}"
        );
        let mut rotation = doc.models[0].rotation;
        for step in 0..60 {
            rotation = turn(rotation, 13., -7. + step as f32 * 0.5, step % 5 == 0);
            doc.models[0].rotation = rotation;
            assert_eq!(frame(&doc, &doc.models[0]), Some((lo, hi)), "{style:?}");
            let inside = |p: Point, r: f32| {
                p.x - r >= lo.x - 1e-3
                    && p.y - r >= lo.y - 1e-3
                    && p.x + r <= hi.x + 1e-3
                    && p.y + r <= hi.y + 1e-3
            };
            for p in primitives(&doc) {
                let held = match &p {
                    Primitive::Sphere { center, radius, .. } => inside(*center, *radius),
                    Primitive::ShadedQuad { corners, cap, .. } => {
                        corners.iter().chain(cap).all(|p| inside(*p, 0.))
                    }
                    Primitive::ShadedPolygon { points, .. } => {
                        points.iter().all(|p| inside(*p, 0.))
                    }
                    _ => true,
                };
                assert!(held, "{style:?} {step}: {p:?} outside {lo:?} {hi:?}");
            }
        }
    }
}

#[test]
fn a_drag_turns_like_the_prototype_and_shift_rolls() {
    let id = [1., 0., 0., 0.];
    let v = [0.3, -0.7, 1.1];
    // The prototype: R = rotY(dx·0.01) · rotX(dy·0.01) · R; rolls rotZ(−dx·0.01).
    let (sy, cy) = 0.1f32.sin_cos();
    let (sx, cx) = 0.2f32.sin_cos();
    let x = [v[0], cx * v[1] - sx * v[2], sx * v[1] + cx * v[2]];
    let expected = [cy * x[0] + sy * x[2], x[1], -sy * x[0] + cy * x[2]];
    let turned = rotate(turn(id, 10., 20., false), v);
    assert!(
        (0..3).all(|i| (turned[i] - expected[i]).abs() < 1e-5),
        "{turned:?}"
    );
    let (sz, cz) = (-0.1f32).sin_cos();
    let rolled = rotate(turn(id, 10., 20., true), v);
    let expected = [cz * v[0] - sz * v[1], sz * v[0] + cz * v[1], v[2]];
    assert!((0..3).all(|i| (rolled[i] - expected[i]).abs() < 1e-5));
    // Turns compose onto the current view and stay unit quaternions.
    let mut q = id;
    for _ in 0..500 {
        q = turn(q, 7., -3., false);
    }
    assert!((q.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-4);
    // The opening view is what the model was created with.
    let (doc, ..) = drawing();
    assert_eq!(doc.models[0].initial_view(&doc), doc.models[0].rotation);
}

#[test]
fn a_both_frame_moves_independently_and_keeps_its_links_through_history_and_files() {
    let (mut doc, atoms, _) = shown(Display::Both);
    let before = doc.clone();
    let origin = frame_origin(&doc, &doc.models[0]).unwrap();
    let by = Point::new(-135., 92.);
    translate(&mut doc, &atoms[..1], by);
    assert_eq!(
        frame_origin(&doc, &doc.models[0]),
        Some(origin.offset(by.x, by.y))
    );
    assert!(doc.models[0].manual_frame);
    let mut expected = before.clone();
    expected.models[0].offset = expected.models[0].offset.offset(by.x, by.y);
    expected.models[0].manual_frame = true;
    assert_eq!(doc, expected);
    assert!(!transaction::chemistry_changed(&before, &doc));
    let mut history = History::default();
    transaction::apply(&mut doc, &mut history, before.clone(), false).unwrap();
    let read = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(read.version, crate::document::MAP_PINS);
    assert_eq!(read.models, doc.models);
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    assert!(history.redo(&mut doc));
    assert_eq!(doc, expected);

    // A new optional flag leaves legacy files and their automatic placement valid.
    let mut legacy: serde_json::Value = serde_json::from_slice(&doc.file_json().unwrap()).unwrap();
    legacy["models"][0]
        .as_object_mut()
        .unwrap()
        .remove("manual_frame");
    let legacy = Document::from_json(&serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert!(!legacy.models[0].manual_frame);
}

#[test]
fn independent_translation_reaches_only_both_views_and_nonzero_finite_moves() {
    for display in [Display::TwoD, Display::ThreeD, Display::Both] {
        let (mut doc, atoms, _) = drawing();
        set_display(&mut doc, 0, display);
        let before = doc.clone();
        for by in [
            Point::default(),
            Point::new(f32::NAN, 0.),
            Point::new(0., f32::INFINITY),
        ] {
            translate(&mut doc, &atoms, by);
            assert_eq!(doc, before);
        }
        translate(&mut doc, &[u64::MAX], Point::new(20., 30.));
        assert_eq!(doc, before);
        translate(&mut doc, &atoms, Point::new(20., 30.));
        assert_eq!(doc.models[0].manual_frame, display == Display::Both);
        if display != Display::Both {
            assert_eq!(doc, before);
        }
    }
}

#[test]
fn manual_both_placement_survives_appearance_changes_and_follows_the_linked_drawing() {
    let (mut doc, atoms, _) = shown(Display::Both);
    translate(&mut doc, &atoms, Point::new(-160., 210.));
    let origin = frame_origin(&doc, &doc.models[0]).unwrap();
    let offset = doc.models[0].offset;
    doc.models[0].look = Look::Glossy;
    doc.models[0].size *= 1.4;
    assert!(!set_display(&mut doc, 0, Display::Both));
    assert_eq!(doc.models[0].offset, offset);
    assert_eq!(frame_origin(&doc, &doc.models[0]), Some(origin));

    let by = Point::new(36., -70.);
    for id in &atoms {
        let atom = doc.atom_mut(*id).unwrap();
        atom.position = atom.position.offset(by.x, by.y);
    }
    assert_eq!(
        frame_origin(&doc, &doc.models[0]),
        Some(origin.offset(by.x, by.y))
    );
    // Flatten/restore can explicitly preserve the frame's pre-layout origin.
    keep_place(&mut doc, 0, origin);
    assert_eq!(frame_origin(&doc, &doc.models[0]), Some(origin));
    assert!(set_display(&mut doc, 0, Display::ThreeD));
    assert!(!doc.models[0].manual_frame);
    assert_eq!(doc.models[0].offset, Point::default());
}

#[test]
fn drawing_selection_bounds_exclude_both_frames_and_keep_3d_only_frames() {
    let (mut doc, atoms, methane) = shown(Display::Both);
    let model = Model3d::new(
        &doc,
        vec![Placed {
            id: methane,
            xyz: [0.; 3],
        }],
        vec![],
        ForceField::default(),
    );
    doc.models.push(model);
    set_display(&mut doc, 1, Display::ThreeD);
    let ids: Vec<_> = atoms.iter().copied().chain([methane]).collect();
    let mut drawing = doc.clone();
    drawing.models[0].display = Display::TwoD;
    for degrees in [0., 37.] {
        let pivot = Point::new(16., -24.);
        let axes = (degrees != 0.).then_some((pivot, degrees));
        let expected = scene::selection_bounds_in_axes(&drawing, &ids, pivot, degrees);
        assert_eq!(scene::drawing_selection_bounds(&doc, &ids, axes), expected);
        assert_ne!(
            scene::selection_bounds_in_axes(&doc, &ids, pivot, degrees),
            expected
        );
    }
}

#[test]
fn a_corner_resize_scales_the_frame_about_the_pivot_and_keeps_the_drawing() {
    for display in [Display::ThreeD, Display::Both] {
        let (mut doc, atoms, methane) = shown(display);
        let before = doc.clone();
        let (lo, hi) = frame(&doc, &doc.models[0]).unwrap();
        let pivot = Point::new(lo.x - 10., lo.y - 4.);
        resize(&mut doc, &atoms, pivot, 1.);
        assert_eq!(doc, before);
        assert!(only_shown(&doc, &atoms) && !only_shown(&doc, &[atoms[0], methane]));
        resize(&mut doc, &atoms, pivot, 1.5);
        let (a, b) = frame(&doc, &doc.models[0]).unwrap();
        let scaled = |p: f32, q: f32| q + (p - q) * 1.5;
        for (got, want) in [
            (a.x, scaled(lo.x, pivot.x)),
            (a.y, scaled(lo.y, pivot.y)),
            (b.x, scaled(hi.x, pivot.x)),
            (b.y, scaled(hi.y, pivot.y)),
        ] {
            assert!((got - want).abs() < 1e-2, "{display:?} {got} {want}");
        }
        assert_eq!(doc.atoms, before.atoms);
        assert_eq!(doc.models[0].rotation, before.models[0].rotation);
        assert_eq!(doc.models[0].manual_frame, display == Display::Both);
        let resized = doc.models[0].offset;
        assert!(!set_display(&mut doc, 0, display));
        assert_eq!(doc.models[0].offset, resized);
        doc.validate().unwrap();
    }
    // A model shown as 2D has no frame to resize; sizes stay in range.
    let (mut doc, atoms, _) = drawing();
    let before = doc.clone();
    resize(&mut doc, &atoms, Point::default(), 3.);
    assert_eq!(doc, before);
    let (mut doc, atoms, _) = shown(Display::ThreeD);
    for _ in 0..20 {
        resize(&mut doc, &atoms, Point::default(), 20.);
    }
    assert_eq!(doc.models[0].size, 1e5);
    doc.validate().unwrap();
}

#[test]
fn the_morph_starts_flat_on_the_drawing_and_ends_on_the_model() {
    let (mut doc, atoms, _) = shown(Display::ThreeD);
    morphs_out_of_the_drawing(&mut doc, &atoms);
    // Away from the drawing, and in a resized frame off its centre, the
    // atoms still start on the drawing rather than at the model's frame.
    let (mut doc, atoms, _) = shown(Display::Both);
    assert_ne!(doc.models[0].offset, Point::default());
    morphs_out_of_the_drawing(&mut doc, &atoms);
    let (mut doc, atoms, _) = shown(Display::ThreeD);
    resize(&mut doc, &atoms, Point::new(-50., -40.), 1.5);
    assert!(doc.models[0].offset != Point::default());
    morphs_out_of_the_drawing(&mut doc, &atoms);
}

fn morphs_out_of_the_drawing(doc: &mut Document, atoms: &[u64]) {
    let settled = format!("{:?}", primitives(doc));
    doc.models[0].morph = Some(1.);
    assert_eq!(format!("{:?}", primitives(doc)), settled);

    doc.models[0].morph = Some(0.);
    let spheres: Vec<_> = primitives(doc)
        .into_iter()
        .filter_map(|p| match p {
            Primitive::Sphere { center, .. } => Some((center, 1.)),
            Primitive::Opacity { alpha, primitive } => match *primitive {
                Primitive::Sphere { center, .. } => Some((center, alpha)),
                _ => None,
            },
            _ => None,
        })
        .collect();
    // The hydrogens start inside the atoms they grow out of, so they are
    // hidden; every other ball starts on a drawn atom.
    assert_eq!(spheres.len(), 3);
    for (center, _) in &spheres {
        assert!(
            atoms
                .iter()
                .any(|id| doc.atom(*id).unwrap().position.distance(*center) < 1e-3),
            "{center:?} is off the drawing"
        );
    }
    assert!(spheres.iter().all(|(_, alpha)| *alpha == 1.));
    // Never saved.
    let read = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(read.models[0].morph, None);
}

fn styled(edit: impl Fn(&mut Model3d)) -> (Document, Vec<Primitive>) {
    let (mut doc, ..) = shown(Display::ThreeD);
    edit(&mut doc.models[0]);
    let parts = primitives(&doc);
    (doc, parts)
}

/// Spheres, shaded quads and wireframe lines.
fn counts(parts: &[Primitive]) -> (usize, usize, usize) {
    let count = |f: fn(&Primitive) -> bool| parts.iter().filter(|p| f(p)).count();
    (
        count(|p| matches!(p, Primitive::Sphere { .. })),
        count(|p| matches!(p, Primitive::ShadedQuad { .. })),
        count(|p| matches!(p, Primitive::Wire { .. })),
    )
}

#[test]
fn a_nearer_red_wireframe_half_crosses_over_a_blue_half() {
    let mut doc = Document::default();
    let atoms = [
        ("O", [-1., 0., 0.]),
        ("O", [1., 0., 2.]),
        ("N", [-0.5, -1., 0.25]),
        ("N", [-0.5, 3., 0.25]),
    ]
    .map(|(symbol, xyz)| Placed {
        id: doc.add_atom(symbol, Point::new(xyz[0] * 30., -xyz[1] * 30.)),
        xyz,
    });
    doc.add_bond(atoms[0].id, atoms[1].id, 1, "plain");
    doc.add_bond(atoms[2].id, atoms[3].id, 1, "plain");
    let mut model = Model3d::new(&doc, atoms.to_vec(), vec![], ForceField::default());
    model.display = Display::ThreeD;
    model.style = Style::Wireframe;
    model.rotation = [1., 0., 0., 0.];
    model.perspective = 0.;
    doc.models.push(model);
    let view = View::new(&doc, &doc.models[0]).unwrap();
    let parts = primitives(&doc);
    let wire = |s, o| {
        let (a, e, ..) = view.half_bond(s, o).unwrap();
        parts
            .iter()
            .enumerate()
            .find_map(|(i, part)| match part {
                Primitive::Wire {
                    from, to, color, ..
                } if *from == a && *to == e => Some((i, *color)),
                _ => None,
            })
            .unwrap()
    };
    let (red, [r, _, b]) = wire(0, 1);
    assert!(r > b);
    let (blue, [r, _, b]) = wire(2, 3);
    assert!(b > r);
    assert!(red > blue, "the red half is nearer at the crossing");
}

#[test]
fn each_style_draws_the_prototype_shapes() {
    // Stick: three front halves, five joint halves, and one disc.
    let (_, stick) = styled(|m| m.style = Style::Stick);
    assert_eq!(counts(&stick), (1, 0, 0));
    assert_eq!(polygons(&stick).len(), 8);

    let (doc, wire) = styled(|m| m.style = Style::Wireframe);
    assert_eq!(counts(&wire), (0, 0, 8));
    // Carbon halves are darker than the others, all as wide as each other.
    let carbon = rgb(mix([141., 148., 155.], BLACK, 0.35));
    let widths: HashSet<_> = wire
        .iter()
        .filter_map(|p| match p {
            Primitive::Wire { width, .. } => Some(width.to_bits()),
            _ => None,
        })
        .collect();
    assert_eq!(widths.len(), 1);
    assert!(wire.iter().any(|p| matches!(p,
        Primitive::Wire { color, .. } if color.iter().zip(carbon).all(|(a, b)| a.abs_diff(b) < 40))));
    let svg = scene::svg(&doc);
    assert_eq!(svg.matches("stroke-linecap=\"round\"").count(), 8);
    assert!(!svg.contains("<radialGradient"));

    // Space-filling: balls only, at van der Waals radii in proportion.
    let (_, space) = styled(|m| m.style = Style::SpaceFilling);
    assert_eq!(counts(&space), (5, 0, 0));
    let (_, ball) = styled(|_| {});
    let radii = |parts: &[Primitive]| -> Vec<f32> {
        let mut r: Vec<_> = parts
            .iter()
            .filter_map(|p| match p {
                Primitive::Sphere { radius, .. } => Some(*radius),
                _ => None,
            })
            .collect();
        r.sort_by(f32::total_cmp);
        r
    };
    // Hydrogens are the smallest balls: 1.10 of carbon's 1.70 Å, against
    // 0.23 of 0.33 Å in ball & stick (within the perspective spread).
    let (s, b) = (radii(&space), radii(&ball));
    let spread = |r: &[f32]| r[0] / r[r.len() - 1];
    assert!((spread(&s) - 1.10 / 1.70).abs() < 0.08, "{s:?}");
    assert!((spread(&b) - 0.23 / 0.33).abs() < 0.08, "{b:?}");
}

/// While it turns, a space-filling model keeps its balls cut where they
/// meet (#756); let go, it is cut exactly as before.
#[test]
fn a_turning_model_keeps_its_seams() {
    let (mut doc, at_rest) = styled(|m| m.style = Style::SpaceFilling);
    doc.models[0].turning = true;
    let turning = primitives(&doc);
    let cut = turning
        .iter()
        .filter(|p| {
            matches!(
                p,
                Primitive::Sphere {
                    contact: Some(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(cut, 5);
    doc.models[0].turning = false;
    assert_eq!(format!("{:?}", primitives(&doc)), format!("{at_rest:?}"));
}

/// Turned during its opening morph, a ball & stick model keeps cutting its
/// balls, so the hydrogens growing out of their atoms stay hidden.
#[test]
fn a_model_turned_while_it_morphs_keeps_its_contacts() {
    let (mut doc, _) = styled(|m| m.morph = Some(0.25));
    doc.models[0].rotation = turn(doc.models[0].rotation, 6., 0., false);
    let still = format!("{:?}", primitives(&doc));
    doc.models[0].turning = true;
    assert_eq!(format!("{:?}", primitives(&doc)), still);
}

#[test]
fn turning_ball_and_stick_keeps_overlapping_balls_cut() {
    let mut doc = lone(&[("C", [0., 0., 0.]), ("O", [0.4, 0., 0.])], &[], |m| {
        m.style = Style::BallStick;
    });
    let still = format!("{:?}", primitives(&doc));
    doc.models[0].turning = true;
    let turning = primitives(&doc);
    assert_eq!(
        turning
            .iter()
            .filter(|p| matches!(
                p,
                Primitive::Sphere {
                    contact: Some(_),
                    ..
                }
            ))
            .count(),
        2
    );
    assert!(turning.iter().any(|p| matches!(p,
        Primitive::Sphere { contact: Some(c), .. } if !c.seams.is_empty())));
    doc.models[0].turning = false;
    assert_eq!(format!("{:?}", primitives(&doc)), still);
}

/// Contacts kept from earlier frames are the ones a fresh drawing works
/// out, after edits elsewhere and as the model turns.
#[test]
fn kept_contacts_match_a_fresh_drawing() {
    let (mut doc, _) = styled(|m| m.style = Style::SpaceFilling);
    let fresh = |doc: &Document| {
        let doc = doc.clone();
        std::thread::spawn(move || format!("{:?}", primitives(&doc)))
            .join()
            .unwrap()
    };
    for step in 0..4 {
        if step % 2 == 0 {
            doc.add_atom("N", Point::new(900. + step as f32 * 40., 0.));
        } else {
            doc.models[0].rotation = turn(doc.models[0].rotation, 12., 5., false);
        }
        for turning in [false, true, false] {
            doc.models[0].turning = turning;
            let _ = primitives(&doc);
            assert_eq!(
                format!("{:?}", primitives(&doc)),
                fresh(&doc),
                "{step}, turning={turning}"
            );
        }
    }
}

/// Space-filling balls that overlap show only what lies in front, filled
/// as paths without a contact shadow; ball & stick balls, apart, stay discs.
#[test]
fn overlapping_balls_are_cut_where_they_meet() {
    let (doc, space) = styled(|m| m.style = Style::SpaceFilling);
    let contacts: Vec<_> = space
        .iter()
        .filter_map(|p| match p {
            Primitive::Sphere { contact, .. } => Some(contact.as_deref()),
            _ => None,
        })
        .collect();
    assert_eq!(contacts.len(), 5);
    assert!(
        contacts
            .iter()
            .all(|c| c.is_some_and(|c| !c.region.is_empty()))
    );
    // Each seam goes with one ball of its pair.
    let seams = contacts
        .iter()
        .flatten()
        .filter(|c| !c.seams.is_empty())
        .count();
    assert!(seams >= 2, "{seams}");
    let svg = scene::svg(&doc);
    let region = "fill-rule=\"evenodd\" fill=\"url(#";
    assert_eq!(svg.matches(region).count(), 5);
    assert!(!svg.contains("<clipPath") && !svg.contains("fill-opacity="));
    // The flat look outlines the visible rim and seams, not whole circles.
    assert!(!svg.contains("<circle"));

    let (doc, ball) = styled(|_| {});
    assert!(ball.iter().all(|p| !matches!(
        p,
        Primitive::Sphere {
            contact: Some(_),
            ..
        }
    )));
    assert_eq!(scene::svg(&doc).matches("<circle").count(), 5);
}

#[test]
fn hydrogens_can_be_all_polar_or_none() {
    // Hydrogens on C1 and on O; only the O–H is polar.
    for (shown, expected) in [
        (Hydrogens::All, (5, 8, 0)),
        (Hydrogens::Polar, (4, 6, 0)),
        (Hydrogens::None, (3, 4, 0)),
    ] {
        let (doc, parts) = styled(|m| m.show_hydrogens = shown);
        assert_eq!(counts(&parts), expected, "{shown:?}");
        let (balls, sticks) = balls_and_sticks(&doc, &doc.models[0]).unwrap();
        assert_eq!((balls.len(), sticks.len()), (expected.0, expected.1));
    }
    // A drawn hydrogen counts by its bonded neighbour.
    let mut doc = Document::default();
    let o = doc.add_atom("O", Point::new(0., 0.));
    let h = doc.add_atom("H", Point::new(30., 0.));
    doc.add_bond(o, h, 1, "plain");
    let atoms = [o, h].map(|id| Placed {
        id,
        xyz: [id as f32, 0., 0.],
    });
    let mut model = Model3d::new(&doc, atoms.to_vec(), vec![], ForceField::Mmff94s);
    model.show_hydrogens = Hydrogens::Polar;
    assert_eq!(model.shown(&doc), [true, true]);
    model.show_hydrogens = Hydrogens::None;
    assert_eq!(model.shown(&doc), [true, false]);
}

#[test]
fn conformer_overlays_draw_faint_atoms_and_bonds_behind_the_selected_model() {
    for (style, expected) in [
        (Style::BallStick, (4, 6, 0)),
        (Style::SpaceFilling, (4, 0, 0)),
        (Style::Wireframe, (0, 0, 6)),
        (Style::Stick, (0, 0, 0)),
    ] {
        let (mut doc, base) = styled(|m| {
            m.style = style;
            m.show_hydrogens = Hydrogens::Polar;
            m.labels = Labels::All;
            m.copy_opacity = 1.;
        });
        let model = &doc.models[0];
        let view = View::new(&doc, model).unwrap();
        let (center, reach, bounds) = (view.center, view.reach, view.bounds());
        let atom_zero = view.project(view.rotated[0]).0;
        let picking = balls_and_sticks(&doc, model).unwrap();
        let ghost = model
            .points(&doc)
            .unwrap()
            .into_iter()
            .map(|(_, [x, y, z])| [x, y + 0.4, z + 0.1])
            .collect();
        doc.models[0].overlay.push(ghost);
        let model = &doc.models[0];
        let view = View::new(&doc, model).unwrap();
        assert_eq!(view.center, center);
        assert_eq!(view.reach, reach);
        assert_eq!(view.project(view.rotated[0]).0, atom_zero);
        assert_eq!(balls_and_sticks(&doc, model).unwrap(), picking);

        let parts = primitives(&doc);
        assert!(parts.len() > base.len(), "{style:?}");
        let (overlay, selected) = parts.split_at(parts.len() - base.len());
        assert_eq!(
            scene::svg_part(selected, bounds.0, bounds.1),
            scene::svg_part(&base, bounds.0, bounds.1),
            "{style:?}",
        );
        let overlay: Vec<_> = overlay
            .iter()
            .map(|p| match p {
                Primitive::Opacity { alpha, primitive } => {
                    assert_eq!(*alpha, 0.18);
                    primitive.as_ref().clone()
                }
                _ => panic!("Unexpected overlay primitive: {p:?}"),
            })
            .collect();
        assert_eq!(counts(&overlay), expected, "{style:?}");
        if style == Style::Stick {
            assert!(matches!(overlay.first(), Some(Primitive::Contour { .. })));
            assert_eq!(overlay.len(), 7); // One contour and six shaded half-bonds.
            assert!(
                overlay[1..]
                    .iter()
                    .all(|p| matches!(p, Primitive::ShadedPolygon { .. }))
            );
        } else {
            assert_eq!(overlay.len(), expected.0 + expected.1 + expected.2);
        }
    }
}

#[test]
fn malformed_conformer_overlays_are_ignored_and_overlays_are_never_saved() {
    let (mut doc, ..) = shown(Display::ThreeD);
    let base = scene::svg(&doc);
    let saved = serde_json::to_string(&doc.models[0]).unwrap();
    doc.models[0].overlay = vec![vec![[0.; 3]; doc.models[0].atoms.len()]];
    assert_eq!(scene::svg(&doc), base);

    let len = doc.models[0].atoms.len() + doc.models[0].hydrogens.len();
    doc.models[0].overlay = vec![vec![[0.; 3]; len]];
    assert_eq!(serde_json::to_string(&doc.models[0]).unwrap(), saved);
    let read: Model3d = serde_json::from_str(&saved).unwrap();
    assert!(read.overlay.is_empty());
}

/// A one-model drawing of these atoms with their hydrogens, shown as 3D.
fn lone(
    atoms: &[(&str, [f32; 3])],
    hydrogens: &[[f32; 3]],
    edit: impl Fn(&mut Model3d),
) -> Document {
    let mut doc = Document::default();
    let placed: Vec<_> = atoms
        .iter()
        .map(|(symbol, xyz)| Placed {
            id: doc.add_atom(symbol, Point::new(xyz[0] * 30., 0.)),
            xyz: *xyz,
        })
        .collect();
    for pair in placed.windows(2) {
        doc.add_bond(pair[0].id, pair[1].id, 1, "plain");
    }
    let hydrogens = hydrogens
        .iter()
        .map(|&xyz| Hydrogen {
            parent: placed[0].id,
            xyz,
        })
        .collect();
    doc.models
        .push(Model3d::new(&doc, placed, hydrogens, ForceField::Mmff94s));
    require_version(&mut doc);
    assert!(set_display(&mut doc, 0, Display::ThreeD));
    edit(&mut doc.models[0]);
    doc
}

#[test]
fn a_molecule_of_hydrogens_alone_stays_shown_and_selectable() {
    let doc = lone(&[("H", [-0.37, 0., 0.]), ("H", [0.37, 0., 0.])], &[], |m| {
        m.show_hydrogens = Hydrogens::None;
        m.background = Background::Card;
    });
    let (lo, hi) = frame(&doc, &doc.models[0]).unwrap();
    assert!(hi.x - lo.x > 1. && hi.y - lo.y > 1.);
    assert_eq!(counts(&primitives(&doc)), (2, 2, 0));
    let middle = Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
    assert_eq!(frame_hit(&doc, middle).map(|ids| ids.len()), Some(2));
}

#[test]
fn a_wireframe_atom_without_shown_bonds_is_a_dot() {
    // Water with its hydrogens hidden: only the oxygen is left.
    let doc = lone(
        &[("O", [0., 0., 0.])],
        &[[0.76, 0.59, 0.], [-0.76, 0.59, 0.]],
        |m| {
            m.style = Style::Wireframe;
            m.show_hydrogens = Hydrogens::None;
        },
    );
    let parts = primitives(&doc);
    assert_eq!(counts(&parts), (1, 0, 0));
    let Primitive::Sphere {
        center,
        radius,
        stops,
        outline: None,
        ..
    } = &parts[0]
    else {
        panic!("a flat dot: {parts:?}");
    };
    assert!(stops.iter().all(|(_, c)| *c == stops[0].1));
    let (lo, hi) = frame(&doc, &doc.models[0]).unwrap();
    assert!(lo.x < center.x - radius && center.x + radius < hi.x);
    // Erasing and hit testing see the dot as drawn, not a larger ball.
    let (balls, sticks) = balls_and_sticks(&doc, &doc.models[0]).unwrap();
    assert_eq!(balls, [(*center, *radius)]);
    assert!(sticks.is_empty());
    // With its hydrogens, the oxygen is drawn by its bonds alone.
    let doc = lone(
        &[("O", [0., 0., 0.])],
        &[[0.76, 0.59, 0.], [-0.76, 0.59, 0.]],
        |m| m.style = Style::Wireframe,
    );
    assert_eq!(counts(&primitives(&doc)), (0, 0, 4));
    let (balls, sticks) = balls_and_sticks(&doc, &doc.models[0]).unwrap();
    assert!(balls.is_empty());
    assert_eq!(sticks.len(), 4);
}

#[test]
fn glossy_has_brighter_highlights_and_no_outlines() {
    let (_, parts) = styled(|m| m.look = Look::Glossy);
    assert_eq!(counts(&parts), (5, 8, 0));
    for p in &parts {
        match p {
            Primitive::Sphere { stops, outline, .. } => {
                assert!(outline.is_none());
                let offsets: Vec<_> = stops.iter().map(|s| s.0).collect();
                assert_eq!(offsets, [0., 0.18, 0.75, 1.]);
            }
            Primitive::ShadedQuad { stops, outline, .. } => {
                assert!(outline.is_none());
                assert_eq!(stops[1].0, 0.3);
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn the_soft_card_fills_the_frame_behind_the_model() {
    let (doc, parts) = styled(|m| m.background = Background::Card);
    let Some(Primitive::Card {
        lo,
        hi,
        fill,
        outline,
        ..
    }) = parts.first()
    else {
        panic!("the card is drawn first");
    };
    assert_eq!(*fill, CARD);
    assert_eq!(outline.color, CARD_EDGE);
    let (flo, fhi) = frame(&doc, &doc.models[0]).unwrap();
    assert!(lo.distance(flo) < 1. && hi.distance(fhi) < 1.);
    // However large the card, its border's outer edge is inside its bounds,
    // which reach the frame.
    let (doc, parts) = styled(|m| {
        m.background = Background::Card;
        m.size = 1e4;
    });
    let (blo, bhi) = scene::bounds(&parts[..1]);
    let (flo, fhi) = frame(&doc, &doc.models[0]).unwrap();
    let (flo, fhi) = scene::bounds(&[Primitive::Line(flo, fhi, 0.)]);
    assert!(
        blo.distance(flo) < 0.01 && bhi.distance(fhi) < 0.01,
        "{blo:?} {flo:?}"
    );
    // Depth fade mixes toward the card, not the paper.
    let (_, plain) = styled(|m| m.depth_fade = 1.);
    let (_, card) = styled(|m| {
        m.depth_fade = 1.;
        m.background = Background::Card;
    });
    assert_ne!(format!("{:?}", plain), format!("{:?}", &card[1..]));
    assert!(scene::svg(&doc).contains("rx=\""));
}

/// Shading runs on across the colour seam: both halves of a bond share their
/// middle edge and one gradient line, on the side facing the light.
#[test]
fn both_halves_of_a_bond_meet_with_continuous_shading() {
    for perspective in [0., 1.] {
        let (_, parts) = styled(|m| m.perspective = perspective);
        let halves: Vec<_> = parts
            .iter()
            .filter_map(|p| match p {
                Primitive::ShadedQuad {
                    corners, from, to, ..
                } => Some((*corners, *from, *to)),
                _ => None,
            })
            .collect();
        let mut matched = 0;
        // Each half's gradient runs across the bond's middle.
        let at_middle = |c: &[Point; 4], from: &Point, to: &Point| {
            c[1].distance(*from) < 1e-3 && c[2].distance(*to) < 1e-3
        };
        for (a, from_a, to_a) in &halves {
            let Some((b, ..)) = halves.iter().find(|(b, from_b, to_b)| {
                b != a && from_a.distance(*from_b) < 1e-3 && to_a.distance(*to_b) < 1e-3
            }) else {
                continue;
            };
            matched += 1;
            // One half ends at the middle; the other, drawn first, runs on
            // under it so no seam shows between them.
            assert!(
                at_middle(a, from_a, to_a) != at_middle(b, from_a, to_a),
                "{a:?} {b:?}"
            );
            let da = Point::new(to_a.x - from_a.x, to_a.y - from_a.y);
            // The gradient starts on the side facing the up-left light.
            assert!(-0.38 * da.x - 0.42 * da.y <= 1e-6, "{da:?}");
        }
        assert_eq!(matched, halves.len(), "every half meets its partner");
    }
}

/// Stick halves, including those that fade in during the morph.
fn polygons(parts: &[Primitive]) -> Vec<Vec<Point>> {
    parts
        .iter()
        .filter_map(|p| match p {
            Primitive::ShadedPolygon { points, .. } => Some(points.clone()),
            Primitive::Opacity { primitive, .. } => match primitive.as_ref() {
                Primitive::ShadedPolygon { points, .. } => Some(points.clone()),
                _ => None,
            },
            _ => None,
        })
        .collect()
}
fn at_atom(doc: &Document, polygon: &[Point]) -> Point {
    let (balls, _) = balls_and_sticks(doc, &doc.models[0]).unwrap();
    // Each half reaches its atom's centre, give or take the overlap.
    let near = |c: &Point| {
        polygon
            .iter()
            .map(|p| p.distance(*c))
            .fold(f32::MAX, f32::min)
    };
    balls
        .iter()
        .map(|(c, _)| *c)
        .min_by(|a, b| near(a).total_cmp(&near(b)))
        .unwrap()
}

/// A carbon with three hydrogens in the screen plane, 120° apart.
fn trigonal(edit: impl Fn(&mut Model3d)) -> Document {
    let arm = |degrees: f32| {
        let (s, c) = degrees.to_radians().sin_cos();
        [1.1 * c, 1.1 * s, 0.]
    };
    lone(
        &[("C", [0., 0., 0.])],
        &[arm(90.), arm(210.), arm(330.)],
        |m| {
            m.style = Style::Stick;
            m.rotation = [1., 0., 0., 0.];
            m.perspective = 0.;
            edit(m);
        },
    )
}

#[test]
fn a_front_stick_half_leaves_its_joint_unclipped() {
    // The first front half passes close to an in-plane neighbour on screen.
    let doc = lone(
        &[("C", [0., 0., 0.])],
        &[
            [1.1, 0.2, 0.],
            [-1.1, 0.6, 0.],
            [0.72, 0., 1.],
            [0.15, -0.9, 1.25],
        ],
        |m| {
            m.style = Style::Stick;
            m.rotation = [1., 0., 0., 0.];
            m.perspective = 0.;
        },
    );
    let view = View::new(&doc, &doc.models[0]).unwrap();
    let parts = primitives(&doc);
    let (_, halves) = paint_order(&view, &parts);
    let half = halves[&(0, 3)].order;
    let center = view.project(view.rotated[0]).0;
    let probe = center.offset(0.1 * view.scale, -0.1 * view.scale);
    let covers_probe = |points: &[Point]| {
        !points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .filter(|&(a, b)| {
                (a.y > probe.y) != (b.y > probe.y)
                    && probe.x < a.x + (b.x - a.x) * (probe.y - a.y) / (b.y - a.y)
            })
            .count()
            .is_multiple_of(2)
    };
    let Primitive::ShadedPolygon {
        points,
        from,
        to,
        outline: Some(outline),
        ..
    } = &parts[half]
    else {
        panic!("expected an outlined front polygon, got {:?}", parts[half]);
    };
    let [b, a, cap @ .., d, c] = points.as_slice() else {
        panic!("expected four corners, got {points:?}");
    };
    assert!(!cap.is_empty());
    assert!(a.lerp(*d, 0.5).distance(center) < 1e-3);
    assert!((a.distance(*d) / 2. - STICK_RADIUS * view.scale).abs() < 1e-3);
    assert!(b.lerp(*c, 0.5).x > from.lerp(*to, 0.5).x);
    let across = screen_sub(*a, *d);
    assert!(
        std::iter::once(a)
            .chain(cap)
            .zip(cap.iter().chain([d]))
            .all(|(p, q)| screen_dot(screen_sub(*p, *q), across) > 0.)
    );
    for o in [1, 2] {
        let joint = halves[&(0, o)].order;
        assert!(matches!(parts[joint], Primitive::ShadedPolygon { .. }));
        assert!(half > joint);
    }
    assert!(covers_probe(points));
    let Some(Primitive::Contour {
        polygons,
        outline: rim,
    }) = parts.first()
    else {
        panic!("the sticks share a contour");
    };
    let rim_points: Vec<_> = [*a, *b, *c, *d]
        .into_iter()
        .chain(cap.iter().rev().copied())
        .collect();
    assert!(polygons.contains(&rim_points));
    assert_eq!(
        *outline,
        Outline {
            color: rgb(mix(
                float(rim.color),
                float(doc.canvas_theme.background()),
                1. - rim.alpha,
            )),
            alpha: 1.,
            width: rim.width,
        }
    );
}

/// Neighbouring sticks share one border on their bisector, so three bonds
/// make a joint with exactly three borders that tile the turn around the
/// atom; each half reaches only a sliver past a border, under its neighbour,
/// so no seam shows. A free end is a round cap as wide as the stick.
#[test]
fn stick_joints_share_borders_and_nothing_overlaps() {
    let doc = trigonal(|_| {});
    let parts = primitives(&doc);
    assert_eq!(counts(&parts), (0, 0, 0), "no balls on the joints");
    let shapes = polygons(&parts);
    assert_eq!(shapes.len(), 6);
    let carbon = view_point(&doc, 0);
    let mut borders: Vec<Point> = vec![];
    let mut turn = 0.;
    let hw = shapes[0][0].distance(*shapes[0].last().unwrap()) / 2.;
    // On the bisector where the two edges meet, hw / sin 60°, then moved
    // the overlap across it.
    let (miter, overlap) = (hw / 60f32.to_radians().sin(), hw * OVERLAP);
    for shape in shapes.iter().filter(|p| at_atom(&doc, p) == carbon) {
        // Middle edge, a border on each side, the centre twice: six points.
        assert_eq!(shape.len(), 6, "{shape:?}");
        let (left, right) = (shape[1], shape[4]);
        for centre in [shape[2], shape[3]] {
            assert!((centre.distance(carbon) - overlap).abs() < 1e-3);
        }
        for border in [left, right] {
            let d = border.distance(carbon);
            assert!((d - miter.hypot(overlap)).abs() < 1e-3, "{d} {hw}");
            borders.push(border);
        }
        let angle = |p: Point| (p.y - carbon.y).atan2(p.x - carbon.x);
        turn += (angle(left) - angle(right)).rem_euclid(std::f32::consts::TAU);
    }
    // Each border meets its neighbour's from the other side.
    for border in &borders {
        let partners = borders
            .iter()
            .filter(|b| (b.distance(*border) - 2. * overlap).abs() < 1e-3)
            .count();
        assert_eq!(partners, 1, "{borders:?}");
    }
    let sliver = 6. * (overlap / miter).atan();
    let tau = std::f32::consts::TAU;
    assert!(turn > tau && turn < tau + sliver + 1e-3, "{turn}");
    // Each hydrogen end is a half circle of the stick's half width.
    for shape in shapes.iter().filter(|p| at_atom(&doc, p) != carbon) {
        let atom = at_atom(&doc, shape);
        let cap: Vec<_> = shape[1..shape.len() - 1]
            .iter()
            .filter(|p| p.distance(atom) > 1e-4)
            .collect();
        assert!(cap.len() > 8, "{cap:?}");
        assert!(
            cap.iter().all(|p| (p.distance(atom) - hw).abs() < 1e-3),
            "{cap:?} {hw}"
        );
    }
}

/// A short neighbour (a bond seen nearly end-on) or a narrow gap does not
/// bend a long stick's edge: it runs on straight, then turns in to the
/// shared border.
#[test]
fn a_short_neighbour_leaves_a_long_stick_straight() {
    let doc = lone(
        &[("C", [0., 0., 0.])],
        &[[1.5, 0., 0.], [0.12, 0.2, -1.]],
        |m| {
            m.style = Style::Stick;
            m.rotation = [1., 0., 0., 0.];
            m.perspective = 0.;
        },
    );
    let parts = primitives(&doc);
    let carbon = view_point(&doc, 0);
    let long = polygons(&parts)
        .into_iter()
        .filter(|p| at_atom(&doc, p) == carbon)
        .max_by(|a, b| a[0].distance(carbon).total_cmp(&b[0].distance(carbon)))
        .unwrap();
    // Screen y points down: the short neighbour is on the right-hand side,
    // the last points. Every point of that side but the shared border lies
    // on the edge line through the middle corner, parallel to the axis.
    let corner = long[long.len() - 1];
    let hw = long[0].distance(corner) / 2.;
    let edge = long[long.len() - 2];
    assert!((edge.y - corner.y).abs() < 1e-3, "{long:?}");
    assert!(((corner.y - carbon.y).abs() - hw).abs() < 1e-3);
}

/// The projected centre of point `i` of the first model.
fn view_point(doc: &Document, i: usize) -> Point {
    let view = View::new(doc, &doc.models[0]).unwrap();
    view.project(view.rotated[i]).0
}

/// The shared contour frames the fills. Flat halves also stroke their sides.
#[test]
fn stick_contour_frames_the_fills() {
    for theme in CanvasTheme::ALL {
        for background in [Background::None, Background::Card] {
            let mut doc = trigonal(|m| m.background = background);
            doc.canvas_theme = theme;
            let parts = primitives(&doc);
            let (backdrop, parts) = match (background, parts.as_slice()) {
                (Background::None, parts) => (theme.background(), parts),
                (Background::Card, [Primitive::Card { fill, .. }, parts @ ..]) => (*fill, parts),
                _ => panic!("the card comes first: {parts:?}"),
            };
            let [
                Primitive::Contour {
                    polygons: rims,
                    outline,
                },
                fills @ ..,
            ] = parts
            else {
                panic!("the contour comes first: {parts:?}");
            };
            assert_eq!(*rims, polygons(parts));
            let line = (doc.models[0].size / 400.).clamp(0.6, 1.1);
            assert_eq!(outline.width, line * 2.);
            assert_eq!(
                (outline.color, outline.alpha),
                if theme.is_dark() { RIM } else { OUTLINE }
            );
            let side = Outline {
                color: rgb(mix(
                    float(outline.color),
                    float(backdrop),
                    1. - outline.alpha,
                )),
                alpha: 1.,
                width: outline.width,
            };
            assert_eq!(fills.len(), 6);
            for fill in fills {
                let Primitive::ShadedPolygon { outline, .. } = fill else {
                    panic!("expected a Stick half: {fill:?}");
                };
                assert_eq!(*outline, Some(side), "{theme} canvas, {background:?}");
            }
            let svg = scene::svg(&doc);
            let stroke = svg.find("stroke-linejoin=\"round\"").unwrap();
            assert!(stroke < svg.find("<polygon").unwrap());
            assert_eq!(svg.matches("<linearGradient").count(), 6);
            // The outline counts toward the drawing's bounds.
            let (lo, _) = scene::bounds(parts);
            let leftmost = rims.iter().flatten().map(|p| p.x).fold(f32::MAX, f32::min);
            assert!(lo.x <= leftmost - line + 1e-4);
        }
    }
    let (_, glossy) = styled(|m| {
        m.style = Style::Stick;
        m.look = Look::Glossy;
    });
    assert!(!glossy.iter().any(|p| matches!(
        p,
        Primitive::Contour { .. }
            | Primitive::ShadedPolygon {
                outline: Some(_),
                ..
            }
            | Primitive::ShadedQuad {
                outline: Some(_),
                ..
            }
    )));
}

/// An atom without a joint is a disc, even at the rear end of a tilted stick.
#[test]
fn stick_atoms_without_joints_are_discs() {
    let water = lone(
        &[("O", [0., 0., 0.])],
        &[[0.76, 0.59, 0.], [-0.76, 0.59, 0.]],
        |m| {
            m.style = Style::Stick;
            m.show_hydrogens = Hydrogens::None;
        },
    );
    let parts = primitives(&water);
    assert_eq!(counts(&parts), (1, 0, 0));
    assert!(polygons(&parts).is_empty());
    let Some(Primitive::Contour { polygons: rims, .. }) = parts.first() else {
        panic!("the disc is outlined: {parts:?}");
    };
    let Some(Primitive::Sphere { center, radius, .. }) = parts.get(1) else {
        panic!("a disc: {parts:?}");
    };
    assert!(
        rims[0]
            .iter()
            .all(|p| (p.distance(*center) - radius).abs() < 1e-3)
    );
    let end_on = lone(&[("C", [0., 0., -0.7]), ("O", [0., 0., 0.7])], &[], |m| {
        m.style = Style::Stick;
        m.rotation = [1., 0., 0., 0.];
    });
    let parts = primitives(&end_on);
    assert_eq!(counts(&parts), (2, 0, 0));
    assert!(polygons(&parts).is_empty());
    // Tilted, the bond shows both halves and the rear atom supplies its disc.
    let tilted = lone(&[("C", [0., 0., -0.7]), ("O", [0.3, 0., 0.7])], &[], |m| {
        m.style = Style::Stick;
        m.rotation = [1., 0., 0., 0.];
    });
    let parts = primitives(&tilted);
    assert_eq!((counts(&parts), polygons(&parts).len()), ((1, 0, 0), 2));
}

/// Under full perspective each stick's round cap is as wide as the stick at
/// its own atom, near the middle's width.
#[test]
fn sticks_taper_to_their_joints_under_perspective() {
    let doc = lone(
        &[("C", [0., 0., 0.])],
        &[[-1.2, 0.13, 0.3], [1.2, 0.21, 0.55]],
        |m| {
            m.style = Style::Stick;
            m.rotation = [1., 0., 0., 0.];
            m.perspective = 1.;
        },
    );
    let parts = primitives(&doc);
    let mut caps = vec![];
    for shape in polygons(&parts) {
        let atom = at_atom(&doc, &shape);
        // The free ends: the two hydrogens.
        if !shape.iter().any(|p| p.distance(atom) < 1e-4) {
            continue;
        }
        let middle = shape[0].distance(shape[shape.len() - 1]) / 2.;
        let cap: Vec<_> = shape[1..shape.len() - 1]
            .iter()
            .map(|p| p.distance(atom))
            .filter(|d| *d > 1e-4)
            .collect();
        assert!(cap.iter().all(|d| (d - cap[0]).abs() < 1e-3), "{cap:?}");
        assert!((cap[0] - middle).abs() < middle * 0.3, "{cap:?} {middle}");
        caps.push(cap[0]);
    }
    assert_eq!(caps.len(), 2);
    assert!(
        (caps[0] - caps[1]).abs() > 1e-3,
        "perspective changes the widths"
    );
}

/// During the morph the hydrogens' halves and their outline fade in.
#[test]
fn stick_hydrogens_fade_in_with_their_outline() {
    let (_, parts) = styled(|m| {
        m.style = Style::Stick;
        m.morph = Some(0.3);
    });
    let faded: Vec<_> = parts
        .iter()
        .filter_map(|p| match p {
            Primitive::Opacity { primitive, .. } => Some(primitive.as_ref()),
            _ => None,
        })
        .collect();
    // Two hydrogen halves and one outline of them.
    assert_eq!(faded.len(), 3);
    assert!(matches!(faded[0], Primitive::Contour { polygons, .. } if polygons.len() == 2));
    assert!(matches!(parts[0], Primitive::Contour { ref polygons, .. } if polygons.len() == 6));
}

#[test]
fn a_fading_front_stick_half_shares_a_joint_without_a_disc() {
    let doc = lone(&[("C", [0., 0., 0.])], &[[0.8, 0., -1.]], |m| {
        m.style = Style::Stick;
        m.rotation = [1., 0., 0., 0.];
        m.morph = Some(0.65);
    });
    let parts = primitives(&doc);
    let faded: Vec<_> = parts
        .iter()
        .filter_map(|p| match p {
            Primitive::Opacity { alpha, primitive } => Some((*alpha, primitive.as_ref())),
            _ => None,
        })
        .collect();
    let [
        (rim_alpha, Primitive::Contour { polygons, .. }),
        (half_alpha, Primitive::ShadedPolygon { points, .. }),
    ] = faded.as_slice()
    else {
        panic!("expected the fading contour and joint half: {faded:?}");
    };
    assert!(*rim_alpha > 0. && *rim_alpha < 1.);
    assert_eq!(half_alpha, rim_alpha);
    assert_eq!(polygons.as_slice(), std::slice::from_ref(points));
    let mut view = View::new(&doc, &doc.models[0]).unwrap();
    view.morph(&doc, &doc.models[0], *half_alpha);
    let hydrogen = view.rotated[1];
    assert!((view.rotated[0][2] - hydrogen[2]) / 4. > 0.05);
    let center = view.project(hydrogen).0;
    assert!(points.iter().any(|p| p.distance(center) < 1e-3));
}

#[test]
fn styles_and_settings_round_trip() {
    let (mut doc, ..) = shown(Display::Both);
    doc.drawing_style = crate::style::DrawingStyle::legacy_default();
    let model = &mut doc.models[0];
    model.style = Style::SpaceFilling;
    model.look = Look::Glossy;
    model.show_hydrogens = Hydrogens::Polar;
    model.background = Background::Card;
    let bytes = doc.file_json().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let saved = &json["models"][0];
    assert_eq!(saved["style"], "space_filling");
    assert_eq!(saved["look"], "glossy");
    assert_eq!(saved["show_hydrogens"], "polar");
    assert_eq!(saved["background"], "card");
    assert_eq!(json["version"], crate::document::MODEL_POLISH);
    assert_eq!(Document::from_json(&bytes).unwrap().models, doc.models);

    // Earlier version 28 files without the settings read the defaults.
    let mut json = json;
    for key in ["show_hydrogens", "background"] {
        json["models"][0].as_object_mut().unwrap().remove(key);
    }
    let read = Document::from_json(&serde_json::to_vec(&json).unwrap()).unwrap();
    assert_eq!(read.models[0].show_hydrogens, Hydrogens::All);
    assert_eq!(read.models[0].background, Background::None);
}

#[test]
fn hidden_indicator_owners_and_group_labels_are_out_of_reach() {
    use crate::abbreviations::label_hit;
    use crate::atom_labels::Owner;
    let (mut doc, atoms, methane) = drawing();
    doc.contract(&[atoms[2]], "OH", "HO").unwrap();
    let o = doc.atom(atoms[2]).unwrap().position;
    assert_eq!(label_hit(&doc, o, 1.), Some(atoms[2]));
    assert!(Owner::BondStereo(atoms[0], atoms[1]).drawn(&doc));
    assert!(set_display(&mut doc, 0, Display::ThreeD));
    assert_eq!(label_hit(&doc, o, 1.), None);
    assert!(!Owner::Number(atoms[0]).drawn(&doc));
    assert!(!Owner::BondStereo(atoms[0], atoms[1]).drawn(&doc));
    assert!(Owner::Number(methane).drawn(&doc));
}

#[test]
fn tilt_turns_a_shown_model_in_the_drawing_s_sense() {
    use crate::projection;
    let close = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
    for display in [Display::TwoD, Display::Both, Display::ThreeD] {
        let (doc, atoms, methane) = if display == Display::TwoD {
            drawing()
        } else {
            shown(display)
        };
        let mut tilted = doc.clone();
        let ids = [atoms.clone(), vec![methane]].concat();
        projection::tilt(&mut tilted, &ids, 30., true);
        projection::tilt(&mut tilted, &ids, -20., false);
        let modelled = display != Display::TwoD;
        let drawing = |d: &Document| {
            atoms
                .iter()
                .map(|id| d.atom(*id).map(|a| (a.position, a.depth)))
                .collect::<Vec<_>>()
        };
        assert_eq!(drawing(&tilted) == drawing(&doc), modelled, "{display:?}");
        // X then Y, as one drag of `turn` (0.01 radian per pixel) would.
        let expected = if modelled {
            turn(
                doc.models[0].rotation,
                -20f32.to_radians() * 100.,
                -30f32.to_radians() * 100.,
                false,
            )
        } else {
            doc.models[0].rotation
        };
        assert!(close(tilted.models[0].rotation, expected), "{display:?}");
    }
    // A positive X tilt sends the top away and a positive Y tilt the right
    // side, for the model as for the 2D drawing.
    let (mut doc, atoms, _) = shown(Display::ThreeD);
    for (around_x, toward) in [(true, [0., 1., 0.]), (false, [1., 0., 0.])] {
        doc.models[0].rotation = [1., 0., 0., 0.];
        tilt(&mut doc, &atoms, 30., around_x);
        assert!(rotate(doc.models[0].rotation, toward)[2] < -0.4);
    }
    let (mut flat, atoms, _) = drawing();
    projection::tilt(&mut flat, &atoms, 30., true);
    let [c1, c2, _] = [0, 1, 2].map(|i| flat.atom(atoms[i]).unwrap().depth);
    assert!(c2 < c1, "the top carbon goes away");
}

#[test]
fn rings_do_not_snap_onto_or_from_a_molecule_shown_in_3d() {
    // Drag a free ring's first edge onto the ethanol C–C bond, or a ring shown
    // only in 3D onto a drawn C–C bond.
    let snap = |display: Display, hidden_ring: bool| {
        let (mut doc, atoms, _) = drawing();
        assert!(display == Display::TwoD || set_display(&mut doc, 0, display));
        let ring = editing::ring(&mut doc, Point::new(300., 300.), 5, false, 21.);
        let target = if hidden_ring {
            doc.models.clear();
            model_ring(&mut doc, &ring);
            let a = doc.add_atom("C", Point::new(500., 0.));
            let b = doc.add_atom("C", Point::new(536., -21.));
            doc.add_bond(a, b, 1, "plain");
            [a, b]
        } else {
            [atoms[0], atoms[1]]
        };
        let p = |id| doc.atom(id).unwrap().position;
        let (a, b, t, u) = (p(ring[0]), p(ring[1]), p(target[0]), p(target[1]));
        let delta = Point::new((t.x + u.x - a.x - b.x) / 2., (t.y + u.y - a.y - b.y) / 2.);
        let before = doc.clone();
        let snapped = editing::snap_ring(&mut doc, &ring, delta, 14.).is_some();
        (snapped, doc == before)
    };
    assert_eq!(snap(Display::TwoD, false), (true, false));
    assert_eq!(snap(Display::Both, false), (true, false));
    assert_eq!(snap(Display::ThreeD, false), (false, true));
    assert_eq!(snap(Display::TwoD, true), (false, true));
}

/// A model of the molecule `ids`, shown only in 3D.
fn model_ring(doc: &mut Document, ids: &[u64]) {
    let atoms = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let angle = i as f32 * std::f32::consts::TAU / ids.len() as f32;
            Placed {
                id: *id,
                xyz: [1.3 * angle.cos(), 1.3 * angle.sin(), 0.],
            }
        })
        .collect();
    let model = Model3d::new(doc, atoms, vec![], ForceField::Mmff94s);
    doc.models.push(model);
    require_version(doc);
    let last = doc.models.len() - 1;
    assert!(set_display(doc, last, Display::ThreeD));
}

#[test]
fn reference_align_and_stretch_leave_a_molecule_shown_in_3d_alone() {
    use crate::editing::reference::{self, Edge, Stretch};
    let (doc, atoms, methane) = shown(Display::ThreeD);
    assert!(reference::edges(&doc, &atoms).is_empty());
    let (drawn, ..) = shown(Display::Both);
    assert_eq!(
        reference::edges(&drawn, &atoms),
        vec![
            Edge::Bond(atoms[0], atoms[1]),
            Edge::Bond(atoms[1], atoms[2])
        ]
    );
    let pivot = Point::new(100., 100.);
    assert_eq!(
        reference::rotate(&doc, &atoms, pivot, 30., false).map(|_| ()),
        Err("Switch to 2D to rotate the drawing".into())
    );
    let mixed = [atoms.clone(), vec![methane]].concat();
    let (rotated, _) = reference::rotate(&doc, &mixed, pivot, 30., false).unwrap();
    for id in &atoms {
        assert_eq!(rotated.atom(*id), doc.atom(*id));
    }
    assert_ne!(
        rotated.atom(methane).unwrap().position,
        doc.atom(methane).unwrap().position
    );
    assert_eq!(
        Stretch::new(&doc, atoms[0], atoms[1]).map(|_| ()),
        Err("Switch to 2D to stretch the drawing".into())
    );
    assert!(Stretch::new(&drawn, atoms[1], atoms[2]).is_ok());
}

#[test]
fn joins_refuse_a_molecule_shown_in_3d() {
    use crate::joining::{self, Prepared, SHOWN_IN_3D};
    let (mut doc, atoms, methane) = shown(Display::ThreeD);
    let iron = doc.add_atom("Fe", Point::new(0., 200.));
    let refused = Err(SHOWN_IN_3D.to_string());
    assert_eq!(Prepared::new(&doc, &[atoms[0]]).map(|_| ()), refused);
    assert_eq!(
        joining::merge_atoms(&doc, &[atoms[0], atoms[1], methane]).map(|_| ()),
        refused
    );
    assert_eq!(
        joining::coordinate_atoms(&doc, atoms[2], iron).map(|_| ()),
        refused
    );
    assert_eq!(joining::shown_in_3d(&doc, &[methane, iron]), Ok(()));
    assert!(Prepared::new(&doc, &[methane]).is_ok());
}

#[test]
fn aligning_moves_a_hidden_molecule_with_its_frame() {
    let (mut doc, atoms, methane) = shown(Display::ThreeD);
    // Methane on top: aligning tops moves ethanol up.
    doc.atom_mut(methane).unwrap().position.y = -500.;
    let before = doc.clone();
    let (lo, _) = frame(&doc, &doc.models[0]).unwrap();
    let ids = [atoms.clone(), vec![methane]].concat();
    editing::arrange(&mut doc, &ids, editing::Arrange::AlignTop);
    let (moved_lo, _) = frame(&doc, &doc.models[0]).unwrap();
    let shift = |id: u64| {
        let (a, b) = (before.atom(id).unwrap(), doc.atom(id).unwrap());
        Point::new(b.position.x - a.position.x, b.position.y - a.position.y)
    };
    let delta = shift(atoms[0]);
    assert!(delta.y.abs() > 1.);
    for id in &atoms {
        assert_eq!(shift(*id), delta);
    }
    assert!((moved_lo.x - lo.x - delta.x).abs() < 1e-3);
    assert!((moved_lo.y - lo.y - delta.y).abs() < 1e-3);
}

#[test]
fn roll_turns_a_model_clockwise_like_a_2d_rotation() {
    let (mut doc, atoms, methane) = shown(Display::ThreeD);
    doc.models[0].perspective = 0.;
    let screen = |doc: &Document| {
        let view = View::new(doc, &doc.models[0]).unwrap();
        let points: Vec<_> = view.rotated.iter().map(|p| view.project(*p).0).collect();
        (view.origin, points)
    };
    let (origin, before) = screen(&doc);
    roll(&mut doc, &[methane], 90.);
    assert_eq!(
        screen(&doc).1,
        before,
        "only models of the given atoms roll"
    );
    roll(&mut doc, &atoms, 90.);
    let (moved, after) = screen(&doc);
    assert_eq!(moved, origin);
    // A quarter turn as editing::transform makes it: (x, y) → (−y, x), y down.
    for (a, b) in before.iter().zip(&after) {
        let (x, y) = (a.x - origin.x, a.y - origin.y);
        assert!((b.x - origin.x + y).abs() < 1e-2, "{a:?} → {b:?}");
        assert!((b.y - origin.y - x).abs() < 1e-2, "{a:?} → {b:?}");
    }
    let (mut both, atoms, _) = shown(Display::Both);
    let rotation = both.models[0].rotation;
    roll(&mut both, &atoms, 90.);
    assert_eq!(
        both.models[0].rotation, rotation,
        "a model beside its drawing does not roll"
    );
}

/// Two unbonded ions in a 4 Å cube with bonds leaving the cell, shown in 3D.
fn crystal() -> (Document, [u64; 2]) {
    let mut doc = Document::default();
    let na = doc.add_atom("Na", Point::new(0., 0.));
    let cl = doc.add_atom("Cl", Point::new(30., 20.));
    let atoms = vec![
        Placed {
            id: na,
            xyz: [0., 0., 0.],
        },
        Placed {
            id: cl,
            xyz: [2., 2., 2.],
        },
    ];
    let cell = Cell {
        vectors: [[4., 0., 0.], [0., 4., 0.], [0., 0., 4.]],
        crossing: vec![Crossing {
            a: na,
            b: cl,
            image: [-1, -1, -1],
            order: 1,
        }],
    };
    let sites = vec![Site {
        id: na,
        label: "Na1".into(),
        adp: Some(Adp::Aniso([0.01, 0.02, 0.03, 0., 0.001, -0.002])),
        asymmetric: false,
    }];
    let model =
        Model3d::new(&doc, atoms, vec![], ForceField::Mmff94s).with_cell(&doc, Some(cell), sites);
    doc.models.push(model);
    doc.require_version(crate::document::CRYSTALS);
    assert!(set_display(&mut doc, 0, Display::ThreeD));
    (doc, [na, cl])
}

#[test]
fn fresh_crystals_match_the_2d_cell_scale_and_keep_resized_frames() {
    let (mut doc, _) = crystal();
    doc.models[0].perspective = 0.;
    let model = doc.models[0].clone();
    lay_out_flat(&mut doc, &model);
    let model = &doc.models[0];
    let cell = model.cell.as_ref().unwrap();
    let view = View::new(&doc, model).unwrap();
    let flat = Flat::fit(&doc, model).unwrap();
    let origin = view
        .project(rotate(model.rotation, sub([0.; 3], view.center)))
        .0;
    let drawn = flat.place([0.; 3]);
    for edge in cell.vectors {
        let end = view
            .project(rotate(model.rotation, sub(edge, view.center)))
            .0;
        let flat_end = flat.place(edge);
        let width = (end.x - origin.x).hypot(end.y - origin.y);
        let flat_width = (flat_end[0] - drawn[0]).hypot(flat_end[1] - drawn[1]);
        assert!(
            (width / flat_width - 1.).abs() < 0.1,
            "{width} vs {flat_width}"
        );
    }
    doc.models[0].size *= 1.7;
    let size = doc.models[0].size;
    for display in [Display::TwoD, Display::Both, Display::ThreeD] {
        assert!(set_display(&mut doc, 0, display));
        assert_eq!(doc.models[0].size, size);
    }
}

fn dashed(p: &Primitive) -> Option<f32> {
    match p {
        Primitive::Opacity { primitive, .. } => dashed(primitive),
        Primitive::Wire { dash, .. } if *dash > 0. => Some(*dash),
        _ => None,
    }
}

#[test]
fn the_cell_draws_hidden_edges_behind_and_front_edges_and_labels_in_front() {
    let (mut doc, _) = crystal();
    for style in Style::ALL {
        doc.models[0].style = style;
        let parts = primitives(&doc);
        // A box seen obliquely hides the three edges at its far corner.
        let edge = |p: &Primitive| match p {
            Primitive::Wire { color, .. } => Some(*color),
            _ => None,
        };
        let hidden = edge(&parts[0]);
        let behind = parts
            .iter()
            .take_while(|p| dashed(p).is_some())
            .filter(|p| edge(p) == hidden)
            .count();
        assert_eq!(behind, 3, "{style:?}");
        let labels: Vec<_> = parts
            .iter()
            .filter_map(|p| match p {
                Primitive::Text { text, style, .. } => Some((text.as_str(), style.italic)),
                _ => None,
            })
            .collect();
        assert_eq!(labels, [("a", true), ("b", true), ("c", true)], "{style:?}");
        let solid = parts
            .iter()
            .filter(|p| matches!(p, Primitive::Wire { dash, .. } if *dash == 0.))
            .count();
        if style != Style::SpaceFilling {
            assert!(solid >= 9, "{style:?}");
        }
        // Seven corner copies still point outside; the eighth meets Cl.
        let leaving = parts.iter().filter_map(dashed).count() - behind;
        let expected = if style == Style::SpaceFilling { 0 } else { 7 };
        assert_eq!(leaving, expected, "{style:?}");
    }
    assert!(scene::svg(&doc).contains("stroke-dasharray"));
}

#[test]
fn the_cell_follows_the_model_and_the_canvas() {
    let (mut doc, [na, _]) = crystal();
    let edges = |doc: &Document| -> Vec<(Point, Point)> {
        primitives(doc)
            .into_iter()
            .filter_map(|p| match p {
                Primitive::Wire { from, to, .. } => Some((from, to)),
                _ => None,
            })
            .collect()
    };
    let before = edges(&doc);
    let rotation = turn(doc.models[0].rotation, 40., 25., false);
    assert!(set_rotation(&mut doc, na, rotation));
    assert_ne!(edges(&doc), before);
    // The edges and the origin are exact; the labels are ink, which the
    // canvas and exports turn light on a dark canvas.
    let origin = |doc: &Document| {
        primitives(doc)
            .into_iter()
            .rev()
            .find_map(|p| match p {
                Primitive::Sphere { stops, .. } => Some(stops[0].1),
                _ => None,
            })
            .unwrap()
    };
    assert!(origin(&doc).iter().all(|v| *v < 80));
    doc.canvas_theme = CanvasTheme::Dark;
    assert!(origin(&doc).iter().all(|v| *v > 175));
    let svg = scene::svg(&doc);
    let label = svg.split(">a</text>").next().unwrap();
    let fill = label.rsplit("fill=\"").next().unwrap();
    assert!(!fill.starts_with("rgb(38,38,38)"), "{fill}");
}

#[test]
fn the_frame_holds_the_cell_corners() {
    let (doc, _) = crystal();
    let model = &doc.models[0];
    let (lo, hi) = frame(&doc, model).unwrap();
    let points: Vec<_> = primitives(&doc)
        .into_iter()
        .filter_map(|p| match p {
            Primitive::Wire { from, to, .. } => Some([from, to]),
            _ => None,
        })
        .flatten()
        .collect();
    for p in points {
        assert!(
            (lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y),
            "{p:?}"
        );
    }
}

#[test]
fn crossing_bond_orders_round_trip_and_require_their_version() {
    use crate::document::{CROSSING_BOND_ORDERS, SEPARATED_REACTANTS};

    let (mut doc, _) = crystal();
    let single_version = doc.file_version();
    assert!(single_version < CROSSING_BOND_ORDERS);
    let legacy = doc.file_json().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&legacy).unwrap();
    assert!(
        json["models"][0]["cell"]["crossing"][0]
            .get("order")
            .is_none()
    );
    assert_eq!(Document::from_json(&legacy).unwrap().models, doc.models);

    for order in [2, 3] {
        doc.models[0].cell.as_mut().unwrap().crossing[0].order = order;
        doc.version = SEPARATED_REACTANTS;
        assert!(validate(&doc).unwrap_err().contains("version 60"));
        require_version(&mut doc);
        assert_eq!(doc.version, CROSSING_BOND_ORDERS);
        assert_eq!(doc.file_version(), CROSSING_BOND_ORDERS);
        let read = Document::from_json(&doc.file_json().unwrap()).unwrap();
        assert_eq!(read.models, doc.models);
    }
    doc.models[0].cell.as_mut().unwrap().crossing[0].order = 1;
    assert_eq!(doc.file_version(), single_version);
}

#[test]
fn crossing_bond_orders_survive_drawing_repeated_cells() {
    let (mut doc, _) = crystal();
    doc.models[0].cell.as_mut().unwrap().crossing[0].order = 2;
    let model = &doc.models[0];
    let cell = model.cell.as_ref().unwrap();
    let fit = Flat::fit(&doc, model).unwrap();
    let sites = shown_sites(&doc, model);
    let (copies, _) = ghosts(&doc, model, cell, &fit, &sites).unwrap();
    assert_eq!(copies.bonds.len(), 1);
    assert_eq!(copies.bonds[0].order, 2);
}

#[test]
fn crossing_bonds_reject_invalid_orders_and_duplicate_edges() {
    let (mut doc, _) = crystal();
    doc.require_version(crate::document::CROSSING_BOND_ORDERS);
    for order in [0, 4] {
        doc.models[0].cell.as_mut().unwrap().crossing[0].order = order;
        assert!(validate(&doc).is_err());
    }

    let bonds = &mut doc.models[0].cell.as_mut().unwrap().crossing;
    bonds[0].order = 1;
    let first = bonds[0];
    bonds.push(Crossing { order: 2, ..first });
    assert!(validate(&doc).is_err());
    doc.models[0].cell.as_mut().unwrap().crossing[1] = Crossing {
        a: first.b,
        b: first.a,
        image: first.image.map(|v| -v),
        order: 3,
    };
    assert!(validate(&doc).is_err());
}

#[test]
fn crystals_round_trip_and_need_their_version() {
    let (doc, [na, cl]) = crystal();
    let bytes = doc.file_json().unwrap();
    let read = Document::from_json(&bytes).unwrap();
    assert_eq!(read.models, doc.models);
    assert_eq!(read.models[0].sites[0].adp, doc.models[0].sites[0].adp);

    let mut old = doc.clone();
    old.version = MODELS_3D;
    assert!(validate(&old).unwrap_err().contains("Crystal"));
    let mut stray = doc.clone();
    stray.models[0].cell.as_mut().unwrap().crossing[0].b = 999;
    assert!(validate(&stray).is_err());
    let mut flat = doc.clone();
    flat.models[0].cell.as_mut().unwrap().vectors[2] = [0., 0., 0.];
    assert!(validate(&flat).is_err());

    let mut moved = doc.models[0].clone();
    moved.remap(&HashMap::from([(na, 10), (cl, 11)])).unwrap();
    let cell = moved.cell.unwrap();
    assert_eq!((cell.crossing[0].a, cell.crossing[0].b), (10, 11));
    assert_eq!(moved.sites[0].id, 10);
}

#[test]
fn a_model_of_several_molecules_is_selected_and_kept_whole() {
    let (mut doc, [na, cl]) = crystal();
    assert_eq!(selected_molecule(&doc, &[na]), Some(vec![na, cl]));
    let before = doc.clone();
    doc.atom_mut(na).unwrap().position = Point::new(5., 5.);
    reconcile(&mut doc, &before);
    assert_eq!(doc.models.len(), 1);
    retain_whole(&mut doc);
    assert_eq!(doc.models.len(), 1);
}

#[test]
fn inserting_a_crystal_keeps_its_version_and_requires_drawing_only_chemistry() {
    let (crystal, _) = crystal();
    let mut doc = Document {
        version: MODELS_3D,
        ..Default::default()
    };
    let ids = editing::append(&mut doc, &crystal, Point::new(100., 0.));
    assert_eq!(ids.len(), 2);
    assert_eq!(doc.version, crate::document::CRYSTALS);
    assert!(validate(&doc).is_ok());

    assert!(matches!(
        crate::chemistry::document::prepare(&crystal),
        Err(crate::chemistry::document::Error::DistanceBonds)
    ));
    assert!(crate::chemistry::document::drawing_graph(&crystal).is_ok());
}

#[test]
fn polar_hydrogens_count_bonds_that_leave_the_cell() {
    let (mut doc, [na, cl]) = crystal();
    doc.atom_mut(na).unwrap().element = "H".into();
    doc.atom_mut(cl).unwrap().element = "N".into();
    doc.models[0].show_hydrogens = Hydrogens::Polar;
    assert_eq!(doc.models[0].shown(&doc), [true, true]);
    doc.models[0].cell.as_mut().unwrap().crossing.clear();
    assert_eq!(doc.models[0].shown(&doc), [false, true]);
}

#[test]
fn the_frame_holds_half_bonds_leaving_the_cell() {
    let (mut doc, _) = crystal();
    // A long bond to the copy three cells away ends far outside the box.
    doc.models[0].cell.as_mut().unwrap().crossing[0].image = [-3, -3, -3];
    doc.models[0].perspective = 1.;
    let (lo, hi) = frame(&doc, &doc.models[0]).unwrap();
    for p in primitives(&doc).into_iter().filter_map(|p| match p {
        Primitive::Wire { from, to, .. } => Some([from, to]),
        _ => None,
    }) {
        for p in p {
            assert!(
                (lo.x..=hi.x).contains(&p.x) && (lo.y..=hi.y).contains(&p.y),
                "{p:?}"
            );
        }
    }
    let mut odd = doc.clone();
    odd.models[0].cell.as_mut().unwrap().crossing[0].image = [-128, 0, 0];
    assert!(validate(&odd).is_err());
}

#[test]
fn crystal_element_and_charge_edits_keep_all_imported_context() {
    let (mut before, [na, _]) = crystal();
    before.models[0].repeat = [2, 3, 1];
    before.models[0].charges = true;
    for edit in [0, 1, 2] {
        let mut doc = before.clone();
        let atom = doc.atom_mut(na).unwrap();
        if edit != 1 {
            atom.element = "K".into();
        }
        if edit != 0 {
            atom.charge = 1;
        }
        commit(&mut doc, before.clone());
        assert_eq!(doc.models, before.models);
    }
}

#[test]
fn crystal_substitution_exemption_rejects_other_chemical_and_stereo_edits() {
    let (mut before, [na, cl]) = crystal();
    before.add_bond(na, cl, 1, "plain");
    for edit in 0..13 {
        let mut doc = before.clone();
        doc.atom_mut(na).unwrap().element = "K".into();
        match edit {
            0 => doc.atom_mut(na).unwrap().isotope = 41,
            1 => doc.atom_mut(na).unwrap().radical_electrons = 1,
            2 => doc.atom_mut(na).unwrap().explicit_h = 1,
            3 => doc.atom_mut(na).unwrap().no_implicit = true,
            4 => {
                doc.atom_mut(na).unwrap().stereo = Some(AtomStereo {
                    winding: "CW".into(),
                    neighbors: vec![cl],
                })
            }
            5 => doc.bonds[0].order = 2,
            6 => doc.bonds[0].stereo_authoritative = true,
            7 => doc.bonds[0].display = "wedge".into(),
            8 => doc.atom_mut(na).unwrap().element = "*".into(),
            9 => doc.atom_mut(na).unwrap().element = "Xx".into(),
            10 => doc.bonds[0].display = "bold".into(),
            11 => doc.bonds[0].display = "hashed".into(),
            12 => doc.bonds[0].display = "wavy".into(),
            _ => unreachable!(),
        }
        reconcile(&mut doc, &before);
        assert!(
            doc.models.is_empty(),
            "edit {edit} must invalidate the crystal"
        );
    }
}

/// An opened XYZ of an SN2 saddle, Cl···CH₃–Br with the chloride not
/// bonded: atoms and their file geometry, as XYZ files open.
fn saddle_file() -> (Document, [u64; 3]) {
    let mut doc = Document::default();
    let at = [
        ("C", [0., 0., -0.5]),
        ("Br", [0., 0., 1.9]),
        ("Cl", [0., 0., -2.89]),
    ];
    let ids: Vec<u64> = at
        .iter()
        .enumerate()
        .map(|(i, (element, _))| doc.add_atom(element, Point::new(i as f32 * 30., 0.)))
        .collect();
    doc.add_bond(ids[0], ids[1], 1, "plain");
    let atoms = ids
        .iter()
        .zip(at)
        .map(|(&id, (_, xyz))| Placed { id, xyz })
        .collect();
    let model =
        Model3d::new(&doc, atoms, vec![], ForceField::Mmff94s).with_cell(&doc, None, vec![]);
    assert!(model.is_file_derived() && model.cell.is_none());
    doc.models.push(model);
    require_version(&mut doc);
    (doc, [ids[0], ids[1], ids[2]])
}

/// Drawing, removing or re-ordering a bond between an opened file's own
/// atoms moves no atom, so its model and file geometry stay. A stereo mark
/// drawn on its bonds could contradict the geometry, and a bond to an atom
/// outside it changes what it holds: either still drops the model.
#[test]
fn file_geometry_keeps_its_model_through_bond_edits_between_its_atoms() {
    let (before, [c, br, cl]) = saddle_file();
    type BondEdit = (&'static str, fn(&mut Document, [u64; 3]));
    let edits: [BondEdit; 3] = [
        ("partial C···Cl", |doc, [c, _, cl]| {
            doc.add_bond(c, cl, 7, "dashed");
        }),
        ("plain C–Cl", |doc, [c, _, cl]| {
            doc.add_bond(c, cl, 1, "plain");
        }),
        ("C–Br removed", |doc, _| doc.bonds.clear()),
    ];
    for (name, edit) in edits {
        let mut doc = before.clone();
        edit(&mut doc, [c, br, cl]);
        commit(&mut doc, before.clone());
        assert_eq!(doc.models, before.models, "{name}");
    }
    // A double bond the perception cannot read keeps the model, with a
    // warning. Terminal Br could not set E/Z anyway.
    let mut doc = before.clone();
    doc.bonds[0].order = 2;
    commit(&mut doc, before.clone());
    assert_eq!(doc.models.len(), 1, "C=Br");
    assert_eq!(doc.models[0].notes, [EZ_UNREAD_NOTE]);
    let drops: [BondEdit; 3] = [
        ("wedged C–Cl", |doc, [c, _, cl]| {
            doc.add_bond(c, cl, 1, "wedge");
        }),
        ("C–Br wedged", |doc, _| {
            doc.bonds[0].display = "wedge".into()
        }),
        ("Cl–O", |doc, [_, _, cl]| {
            let o = doc.add_atom("O", Point::new(120., 0.));
            doc.add_bond(cl, o, 1, "plain");
        }),
    ];
    for (name, edit) in drops {
        let mut doc = before.clone();
        edit(&mut doc, [c, br, cl]);
        commit(&mut doc, before.clone());
        assert!(doc.models.is_empty(), "{name}");
    }
}

/// A bond drawn between an opened file's atoms draws dashed in 3D when it is
/// a partial bond or longer than a covalent bond, and as a stick otherwise.
#[test]
fn a_drawn_bond_the_file_geometry_does_not_hold_draws_dashed() {
    let (mut before, [c, _, cl]) = saddle_file();
    before.models[0].display = Display::ThreeD;
    let dashed_halves = |doc: &Document| primitives(doc).iter().filter_map(dashed).count();
    assert_eq!(dashed_halves(&before), 0, "C–Br at 2.40 Å is a stick");
    // The C···Cl distance, 2.39 Å, is past C and Cl's covalent reach.
    // Partial (solid / dashed) is order 7 with a plain first stroke.
    for (order, display, secondary) in [
        (7, "dashed", None),
        (7, "plain", Some("dashed")),
        (5, "dashed", None),
        (0, "dotted", None),
        (1, "plain", None),
    ] {
        let mut doc = before.clone();
        doc.add_bond(c, cl, order, display);
        if let Some(bond) = doc.bonds.iter_mut().find(|b| [b.a, b.b] == [c, cl]) {
            bond.secondary_display = secondary.map(str::to_string);
        }
        commit(&mut doc, before.clone());
        assert_eq!(doc.models, before.models);
        for style in [Style::BallStick, Style::Stick, Style::Wireframe] {
            doc.models[0].style = style;
            assert_eq!(
                dashed_halves(&doc),
                2,
                "{display} order {order} in {style:?}"
            );
        }
    }
    // At a covalent C–Cl distance a plain bond is a stick.
    let mut near = before.clone();
    near.models[0].atoms[2].xyz = [0., 0., -2.28];
    let mut doc = near.clone();
    doc.add_bond(c, cl, 1, "plain");
    commit(&mut doc, near.clone());
    assert_eq!(dashed_halves(&doc), 0);
    // There order 7 alone, and a dashed second stroke alone, still draw
    // dashed. The second stroke goes on a C=O the perception reads.
    let mut oxygen = near.clone();
    oxygen.atom_mut(cl).unwrap().element = "O".into();
    oxygen.models[0].atoms[2].xyz = [0., 0., -1.72];
    for (order, secondary, near) in [(7, None, &near), (2, Some("dashed"), &oxygen)] {
        let mut doc = near.clone();
        doc.add_bond(c, cl, order, "plain");
        if let Some(bond) = doc.bonds.iter_mut().find(|b| [b.a, b.b] == [c, cl]) {
            bond.secondary_display = secondary.map(str::to_string);
        }
        commit(&mut doc, near.clone());
        assert_eq!(
            dashed_halves(&doc),
            2,
            "order {order}, second stroke {secondary:?} at a covalent length"
        );
    }
}

/// A file model of `at` (element, ångström, drawn point) with single bonds
/// between `bonds`' index pairs, its other hydrogens implicit.
fn file_model(at: &[(&str, [f32; 3], Point)], bonds: &[(usize, usize)]) -> (Document, Vec<u64>) {
    let mut doc = Document::default();
    let ids: Vec<u64> = at.iter().map(|(e, _, p)| doc.add_atom(e, *p)).collect();
    for &(a, b) in bonds {
        doc.add_bond(ids[a], ids[b], 1, "plain");
    }
    let atoms = ids
        .iter()
        .zip(at)
        .map(|(&id, (_, xyz, _))| Placed { id, xyz: *xyz })
        .collect();
    let model =
        Model3d::new(&doc, atoms, vec![], ForceField::Mmff94s).with_cell(&doc, None, vec![]);
    doc.models.push(model);
    require_version(&mut doc);
    (doc, ids)
}

/// Set the bond between atoms `a` and `b` to `order`.
fn set_order(doc: &mut Document, [a, b]: [u64; 2], order: u8) {
    let bond = doc.bonds.iter_mut().find(|x| (x.a, x.b) == (a, b)).unwrap();
    bond.order = order;
}

#[test]
fn a_layout_capture_accepts_the_drawn_alkene_but_never_new_stereo_or_chemistry() {
    let (mut before, ids) = file_model(
        &[
            ("C", [-0.7, 1.2, 0.], Point::new(15., -26.)),
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.34, 0., 0.], Point::new(60., 0.)),
            ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
        ],
        &[(0, 1), (1, 2), (2, 3)],
    );
    set_order(&mut before, [ids[1], ids[2]], 2);
    let drawn = Drawn::of(&before, &before.models[0]);
    let expected = polish::current_stereo(&before, &before.models[0]);
    let (_, _, stereo, refs, authoritative) = &expected.bonds[1];
    assert!(stereo.is_some() && *authoritative && !refs.is_empty());
    for edit in [
        "layout",
        "authority only",
        "stereo",
        "control atoms",
        "marker",
        "isotope",
        "order",
    ] {
        let mut doc = before.clone();
        if edit != "authority only" {
            doc.models[0].drawn = Some(drawn.clone());
            doc.models[0].display = Display::TwoD;
            doc.models[0].layout = Layout::View;
        }
        let double = &mut doc.bonds[1];
        double.stereo.clone_from(stereo);
        double.stereo_atoms.clone_from(refs);
        double.stereo_authoritative = true;
        match edit {
            "layout" | "authority only" => {}
            "stereo" => double.stereo = Some("trans".into()),
            "control atoms" => double.stereo_atoms.reverse(),
            "marker" => doc.bonds[0].display = "wedge".into(),
            "isotope" => doc.atoms[0].isotope = 13,
            "order" => doc.bonds[2].order = 2,
            _ => unreachable!(),
        }
        reconcile(&mut doc, &before);
        assert_eq!(!doc.models.is_empty(), edit == "layout", "{edit}");
    }
}

/// Making the central bond of a cis four-carbon file double keeps its model
/// only when the drawing shows the same cis shape as its geometry.
#[test]
fn a_new_double_bond_keeps_a_file_model_only_with_its_drawn_e_z() {
    for (trans_drawn, kept) in [(false, true), (true, false)] {
        let end = if trans_drawn { 26. } else { -26. };
        let (before, ids) = file_model(
            &[
                ("C", [-0.7, 1.2, 0.], Point::new(15., -26.)),
                ("C", [0., 0., 0.], Point::new(30., 0.)),
                ("C", [1.34, 0., 0.], Point::new(60., 0.)),
                ("C", [2.04, 1.2, 0.], Point::new(75., end)),
            ],
            &[(0, 1), (1, 2), (2, 3)],
        );
        let mut doc = before.clone();
        set_order(&mut doc, [ids[1], ids[2]], 2);
        commit(&mut doc, before.clone());
        assert_eq!(!doc.models.is_empty(), kept, "trans drawn: {trans_drawn}");
    }
}

/// Propene's =CH₂ has no E/Z: its two hydrogens drawn the other way round
/// from the file keep the model, and so does a ring's double bond however
/// its drawing turns the ring.
#[test]
fn a_double_bond_with_no_e_z_keeps_a_file_model() {
    // The hydrogen first on the CH₂ is drawn beside the methyl, but lies
    // across from it in the file.
    let (before, ids) = file_model(
        &[
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.34, 0., 0.], Point::new(60., 0.)),
            ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
            ("H", [-0.55, -0.93, 0.], Point::new(15., -26.)),
            ("H", [-0.55, 0.93, 0.], Point::new(15., 26.)),
        ],
        &[(0, 3), (0, 4), (0, 1), (1, 2)],
    );
    let mut doc = before.clone();
    set_order(&mut doc, [ids[0], ids[1]], 2);
    commit(&mut doc, before.clone());
    assert!(!doc.models.is_empty(), "propene keeps its model");
    // Cyclohexene drawn as a projection that puts the ring's two sides
    // across its double bond.
    let (before, ids) = file_model(
        &[
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.34, 0., 0.], Point::new(60., 0.)),
            ("C", [2.0, 1.2, 0.3], Point::new(75., -26.)),
            ("C", [1.34, 2.4, 0.], Point::new(60., -52.)),
            ("C", [0., 2.4, -0.3], Point::new(30., 52.)),
            ("C", [-0.66, 1.2, 0.], Point::new(15., 26.)),
        ],
        &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 0)],
    );
    let mut doc = before.clone();
    set_order(&mut doc, [ids[0], ids[1]], 2);
    commit(&mut doc, before.clone());
    assert!(!doc.models.is_empty(), "cyclohexene keeps its model");
}

/// An existing double bond gains E/Z when a hydrogen on its =CH₂ becomes a
/// chlorine: drawn beside the methyl but across from it in the file, the
/// model goes; drawn where the file has it, the model stays.
#[test]
fn a_substituent_drawn_across_from_its_file_position_drops_the_model() {
    for (beside, kept) in [(true, false), (false, true)] {
        // The hydrogen across from the methyl in the file.
        let drawn = Point::new(15., if beside { -26. } else { 26. });
        let (mut before, ids) = file_model(
            &[
                ("C", [0., 0., 0.], Point::new(30., 0.)),
                ("C", [1.34, 0., 0.], Point::new(60., 0.)),
                ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
                ("H", [-0.55, -0.93, 0.], drawn),
                ("H", [-0.55, 0.93, 0.], Point::new(15., -drawn.y)),
            ],
            &[(0, 3), (0, 4), (0, 1), (1, 2)],
        );
        set_order(&mut before, [ids[0], ids[1]], 2);
        let mut doc = before.clone();
        doc.atom_mut(ids[3]).unwrap().element = "Cl".into();
        commit(&mut doc, before.clone());
        assert_eq!(!doc.models.is_empty(), kept, "drawn beside: {beside}");
    }
}

/// A five-valent carbon elsewhere in the same file model, which the stereo
/// perception cannot read, does not hide an E/Z change in the edited molecule.
#[test]
fn an_unreadable_fragment_elsewhere_does_not_hide_an_e_z_change() {
    let mut at = vec![
        ("C", [0., 0., 0.], Point::new(30., 0.)),
        ("C", [1.34, 0., 0.], Point::new(60., 0.)),
        ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
        ("H", [-0.55, -0.93, 0.], Point::new(15., -26.)),
        ("H", [-0.55, 0.93, 0.], Point::new(15., 26.)),
        ("C", [10., 0., 0.], Point::new(200., 0.)),
    ];
    let arms = [
        [1.35, 0., 0.],
        [-1.35, 0., 0.],
        [0., 1.35, 0.],
        [0., -1.35, 0.],
        [0., 0., 1.35],
    ];
    for (i, [x, y, z]) in arms.into_iter().enumerate() {
        at.push((
            "F",
            [10. + x, y, z],
            Point::new(200. + 20. * x, 20. * y + i as f32),
        ));
    }
    let mut bonds = vec![(0, 3), (0, 4), (0, 1), (1, 2)];
    bonds.extend((6..11).map(|f| (5, f)));
    let (mut before, ids) = file_model(&at, &bonds);
    set_order(&mut before, [ids[0], ids[1]], 2);
    let mut doc = before.clone();
    doc.atom_mut(ids[3]).unwrap().element = "Cl".into();
    commit(&mut doc, before.clone());
    assert!(
        doc.models.is_empty(),
        "the chlorine is drawn beside the methyl"
    );
}

#[test]
fn crystal_presentation_edits_keep_the_cell_without_relaxing_stereo_sources() {
    for (order, display) in [(1, "plain"), (2, "dashed"), (2, "bold")] {
        let (mut before, [na, cl]) = crystal();
        before.add_bond(na, cl, order, "plain");
        let mut doc = before.clone();
        doc.bonds[0].display = display.into();
        doc.bonds[0].color = crate::palette::Color::Custom([30, 80, 140]);
        doc.atom_mut(na).unwrap().depth += 5.;
        doc.atom_mut(na).unwrap().position.x += 5.;
        commit(&mut doc, before.clone());
        assert_eq!(doc.models, before.models, "{order}/{display}");
    }
}

#[test]
fn import_notes_are_optional_and_bounded_provenance() {
    let (mut doc, [na, _]) = crystal();
    let original = doc.file_json().unwrap();
    let value: serde_json::Value = serde_json::from_slice(&original).unwrap();
    assert!(value["models"][0].get("notes").is_none());
    assert!(
        Document::from_json(&original).unwrap().models[0]
            .notes
            .is_empty()
    );
    doc.models[0].notes =
        vec!["First alternative kept; 10 alternative site records left out".into()];
    assert_eq!(crystal::import_notes(&doc, &[na]), doc.models[0].notes);
    assert!(crystal::import_notes(&doc, &[999]).is_empty());
    let saved = doc.file_json().unwrap();
    assert_eq!(
        Document::from_json(&saved).unwrap().models[0].notes,
        doc.models[0].notes
    );
    for notes in [
        vec!["x".repeat(513)],
        vec!["x".into(); 17],
        vec!["  ".into()],
        vec!["line\ncontrol".into()],
    ] {
        doc.models[0].notes = notes;
        assert!(validate(&doc).is_err());
    }
}

/// Opening a ring two bonds from its double bond gives that bond E/Z: here
/// the file geometry has it trans and the drawn hexagon cis.
#[test]
fn opening_a_ring_far_from_its_double_bond_checks_its_new_e_z() {
    let (before, ids) = file_model(
        &[
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.34, 0., 0.], Point::new(60., 0.)),
            ("C", [2.04, -1.2, 0.], Point::new(75., 26.)),
            ("C", [3.5, -1.2, 0.], Point::new(60., 52.)),
            ("C", [-1.5, 2.4, 0.], Point::new(30., 52.)),
            ("C", [-0.7, 1.2, 0.], Point::new(15., 26.)),
        ],
        &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 0)],
    );
    let mut before = before;
    set_order(&mut before, [ids[0], ids[1]], 2);
    let mut doc = before.clone();
    doc.bonds.retain(|b| (b.a, b.b) != (ids[3], ids[4]));
    commit(&mut doc, before.clone());
    assert!(doc.models.is_empty(), "drawn cis, trans in the file");
}

/// An alkene with two ethyls on one carbon, the methyl on the other drawn
/// beside the first ethyl (`swap`: beside the second). Fluorinating the
/// second ethyl's methyl gives the alkene E/Z, which the geometry must keep.
fn diethyl_alkene(swap: bool) -> (Document, Vec<u64>) {
    let side = |y: f32| if swap { -y } else { y };
    let (mut doc, ids) = file_model(
        &[
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.34, 0., 0.], Point::new(60., 0.)),
            ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
            ("C", [-0.7, 1.2, 0.], Point::new(15., side(-26.))),
            ("C", [-2.2, 1.2, 0.], Point::new(0., side(-26.))),
            ("C", [-0.7, -1.2, 0.], Point::new(15., side(26.))),
            ("C", [-2.2, -1.2, 0.], Point::new(0., side(26.))),
            ("H", [-2.6, -2.2, 0.], Point::new(-10., side(40.))),
            ("H", [-2.6, -0.7, 0.9], Point::new(-15., side(20.))),
            ("H", [-2.6, -0.7, -0.9], Point::new(-10., side(12.))),
        ],
        &[
            (0, 1),
            (1, 2),
            (0, 3),
            (3, 4),
            (0, 5),
            (5, 6),
            (6, 7),
            (6, 8),
            (6, 9),
        ],
    );
    set_order(&mut doc, [ids[0], ids[1]], 2);
    (doc, ids)
}

#[test]
fn a_new_e_z_far_from_the_edit_must_match_the_geometry() {
    for (swap, kept) in [(false, true), (true, false)] {
        let (before, ids) = diethyl_alkene(swap);
        let mut doc = before.clone();
        doc.atom_mut(ids[7]).unwrap().element = "F".into();
        commit(&mut doc, before.clone());
        assert_eq!(doc.models.len(), usize::from(kept), "swapped: {swap}");
    }
}

/// A trans-but-2-ene drawn as in its file, bonded to a carbon with five
/// fluorines (`oxo`: four, and a double-bonded oxygen) that no perception
/// can read.
fn butene_with_overvalent_carbon(oxo: bool) -> (Document, Vec<u64>) {
    let mut at = vec![
        ("C", [0., 0., 0.], Point::new(30., 0.)),
        ("C", [1.34, 0., 0.], Point::new(60., 0.)),
        ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
        ("C", [-0.7, -1.2, 0.], Point::new(15., 26.)),
        ("C", [-0.7, -2.7, 0.], Point::new(15., 56.)),
    ];
    let arms = [
        [1.35, 0., 0.],
        [-1.35, 0., 0.],
        [0., 1.35, 0.],
        [0., 0., 1.35],
        [0., 0., -1.35],
    ];
    for (i, [x, y, z]) in arms.into_iter().enumerate() {
        let element = if oxo && i == 4 { "O" } else { "F" };
        at.push((
            element,
            [-0.7 + x, -2.7 - y, z],
            Point::new(15. + 20. * x, 56. + 20. * y + i as f32),
        ));
    }
    let mut bonds = vec![(0, 1), (1, 2), (0, 3), (3, 4)];
    bonds.extend((5..10).map(|f| (4, f)));
    let (mut doc, ids) = file_model(&at, &bonds);
    set_order(&mut doc, [ids[0], ids[1]], 2);
    if oxo {
        set_order(&mut doc, [ids[4], ids[9]], 2);
    }
    (doc, ids)
}

/// Detaching the unreadable carbon leaves a readable butene: its matching
/// E/Z keeps the model, and the carbon, without a double bond, needs no
/// check.
#[test]
fn a_detached_unreadable_fragment_does_not_drop_the_model() {
    let (before, ids) = butene_with_overvalent_carbon(false);
    let mut doc = before.clone();
    doc.bonds.retain(|b| (b.a, b.b) != (ids[3], ids[4]));
    commit(&mut doc, before.clone());
    assert_eq!(doc.models.len(), 1);
    assert!(doc.models[0].notes.is_empty());
}

/// An edited molecule the perception cannot read, beside one whose E/Z
/// matches, keeps the model and says its E/Z went unchecked.
#[test]
fn an_unreadable_edited_molecule_keeps_the_model_with_a_warning() {
    let (before, ids) = butene_with_overvalent_carbon(true);
    let mut doc = before.clone();
    doc.bonds.retain(|b| (b.a, b.b) != (ids[3], ids[4]));
    commit(&mut doc, before.clone());
    assert_eq!(doc.models.len(), 1);
    assert_eq!(doc.models[0].notes, [EZ_UNREAD_NOTE]);
}

/// A cis-2-butene file drawn cis, with the bond axis along x.
fn cis_butene() -> (Document, Vec<u64>) {
    let (mut doc, ids) = file_model(
        &[
            ("C", [-0.7, 1.2, 0.], Point::new(15., -26.)),
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.34, 0., 0.], Point::new(60., 0.)),
            ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
        ],
        &[(0, 1), (1, 2), (2, 3)],
    );
    set_order(&mut doc, [ids[1], ids[2]], 2);
    (doc, ids)
}

/// Dragging one methyl across the double bond draws the trans isomer, an
/// edit the cis file geometry no longer matches. Moving the whole molecule
/// keeps the model.
#[test]
fn dragging_a_substituent_across_a_double_bond_checks_its_e_z() {
    let (before, ids) = cis_butene();
    let mut moved = before.clone();
    moved.translate(&ids, 15., 5.);
    commit(&mut moved, before.clone());
    assert_eq!(moved.models.len(), 1, "the molecule moved");
    let mut doc = before.clone();
    doc.translate(&[ids[3]], 0., 52.);
    commit(&mut doc, before);
    assert!(doc.models.is_empty(), "drawn trans, cis in the file");
}

/// Once an edited molecule reads again, or no longer holds a double bond,
/// the "not checked" note goes.
#[test]
fn a_later_check_clears_the_e_z_note() {
    let (before, ids) = butene_with_overvalent_carbon(true);
    let mut doc = before.clone();
    doc.bonds.retain(|b| (b.a, b.b) != (ids[3], ids[4]));
    commit(&mut doc, before);
    assert_eq!(doc.models[0].notes, [EZ_UNREAD_NOTE]);
    let before = doc.clone();
    set_order(&mut doc, [ids[4], ids[9]], 1);
    commit(&mut doc, before);
    assert_eq!(doc.models.len(), 1);
    assert!(doc.models[0].notes.is_empty(), "{:?}", doc.models[0].notes);
}

/// A substituent on the double bond's axis in the file gives no dihedral:
/// its E/Z is not checked, which the note says.
#[test]
fn a_substituent_on_the_bond_axis_leaves_e_z_unchecked() {
    let (before, ids) = file_model(
        &[
            ("C", [-1.5, 0., 0.], Point::new(15., -26.)),
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.34, 0., 0.], Point::new(60., 0.)),
            ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
        ],
        &[(0, 1), (1, 2), (2, 3)],
    );
    let mut before = before;
    set_order(&mut before, [ids[1], ids[2]], 2);
    let mut doc = before.clone();
    doc.atom_mut(ids[0]).unwrap().element = "N".into();
    commit(&mut doc, before);
    assert_eq!(doc.models.len(), 1);
    assert_eq!(doc.models[0].notes, [EZ_UNREAD_NOTE]);
}

/// A diene whose first double bond has a substituent on its axis: a drag
/// across the second, readable one still drops the model, since a definite
/// mismatch outweighs a bond that can't be read.
#[test]
fn a_mismatch_beside_an_unreadable_double_bond_drops_the_model() {
    let (before, ids) = file_model(
        &[
            ("C", [-1.5, 0., 0.], Point::new(15., -26.)),
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.34, 0., 0.], Point::new(60., 0.)),
            ("C", [2.04, 1.2, 0.], Point::new(75., -26.)),
            ("C", [3.38, 1.2, 0.], Point::new(105., -26.)),
            ("C", [4.08, 0., 0.], Point::new(120., 0.)),
        ],
        &[(0, 1), (1, 2), (2, 3), (3, 4), (4, 5)],
    );
    let mut before = before;
    set_order(&mut before, [ids[1], ids[2]], 2);
    set_order(&mut before, [ids[3], ids[4]], 2);
    let mut doc = before.clone();
    doc.translate(&[ids[5]], 0., -52.);
    commit(&mut doc, before);
    assert!(
        doc.models.is_empty(),
        "drawn trans at C3=C4, cis in the file"
    );
}

/// A substituent on the axis to f32 precision, as an importer stores it,
/// leaves E/Z unchecked instead of reading a ~104° dihedral.
#[test]
fn a_rounded_on_axis_substituent_leaves_e_z_unchecked() {
    let (before, ids) = file_model(
        &[
            ("C", [-1.32, -0.66, -0.22], Point::new(15., -26.)),
            ("C", [0., 0., 0.], Point::new(30., 0.)),
            ("C", [1.2, 0.6, 0.2], Point::new(60., 0.)),
            ("C", [1.9, 1.7, 0.2], Point::new(75., -26.)),
        ],
        &[(0, 1), (1, 2), (2, 3)],
    );
    let mut before = before;
    set_order(&mut before, [ids[1], ids[2]], 2);
    let mut doc = before.clone();
    doc.atom_mut(ids[0]).unwrap().element = "N".into();
    commit(&mut doc, before);
    assert_eq!(doc.models.len(), 1);
    assert_eq!(doc.models[0].notes, [EZ_UNREAD_NOTE]);
}

/// An edit in one file model leaves another model's E/Z alone.
#[test]
fn an_edit_checks_only_its_own_model() {
    let (mut before, ids) = butene_with_overvalent_carbon(true);
    let (other, _) = cis_butene();
    let offset = before.atoms.iter().map(|a| a.id).max().unwrap();
    let mut other = other;
    for atom in &mut other.atoms {
        atom.id += offset;
    }
    for bond in &mut other.bonds {
        bond.a += offset;
        bond.b += offset;
    }
    let mut model = other.models.remove(0);
    for atom in &mut model.atoms {
        atom.id += offset;
    }
    model.linked_atoms = model.linked_atoms.iter().map(|id| id + offset).collect();
    before.atoms.extend(other.atoms);
    before.bonds.extend(other.bonds);
    before.models.push(model);
    let mut doc = before.clone();
    doc.bonds.retain(|b| (b.a, b.b) != (ids[3], ids[4]));
    commit(&mut doc, before);
    assert_eq!(doc.models.len(), 2);
    assert_eq!(doc.models[0].notes, [EZ_UNREAD_NOTE]);
    assert!(doc.models[1].notes.is_empty(), "{:?}", doc.models[1].notes);
}

/// A saved conformer keeps every bond a stick, however long: only an
/// opened file's geometry draws a bond it does not hold as dashed.
#[test]
fn a_saved_conformer_draws_a_long_bond_as_a_stick() {
    let (mut doc, [c, _, cl]) = saddle_file();
    doc.add_bond(c, cl, 1, "plain");
    let mut conformer = doc.models[0].clone();
    conformer.file_geometry = false;
    assert!(conformer.generated.is_none() && conformer.cell.is_none());
    assert!(
        !doc.models[0].loose_bonds(&doc).is_empty(),
        "C–Cl at 2.39 Å"
    );
    assert!(conformer.loose_bonds(&doc).is_empty());
}
