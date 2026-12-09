use super::*;
use crate::document::{Arrow, Point};
use crate::palette::{Color, Hue, Row};

const JOINS: &str =
    "This joins separate reaction participants. Clear their reaction roles before joining them.";
const BLUE: Color = Color::Palette(Hue::Blue, Row::Strong);

#[test]
fn replacement_retains_the_reference_edit_caption_passes() {
    // Mirrors reference_noops_preserve_authored_captions_and_real_edits_reconcile_them
    // in src/app/numeric_transforms/reference/tests.rs.
    let mut doc = Document::from_json(include_bytes!(
        "../../../../tests/fixtures/chemical-naming-rust/ethanol-rust-native.rsk"
    ))
    .unwrap();
    let a = doc.add_atom("C", Point::new(200., 0.));
    let b = doc.add_atom("C", Point::new(242., 0.));
    doc.add_bond(a, b, 1, "plain");
    let id = crate::molecule_names::show(
        &mut doc,
        &[1, 2, 3],
        "ethan-1-ol".into(),
        "CCO".into(),
        Default::default(),
        true,
    )
    .unwrap();
    let shown = doc.clone();
    crate::molecule_names::reconcile(&mut doc, &shown);
    let caption = doc.annotations.iter_mut().find(|a| a.id == id).unwrap();
    let computed = caption.position;
    caption.position = computed.offset(5., 5.);
    let mut candidate = doc.clone();
    assert!(
        reconcile_replacement(&mut candidate, &doc)
            .unwrap()
            .is_none()
    );
    assert_eq!(candidate, doc);

    candidate.atom_mut(b).unwrap().position = Point::new(221.6, 0.);
    let (edit, changed) = reconcile_replacement(&mut candidate, &doc)
        .unwrap()
        .unwrap();
    assert!(changed);
    assert_eq!(edit.before(), &doc);
    for id in [1, 2, 3] {
        assert_eq!(candidate.atom(id), doc.atom(id));
    }
    let caption = candidate.annotations.iter().find(|a| a.id == id).unwrap();
    assert_eq!(
        (caption.text.as_str(), caption.position),
        ("ethan-1-ol", computed)
    );
    assert!(candidate.molecule_names.is_empty());
}

#[test]
fn replacement_rejection_restores_the_previous_drawing() {
    // Mirrors rejected_document_replacement_keeps_selection_history_revision_and_status
    // in src/app/numeric_transforms/reference/tests.rs.
    let (doc, _) = ethane(1);
    let mut candidate = doc.clone();
    candidate.atoms.push(candidate.atoms[0].clone());
    let Err(error) = reconcile_replacement(&mut candidate, &doc) else {
        panic!("expected duplicate atom ID to be rejected");
    };
    assert_eq!(error.message(), "Duplicate or zero object ID");
    assert_eq!(candidate, doc);
}

/// Two carbons joined by one bond of `order`.
fn ethane(order: u8) -> (Document, [u64; 2]) {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(42., 0.));
    doc.add_bond(a, b, order, "plain");
    (doc, [a, b])
}

/// Reactant a–b and product c on one arrow.
fn reaction() -> (Document, [u64; 3]) {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    let c = doc.add_atom("C", Point::new(300., 0.));
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(100., 0.),
        Point::new(240., 0.),
        Default::default(),
        Default::default(),
    ));
    crate::reactions::assign(&mut doc, arrow, &[a], crate::reactions::Role::Reactant).unwrap();
    crate::reactions::assign(&mut doc, arrow, &[c], crate::reactions::Role::Product).unwrap();
    assert_eq!(doc.reactions[0].reactants[0].atoms, [a, b]);
    assert_eq!(doc.reactions[0].products[0].atoms, [c]);
    (doc, [a, b, c])
}

/// The ether a–b–c with b–c contracted to OMe; c is the hidden member.
fn methoxy() -> (Document, [u64; 3]) {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("O", Point::new(42., 0.));
    let c = doc.add_atom("C", Point::new(63., 36.373));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    doc.contract(&[b, c], "OMe", "MeO").unwrap();
    assert_eq!(doc.abbreviations.len(), 1);
    assert_eq!(doc.abbreviations[0].members, [b, c]);
    (doc, [a, b, c])
}

