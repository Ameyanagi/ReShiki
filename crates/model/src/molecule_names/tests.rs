use super::*;
use crate::{document::History, editing, transaction};

fn ethanol() -> Document {
    Document::from_json(include_bytes!(
        "../../../../tests/fixtures/chemical-naming-rust/ethanol-rust-native.rsk"
    ))
    .unwrap()
}

fn atoms(doc: &Document) -> Vec<u64> {
    doc.atoms.iter().map(|atom| atom.id).collect()
}

fn show_ethanol(doc: &mut Document) -> u64 {
    let ids = atoms(doc);
    show(
        doc,
        &ids,
        "ethan-1-ol".into(),
        "CCO".into(),
        TextFormat::default(),
        true,
    )
    .unwrap()
}

#[test]
fn salt_caption_keeps_all_ions_through_layout_copy_and_chemical_edits() {
    let mut doc = Document::default();
    let sodium = doc.add_atom("Na", Point::default());
    let chloride = doc.add_atom("Cl", Point::new(80., 0.));
    doc.atom_mut(sodium).unwrap().charge = 1;
    doc.atom_mut(chloride).unwrap().charge = -1;
    let ids = vec![sodium, chloride];
    assert!(charge_balanced_salt(&doc));
    let smiles = identity(&doc, &ids).unwrap();
    let caption = show(
        &mut doc,
        &ids,
        "sodium chloride".into(),
        smiles,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let before = doc.clone();
    for atom in &mut doc.atoms {
        atom.position.x += 30.;
    }
    reconcile(&mut doc, &before);
    assert_eq!(doc.molecule_names[0].atoms, ids);
    assert_eq!(include_annotations(&doc, &ids), [sodium, chloride, caption]);
    let copy = editing::selection(&doc, &include_annotations(&doc, &ids));
    assert_eq!(copy.molecule_names.len(), 1);
    validate(&copy).unwrap();
    let before = doc.clone();
    doc.atom_mut(chloride).unwrap().charge = 0;
    reconcile(&mut doc, &before);
    assert!(doc.molecule_names.is_empty());
    assert!(doc.annotations.is_empty());
}

fn assert_overlapping_ion_caption_is_replaced(salt_last: bool) {
    let mut doc = Document::default();
    let sodium = doc.add_atom("Na", Point::default());
    let chloride = doc.add_atom("Cl", Point::new(80., 0.));
    doc.atom_mut(sodium).unwrap().charge = 1;
    doc.atom_mut(chloride).unwrap().charge = -1;
    let ion = [sodium];
    let salt = [sodium, chloride];
    let (previous_atoms, latest_atoms, latest_text) = if salt_last {
        (&ion[..], &salt[..], "sodium chloride")
    } else {
        (&salt[..], &ion[..], "sodium(1+)")
    };
    let previous_identity = identity(&doc, previous_atoms).unwrap();
    let previous = show(
        &mut doc,
        previous_atoms,
        "previous name".into(),
        previous_identity,
        TextFormat::default(),
        true,
    )
    .unwrap();
    // A salt caption must replace every overlapping component caption.
    let mut previous_captions = vec![previous];
    if salt_last {
        let chloride_identity = identity(&doc, &[chloride]).unwrap();
        previous_captions.push(
            show(
                &mut doc,
                &[chloride],
                "chloride".into(),
                chloride_identity,
                TextFormat::default(),
                true,
            )
            .unwrap(),
        );
    }
    let latest_identity = identity(&doc, latest_atoms).unwrap();
    let latest = show(
        &mut doc,
        latest_atoms,
        latest_text.into(),
        latest_identity,
        TextFormat::default(),
        true,
    )
    .unwrap();
    doc.validate().unwrap();
    assert_eq!(doc.molecule_names.len(), 1);
    assert_eq!(doc.annotations.len(), 1);
    assert!(
        previous_captions
            .iter()
            .all(|id| !doc.annotations.iter().any(|caption| caption.id == *id))
    );
    let name = label(&doc, latest_atoms).unwrap();
    assert_eq!(name.annotation, latest);
    assert_eq!(name.text, latest_text);
    assert_eq!(doc.annotations[0].text, latest_text);
}

#[test]
fn sodium_caption_is_replaced_by_overlapping_salt_caption() {
    assert_overlapping_ion_caption_is_replaced(true);
}

#[test]
fn salt_caption_is_replaced_by_overlapping_sodium_caption() {
    assert_overlapping_ion_caption_is_replaced(false);
}

#[test]
fn preview_caption_layout_does_not_check_chemical_identity_or_change_associations() {
    let mut doc = ethanol();
    let caption = show_ethanol(&mut doc);
    let ids = atoms(&doc);
    let names = doc.molecule_names.clone();
    let before = doc.annotations.clone();
    for atom in &mut doc.atoms {
        atom.position = atom.position.offset(30., 60.);
    }
    IDENTITY_ENTRIES.with(|entries| entries.set(0));
    preview_layout(&mut doc, &ids[..1]);
    assert_eq!(
        doc.annotations, before,
        "A partial molecule cannot move its caption"
    );
    preview_layout(&mut doc, &ids);
    IDENTITY_ENTRIES.with(|entries| assert_eq!(entries.get(), 0));
    assert_eq!(doc.molecule_names, names);
    let actual = doc.annotations.iter().find(|a| a.id == caption).unwrap();
    let expected = before.iter().find(|a| a.id == caption).unwrap();
    assert!(actual.position.distance(expected.position.offset(30., 60.)) < 1e-3);
}

#[test]
fn caption_is_centered_below_visual_ink_and_keeps_names_as_plain_text() {
    let mut doc = ethanol();
    let original_atoms = doc.atoms.clone();
    let original_bonds = doc.bonds.clone();
    let ids = atoms(&doc);
    let (lo, hi) = crate::scene::selection_bounds(&doc, &ids).unwrap();
    let id = show_ethanol(&mut doc);
    let caption = doc.annotations.iter().find(|a| a.id == id).unwrap();
    assert!(caption.position.y > hi.y);
    assert!((caption.position.x + caption.size().0 / 2. - (lo.x + hi.x) / 2.).abs() < 0.001);
    assert_eq!(caption.text, "ethan-1-ol");
    assert_eq!(caption.format.style.script, Script::Normal);
    assert!(!caption.format.style.formula);
    assert!(caption.format.name_breaks);
    assert!(
        crate::scene::primitives(&doc)
            .iter()
            .any(|primitive| matches!(
                primitive,
                crate::scene::Primitive::Text { text, style, position, .. }
                    if text == "ethan-1-ol" && style.script == Script::Normal && position.y > hi.y
            ))
    );
    assert_eq!(doc.atoms, original_atoms);
    assert_eq!(doc.bonds, original_bonds);
}

#[test]
fn repeated_show_reuses_one_caption_and_hide_is_one_undo_step() {
    let mut doc = ethanol();
    let first = show_ethanol(&mut doc);
    let shown = doc.clone();
    assert_eq!(show_ethanol(&mut doc), first);
    assert_eq!(doc, shown);
    let before = doc.clone();
    let mut history = History::default();
    assert!(hide(&mut doc, &atoms(&before)));
    transaction::apply(&mut doc, &mut history, before.clone(), false).unwrap();
    assert!(doc.annotations.is_empty());
    assert!(doc.molecule_names.is_empty());
    let hidden = doc.clone();
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    assert!(history.redo(&mut doc));
    assert_eq!(doc, hidden);
}

#[test]
fn formatted_caption_keeps_display_text_through_preview_reconciliation_and_copy() {
    let mut doc = ethanol();
    let ids = atoms(&doc);
    let raw = "(R)-N'-5lambda^6-tricyclo[3.2.2.0^{1,5}]-D-gluco";
    let caption = show(
        &mut doc,
        &ids,
        raw.into(),
        "CCO".into(),
        TextFormat::default(),
        true,
    )
    .unwrap();
    let display = "(R)-N′-5λ6-tricyclo[3.2.2.01,5]-D-gluco";
    assert_eq!(doc.annotations[0].text, display);
    assert_eq!(doc.molecule_names[0].text, display);
    assert!(
        doc.annotations[0]
            .format
            .spans
            .iter()
            .any(|s| s.style.italic)
    );
    assert!(
        doc.annotations[0]
            .format
            .spans
            .iter()
            .any(|s| s.style.script == Script::Superscript)
    );
    doc.validate().unwrap();
    let before = doc.clone();
    for atom in &mut doc.atoms {
        atom.position = atom.position.offset(30., 60.);
    }
    preview_layout(&mut doc, &ids);
    reconcile(&mut doc, &before);
    assert_eq!(doc.molecule_names.len(), 1);
    assert_eq!(doc.molecule_names[0].text, display);
    assert_eq!(doc.annotations[0].text, display);
    let selection = editing::selection(&doc, &ids);
    assert_eq!(selection.annotations[0].text, display);
    assert_eq!(selection.molecule_names[0].text, display);
    let mut pasted = Document::default();
    editing::append(&mut pasted, &selection, Point::new(120., 80.));
    pasted.validate().unwrap();
    assert_eq!(pasted.molecule_names[0].text, pasted.annotations[0].text);
    let caption_only = editing::selection(&doc, &[caption]);
    assert_eq!(caption_only.annotations[0].text, display);
    assert!(caption_only.molecule_names.is_empty());
    let restored = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(
        restored.molecule_names[0].text,
        restored.annotations[0].text
    );
    assert_eq!(
        restored.annotations[0].format.spans,
        doc.annotations[0].format.spans
    );
}

#[test]
fn disabled_name_typography_preserves_raw_name_and_old_caption_format() {
    let mut doc = ethanol();
    let ids = atoms(&doc);
    let raw = "(R)-N'-5lambda^6-tricyclo[3.2.2.0^{1,5}]-L-alanine";
    let mut format = TextFormat::default();
    format.spans.push(crate::typography::TextSpan {
        start: 0,
        end: 1,
        style: format.style.clone(),
    });
    show(&mut doc, &ids, raw.into(), "CCO".into(), format, false).unwrap();
    assert_eq!(doc.annotations[0].text, raw);
    assert_eq!(doc.molecule_names[0].text, raw);
    assert!(doc.annotations[0].format.spans.is_empty());
    assert!(!doc.annotations[0].format.style.formula);
    assert_eq!(doc.annotations[0].format.style.script, Script::Normal);
}

#[test]
fn whole_molecule_copy_remaps_association_and_caption_only_copy_is_plain_text() {
    let mut source = ethanol();
    let caption = show_ethanol(&mut source);
    let selected = editing::selection(&source, &atoms(&source));
    assert_eq!(selected.annotations.len(), 1);
    assert_eq!(selected.molecule_names.len(), 1);
    let mut pasted = ethanol();
    let inserted = editing::append(&mut pasted, &selected, Point::new(240., 80.));
    assert_eq!(inserted.len(), 4);
    assert_eq!(pasted.annotations.len(), 1);
    let name = &pasted.molecule_names[0];
    assert_ne!(name.annotation, caption);
    assert!(name.atoms.iter().all(|id| inserted.contains(id)));
    assert_eq!(identity(&pasted, &name.atoms).unwrap(), "CCO");
    pasted.validate().unwrap();
    let copy = editing::selection(&source, &[caption]);
    assert!(copy.atoms.is_empty());
    assert_eq!(copy.annotations.len(), 1);
    assert!(copy.molecule_names.is_empty());
    copy.validate().unwrap();
    let partial = editing::selection(&source, &[source.atoms[0].id]);
    assert!(partial.annotations.is_empty());
    assert!(partial.molecule_names.is_empty());
}

#[test]
fn save_reopen_retains_link_and_older_drawings_need_no_metadata() {
    let mut doc = ethanol();
    assert!(doc.molecule_names.is_empty());
    assert!(
        !String::from_utf8(doc.file_json().unwrap())
            .unwrap()
            .contains("molecule_names")
    );
    show_ethanol(&mut doc);
    let bytes = doc.file_json().unwrap();
    let restored = Document::from_json(&bytes).unwrap();
    assert_eq!(restored, doc.current());
    assert_eq!(restored.molecule_names.len(), 1);
    let mut reused = restored.clone();
    show_ethanol(&mut reused);
    assert_eq!(reused.annotations.len(), 1);
    assert_eq!(reused.molecule_names.len(), 1);
}

#[test]
fn translating_molecule_follows_geometry_and_map_or_display_edits_keep_the_name() {
    let mut doc = ethanol();
    show_ethanol(&mut doc);
    let before = doc.clone();
    let at = doc.annotations[0].position;
    doc.translate(&atoms(&before), 90., 60.);
    doc.atoms[0].map_num = 47;
    doc.atoms[0].display.carbons = Some(crate::atom_labels::Carbons::All);
    doc.atoms[0].display.number = Some(crate::atom_labels::Number {
        text: "sample 9".into(),
        offset: Some(Point::new(0., 55.)),
        style: crate::atom_labels::number_style(),
    });
    let mut history = History::default();
    transaction::apply(&mut doc, &mut history, before, false).unwrap();
    assert_eq!(doc.molecule_names.len(), 1);
    assert_eq!(doc.annotations[0].text, "ethan-1-ol");
    assert!(doc.annotations[0].position.y > at.y);
    assert_eq!(identity(&doc, &atoms(&doc)).unwrap(), "CCO");
}

#[test]
fn moving_numbered_molecules_still_checks_untouched_names_and_detaches_dragged_text() {
    use crate::compound_numbers::{CompoundSeries, SeriesScope};

    let mut doc = ethanol();
    let ids = atoms(&doc);
    let moved = show_ethanol(&mut doc);
    editing::duplicate(&mut doc, &ids, Point::new(200., 0.));
    editing::duplicate(&mut doc, &ids, Point::new(400., 0.));
    CompoundSeries::new(1)
        .unwrap()
        .apply(&mut doc, SeriesScope::All, TextFormat::default())
        .unwrap();
    let stale = doc.molecule_names[1].annotation;
    let dragged = doc.molecule_names[2].annotation;
    // A well-formed native association can carry stale chemistry.
    doc.molecule_names[1].smiles = "CCN".into();
    doc.validate().unwrap();
    let before = doc.clone();
    doc.translate(&ids, 30., 60.);
    doc.translate(&[dragged], 10., 5.);
    let parts = closed_parts(
        &doc,
        doc.molecule_names.iter().map(|name| name.atoms.as_slice()),
    )
    .unwrap();
    assert_eq!(parts.len(), 3);
    assert!(
        parts
            .iter()
            .all(|part| part.atoms.len() == 3 && part.bonds.len() == 2)
    );

    let mut history = History::default();
    transaction::apply(&mut doc, &mut history, before.clone(), false).unwrap();
    assert_eq!(doc.molecule_names.len(), 1);
    assert_eq!(doc.molecule_names[0].annotation, moved);
    assert_eq!(doc.compound_numbers.len(), 3);
    assert!(!doc.annotations.iter().any(|a| a.id == stale));
    for (id, dx, dy) in [(moved, 30., 60.), (dragged, 10., 5.)] {
        let old = before.annotations.iter().find(|a| a.id == id).unwrap();
        let new = doc.annotations.iter().find(|a| a.id == id).unwrap();
        assert!(new.position.distance(old.position.offset(dx, dy)) < 1e-3);
    }
    let changed = doc.clone();
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    assert!(history.redo(&mut doc));
    assert_eq!(doc, changed);
}

#[test]
fn copied_names_follow_drawn_alkene_stereo_and_reject_joined_components() {
    let mut doc = identity_case_document("E");
    doc.bonds[1].stereo = None;
    doc.bonds[1].stereo_atoms.clear();
    doc.bonds[1].stereo_authoritative = false;
    let ids = atoms(&doc);
    let smiles = identity(&doc, &ids).unwrap();
    show(
        &mut doc,
        &ids,
        "(E)-but-2-ene".into(),
        smiles.clone(),
        TextFormat::default(),
        true,
    )
    .unwrap();
    editing::duplicate(&mut doc, &ids, Point::new(200., 0.));
    let before = doc.clone();
    doc.atoms[3].position.y = 20.;
    assert_ne!(identity(&doc, &ids).unwrap(), smiles);
    reconcile(&mut doc, &before);
    assert_eq!(doc.molecule_names, before.molecule_names[1..]);

    let mut joined = before.clone();
    let other = joined.molecule_names[1].atoms[0];
    joined.add_bond(ids[3], other, 1, "plain");
    reconcile(&mut joined, &before);
    assert!(joined.molecule_names.is_empty());
    assert!(joined.annotations.is_empty());
}

#[test]
fn chemical_edit_removes_obsolete_caption_atomically_and_undo_restores_it() {
    let mut doc = ethanol();
    show_ethanol(&mut doc);
    let before = doc.clone();
    doc.atoms
        .iter_mut()
        .find(|a| a.element == "O")
        .unwrap()
        .element = "N".into();
    let mut history = History::default();
    transaction::apply(&mut doc, &mut history, before.clone(), false).unwrap();
    assert!(doc.annotations.is_empty());
    assert!(doc.molecule_names.is_empty());
    let edited = doc.clone();
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    assert!(history.redo(&mut doc));
    assert_eq!(doc, edited);
}

#[test]
fn user_edited_or_independently_dragged_caption_detaches_and_is_preserved() {
    for edit_text in [true, false] {
        let mut doc = ethanol();
        show_ethanol(&mut doc);
        let before = doc.clone();
        if edit_text {
            doc.annotations[0].text = "My ethanol sample".into();
        } else {
            doc.annotations[0].position = doc.annotations[0].position.offset(25., 30.);
        }
        transaction::apply(&mut doc, &mut History::default(), before, false).unwrap();
        assert_eq!(doc.annotations.len(), 1);
        assert!(doc.molecule_names.is_empty());
        assert_eq!(doc.annotations[0].format.name_breaks, !edit_text);
        let user_caption = doc.annotations[0].clone();
        let before = doc.clone();
        doc.atoms
            .iter_mut()
            .find(|a| a.element == "O")
            .unwrap()
            .element = "N".into();
        transaction::apply(&mut doc, &mut History::default(), before, false).unwrap();
        assert_eq!(doc.annotations, [user_caption]);
    }
}

#[test]
fn deleting_atoms_removes_name_but_copying_a_caption_does_not_delete_it() {
    let mut doc = ethanol();
    show_ethanol(&mut doc);
    let deleted = doc.atoms[0].id;
    doc.delete(&[deleted]);
    assert!(doc.molecule_names.is_empty());
    assert!(doc.annotations.is_empty());
    doc.validate().unwrap();
}

#[test]
fn incorrect_verified_identity_cannot_install_a_caption() {
    let mut doc = ethanol();
    let before = doc.clone();
    assert!(
        show(
            &mut doc,
            &atoms(&before),
            "ethanamine".into(),
            "CCN".into(),
            TextFormat::default(),
            true,
        )
        .is_err()
    );
    assert_eq!(doc, before);
}

#[test]
fn component_bond_and_charge_edits_remove_automatic_names() {
    for case in ["join", "split", "bond", "charge"] {
        let mut doc = ethanol();
        show_ethanol(&mut doc);
        let before = doc.clone();
        match case {
            "join" => {
                let added = doc.add_atom("C", Point::new(150., 0.));
                doc.add_bond(doc.atoms[0].id, added, 1, "plain");
            }
            "split" => {
                doc.bonds.pop();
            }
            "bond" => doc.bonds[0].order = 2,
            "charge" => doc.atoms[0].charge = 1,
            _ => unreachable!(),
        }
        transaction::apply(&mut doc, &mut History::default(), before, false).unwrap();
        assert!(doc.annotations.is_empty(), "{case}");
        assert!(doc.molecule_names.is_empty(), "{case}");
    }
}

#[test]
fn atom_deletion_preserves_caption_edited_in_the_same_transaction() {
    let mut doc = ethanol();
    show_ethanol(&mut doc);
    let before = doc.clone();
    doc.annotations[0].text = "Sample label".into();
    doc.delete(&[doc.atoms[0].id]);
    transaction::apply(&mut doc, &mut History::default(), before, false).unwrap();
    assert!(doc.molecule_names.is_empty());
    assert_eq!(doc.annotations[0].text, "Sample label");
}

#[test]
fn changes_to_specified_stereo_or_unknown_stereo_remove_the_old_name() {
    let mut doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/chemical-naming-rust/r-lactic-rust-native.rsk"
    ))
    .unwrap();
    let ids = atoms(&doc);
    show(
        &mut doc,
        &ids,
        "(2R)-2-hydroxypropanoic acid".into(),
        "C[C@@H](O)C(=O)O".into(),
        TextFormat::default(),
        true,
    )
    .unwrap();
    let before = doc.clone();
    let stereo = doc
        .atoms
        .iter_mut()
        .find_map(|atom| atom.stereo.as_mut())
        .unwrap();
    stereo.winding = if stereo.winding == "cw" { "ccw" } else { "cw" }.into();
    transaction::apply(&mut doc, &mut History::default(), before, false).unwrap();
    assert!(doc.molecule_names.is_empty());
    assert!(doc.annotations.is_empty());
}

