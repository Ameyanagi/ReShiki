use super::*;
use crate::{document::History, editing, transaction};

fn molecule(doc: &mut Document, x: f32, y: f32) -> Vec<u64> {
    let a = doc.add_atom("C", Point::new(x, y));
    let b = doc.add_atom("C", Point::new(x + 42., y));
    doc.add_bond(a, b, 1, "plain");
    vec![a, b]
}
fn add(doc: &mut Document, atoms: &[u64]) {
    number(doc, atoms, TextFormat::default()).unwrap();
}
fn caption<'a>(doc: &'a Document, atoms: &[u64]) -> &'a Annotation {
    let id = label(doc, atoms).unwrap().annotation;
    doc.annotations.iter().find(|a| a.id == id).unwrap()
}
fn edit(doc: &mut Document, history: &mut History, change: impl FnOnce(&mut Document)) {
    let before = doc.clone();
    change(doc);
    transaction::apply(doc, history, before, false).unwrap();
}
fn typed(doc: &mut Document, atoms: &[u64], text: &str) {
    let id = label(doc, atoms).unwrap().annotation;
    doc.annotations
        .iter_mut()
        .find(|a| a.id == id)
        .unwrap()
        .text = text.into();
}

#[test]
fn adding_is_bold_below_and_idempotent_in_one_undo() {
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    let source = doc.clone();
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| add(doc, &atoms));
    let a = caption(&doc, &atoms);
    let (lo, hi) = crate::scene::selection_bounds(&doc, &atoms).unwrap();
    assert_eq!(a.text, "1");
    assert!(a.format.style.bold && !a.format.style.formula);
    assert!(a.position.y > hi.y);
    assert!((a.position.x + a.size().0 / 2. - (lo.x + hi.x) / 2.).abs() < 0.001);
    let numbered = doc.clone();
    edit(&mut doc, &mut history, |doc| add(doc, &atoms));
    assert_eq!(doc, numbered);
    assert_eq!(history.frames(), 1);
    assert!(history.undo(&mut doc));
    assert_eq!(doc, source);
    assert!(history.redo(&mut doc));
    assert_eq!(doc, numbered);
}

#[test]
fn reading_order_is_rows_then_left_to_right_independent_of_click_or_storage_order() {
    let mut doc = Document::default();
    let bottom = molecule(&mut doc, -100., 160.);
    let right = molecule(&mut doc, 200., 15.);
    let left = molecule(&mut doc, 0., 0.);
    // A slightly taller molecule in the same row should not become another row.
    doc.atom_mut(right[1]).unwrap().position.y += 35.;
    for atoms in [&bottom, &right, &left] {
        add(&mut doc, atoms);
    }
    assert_eq!(caption(&doc, &left).text, "1");
    assert_eq!(caption(&doc, &right).text, "2");
    assert_eq!(caption(&doc, &bottom).text, "3");
    let expected: Vec<_> = doc
        .compound_numbers
        .iter()
        .map(|n| (n.annotation, n.text.clone()))
        .collect();
    doc.atoms.reverse();
    doc.compound_numbers.reverse();
    renumber(&mut doc);
    for (id, text) in expected {
        assert_eq!(
            doc.annotations.iter().find(|a| a.id == id).unwrap().text,
            text
        );
    }
}

#[test]
fn tied_positions_use_atom_ids_and_tall_molecules_do_not_chain_rows() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, 0., 0.);
    let b = molecule(&mut doc, 0., 0.);
    let tall = molecule(&mut doc, 200., 0.);
    doc.atom_mut(tall[1]).unwrap().position.y = 160.;
    let lower = molecule(&mut doc, -100., 160.);
    for atoms in [&lower, &tall, &b, &a] {
        add(&mut doc, atoms);
    }
    assert_eq!(caption(&doc, &a).text, "1");
    assert_eq!(caption(&doc, &b).text, "2");
    assert_eq!(caption(&doc, &tall).text, "3");
    assert_eq!(caption(&doc, &lower).text, "4");
}

#[test]
fn moving_keeps_numbers_until_one_action_renumber_and_undo_restores_all() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, 0., 0.);
    let b = molecule(&mut doc, 200., 0.);
    add(&mut doc, &a);
    add(&mut doc, &b);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| doc.translate(&a, 400., 0.));
    assert_eq!(caption(&doc, &a).text, "1");
    let moved = doc.clone();
    edit(&mut doc, &mut history, renumber);
    assert_eq!(caption(&doc, &b).text, "1");
    assert_eq!(caption(&doc, &a).text, "2");
    history.undo(&mut doc);
    assert_eq!(doc, moved);
}