/// Every undo frame, newest first, plus whether redo is available.
fn frames(mut history: History, mut doc: Document) -> (Vec<Document>, bool) {
    let redo = history.can_redo();
    let mut frames = vec![];
    while history.undo(&mut doc) {
        frames.push(doc.clone());
    }
    (frames, redo)
}

#[test]
fn reaction_join_restores_before_and_reports_reactions() {
    let (mut doc, [_, b, c]) = reaction();
    let before = doc.clone();
    doc.add_bond(b, c, 1, "plain");
    let rejection = reconcile(&mut doc, before.clone()).err().unwrap();
    assert_eq!(rejection, Rejection::Reactions(JOINS.into()));
    assert_eq!(rejection.message(), JOINS);
    assert_eq!(doc, before);
}

#[test]
fn invalid_change_restores_before_and_reports_validation_message() {
    let (mut doc, _) = ethane(1);
    let before = doc.clone();
    doc.bonds[0].order = 8;
    let rejection = reconcile(&mut doc, before.clone()).err().unwrap();
    assert_eq!(
        rejection,
        Rejection::Invalid("Invalid bond endpoints or order".into())
    );
    assert_eq!(rejection.message(), "Invalid bond endpoints or order");
    assert_eq!(doc, before);
}

#[test]
fn unchanged_document_skips_validation_and_group_reconcile() {
    let (mut doc, [a, b]) = ethane(1);
    let c = doc.add_atom("C", Point::new(84., 0.));
    doc.group_selection(&[a, b]).unwrap();
    doc.add_bond(b, c, 1, "plain");
    let before = doc.clone();
    let mut absorbed = doc.clone();
    absorbed.reconcile_molecule_groups();
    assert!(absorbed.groups[0].members.contains(&c));

    let reconciled = reconcile(&mut doc, before.clone()).unwrap();
    assert_eq!(reconciled.before(), &before);
    assert_eq!(doc.groups, before.groups);
    assert!(!doc.groups[0].members.contains(&c));
    assert_eq!(doc, before);
}

#[test]
fn labels_survive_reconcile_and_clear_only_on_chemistry_commit() {
    for chemistry in [false, true] {
        let (mut doc, [a, _]) = ethane(2);
        doc.atom_mut(a).unwrap().cip_label = Some("R".into());
        doc.bonds[0].cip_label = Some("E".into());
        let mut history = History::default();
        let before = doc.clone();
        if chemistry {
            doc.atom_mut(a).unwrap().element = "N".into();
        } else {
            doc.bonds[0].color = BLUE;
        }

        let reconciled = reconcile(&mut doc, before.clone()).unwrap();
        assert_eq!(reconciled.before(), &before, "chemistry {chemistry}");
        assert_eq!(doc.atom(a).unwrap().cip_label.as_deref(), Some("R"));
        assert_eq!(doc.bonds[0].cip_label.as_deref(), Some("E"));

        let committed = reconciled.commit(&mut doc, &mut history, false);
        assert_eq!(
            committed,
            Committed {
                recorded: true,
                chemistry_changed: chemistry,
                drawing_style_changed: false,
            }
        );
        let labeled = doc.atom(a).unwrap().cip_label.is_some();
        assert_eq!(labeled, !chemistry, "chemistry {chemistry}");
        assert_eq!(doc.bonds[0].cip_label.is_some(), !chemistry);

        assert!(history.undo(&mut doc));
        assert_eq!(doc, before, "chemistry {chemistry}");
    }
}