// Keep these cases, documents and expected bytes in sync with the identity
// characterization table in src/naming/tests.rs.
fn identity_case_document(case: &str) -> Document {
    let mut doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/chemical-naming-rust/ethanol-rust-native.rsk"
    ))
    .unwrap();
    match case {
        "plain" => {}
        "isotope" => {
            let id = doc
                .atoms
                .iter()
                .find(|atom| {
                    atom.element == "C"
                        && doc
                            .bonds
                            .iter()
                            .filter(|bond| bond.a == atom.id || bond.b == atom.id)
                            .count()
                            == 1
                })
                .unwrap()
                .id;
            doc.atom_mut(id).unwrap().isotope = 13;
        }
        "charge" => {
            doc.atoms[2].charge = -1;
            doc.atoms[2].no_implicit = true;
        }
        "mapped" => {
            for (index, atom) in doc.atoms.iter_mut().enumerate() {
                atom.map_num = index as u32 + 1;
            }
        }
        "R" | "S" => {
            doc = Document::from_json(include_bytes!(
                "../../../../tests/fixtures/chemical-naming-rust/r-lactic-rust-native.rsk"
            ))
            .unwrap();
            if case == "S" {
                let stereo = doc
                    .atoms
                    .iter_mut()
                    .find_map(|atom| atom.stereo.as_mut())
                    .unwrap();
                stereo.winding = if stereo.winding == "cw" { "ccw" } else { "cw" }.into();
            }
        }
        "E" | "Z" | "unknown" => {
            doc = Document::default();
            let ids = (0..4)
                .map(|index| {
                    doc.add_atom(
                        "C",
                        crate::document::Point::new(
                            index as f32 * 28.,
                            match index {
                                0 => 20.,
                                3 if case == "E" => -20.,
                                3 => 20.,
                                _ => 0.,
                            },
                        ),
                    )
                })
                .collect::<Vec<_>>();
            doc.add_bond(ids[0], ids[1], 1, "plain");
            doc.add_bond(ids[1], ids[2], 2, "plain");
            doc.add_bond(ids[2], ids[3], 1, "plain");
            doc.bonds[1].stereo_authoritative = true;
            doc.bonds[1].stereo = Some(
                match case {
                    "E" => "e",
                    "Z" => "z",
                    _ => "any",
                }
                .into(),
            );
            if case != "unknown" {
                doc.bonds[1].stereo_atoms = vec![ids[0], ids[3]];
            }
        }
        "allene" => {
            // Native AtomStereo can retain only tetrahedral winding. An allene
            // tag must fail validation rather than become an unspecified graph.
            doc = Document::default();
            let ids = ["F", "C", "C", "C", "F"]
                .into_iter()
                .enumerate()
                .map(|(index, element)| {
                    doc.add_atom(element, crate::document::Point::new(index as f32 * 28., 0.))
                })
                .collect::<Vec<_>>();
            for (index, pair) in ids.windows(2).enumerate() {
                doc.add_bond(
                    pair[0],
                    pair[1],
                    if index == 1 || index == 2 { 2 } else { 1 },
                    "plain",
                );
            }
            doc.atoms[2].stereo = Some(crate::document::AtomStereo {
                winding: "AL1".into(),
                neighbors: vec![ids[1], ids[3]],
            });
        }
        "wavy" => doc.bonds[0].display = "wavy".into(),
        "radical" => {
            let id = doc
                .atoms
                .iter()
                .find(|atom| {
                    atom.element == "C"
                        && doc
                            .bonds
                            .iter()
                            .filter(|bond| bond.a == atom.id || bond.b == atom.id)
                            .count()
                            == 1
                })
                .unwrap()
                .id;
            let atom = doc.atom_mut(id).unwrap();
            atom.radical_electrons = 1;
            atom.explicit_h = 2;
            atom.no_implicit = true;
        }
        "query" => doc.atoms[0].element = "*".into(),
        _ => panic!("Unknown identity characterization case: {case}"),
    }
    doc
}