#[test]
fn edited_suffix_stays_fixed_reserves_its_family_and_survives_native_undo() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, 0., 0.);
    let b = molecule(&mut doc, 200., 0.);
    let c = molecule(&mut doc, 400., 0.);
    for atoms in [&a, &b, &c] {
        add(&mut doc, atoms);
    }
    let before = doc.clone();
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| typed(doc, &a, "2a"));
    assert!(label(&doc, &a).unwrap().fixed);
    assert_ne!(caption(&doc, &b).text, "2");
    edit(&mut doc, &mut history, |doc| {
        doc.translate(&a, 600., 30.);
        doc.atom_mut(a[0]).unwrap().element = "N".into();
        renumber(doc);
    });
    assert_eq!(caption(&doc, &a).text, "2a");
    assert_eq!(caption(&doc, &b).text, "1");
    assert_eq!(caption(&doc, &c).text, "3");
    let loaded = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(loaded.compound_numbers, doc.compound_numbers);
    assert_eq!(caption(&loaded, &a).text, "2a");
    history.undo(&mut doc);
    history.undo(&mut doc);
    assert_eq!(doc, before);
}

#[test]
fn movement_and_manual_offset_do_not_double_translate_or_unlink() {
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    add(&mut doc, &atoms);
    let id = label(&doc, &atoms).unwrap().annotation;
    let start = caption(&doc, &atoms).position;
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        doc.translate(&atoms, 40., 10.)
    });
    assert_eq!(caption(&doc, &atoms).position, start.offset(40., 10.));
    let mut all = atoms.clone();
    all.push(id);
    edit(&mut doc, &mut history, |doc| doc.translate(&all, 5., 2.));
    assert_eq!(caption(&doc, &atoms).position, start.offset(45., 12.));
    edit(&mut doc, &mut history, |doc| doc.translate(&[id], -3., 20.));
    edit(&mut doc, &mut history, |doc| doc.translate(&atoms, 10., 0.));
    assert_eq!(caption(&doc, &atoms).position, start.offset(52., 32.));
    assert!(!label(&doc, &atoms).unwrap().fixed);
}

#[test]
fn text_width_changes_keep_center_and_user_style() {
    let mut doc = Document::default();
    let mut molecules = vec![];
    for i in 0..10 {
        let atoms = molecule(&mut doc, i as f32 * 100., 0.);
        add(&mut doc, &atoms);
        molecules.push(atoms);
    }
    let atoms = &molecules[8];
    let id = label(&doc, atoms).unwrap().annotation;
    let a = doc.annotations.iter_mut().find(|a| a.id == id).unwrap();
    a.format.style.italic = true;
    let center = a.position.x + a.size().0 / 2.;
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        doc.translate(atoms, 1000., 0.);
        renumber(doc);
    });
    let a = caption(&doc, atoms);
    assert_eq!(a.text, "10");
    assert!(a.format.style.italic && a.format.style.bold);
    assert!((a.position.x + a.size().0 / 2. - center - 1000.).abs() < 0.001);
}

#[test]
fn whole_copy_gets_a_fresh_automatic_number_partial_or_caption_only_is_plain() {
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    add(&mut doc, &atoms);
    let id = label(&doc, &atoms).unwrap().annotation;
    let whole = editing::selection(&doc, &atoms);
    assert_eq!(whole.compound_numbers.len(), 1);
    let caption_only = editing::selection(&doc, &[id]);
    assert_eq!(caption_only.annotations.len(), 1);
    assert!(caption_only.compound_numbers.is_empty());
    let partial = editing::selection(&doc, &[atoms[0], id]);
    assert_eq!(partial.annotations.len(), 1);
    assert!(partial.compound_numbers.is_empty());
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        assert!(!editing::append(doc, &whole, Point::new(200., 0.)).is_empty());
    });
    assert_eq!(doc.compound_numbers.len(), 2);
    assert_eq!(caption(&doc, &atoms).text, "1");
    assert_eq!(
        doc.compound_numbers
            .iter()
            .map(|n| n.text.as_str())
            .collect::<Vec<_>>(),
        ["1", "2"]
    );
    doc.validate().unwrap();
    history.undo(&mut doc);
    assert_eq!(doc.compound_numbers.len(), 1);
}

#[test]
fn fixed_copies_keep_intentional_duplicate_overrides() {
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    add(&mut doc, &atoms);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| typed(doc, &atoms, "2a"));
    let whole = editing::selection(&doc, &atoms);
    edit(&mut doc, &mut history, |doc| {
        editing::append(doc, &whole, Point::new(200., 0.));
        renumber(doc);
    });
    assert_eq!(doc.compound_numbers.len(), 2);
    assert!(
        doc.compound_numbers
            .iter()
            .all(|n| n.fixed && n.text == "2a")
    );
}