#[test]
fn commit_reports_style_change_and_noop_records_nothing() {
    let (mut doc, _) = ethane(1);
    let mut history = History::default();
    let before = doc.clone();
    doc.drawing_style.name = "Custom".into();
    let committed =
        reconcile(&mut doc, before.clone())
            .unwrap()
            .commit(&mut doc, &mut history, false);
    assert_eq!(
        committed,
        Committed {
            recorded: true,
            chemistry_changed: false,
            drawing_style_changed: true,
        }
    );

    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    assert!(history.can_redo());
    let unchanged = doc.clone();
    let committed = reconcile(&mut doc, unchanged)
        .unwrap()
        .commit(&mut doc, &mut history, false);
    assert_eq!(
        committed,
        Committed {
            recorded: false,
            chemistry_changed: false,
            drawing_style_changed: false,
        }
    );
    assert_eq!(doc, before);
    assert!(!history.can_undo());
    assert!(history.can_redo());
}

#[test]
fn outcome_matches_history_recording_for_every_edit_and_continuing_state() {
    type Edit = fn(&mut Document);
    let edits: [(&str, Edit, bool, bool); 4] = [
        ("unchanged", |_| {}, false, false),
        ("presentation", |doc| doc.bonds[0].color = BLUE, true, false),
        (
            "computed label",
            |doc| doc.atoms[0].label_h += 1,
            true,
            false,
        ),
        (
            "chemistry",
            |doc| doc.atoms[0].element = "N".into(),
            true,
            true,
        ),
    ];
    for (name, edit, recorded, chemistry_changed) in edits {
        for continuing in [false, true] {
            // Empty history, an undo frame, and an empty undo stack with redo.
            for state in 0..3 {
                let (mut before, _) = ethane(1);
                before.atoms[0].label_h = 3;
                before.atoms[0].cip_label = Some("R".into());
                before.bonds[0].cip_label = Some("E".into());
                let history = || {
                    let mut history = History::with_limit(1);
                    if state == 1 {
                        assert!(history.commit(Document::default(), &before));
                    } else if state == 2 {
                        let mut later = before.clone();
                        later.drawing_style.name = "Custom".into();
                        assert!(history.commit(before.clone(), &later));
                        assert!(history.undo(&mut later));
                        assert_eq!(later, before);
                    }
                    history
                };
                let context = format!("{name}, continuing {continuing}, history {state}");
                let mut doc = before.clone();
                edit(&mut doc);
                let reconciled = reconcile(&mut doc, before.clone()).unwrap();
                let unchanged = doc.clone();
                let outcome = reconciled.outcome(&doc);
                assert_eq!(doc, unchanged, "{context}");
                assert_eq!(
                    outcome,
                    Outcome {
                        recorded,
                        chemistry_changed
                    },
                    "{context}"
                );

                let mut expected_doc = doc.clone();
                if chemistry_changed {
                    crate::atom_labels::clear_computed(&mut expected_doc);
                }
                let mut expected_history = history();
                let actual_recorded =
                    expected_history.commit_continuing(before.clone(), &expected_doc, continuing);
                assert_eq!(outcome.recorded, actual_recorded, "{context}");
                let mut committed_history = history();
                let committed = reconciled.commit(&mut doc, &mut committed_history, continuing);
                assert_eq!(committed.recorded, actual_recorded, "{context}");
                assert_eq!(
                    committed.chemistry_changed, outcome.chemistry_changed,
                    "{context}"
                );
                assert_eq!(doc, expected_doc, "{context}");
                assert_eq!(
                    committed_history.undo_frames().collect::<Vec<_>>(),
                    expected_history.undo_frames().collect::<Vec<_>>(),
                    "{context}",
                );
                assert_eq!(
                    committed_history.redo_frames().collect::<Vec<_>>(),
                    expected_history.redo_frames().collect::<Vec<_>>(),
                    "{context}",
                );
            }
        }
    }
}

#[test]
fn continuing_commits_keep_the_first_snapshot() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let initial = doc.clone();
    let mut history = History::default();
    for continuing in [false, true, true] {
        let before = doc.clone();
        doc.atom_mut(a).unwrap().position.x += 1.;
        let committed =
            reconcile(&mut doc, before)
                .unwrap()
                .commit(&mut doc, &mut history, continuing);
        assert!(committed.recorded, "continuing {continuing}");
        assert!(committed.chemistry_changed, "continuing {continuing}");
    }
    assert!(history.undo(&mut doc));
    assert_eq!(doc, initial);
    assert!(!history.can_undo());

    // A continuing frame on an empty history still records its snapshot.
    let mut history = History::default();
    let before = doc.clone();
    doc.atom_mut(a).unwrap().position.y += 1.;
    let committed =
        reconcile(&mut doc, before.clone())
            .unwrap()
            .commit(&mut doc, &mut history, true);
    assert!(committed.recorded);
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
}