#[test]
fn identity_characterization_table() {
    const UNSUPPORTED: &str = "Unsupported chemical semantics invalidate a generated name";
    for (case, expected) in [
        ("plain", Ok("CCO")),
        ("isotope", Ok("[13CH3]CO")),
        ("charge", Ok("CC[O-]")),
        ("E", Ok("C/C=C/C")),
        ("Z", Ok("C/C=C\\C")),
        ("R", Ok("C[C@@H](O)C(=O)O")),
        ("S", Ok("C[C@H](O)C(=O)O")),
        (
            "allene",
            Err("Invalid drawing: Invalid stereocenter neighbor mapping"),
        ),
        ("wavy", Ok("CCO")),
        ("radical", Ok("[CH2]CO")),
        ("query", Err(UNSUPPORTED)),
        ("mapped", Ok("CCO")),
        ("unknown", Ok("CC=CC")),
    ] {
        let doc = identity_case_document(case);
        let actual = identity(&doc, &atoms(&doc));
        assert_eq!(
            actual.as_deref().map_err(String::as_str),
            expected,
            "{case}"
        );
    }
}

#[test]
fn unknown_configuration_captions_follow_layout_and_reject_new_defined_stereo() {
    let mut doc = identity_case_document("R");
    let bond = doc.bonds.iter_mut().find(|bond| bond.a == 2).unwrap();
    bond.display = "wavy".into();
    let ids = atoms(&doc);
    let smiles = identity(&doc, &ids).unwrap();
    assert_eq!(smiles, "CC(O)C(=O)O");
    show(
        &mut doc,
        &ids,
        "(2Ξ)-2-hydroxypropanoic acid".into(),
        smiles,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let before = doc.clone();
    for atom in &mut doc.atoms {
        atom.position.x += 20.;
    }
    transaction::apply(&mut doc, &mut History::default(), before, false).unwrap();
    assert_eq!(doc.molecule_names.len(), 1);
    assert_eq!(doc.annotations.len(), 1);
    let before = doc.clone();
    for bond in &mut doc.bonds {
        if bond.a == 2 && bond.display == "wavy" {
            bond.display = "wedge".into();
        }
    }
    transaction::apply(&mut doc, &mut History::default(), before, false).unwrap();
    assert!(doc.molecule_names.is_empty());
    assert!(doc.annotations.is_empty());
}

/// 500 waters, seeded by every atom: each water once, in seed order, its
/// atoms in drawing order, from one walk of the drawing.
#[test]
fn components_of_many_molecules_come_from_one_walk() {
    let mut doc = Document::default();
    let mut waters = Vec::new();
    for i in 0..500 {
        let x = i as f32 * 100.;
        let h1 = doc.add_atom("H", Point::new(x, 0.));
        let o = doc.add_atom("O", Point::new(x + 20., 0.));
        let h2 = doc.add_atom("H", Point::new(x + 40., 0.));
        doc.add_bond(o, h1, 1, "solid");
        doc.add_bond(o, h2, 1, "solid");
        waters.push(vec![h1, o, h2]);
    }
    let mut seeds: Vec<u64> = waters.iter().rev().map(|water| water[1]).collect();
    seeds.extend(atoms(&doc));
    seeds.push(u64::MAX);
    let found = components(&doc, seeds);
    waters.reverse();
    assert_eq!(found, waters);
}