#[test]
fn split_join_and_deletion_follow_instances_not_chemical_identity() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, 0., 0.);
    let b = molecule(&mut doc, 200., 0.);
    add(&mut doc, &a);
    add(&mut doc, &b);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| typed(doc, &b, "2a"));
    let joined_before = doc.clone();
    edit(&mut doc, &mut history, |doc| {
        doc.add_bond(a[1], b[0], 1, "plain")
    });
    assert_eq!(doc.compound_numbers.len(), 1);
    assert_eq!(doc.compound_numbers[0].text, "2a");
    assert_eq!(doc.compound_numbers[0].atoms.len(), 4);
    assert_eq!(doc.annotations.len(), 1);
    history.undo(&mut doc);
    assert_eq!(doc, joined_before);
    edit(&mut doc, &mut history, |doc| {
        doc.bonds.retain(|bond| bond.a != a[0] || bond.b != a[1])
    });
    let link = doc.compound_numbers.iter().find(|n| n.text == "1").unwrap();
    assert_eq!(link.atoms, [a[0]]);
    edit(&mut doc, &mut history, |doc| doc.delete(&b));
    assert!(!doc.annotations.iter().any(|a| a.text == "2a"));
    let id = doc.compound_numbers[0].annotation;
    edit(&mut doc, &mut history, |doc| doc.delete(&[id]));
    assert!(doc.compound_numbers.is_empty());
    assert!(!doc.atoms.is_empty());
}

#[test]
fn numbers_coexist_with_and_follow_property_captions() {
    use crate::linked_properties::{self, Property};
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    add(&mut doc, &atoms);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        linked_properties::toggle(doc, &atoms, Property::Formula, TextFormat::default(), false)
            .unwrap()
    });
    let property = doc.property_captions[0].annotation.unwrap();
    let (_, bottom) = crate::scene::selection_bounds(&doc, &[property]).unwrap();
    assert!(caption(&doc, &atoms).position.y > bottom.y);
    let start = caption(&doc, &atoms).position;
    edit(&mut doc, &mut history, |doc| {
        doc.translate(&atoms, 20., 10.)
    });
    assert_eq!(caption(&doc, &atoms).position, start.offset(20., 10.));
    assert_eq!(doc.property_captions.len(), 1);
    assert_eq!(doc.compound_numbers.len(), 1);
}

#[test]
fn format_40_keeps_visible_text_without_optional_links_and_old_files_open() {
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    let old_file = doc.file_json().unwrap();
    let old = Document::from_native_file(&old_file).unwrap();
    assert!(old.compound_numbers.is_empty());
    assert!(
        !String::from_utf8(old_file)
            .unwrap()
            .contains("compound_numbers")
    );
    add(&mut doc, &atoms);
    let file = doc.file_json().unwrap();
    let loaded = Document::from_native_file(&file).unwrap();
    assert_eq!(loaded.version, 40);
    assert_eq!(loaded.compound_numbers, doc.compound_numbers);
    // Model the format-40 reader ignoring the new optional field: no visible
    // text or typography depends on it. The exact reader also ignores unknown fields.
    let mut flat: serde_json::Value = serde_json::from_slice(&file).unwrap();
    flat.as_object_mut().unwrap().remove("compound_numbers");
    flat["future_optional_link"] = serde_json::json!({"ignored": true});
    let flattened = Document::from_native_file(&serde_json::to_vec(&flat).unwrap()).unwrap();
    assert_eq!(flattened.annotations, doc.annotations);
    assert_eq!(flattened.atoms, doc.atoms);
    assert!(flattened.compound_numbers.is_empty());
    let again = Document::from_native_file(&flattened.file_json().unwrap()).unwrap();
    assert_eq!(again.annotations, doc.annotations);
    assert!(again.compound_numbers.is_empty());
}

#[test]
fn atom_only_preview_follows_move_and_resize_without_pinning_or_renumbering() {
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    add(&mut doc, &atoms);
    let before = doc.clone();
    let start = caption(&doc, &atoms).position;
    doc.translate(&atoms, 60., 20.);
    preview_layout(&mut doc, &before);
    assert_eq!(caption(&doc, &atoms).position, start.offset(60., 20.));
    assert_eq!(doc.compound_numbers, before.compound_numbers);
    let mut committed = before.clone();
    committed.translate(&atoms, 60., 20.);
    reconcile(&mut committed, &before);
    assert_eq!(doc, committed);
    // A label explicitly included in the drag must move only once.
    let mut doc = before.clone();
    let mut all = atoms.clone();
    all.push(label(&doc, &atoms).unwrap().annotation);
    doc.translate(&all, 20., 10.);
    preview_layout(&mut doc, &before);
    assert_eq!(caption(&doc, &atoms).position, start.offset(20., 10.));
    // Transform geometry without selecting the number.
    let mut doc = before.clone();
    doc.atom_mut(atoms[1]).unwrap().position = Point::new(84., 42.);
    preview_layout(&mut doc, &before);
    assert_eq!(caption(&doc, &atoms).position, start.offset(21., 42.));
    assert_eq!(doc.compound_numbers, before.compound_numbers);
}