#[test]
fn apply_matches_reconcile_then_commit() {
    type Edit = fn(&mut Document, [u64; 3]);
    let corpus: [(&str, Edit, &str); 6] = [
        ("color", |doc, _| doc.bonds[0].color = BLUE, "display"),
        (
            "move",
            |doc, [a, ..]| doc.atom_mut(a).unwrap().position.y += 10.,
            "chemistry",
        ),
        (
            "element",
            |doc, [a, ..]| doc.atom_mut(a).unwrap().element = "N".into(),
            "chemistry",
        ),
        ("order 8", |doc, _| doc.bonds[0].order = 8, "invalid"),
        (
            "join",
            |doc, [_, b, c]| doc.add_bond(b, c, 1, "plain"),
            "reactions",
        ),
        ("no-op", |_, _| {}, "noop"),
    ];
    for (name, edit, expected) in corpus {
        for continuing in [false, true] {
            let context = format!("{name}, continuing {continuing}");
            let (start, ids) = reaction();
            let mut history = History::default();
            assert!(history.commit(Document::default(), &start));
            let before = start.clone();
            let mut edited = start;
            edit(&mut edited, ids);

            let mut applied = (edited.clone(), history);
            let applied_result = apply(&mut applied.0, &mut applied.1, before.clone(), continuing);
            let mut history = History::default();
            assert!(history.commit(Document::default(), &before));
            let mut phased = (edited, history);
            let phased_result = reconcile(&mut phased.0, before)
                .map(|reconciled| reconciled.commit(&mut phased.0, &mut phased.1, continuing));

            assert_eq!(applied_result, phased_result, "{context}");
            assert_eq!(applied.0, phased.0, "{context}");
            let (applied, phased) = (frames(applied.1, applied.0), frames(phased.1, phased.0));
            assert_eq!(applied, phased, "{context}");
            let outcome = match applied_result {
                Ok(c) if !c.recorded => "noop",
                Ok(c) if c.chemistry_changed => "chemistry",
                Ok(_) => "display",
                Err(Rejection::Reactions(_)) => "reactions",
                Err(Rejection::Invalid(_)) => "invalid",
            };
            assert_eq!(outcome, expected, "{context}");
        }
    }
}