#[test]
fn numbered_copies_follow_both_generated_names_and_offset_property_lines() {
    use crate::{
        linked_properties::{self, Property},
        molecule_names,
    };
    let mut before = Document::default();
    let left = molecule(&mut before, 0., 0.);
    let right = molecule(&mut before, 400., 0.);
    for ids in [&left, &right] {
        molecule_names::show(
            &mut before,
            ids,
            "ethane".into(),
            "CC".into(),
            TextFormat::default(),
            true,
        )
        .unwrap();
        linked_properties::toggle(
            &mut before,
            ids,
            Property::Formula,
            TextFormat::default(),
            false,
        )
        .unwrap();
        let formula = linked_properties::caption(&before, ids)
            .unwrap()
            .annotation
            .unwrap();
        before.translate(&[formula], 3., 40.);
        add(&mut before, ids);
        let number = caption(&before, ids).id;
        before.translate(&[number], 5., 8.);
    }
    before.annotations.reverse();
    before.validate().unwrap();
    let mut preview = before.clone();
    preview.translate(&left, 26., 18.);
    let mut committed = preview.clone();
    preview_layout(&mut preview, &before);
    let _ = transaction::reconcile(&mut committed, before.clone()).unwrap();
    assert_eq!(preview.annotations, committed.annotations);
    assert_eq!(committed.molecule_names, before.molecule_names);
    let moved = molecule_names::include_annotations(&before, &left);
    for old in &before.annotations {
        let expected = if moved.contains(&old.id) {
            old.position.offset(26., 18.)
        } else {
            old.position
        };
        let current = committed
            .annotations
            .iter()
            .find(|a| a.id == old.id)
            .unwrap();
        assert!(current.position.distance(expected) < 1e-3, "{}", old.text);
    }
}

#[test]
fn caption_aware_previews_match_commit_and_keep_explicit_offsets() {
    use crate::{linked_properties, molecule_names};
    for legacy_name in [false, true] {
        let mut before = Document::default();
        let atoms = molecule(&mut before, 0., 0.);
        before.atom_mut(atoms[1]).unwrap().position.x = 500.;
        let name = "2-(acetyloxy)benzoic acid";
        let name_id = if legacy_name {
            molecule_names::show(
                &mut before,
                &atoms,
                name.into(),
                "CC".into(),
                TextFormat::default(),
                true,
            )
            .unwrap()
        } else {
            linked_properties::rename(&mut before, &atoms, name, TextFormat::default(), false)
                .unwrap();
            let id = before.property_captions[0].annotation.unwrap();
            before.translate(&[id], 7., 11.);
            id
        };
        add(&mut before, &atoms);
        let number_id = label(&before, &atoms).unwrap().annotation;
        before.translate(&[number_id], 5., 9.);
        for explicit_captions in [false, true] {
            for (scale, degrees, delta) in [
                (0.25, 0., Point::default()),
                (1., 90., Point::default()),
                (1., 0., Point::new(60., 20.)),
            ] {
                let mut ids = atoms.clone();
                if explicit_captions {
                    ids.extend([name_id, number_id]);
                }
                let mut preview = before.clone();
                editing::transform_about(&mut preview, &ids, Point::default(), scale, degrees);
                preview.translate(&ids, delta.x, delta.y);
                let mut committed = preview.clone();
                let identities = molecule_names::IDENTITY_ENTRIES.with(|count| count.get());
                preview_layout(&mut preview, &before);
                assert_eq!(
                    molecule_names::IDENTITY_ENTRIES.with(|count| count.get()),
                    identities,
                    "geometry previews do not check chemical identity"
                );
                let _ = transaction::reconcile(&mut committed, before.clone()).unwrap();
                assert_eq!(preview.annotations, committed.annotations);
                assert_eq!(preview.compound_numbers, before.compound_numbers);
                assert_eq!(preview.property_captions, before.property_captions);
                assert_eq!(preview.molecule_names, before.molecule_names);
                if !legacy_name && scale < 1. {
                    let height = |doc: &Document| {
                        doc.annotations
                            .iter()
                            .find(|a| a.id == name_id)
                            .unwrap()
                            .size()
                            .1
                    };
                    assert!(
                        height(&preview) > height(&before),
                        "the narrowed name wraps"
                    );
                }
            }
        }
        let mut preview = before.clone();
        preview.translate(&[number_id], -13., 17.);
        let mut committed = preview.clone();
        preview_layout(&mut preview, &before);
        let _ = transaction::reconcile(&mut committed, before.clone()).unwrap();
        assert_eq!(preview.annotations, committed.annotations);
    }
}