#[test]
fn chemistry_changed_ignores_display_only_fields() {
    type Edit<'a> = &'a dyn Fn(&mut Document);
    let (base, [a, b]) = ethane(1);
    let edited = |edit: Edit| {
        let mut doc = base.clone();
        edit(&mut doc);
        assert_ne!(doc, base);
        doc
    };
    let display: [(&str, Edit); 10] = [
        ("z_order", &|doc| doc.bonds[0].z_order = 3),
        ("color", &|doc| doc.bonds[0].color = BLUE),
        ("highlight", &|doc| doc.bonds[0].highlight = Some(BLUE)),
        ("bond cip_label", &|doc| {
            doc.bonds[0].cip_label = Some("E".into())
        }),
        ("atom cip_label", &|doc| {
            doc.atom_mut(a).unwrap().cip_label = Some("R".into())
        }),
        ("bond undefined_stereo", &|doc| {
            doc.bonds[0].undefined_stereo = true
        }),
        ("atom undefined_stereo", &|doc| {
            doc.atom_mut(a).unwrap().undefined_stereo = true
        }),
        ("label_h", &|doc| doc.atom_mut(a).unwrap().label_h = 2),
        ("text_style", &|doc| {
            doc.atom_mut(a).unwrap().text_style = Some(Default::default())
        }),
        ("marks", &|doc| {
            doc.atom_mut(a)
                .unwrap()
                .marks
                .push(crate::scientific::AtomMark {
                    id: None,
                    kind: crate::scientific::MarkKind::Radical,
                    offset: Point::new(5., 5.),
                    angle: 0.,
                    size_pt: None,
                })
        }),
    ];
    for (name, edit) in display {
        assert!(!chemistry_changed(&base, &edited(edit)), "{name}");
    }
    let chemistry: [(&str, Edit); 3] = [
        ("element", &|doc| {
            doc.atom_mut(b).unwrap().element = "N".into()
        }),
        ("order", &|doc| doc.bonds[0].order = 2),
        ("position", &|doc| doc.atom_mut(b).unwrap().position.x += 1.),
    ];
    for (name, edit) in chemistry {
        assert!(chemistry_changed(&base, &edited(edit)), "{name}");
    }

    // Aromatic bonds and bonds that are projections on both sides ignore their
    // display and direction; other bonds do not.
    let reversed = |doc: &mut Document| {
        doc.bonds[0].reverse();
        doc.bonds[0].display = "bold".into();
    };
    for (order, projection, changed) in [(4, false, false), (1, true, false), (1, false, true)] {
        let mut before = base.clone();
        before.bonds[0].order = order;
        before.bonds[0].projection = projection;
        let mut after = before.clone();
        reversed(&mut after);
        assert_eq!(
            chemistry_changed(&before, &after),
            changed,
            "order {order}, projection {projection}"
        );
    }
    let mut before = base.clone();
    before.bonds[0].projection = true;
    let mut after = before.clone();
    after.bonds[0].projection = false;
    assert!(chemistry_changed(&before, &after));
}

#[test]
fn stage_order_is_fixed() {
    // A ring fill whose cycle lost a bond is pruned, not rejected.
    {
        let mut doc = crate::rings::Preset::Regular.document(42., false);
        let ids = doc.all_ids();
        assert_eq!(crate::ring_fills::apply(&mut doc, &ids, Some(BLUE)), 1);
        let before = doc.clone();
        doc.bonds.remove(0);
        assert_eq!(doc.ring_fills.len(), 1);
        assert!(crate::ring_fills::validate(&doc).is_err());
        let reconciled = reconcile(&mut doc, before.clone()).unwrap();
        assert!(doc.ring_fills.is_empty());
        assert_eq!(reconciled.before(), &before);
    }
    // An outside bond to the hidden member drops the abbreviation before
    // validation, which would reject it.
    {
        let (mut doc, [_, _, c]) = methoxy();
        let before = doc.clone();
        let d = doc.add_atom("C", Point::new(84., 0.));
        doc.add_bond(c, d, 1, "plain");
        assert_eq!(
            doc.validate(),
            Err("Only the abbreviation's attachment atom can connect outside it".into())
        );
        assert!(reconcile(&mut doc, before).is_ok());
        assert!(doc.abbreviations.is_empty());
    }
    // Validation runs before group reconciliation, whose prune would repair the
    // stale member.
    {
        let mut doc = Document::default();
        let x = doc.add_atom("C", Point::default());
        let y = doc.add_atom("C", Point::new(42., 0.));
        let z = doc.add_atom("C", Point::new(84., 0.));
        doc.group_selection(&[x, y, z]).unwrap();
        let before = doc.clone();
        doc.atoms.retain(|t| t.id != z);
        assert!(doc.groups[0].members.contains(&z));
        assert_eq!(
            reconcile(&mut doc, before.clone()).err(),
            Some(Rejection::Invalid("Invalid group ID or membership".into()))
        );
        assert_eq!(doc, before);
    }
    // Reactions reconcile before validation, which would reject order 8.
    {
        let (mut doc, [_, b, c]) = reaction();
        let before = doc.clone();
        doc.add_bond(b, c, 8, "plain");
        assert!(doc.validate().is_err());
        assert_eq!(
            reconcile(&mut doc, before.clone()).err(),
            Some(Rejection::Reactions(JOINS.into()))
        );
        assert_eq!(doc, before);
    }
}