#[test]
fn atom_merge_remaps_removed_instances_and_retains_fixed_number() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, 0., 0.);
    let b = molecule(&mut doc, 200., 0.);
    let c = molecule(&mut doc, 400., 0.);
    for atoms in [&a, &b, &c] {
        add(&mut doc, atoms);
    }
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| typed(doc, &c, "3a"));
    // Preserve an explicit caption offset relative to the winning molecule.
    let id = label(&doc, &c).unwrap().annotation;
    edit(&mut doc, &mut history, |doc| doc.translate(&[id], 7., 9.));
    let old_anchor = anchor(&doc, &c).unwrap();
    let old_position = caption(&doc, &c).position;
    let before = doc.clone();
    let (merged, _) = crate::joining::merge_atoms(&doc, &[a[0], b[0], c[0]]).unwrap();
    edit(&mut doc, &mut history, |doc| *doc = merged);
    assert_eq!(doc.compound_numbers.len(), 1);
    assert_eq!(doc.compound_numbers[0].text, "3a");
    assert_eq!(doc.compound_numbers[0].atoms.len(), 4);
    assert!(!doc.compound_numbers[0].atoms.contains(&b[0]));
    assert!(!doc.compound_numbers[0].atoms.contains(&c[0]));
    let new_anchor = anchor(&doc, &doc.compound_numbers[0].atoms).unwrap();
    let expected = old_position.offset(new_anchor.x - old_anchor.x, new_anchor.y - old_anchor.y);
    let actual = doc
        .annotations
        .iter()
        .find(|a| a.id == id)
        .unwrap()
        .position;
    assert!(
        actual.distance(expected) < 0.001,
        "{actual:?} != {expected:?}"
    );
    doc.validate().unwrap();
    history.undo(&mut doc);
    assert_eq!(doc, before);
}

#[test]
fn sharing_a_numbered_single_atom_keeps_incoming_fixed_label_offset() {
    use crate::templates::{Anchor, Connection};
    let mut doc = Document::default();
    let host = molecule(&mut doc, 0., 0.);
    let source = doc.add_atom("C", Point::new(200., 0.));
    add(&mut doc, &host);
    add(&mut doc, &[source]);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| typed(doc, &[source], "2a"));
    let old = caption(&doc, &[source]);
    let old_anchor = anchor(&doc, &[source]).unwrap();
    let offset = Point::new(
        old.position.x + old.size().0 / 2. - old_anchor.x,
        old.position.y - old_anchor.y,
    );
    let prepared = crate::joining::Prepared::new(&doc, &[source]).unwrap();
    let (joined, _) = prepared
        .place(
            Point::default(),
            None,
            5.,
            Anchor::Atom(source),
            Connection::ShareAtom,
        )
        .unwrap();
    assert_eq!(joined.compound_numbers.len(), 1);
    let link = &joined.compound_numbers[0];
    assert!(link.fixed);
    assert_eq!(link.text, "2a");
    let at = anchor(&joined, &link.atoms).unwrap();
    let actual = joined
        .annotations
        .iter()
        .find(|a| a.id == link.annotation)
        .unwrap();
    assert!((actual.position.x + actual.size().0 / 2. - at.x - offset.x).abs() < 0.001);
    assert!((actual.position.y - at.y - offset.y).abs() < 0.001);
    joined.validate().unwrap();
}

fn reference(label: &str, parentheses: bool, yield_text: &str) -> CompoundReference {
    CompoundReference {
        label: label.into(),
        before: if parentheses { "(" } else { "" }.into(),
        after: format!(
            "{}{}",
            if parentheses { ")" } else { "" },
            if yield_text.is_empty() {
                String::new()
            } else {
                format!(", {yield_text}")
            }
        ),
        automatic: true,
        local: false,
    }
}

#[test]
fn repeated_structure_keeps_local_yield_and_fixed_copies_through_native_files() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, 0., 0.);
    let b = molecule(&mut doc, 200., 0.);
    let formatted = reference("3a", true, "82%");
    set_reference(&mut doc, &a, TextFormat::default(), formatted.clone()).unwrap();
    set_reference(
        &mut doc,
        &b,
        TextFormat::default(),
        reference("3a", false, ""),
    )
    .unwrap();
    assert_eq!(caption(&doc, &a).text, "(3a), 82%");
    assert_eq!(caption(&doc, &b).text, "3a");
    assert!(caption(&doc, &a).format.style.bold);
    let copy = editing::selection(&doc, &a);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        editing::append(doc, &copy, Point::new(400., 0.));
        renumber(doc);
    });
    assert_eq!(doc.compound_numbers.len(), 3);
    assert_eq!(
        doc.compound_numbers
            .iter()
            .filter(|n| n.reference.as_ref() == Some(&formatted))
            .count(),
        2
    );
    assert!(
        doc.compound_numbers
            .iter()
            .all(|n| n.fixed && n.is_automatic() && n.label_text() == "3a")
    );
    let restored = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(restored.compound_numbers, doc.compound_numbers);
    assert_eq!(restored.annotations, doc.annotations);
}

#[test]
fn relabel_reuses_annotation_and_keeps_manual_offset_and_yield_style() {
    use crate::typography::StyleChange;
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    add(&mut doc, &atoms);
    let id = caption(&doc, &atoms).id;
    doc.translate(&[id], 13., 21.);
    let centre = caption(&doc, &atoms).centre();
    set_reference(
        &mut doc,
        &atoms,
        TextFormat::default(),
        reference("3a", true, "≥82%"),
    )
    .unwrap();
    let a = &mut doc.annotations[0];
    assert_eq!(a.id, id);
    assert!(a.centre().distance(centre) < 0.001);
    a.format.apply(
        &a.text,
        Some(a.text.find('≥').unwrap()..a.text.len()),
        &StyleChange::Italic(true),
    );
    let centre = a.centre();
    let before = doc.clone();
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        doc.translate(&atoms, 90., 27.);
        let mut next = label(doc, &atoms).unwrap().reference.clone().unwrap();
        next.label = "113b".into();
        next.automatic = false;
        set_reference(doc, &atoms, TextFormat::default(), next).unwrap();
    });
    let a = caption(&doc, &atoms);
    assert_eq!(a.id, id);
    assert_eq!(a.text, "(113b), ≥82%");
    assert!(a.centre().distance(centre.offset(90., 27.)) < 0.001);
    assert!(!a.format.at(1).italic);
    assert!(a.format.at(a.text.find('≥').unwrap()).italic);
    assert!(!label(&doc, &atoms).unwrap().is_automatic());
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
}

#[test]
fn ordinary_renumber_reserves_inner_family_and_manual_edits_drop_reference() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, 0., 0.);
    let b = molecule(&mut doc, 200., 0.);
    add(&mut doc, &a);
    assert!(label(&doc, &a).unwrap().is_automatic());
    let old = serde_json::to_value(label(&doc, &a).unwrap()).unwrap();
    assert!(old.get("reference").is_none());
    assert!(
        serde_json::from_value::<CompoundNumber>(old)
            .unwrap()
            .reference
            .is_none()
    );

    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        set_reference(doc, &b, TextFormat::default(), reference("1a", true, "2%")).unwrap();
    });
    assert_eq!(caption(&doc, &a).text, "1");
    edit(&mut doc, &mut history, renumber);
    assert_eq!(caption(&doc, &a).text, "2");
    assert_eq!(caption(&doc, &b).text, "(1a), 2%");
    edit(&mut doc, &mut history, |doc| {
        typed(doc, &b, "isolate (4b), 90%")
    });
    let link = label(&doc, &b).unwrap();
    assert!(link.reference.is_none() && link.fixed && !link.is_automatic());
    assert_eq!(link.label_text(), "isolate (4b), 90%");
    renumber(&mut doc);
    assert_eq!(caption(&doc, &b).text, "isolate (4b), 90%");
    assert_eq!(caption(&doc, &a).text, "1");
}

#[test]
fn reordered_captions_still_pin_by_id_and_validate_unique_links() {
    let mut doc = Document::default();
    let left = molecule(&mut doc, 0., 0.);
    let right = molecule(&mut doc, 250., 0.);
    add(&mut doc, &left);
    add(&mut doc, &right);
    doc.annotations.reverse();
    doc.annotations[0].text = "Product 7b".into();
    pin_edits(&mut doc);
    assert_eq!(label(&doc, &right).unwrap().text, "Product 7b");
    assert!(!label(&doc, &left).unwrap().fixed);
    validate(&doc).unwrap();
    doc.validate().unwrap();

    let first = doc.compound_numbers[0].annotation;
    for id in [first, left[0]] {
        let mut wrong = doc.clone();
        wrong.compound_numbers[1].annotation = id;
        assert!(validate(&wrong).is_err());
        assert!(wrong.validate().is_err());
    }
    for id in [left[0], first] {
        let mut wrong = doc.clone();
        wrong.compound_numbers[1].atoms[0] = id;
        assert!(validate(&wrong).is_err());
        assert!(wrong.validate().is_err());
    }
    doc.molecule_names
        .push(crate::molecule_names::MoleculeName {
            annotation: first,
            atoms: left,
            smiles: "CC".into(),
            text: "1".into(),
        });
    assert!(validate(&doc).is_err());
}