/// One atom with no implicit hydrogens, as SMILES `[C]` or `[CH]` imports.
fn bracket_atom(element: &str, hydrogens: u32, electrons: u8) -> (Document, u64) {
    let mut doc = Document::default();
    let id = doc.add_atom(element, Point::default());
    let atom = doc.atom_mut(id).unwrap();
    atom.no_implicit = true;
    atom.explicit_h = hydrogens;
    atom.radical_electrons = electrons;
    (doc, id)
}

fn radicals(doc: &Document, id: u64) -> u8 {
    doc.atom(id).unwrap().radical_electrons
}

#[test]
fn bonds_drawn_to_or_removed_from_bracket_radicals_recount_their_electrons() {
    for (element, hydrogens, bare, bonded, double) in [
        ("C", 0, 4, 3, 2),
        ("C", 1, 3, 2, 1),
        ("Si", 0, 4, 3, 2),
        ("N", 0, 3, 2, 1),
        ("B", 0, 3, 2, 1),
    ] {
        let (doc, id) = bracket_atom(element, hydrogens, bare);
        let (mut drawn, other) =
            crate::editing::add_bonded_atom(&doc, id, Point::new(42., 0.), None, "C").unwrap();
        let _ = reconcile(&mut drawn, doc.clone()).unwrap();
        assert_eq!(radicals(&drawn, id), bonded, "{element}H{hydrogens} + C");
        crate::chemistry::document::prepare(&drawn).unwrap();

        let mut raised = drawn.clone();
        raised.bonds[0].order = 2;
        let _ = reconcile(&mut raised, drawn.clone()).unwrap();
        assert_eq!(radicals(&raised, id), double, "{element}H{hydrogens} = C");
        crate::chemistry::document::prepare(&raised).unwrap();

        let mut removed = drawn.clone();
        removed.bonds.clear();
        removed.atoms.retain(|a| a.id != other);
        let _ = reconcile(&mut removed, drawn.clone()).unwrap();
        assert_eq!(radicals(&removed, id), bare, "{element}H{hydrogens} again");
        assert_eq!(removed.atoms, doc.atoms);
    }
}

#[test]
fn radical_recount_keeps_a_set_count_and_unrelated_atoms() {
    // A filled valence leaves no radical, and the singlet flag needs two.
    let (mut doc, id) = bracket_atom("C", 2, 2);
    doc.atom_mut(id).unwrap().singlet = true;
    let (mut drawn, _) =
        crate::editing::add_bonded_atom(&doc, id, Point::new(42., 0.), None, "C").unwrap();
    drawn.bonds[0].order = 2;
    let _ = reconcile(&mut drawn, doc).unwrap();
    assert_eq!(radicals(&drawn, id), 0);
    assert!(!drawn.atom(id).unwrap().singlet);

    // An edit that sets the count itself keeps it, as do implicit-H atoms
    // and atoms the edit did not touch.
    let (doc, id) = bracket_atom("C", 0, 4);
    let mut set = doc.clone();
    set.atom_mut(id).unwrap().radical_electrons = 2;
    let _ = reconcile(&mut set, doc).unwrap();
    assert_eq!(radicals(&set, id), 2);

    let mut doc = Document::default();
    let marked = doc.add_atom("C", Point::default());
    doc.atom_mut(marked).unwrap().radical_electrons = 3;
    // Inconsistent on purpose: only edited atoms are recounted.
    let (untouched, _) = bracket_atom("C", 0, 1);
    let bare = doc.add_atom("C", Point::new(200., 0.));
    *doc.atom_mut(bare).unwrap() = crate::document::Atom {
        id: bare,
        position: Point::new(200., 0.),
        ..untouched.atoms[0].clone()
    };
    let (mut drawn, _) =
        crate::editing::add_bonded_atom(&doc, marked, Point::new(42., 0.), None, "C").unwrap();
    let _ = reconcile(&mut drawn, doc).unwrap();
    assert_eq!(radicals(&drawn, marked), 3);
    assert_eq!(radicals(&drawn, bare), 1);
}