#[test]
fn reference_requires_a_complete_component_and_matching_metadata() {
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    let before = doc.clone();
    for ids in [&atoms[..1], &[atoms[0], atoms[0]]] {
        assert!(
            set_reference(
                &mut doc,
                ids,
                TextFormat::default(),
                reference("3a", true, "")
            )
            .is_err()
        );
    }
    assert!(
        set_reference(
            &mut doc,
            &atoms,
            TextFormat::default(),
            reference(" ", false, "")
        )
        .is_err()
    );
    assert_eq!(doc, before);
    set_reference(
        &mut doc,
        &atoms,
        TextFormat::default(),
        reference("3a", true, ""),
    )
    .unwrap();
    assert_eq!(caption(&doc, &atoms).text, "(3a)");
    doc.compound_numbers[0].reference.as_mut().unwrap().label = "4".into();
    assert!(doc.validate().is_err());
}

#[test]
fn saved_parentheses_and_yield_become_literal_text_around_the_reference() {
    let saved = serde_json::json!({
        "label": "3a", "parentheses": true, "yield_text": "82%", "automatic": true
    });
    let mut reference: CompoundReference = serde_json::from_value(saved).unwrap();
    assert_eq!(reference.text(), "(3a), 82%");
    assert_eq!(reference.before, "(");
    assert_eq!(reference.after, "), 82%");
    reference.label = "12c".into();
    assert_eq!(reference.text(), "(12c), 82%");
    let saved = serde_json::to_value(&reference).unwrap();
    assert!(saved.get("parentheses").is_none() && saved.get("yield_text").is_none());
    assert_eq!(
        serde_json::from_value::<CompoundReference>(saved).unwrap(),
        reference
    );
}

#[test]
fn explicitly_typed_number_with_a_parenthetical_note_reserves_only_the_number() {
    for text in ["3a (81%)", "3a (R=Me)", "3a (R=CH(CH3)2)"] {
        let mut doc = Document::default();
        let a = molecule(&mut doc, 0., 0.);
        add(&mut doc, &a);
        typed(&mut doc, &a, text);
        pin_edits(&mut doc);
        let link = label(&doc, &a).unwrap();
        assert_eq!(link.text, text);
        assert_eq!(link.label_text(), "3a");
        assert!(!link.is_automatic());
        doc.validate().unwrap();
    }
}

#[test]
fn crowded_custom_caption_wraps_below_its_molecule_but_respects_a_manual_offset() {
    let mut doc = Document::default();
    let left = molecule(&mut doc, 0., 0.);
    let right = molecule(&mut doc, 110., 0.);
    add(&mut doc, &left);
    add(&mut doc, &right);
    let mut manual = doc.clone();
    let at = caption(&doc, &left).centre();
    let top = caption(&doc, &left).position.y;
    let other = caption(&doc, &right).clone();
    let reference = CompoundReference {
        before: "Product ".into(),
        after: " (81%, R=Me)".into(),
        ..reference("3a", false, "")
    };
    set_reference(&mut doc, &left, TextFormat::default(), reference.clone()).unwrap();
    let fitted = caption(&doc, &left);
    assert!(fitted.format.width_pt.is_some());
    assert!(fitted.bounds().1.x < other.position.x);
    assert!((fitted.position.y - top).abs() < 0.001);
    assert!((fitted.centre().x - at.x).abs() < 0.001);
    assert_eq!(caption(&doc, &right), &other);
    assert_eq!(fitted.text, "Product 3a (81%, R=Me)");
    let id = caption(&manual, &left).id;
    manual.translate(&[id], 5., 2.);
    set_reference(&mut manual, &left, TextFormat::default(), reference).unwrap();
    let moved = caption(&manual, &left);
    assert!(moved.format.width_pt.is_none());
    assert!(moved.centre().distance(at.offset(5., 2.)) < 0.001);
}

#[test]
fn automatic_atom_number_moves_out_of_the_way_of_an_earlier_caption() {
    let mut doc = Document::default();
    let a = molecule(&mut doc, 0., 0.);
    let b = molecule(&mut doc, 46., 32.);
    doc.atom_mut(b[0]).unwrap().display.number = Some(crate::atom_labels::Number {
        text: "7".into(),
        offset: None,
        style: crate::atom_labels::number_style(),
    });

    // Placing the first caption moves the 7 on the second molecule.
    let mut batch = doc.clone();
    CompoundSeries::new(1)
        .unwrap()
        .apply(&mut batch, SeriesScope::All, TextFormat::default())
        .unwrap();
    let mut sequential = doc.clone();
    for ids in [&a, &b] {
        let reference = label(&batch, ids).unwrap().reference.clone().unwrap();
        set_reference(&mut sequential, ids, TextFormat::default(), reference).unwrap();
    }
    assert_eq!(
        caption(&batch, &b).position,
        caption(&sequential, &b).position
    );

    // Moving the first caption into the same space gives the same displacement
    // during a drag and in the committed drawing.
    doc.translate(&a, -200., 0.);
    add(&mut doc, &a);
    add(&mut doc, &b);
    let mut moved = doc.clone();
    moved.translate(&a, 200., 0.);
    let mut first = moved.clone();
    first.translate(&[caption(&doc, &a).id], 200., 0.);
    let old = anchor(&doc, &b).unwrap();
    let new = anchor(&first, &b).unwrap();
    let expected = caption(&doc, &b)
        .position
        .offset(new.x - old.x, new.y - old.y);
    let mut preview = moved.clone();
    preview_layout(&mut preview, &doc);
    reconcile(&mut moved, &doc);
    for result in [&preview, &moved] {
        assert!(caption(result, &b).position.distance(expected) < 0.001);
    }
}

#[test]
fn wrapped_reference_reopens_and_grows_down_when_edited_or_renumbered() {
    let mut doc = Document::default();
    let left = molecule(&mut doc, 0., 0.);
    let middle = molecule(&mut doc, 110., 0.);
    let right = molecule(&mut doc, 220., 0.);
    let mut history = History::default();
    let mut change = |doc: &mut Document, ids: &[u64], request| {
        edit(doc, &mut history, |doc| {
            CompoundSeries::new(1)
                .unwrap()
                .edit(doc, ids, TextFormat::default(), request)
                .unwrap();
        });
    };
    let product = CompoundReference {
        before: "Product ".into(),
        after: " (81%, R=Me)".into(),
        ..reference("1", false, "")
    };
    change(&mut doc, &middle, product.clone());
    let initial = caption(&doc, &middle).clone();
    assert!(initial.format.width_pt.is_some());

    // A series pass replaces the shared number without opening the editor.
    let mut batch = doc.clone();
    CompoundSeries::new(12345678)
        .unwrap()
        .apply(&mut batch, SeriesScope::Existing, TextFormat::default())
        .unwrap();
    let renumbered = caption(&batch, &middle);
    assert_eq!(renumbered.text, "Product 12345678 (81%, R=Me)");
    assert!(renumbered.size().1 > initial.size().1);
    assert!((renumbered.position.y - initial.position.y).abs() < 0.001);

    change(
        &mut doc,
        &left,
        CompoundReference {
            automatic: false,
            ..reference("7b", false, "")
        },
    );
    doc = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(caption(&doc, &middle).text, "Product 7b (81%, R=Me)");
    assert_eq!(caption(&doc, &right).text, "7b");
    let height = caption(&doc, &middle).size().1;
    for prefix in [
        "Isolated main product ",
        "Product ",
        "Isolated main product ",
    ] {
        change(
            &mut doc,
            &middle,
            CompoundReference {
                before: prefix.into(),
                label: "7b".into(),
                automatic: false,
                ..product.clone()
            },
        );
        let edited = caption(&doc, &middle);
        assert_eq!(edited.text, format!("{prefix}7b (81%, R=Me)"));
        assert_eq!(edited.format.width_pt, initial.format.width_pt);
        assert!((edited.position.y - initial.position.y).abs() < 0.001);
        assert!((edited.centre().x - initial.centre().x).abs() < 0.001);
        assert_eq!(edited.size().1 > height, prefix != "Product ");
    }
}

#[test]
fn wrapped_reference_keeps_a_resized_and_moved_box_centered_on_its_manual_position() {
    let mut doc = Document::default();
    let atoms = molecule(&mut doc, 0., 0.);
    add(&mut doc, &atoms);
    let a = &mut doc.annotations[0];
    a.format.width_pt = Some(57.);
    a.position = a.position.offset(19., 11.);
    let centre = a.centre();
    let longer = CompoundReference {
        before: "Isolated main product ".into(),
        after: " (81%, R=Me)".into(),
        ..reference("7b", false, "")
    };
    set_reference(&mut doc, &atoms, TextFormat::default(), longer).unwrap();
    let a = caption(&doc, &atoms);
    assert_eq!(a.format.width_pt, Some(57.));
    assert!(a.centre().distance(centre) < 0.001);
    assert_eq!(a.text, "Isolated main product 7b (81%, R=Me)");
}