// Captured pre-optimization normalization, independent of the borrowed views.
fn cloned_reference_chemistry_changed(before: &Document, after: &Document) -> bool {
    before.generic != after.generic
        || before.bonds.len() != after.bonds.len()
        || before.bonds.iter().zip(&after.bonds).any(|(a, b)| {
            let mut a = a.clone();
            let mut b = b.clone();
            a.distance_derived = false;
            b.distance_derived = false;
            a.z_order = 0;
            b.z_order = 0;
            a.color = Default::default();
            b.color = Default::default();
            a.highlight = None;
            b.highlight = None;
            a.double_position = Default::default();
            b.double_position = Default::default();
            a.secondary_display = None;
            b.secondary_display = None;
            a.indicator = Default::default();
            b.indicator = Default::default();
            a.cip_label = None;
            a.undefined_stereo = false;
            b.cip_label = None;
            b.undefined_stereo = false;
            if a.order == 4 && b.order == 4 || a.order == b.order && a.projection && b.projection {
                a.display = "plain".into();
                b.display = "plain".into();
                a.projection = false;
                b.projection = false;
                if a.a > a.b {
                    a.reverse();
                }
                if b.a > b.b {
                    b.reverse();
                }
            }
            a != b
        })
        || before.atoms.len() != after.atoms.len()
        || before.atoms.iter().zip(&after.atoms).any(|(a, b)| {
            let mut a = a.clone();
            let mut b = b.clone();
            a.text_style = None;
            b.text_style = None;
            a.marks.clear();
            b.marks.clear();
            a.mark_serial = 0;
            b.mark_serial = 0;
            a.display = Default::default();
            b.display = Default::default();
            a.cip_label = None;
            a.steroid_label = None;
            a.undefined_stereo = false;
            a.undefined_pseudoasymmetric = false;
            b.cip_label = None;
            b.steroid_label = None;
            b.undefined_stereo = false;
            b.undefined_pseudoasymmetric = false;
            a.label_h = 0;
            b.label_h = 0;
            a != b
        })
}

#[test]
fn borrowed_chemistry_comparison_matches_cloned_normalization() {
    let (base, _) = ethane(1);
    for order_a in [1, 4, 5] {
        for order_b in [1, 4, 5] {
            for projection_a in [false, true] {
                for projection_b in [false, true] {
                    for reverse_a in [false, true] {
                        for reverse_b in [false, true] {
                            let mut before = base.clone();
                            let mut after = base.clone();
                            for (doc, order, projection, reverse, display) in [
                                (&mut before, order_a, projection_a, reverse_a, "wedge"),
                                (&mut after, order_b, projection_b, reverse_b, "bold"),
                            ] {
                                let bond = &mut doc.bonds[0];
                                bond.order = order;
                                bond.projection = projection;
                                bond.display = display.into();
                                bond.stereo = Some("trans".into());
                                bond.stereo_atoms = vec![41, 42, 43];
                                if reverse {
                                    bond.reverse();
                                }
                            }
                            after.atoms[0].cip_label = Some("R".into());
                            after.atoms[0].label_h = 5;
                            after.bonds[0].color = BLUE;
                            assert_eq!(
                                chemistry_changed(&before, &after),
                                cloned_reference_chemistry_changed(&before, &after),
                                "orders {order_a}/{order_b}, projection {projection_a}/{projection_b}, reversed {reverse_a}/{reverse_b}",
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "isolated requested-Rust-allocation measurement; run with --test-threads=1"]
fn chemistry_comparison_allocates_nothing() {
    let (mut before, _) = ethane(1);
    before.atoms = vec![before.atoms[0].clone(); 2_000];
    before.bonds = vec![before.bonds[0].clone(); 2_000];
    let mut after = before.clone();
    after.atoms[0].cip_label = Some("R".into());
    let (changed, allocations) = crate::parity_tests::measured(|| {
        let mut changed = false;
        for _ in 0..100 {
            changed |= std::hint::black_box(chemistry_changed(&before, &after));
        }
        changed
    });
    assert!(!changed);
    assert_eq!(allocations.count, 0);
    assert_eq!(allocations.bytes, 0);
}
