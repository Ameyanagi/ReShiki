//! Exercise the real ignored-key dispatcher, hover resolution and app history.
use super::*;
use crate::canvas::Edit;
use reshiki::{atom_labels::HydrogenPosition, keyboard_drawing::Target, scene::Primitive};

fn key(app: &mut App, text: &str) {
    let modifiers = if text.chars().any(char::is_uppercase) {
        Modifiers::SHIFT
    } else {
        Modifiers::empty()
    };
    let raw = Key::Character(text.to_ascii_lowercase().into());
    let modified = Key::Character(text.into());
    let message = key_message(&raw, &modified, modifiers).expect("Registered character shortcut");
    let _ = app.update(message);
}

fn press_delete_key(app: &mut App, named: Named) {
    let key = Key::Named(named);
    let _ = app.update(key_message(&key, &key, Modifiers::empty()).unwrap());
}

fn fixture(element: &str) -> (App, u64, Vec<u64>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.bond_drawing.length = 42.;
    app.tab.doc = reshiki::rings::Preset::Benzene.document(42., false);
    let ring = app.tab.doc.atoms[0].clone();
    let target = app.tab.doc.add_atom(element, ring.position.offset(42., 0.));
    app.tab.doc.add_bond(ring.id, target, 1, "plain");
    let other = app.tab.doc.add_atom("C", Point::new(400., 200.));
    let end = app.tab.doc.add_atom("C", Point::new(442., 200.));
    app.tab.doc.add_bond(other, end, 1, "plain");
    // Bond edits invalidate computed H counts across the document. Populate
    // the visible label only after the entire fixture graph is constructed.
    let atom = app.tab.doc.atom_mut(target).unwrap();
    atom.label_h = match element {
        "C" => 3,
        "N" | "P" => 2,
        "O" | "S" => 1,
        _ => 0,
    };
    atom.display.hydrogens = Some(true);
    atom.display.hydrogen_position = HydrogenPosition::Right;
    let unrelated = vec![other, end];
    app.tab.selected = unrelated.clone();
    (app, target, unrelated)
}

/// Sample a rendered Text run independently of the atom-hit lookup.
/// Use glyph ink: the line-height midpoint can be blank above a charge mark.
#[track_caller]
fn glyph_center(doc: &Document, text: &str) -> Point {
    let runs: Vec<_> = reshiki::scene::primitives(doc)
        .into_iter()
        .filter_map(|primitive| match primitive {
            Primitive::Text {
                position,
                text: run,
                size,
                style,
                ..
            } => Some((position, run, size, style)),
            _ => None,
        })
        .collect();
    runs.iter()
        .find_map(|(position, run, size, style)| {
            run.find(text).map(|start| {
                let (lo, hi) = reshiki::style::text_ink_boxes(text, *size, style)
                    .into_iter()
                    .next()
                    .expect("Rendered label glyph has ink");
                position.offset(
                    reshiki::style::styled_text_width(&run[..start], *size, style)
                        + (lo.x + hi.x) / 2.,
                    (lo.y + hi.y) / 2.,
                )
            })
        })
        .unwrap_or_else(|| {
            panic!(
                "Expected rendered label glyph {text:?}; actual runs: {:?}",
                runs.iter().map(|(_, run, _, _)| run).collect::<Vec<_>>()
            )
        })
}

fn hover(app: &mut App, point: Point) {
    let _ = app.update(Message::Canvas(Edit::Hover(Some(point))));
}

fn assert_unrelated(before: &Document, after: &Document, ids: &[u64]) {
    for id in ids {
        assert_eq!(after.atom(*id), before.atom(*id), "Unrelated atom {id}");
    }
    let bonds = |doc: &Document| {
        doc.bonds
            .iter()
            .filter(|bond| ids.contains(&bond.a) || ids.contains(&bond.b))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(bonds(after), bonds(before), "Unrelated bonds");
}

fn assert_one_undo(app: &mut App, before: &Document) {
    let changed = app.tab.doc.clone();
    assert_ne!(&changed, before);
    let _ = app.update(Message::Undo);
    assert_eq!(&app.tab.doc, before);
    assert!(
        !app.tab.history.can_undo(),
        "One shortcut is one history entry"
    );
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, changed);
}

#[test]
fn delete_and_backspace_reset_hovered_atoms_before_deleting_them() {
    for (element, charge, isotope, named) in [
        ("N", 0, 0, Named::Delete),
        ("N", 1, 0, Named::Delete),
        ("N", 0, 15, Named::Backspace),
        ("C", 1, 0, Named::Backspace),
        ("C", 0, 13, Named::Delete),
    ] {
        let (mut app, target, unrelated) = fixture(element);
        app.tab.keyboard_drawing.leave();
        let atom = app.tab.doc.atom_mut(target).unwrap();
        atom.charge = charge;
        atom.isotope = isotope;
        let point = atom.position;
        hover(&mut app, point);
        let before = app.tab.doc.clone();

        press_delete_key(&mut app, named);

        let atom = app.tab.doc.atom(target).unwrap();
        assert_eq!(
            (atom.element.as_str(), atom.charge, atom.isotope),
            ("C", 0, 0)
        );
        assert_eq!(atom.display.carbons, None);
        assert_eq!(atom.display.hydrogens, None);
        assert_eq!(app.tab.doc.atoms.len(), before.atoms.len());
        assert_eq!(app.tab.doc.bonds, before.bonds);
        assert_eq!(app.tab.selected, [target]);
        assert_eq!(app.hovered_target().0, Some(target));

        press_delete_key(&mut app, named);
        assert!(app.tab.doc.atom(target).is_none());
        assert_unrelated(&before, &app.tab.doc, &unrelated);

        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc.atom(target).unwrap().element, "C");
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn delete_key_deletes_the_selection_over_plain_carbon_or_a_bond() {
    for offset in [0., -21.] {
        let (mut app, target, unrelated) = fixture("C");
        let point = app.tab.doc.atom(target).unwrap().position;
        hover(&mut app, point.offset(offset, 0.));

        press_delete_key(&mut app, Named::Delete);

        assert_eq!(app.tab.doc.atom(target).unwrap().element, "C");
        assert!(unrelated.iter().all(|id| app.tab.doc.atom(*id).is_none()));
    }
}

#[test]
fn delete_command_deletes_the_selection_over_a_heteroatom() {
    let (mut app, target, unrelated) = fixture("N");
    let point = app.tab.doc.atom(target).unwrap().position;
    hover(&mut app, point);

    let _ = app.update(Message::Delete);

    assert_eq!(app.tab.doc.atom(target).unwrap().element, "N");
    assert!(unrelated.iter().all(|id| app.tab.doc.atom(*id).is_none()));
}

#[test]
fn delete_key_resets_the_keyboard_drawing_atom() {
    let (mut app, target, unrelated) = fixture("O");
    let point = app.tab.doc.atom(unrelated[0]).unwrap().position;
    hover(&mut app, point);
    app.tab
        .keyboard_drawing
        .set_target(Target::Atom(target), &app.tab.doc);
    assert!(app.keyboard_drawing_active());
    assert_eq!(app.hovered_target().0, Some(unrelated[0]));

    press_delete_key(&mut app, Named::Delete);

    assert_eq!(app.tab.doc.atom(target).unwrap().element, "C");
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(target));
    assert_eq!(app.tab.selected, [target]);
    assert_eq!(app.tab.hover, Some((point, app.tab.file_epoch)));
}

#[test]
fn delete_key_deletes_the_selection_over_an_abbreviation() {
    let (mut app, target, unrelated) = fixture("O");
    let point = app.tab.doc.atom(target).unwrap().position;
    let methyl = app.tab.doc.add_atom("C", point.offset(42., 0.));
    app.tab.doc.add_bond(target, methyl, 1, "plain");
    app.tab
        .doc
        .contract(&[target, methyl], "OMe", "MeO")
        .unwrap();
    hover(&mut app, point);

    press_delete_key(&mut app, Named::Delete);

    assert_eq!(app.tab.doc.atom(target).unwrap().element, "O");
    assert!(app.tab.doc.abbreviation_containing(target).is_some());
    assert!(unrelated.iter().all(|id| app.tab.doc.atom(*id).is_none()));
}

#[test]
fn delete_key_deletes_a_selected_centroid_marker() {
    let (mut app, _, members) = fixture("C");
    app.tab.keyboard_drawing.leave();
    let marker = reshiki::projection::add_centroid(&mut app.tab.doc, &members).unwrap();
    let point = app.tab.doc.atom(marker).unwrap().position;
    app.tab.selected = vec![marker];
    hover(&mut app, point);
    assert_eq!(app.hovered_target().0, Some(marker));

    press_delete_key(&mut app, Named::Delete);

    assert!(app.tab.doc.atom(marker).is_none());
    assert!(members.iter().all(|id| app.tab.doc.atom(*id).is_some()));
}

#[test]
fn delete_key_keeps_crystal_site_charge() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = reshiki::crystal::read(
        "cif",
        include_str!("../../../tests/fixtures/crystal/nacl.cif"),
    )
    .unwrap()
    .0;
    let before = app.tab.doc.clone();
    let atom = before
        .atoms
        .iter()
        .find(|atom| atom.element == "Cl")
        .unwrap();
    hover(&mut app, atom.position);

    press_delete_key(&mut app, Named::Delete);

    let carbon = app.tab.doc.atom(atom.id).unwrap();
    assert_eq!(carbon.element, "C");
    assert_eq!(carbon.charge, atom.charge);
    assert_eq!(app.tab.doc.models, before.models);
    assert_eq!(app.status, "C−: charge kept · Edit atom label to change it");

    let converted = app.tab.doc.clone();
    press_delete_key(&mut app, Named::Delete);
    assert!(app.tab.doc.atom(atom.id).is_none());

    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, converted);
    assert_one_undo(&mut app, &before);
}

#[test]
fn element_hotkey_keeps_crystal_charge_but_resets_ordinary_charge() {
    for crystal in [true, false] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = if crystal {
            reshiki::crystal::read(
                "cif",
                include_str!("../../../tests/fixtures/crystal/nacl.cif"),
            )
            .unwrap()
            .0
        } else {
            let mut doc = Document::default();
            let id = doc.add_atom("Cl", Point::default());
            doc.atom_mut(id).unwrap().charge = -1;
            doc
        };
        let atom = app
            .tab
            .doc
            .atoms
            .iter()
            .find(|atom| atom.element == "Cl")
            .unwrap()
            .clone();
        let before = app.tab.doc.clone();
        hover(&mut app, atom.position);
        key(&mut app, "b");
        assert!(!app.error, "{}", app.status);
        let replaced = app.tab.doc.atom(atom.id).unwrap();
        assert_eq!(replaced.element, "Br");
        assert_eq!(replaced.charge, if crystal { -1 } else { 0 });
        assert_eq!(replaced.no_implicit, crystal);
        assert_eq!(app.tab.doc.models, before.models);
        if crystal {
            assert_eq!(
                app.status,
                "Br−: charge kept · Edit atom label to change it"
            );
            assert_eq!(
                reshiki::models3d::crystal::composition(&app.tab.doc, &[])
                    .unwrap()
                    .formula,
                "BrCl3Na4"
            );
        } else {
            assert_eq!(app.status, "Atom shortcut applied");
        }
        assert_one_undo(&mut app, &before);
    }
}

#[test]
fn aniline_and_toluene_dimethyl_shortcut_grows_on_the_hovered_center() {
    for element in ["C", "N"] {
        let (mut app, target, unrelated) = fixture(element);
        let before = app.tab.doc.clone();
        let point = app.tab.doc.atom(target).unwrap().position;
        hover(&mut app, point);
        key(&mut app, "9");
        assert!(!app.error, "{element}: {}", app.status);
        let added: Vec<_> = app
            .tab
            .doc
            .atoms
            .iter()
            .filter(|atom| before.atom(atom.id).is_none())
            .collect();
        assert_eq!(
            added.len(),
            2,
            "Two methyls, without an inserted carbon center on N"
        );
        assert!(added.iter().all(|atom| atom.element == "C"));
        for atom in added {
            let bonds: Vec<_> = app
                .tab
                .doc
                .bonds
                .iter()
                .filter(|bond| bond.a == atom.id || bond.b == atom.id)
                .collect();
            assert_eq!(bonds.len(), 1);
            assert!(bonds[0].a == target || bonds[0].b == target);
            assert_eq!(bonds[0].order, 1);
        }
        assert_eq!(app.tab.doc.atom(target).unwrap().element, element);
        assert_eq!(app.tab.doc.atom(target).unwrap().position, point);
        assert_eq!(
            app.tab.selected,
            vec![target],
            "Keep the growth hotspot on its center"
        );
        assert_unrelated(&before, &app.tab.doc, &unrelated);
        assert_one_undo(&mut app, &before);
    }
}

#[test]
fn dimethyl_rejects_insufficient_heteroatom_valence_without_adding_a_carbon() {
    // Aniline is the native ChemDraw parity oracle above. These are ReShiki
    // chemistry/transaction contracts, not claims about ChemDraw's warnings.
    for element in ["O", "S", "P", "N"] {
        let (mut app, target, unrelated) = fixture(element);
        if element == "N" {
            let other = app.tab.doc.add_atom(
                "C",
                app.tab
                    .doc
                    .atom(target)
                    .unwrap()
                    .position
                    .offset(21., -36.373),
            );
            app.tab.doc.add_bond(target, other, 1, "plain");
        }
        let before = app.tab.doc.clone();
        let point = before.atom(target).unwrap().position;
        hover(&mut app, point);
        key(&mut app, "9");
        assert!(
            app.error,
            "{element}: insufficient/unsupported valence must not choose another group"
        );
        assert!(app.status.contains("two methyl groups"));
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.selected, unrelated);
        assert!(!app.tab.history.can_undo());
    }
    for element in ["N", "O", "S"] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = Document::default();
        let target = app.tab.doc.add_atom(element, Point::default());
        let before = app.tab.doc.clone();
        hover(&mut app, Point::default());
        key(&mut app, "9");
        assert!(!app.error, "{element}: {}", app.status);
        assert_eq!(app.tab.doc.atoms.len(), 3);
        assert_eq!(app.tab.doc.bonds.len(), 2);
        assert!(
            app.tab
                .doc
                .bonds
                .iter()
                .all(|bond| (bond.a == target || bond.b == target) && bond.order == 1)
        );
        assert_eq!(app.tab.doc.atom(target).unwrap().element, element);
        assert_one_undo(&mut app, &before);
    }
}

#[test]
fn saturated_ring_hotkeys_share_the_aniline_nitrogen_without_an_extra_carbon() {
    // ChemDraw 26's aniline+6 file is the independent N-phenylpiperidine
    // graph oracle. The same valid sharing applies to its smaller ring family.
    for (shortcut, size) in [("6", 6), ("7", 5), ("u", 4), ("v", 3)] {
        let (mut app, target, unrelated) = fixture("N");
        let before = app.tab.doc.clone();
        let point = before.atom(target).unwrap().position;
        hover(&mut app, point);
        key(&mut app, shortcut);
        assert!(!app.error, "{shortcut}: {}", app.status);
        let mut ring: Vec<_> = app
            .tab
            .doc
            .atoms
            .iter()
            .filter(|atom| before.atom(atom.id).is_none())
            .map(|atom| atom.id)
            .collect();
        assert_eq!(
            ring.len(),
            size - 1,
            "The existing nitrogen is one of the ring vertices"
        );
        assert!(
            ring.iter()
                .all(|id| app.tab.doc.atom(*id).unwrap().element == "C")
        );
        ring.push(target);
        let ring_bonds: Vec<_> = app
            .tab
            .doc
            .bonds
            .iter()
            .filter(|bond| ring.contains(&bond.a) && ring.contains(&bond.b))
            .collect();
        assert_eq!(ring_bonds.len(), size);
        assert!(ring_bonds.iter().all(|bond| bond.order == 1));
        for id in &ring {
            assert_eq!(
                ring_bonds
                    .iter()
                    .filter(|bond| bond.a == *id || bond.b == *id)
                    .count(),
                2
            );
        }
        assert_eq!(
            app.tab
                .doc
                .bonds
                .iter()
                .filter(|bond| bond.a == target || bond.b == target)
                .count(),
            3
        );
        assert_eq!(app.tab.doc.atom(target).unwrap().element, "N");
        assert_eq!(app.tab.doc.atom(target).unwrap().charge, 0);
        assert_eq!(app.tab.doc.atom(target).unwrap().position, point);
        assert_eq!(app.tab.doc.bonds.len(), before.bonds.len() + size);
        assert_unrelated(&before, &app.tab.doc, &unrelated);
        assert_one_undo(&mut app, &before);
    }
    // Explicitly entered hydrogens remain a protected chemical constraint.
    for shortcut in ["9", "6", "7", "u", "v"] {
        let (mut app, target, _) = fixture("N");
        app.tab.doc =
            reshiki::atom_text::apply(&app.tab.doc, target, "NH2", reshiki::atom_text::Mode::Auto)
                .unwrap();
        let before = app.tab.doc.clone();
        hover(&mut app, before.atom(target).unwrap().position);
        key(&mut app, shortcut);
        assert!(
            app.error,
            "{shortcut}: fixed hydrogens require an explicit edit"
        );
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn aniline_group_hotkeys_keep_valid_acetyl_tert_butyl_and_phenyl_attachments() {
    // K matches the native reference. Native 2/3 produce a neutral nitrogen
    // valence warning; ReShiki deliberately keeps these valid group attachments.
    for (shortcut, added_c, added_o) in [("2", 2, 1), ("K", 4, 0), ("3", 6, 0), ("a", 6, 0)] {
        let (mut app, target, unrelated) = fixture("N");
        let before = app.tab.doc.clone();
        hover(&mut app, before.atom(target).unwrap().position);
        key(&mut app, shortcut);
        assert!(!app.error, "{shortcut}: {}", app.status);
        let added: Vec<_> = app
            .tab
            .doc
            .atoms
            .iter()
            .filter(|atom| before.atom(atom.id).is_none())
            .collect();
        assert_eq!(
            added.iter().filter(|atom| atom.element == "C").count(),
            added_c
        );
        assert_eq!(
            added.iter().filter(|atom| atom.element == "O").count(),
            added_o
        );
        assert_eq!(added.len(), added_c + added_o);
        let neighbors: Vec<_> = app
            .tab
            .doc
            .bonds
            .iter()
            .filter_map(|bond| {
                if bond.a == target {
                    Some((bond.b, bond.order))
                } else if bond.b == target {
                    Some((bond.a, bond.order))
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(neighbors.len(), 2);
        assert!(neighbors.iter().all(|(_, order)| *order == 1));
        assert_eq!(
            neighbors
                .iter()
                .filter(|(id, _)| before.atom(*id).is_none())
                .count(),
            1
        );
        let attached = neighbors
            .iter()
            .find(|(id, _)| before.atom(*id).is_none())
            .unwrap()
            .0;
        assert_eq!(app.tab.doc.atom(attached).unwrap().element, "C");
        if shortcut == "2" {
            assert!(app.tab.doc.bonds.iter().any(|bond| bond.order == 2
                && ((bond.a == attached && app.tab.doc.atom(bond.b).unwrap().element == "O")
                    || (bond.b == attached && app.tab.doc.atom(bond.a).unwrap().element == "O"))));
        }
        assert_unrelated(&before, &app.tab.doc, &unrelated);
        assert_one_undo(&mut app, &before);
    }
}

#[test]
fn single_bond_shortcut_grows_on_hovered_silicon_and_boron_ring_atoms() {
    for element in ["Si", "B"] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.bond_drawing.length = 42.;
        app.tab.doc = reshiki::rings::Preset::Regular.document(42., false);
        let target = app.tab.doc.atoms[0].id;
        app.tab.doc.atom_mut(target).unwrap().element = element.into();
        app.tab.selected = vec![app.tab.doc.atoms[1].id];
        let before = app.tab.doc.clone();
        hover(&mut app, before.atom(target).unwrap().position);
        key(&mut app, "1");
        assert!(!app.error, "{element}: {}", app.status);

        let doc = &app.tab.doc;
        assert_eq!(doc.atoms.len(), before.atoms.len() + 1, "{element}");
        assert_eq!(doc.bonds.len(), before.bonds.len() + 1, "{element}");
        let added = doc
            .atoms
            .iter()
            .find(|atom| before.atom(atom.id).is_none())
            .unwrap();
        assert!(
            doc.bonds
                .iter()
                .any(|bond| bond.connects(target, added.id) && bond.order == 1),
            "{element}: expected a new single bond on the hovered atom"
        );
        doc.validate().unwrap();
        assert_one_undo(&mut app, &before);
    }
}

#[test]
fn atom_growth_keys_preserve_the_target_and_add_the_documented_carbon_graph() {
    for (shortcut, order, display, added_c, added_o) in [
        (",", 1, "plain", 1, 0),
        ("0", 1, "plain", 1, 0),
        ("1", 1, "plain", 1, 0),
        ("4", 1, "wedge", 1, 0),
        ("5", 1, "hash", 1, 0),
        ("8", 2, "plain", 1, 0),
        ("z", 3, "plain", 1, 0),
        ("2", 2, "plain", 1, 1),
        ("9", 1, "plain", 2, 0),
        ("K", 1, "plain", 3, 0),
    ] {
        let (mut app, target, unrelated) = fixture("C");
        let before = app.tab.doc.clone();
        let point = before.atom(target).unwrap().position;
        hover(&mut app, point);
        key(&mut app, shortcut);
        assert!(!app.error, "{shortcut}: {}", app.status);
        let added: Vec<_> = app
            .tab
            .doc
            .atoms
            .iter()
            .filter(|atom| before.atom(atom.id).is_none())
            .collect();
        assert_eq!(
            added.iter().filter(|atom| atom.element == "C").count(),
            added_c,
            "{shortcut}: added carbons"
        );
        assert_eq!(
            added.iter().filter(|atom| atom.element == "O").count(),
            added_o,
            "{shortcut}: added oxygens"
        );
        assert_eq!(added.len(), added_c + added_o);
        assert!(
            added.iter().all(|atom| app
                .tab
                .doc
                .bonds
                .iter()
                .any(|bond| (bond.a == target && bond.b == atom.id)
                    || (bond.b == target && bond.a == atom.id))),
            "{shortcut}: new atoms attach directly to the carbon hotspot"
        );
        assert!(
            app.tab
                .doc
                .bonds
                .iter()
                .filter(|bond| (bond.a == target && before.atom(bond.b).is_none())
                    || (bond.b == target && before.atom(bond.a).is_none()))
                .any(|bond| bond.order == order && bond.display == display),
            "{shortcut}: bond order/style"
        );
        assert_eq!(app.tab.doc.atom(target).unwrap().position, point);
        assert_eq!(app.tab.doc.atom(target).unwrap().element, "C");
        assert_unrelated(&before, &app.tab.doc, &unrelated);
        assert_one_undo(&mut app, &before);
    }
}

fn draw_chain(keys: &str) -> App {
    draw_chain_at(keys, 42.)
}

fn draw_chain_at(keys: &str, length: f32) -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::default();
    app.tab.bond_drawing.length = length;
    for ch in keys.chars() {
        key(&mut app, &ch.to_string());
        assert!(!app.error, "{keys} at {ch}: {}", app.status);
    }
    app
}

#[test]
fn cyclic_growth_closes_cyclohexane_and_crown_ether_on_the_original_atom() {
    for (keys, size, length) in [
        ("000000".to_owned(), 6, 42.),
        ("0o11".repeat(6), 18, 42.),
        ("0o11".repeat(6), 18, 18.),
        (format!("c{}", "0o11".repeat(6)), 18, 60.),
    ] {
        let (prefix, last) = keys.split_at(keys.len() - 1);
        let mut app = draw_chain_at(prefix, length);
        let open = app.tab.doc.clone();
        assert_eq!((open.atoms.len(), open.bonds.len()), (size, size - 1));
        let start = Target::Atom(open.atoms[0].id);
        let end = Target::Atom(open.atoms[size - 1].id);
        assert_eq!(app.tab.keyboard_drawing.target(), end);
        let history = app.tab.history.undo_frames().len();

        key(&mut app, last);
        assert!(!app.error, "{keys}: {}", app.status);
        let closed = app.tab.doc.clone();
        assert_eq!((closed.atoms.len(), closed.bonds.len()), (size, size));
        assert_eq!(app.tab.keyboard_drawing.target(), start);
        assert_eq!(app.tab.selected, [open.atoms[0].id]);
        assert_eq!(app.tab.history.undo_frames().len(), history + 1);
        for (i, atom) in open.atoms.iter().enumerate() {
            let next = &open.atoms[(i + 1) % size];
            let element = if size == 18 && i % 3 == 1 { "O" } else { "C" };
            let saved = closed.atom(atom.id).unwrap();
            assert_eq!(saved.position, atom.position);
            assert_eq!(saved.element, element);
            assert!(
                closed
                    .bonds
                    .iter()
                    .any(|bond| bond.connects(atom.id, next.id) && bond.order == 1)
            );
            assert!((atom.position.distance(next.position) - length).abs() < 0.001);
        }
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, open);
        assert_eq!(app.tab.keyboard_drawing.target(), end);
        key(&mut app, last);
        assert_eq!(app.tab.doc, closed);
        let _ = app.update(Message::Undo);
        let _ = app.update(Message::Redo);
        assert_eq!(app.tab.doc, closed);
        assert_eq!(app.tab.keyboard_drawing.target(), start);
    }
}

#[test]
fn comma_branches_in_place_and_hover_growth_does_not_auto_close() {
    let app = draw_chain(",");
    let start = app.tab.doc.atoms[0].id;
    assert_eq!(app.tab.keyboard_drawing.target(), Target::Atom(start));
    assert_eq!(app.tab.keyboard_drawing.chain_start(start), None);

    let mut app = draw_chain("c");
    let _ = app.update(Message::KeyboardDrawing(
        crate::app::keyboard_drawing::Action::Leave,
    ));
    let first = app.tab.doc.atoms[0].position;
    hover(&mut app, first);
    for _ in 0..5 {
        key(&mut app, "0");
        assert!(!app.error, "{}", app.status);
        assert_eq!(
            app.tab.hover.unwrap().0,
            app.tab.doc.atoms.last().unwrap().position
        );
    }
    let before = app.tab.doc.clone();
    key(&mut app, "0");
    assert!(app.error);
    assert_eq!(app.tab.doc, before);
    hover(&mut app, first);
    key(&mut app, ",");
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.hover.unwrap().0, first);
    assert_eq!(app.tab.selected, [app.tab.doc.atoms[0].id]);
}

#[test]
fn repeated_ones_keep_an_open_zigzag() {
    let app = draw_chain("111111");
    let doc = &app.tab.doc;
    assert_eq!((doc.atoms.len(), doc.bonds.len()), (7, 6));
    for atoms in doc.atoms.windows(3) {
        let [a, b, c] = [atoms[0].position, atoms[1].position, atoms[2].position];
        assert!(a.x < b.x && b.x < c.x);
        assert!((a.y - c.y).abs() < 0.001);
        assert!((a.distance(c) - 42. * 3_f32.sqrt()).abs() < 0.001);
    }
}

#[test]
fn cyclic_growth_rejects_unrelated_overlaps_and_saturated_starts_atomically() {
    let mut blocked = draw_chain("000");
    let occupied = blocked.tab.doc.atoms[3].position;
    let _ = blocked.update(Message::Undo);
    blocked.tab.doc.add_atom("O", occupied);

    let mut saturated = draw_chain("00000");
    saturated.tab.doc.atoms[0].element = "F".into();
    for mut app in [blocked, saturated] {
        let before = app.tab.doc.clone();
        let history = app.tab.history.undo_frames().len();
        let target = app.tab.keyboard_drawing.target();
        key(&mut app, "0");
        assert!(app.error, "{}", app.status);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.history.undo_frames().len(), history);
        assert_eq!(app.tab.keyboard_drawing.target(), target);
    }
}

#[test]
fn moving_within_the_tip_keeps_growth_but_escape_and_manual_marks_stop_it() {
    for interrupt in [
        None,
        Some(Message::Escape),
        Some(Message::ContextKey("[".into())),
    ] {
        let mut app = draw_chain("00000");
        let tip = app.tab.doc.atoms[5].position;
        hover(&mut app, tip.offset(0.5, 0.));
        assert!(!app.tab.keyboard_drawing.camera_target(
            tip.offset(1., 0.),
            Target::Atom(app.tab.doc.atoms[5].id),
            &app.tab.doc,
        ));
        let interrupted = interrupt.is_some();
        if let Some(message) = interrupt {
            let _ = app.update(message);
        }
        key(&mut app, "0");
        assert_eq!(app.error, interrupted, "{}", app.status);
        assert_eq!(app.tab.doc.bonds.len(), if interrupted { 5 } else { 6 });
    }
}

#[test]
fn navigating_away_and_back_forgets_the_automatic_ring_start() {
    let mut app = draw_chain("0");
    for (named, index) in [(Named::ArrowLeft, 0), (Named::ArrowRight, 1)] {
        let arrow = Key::Named(named);
        let _ = app.update(key_message(&arrow, &arrow, Modifiers::SHIFT).unwrap());
        assert_eq!(
            app.tab.keyboard_drawing.target(),
            Target::Atom(app.tab.doc.atoms[index].id)
        );
    }
    for _ in 0..4 {
        key(&mut app, "0");
        assert!(!app.error, "{}", app.status);
    }
    let before = app.tab.doc.clone();
    key(&mut app, "0");
    assert!(app.error, "{}", app.status);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn terminal_carbonyl_keeps_carbon_on_the_chain_and_oxygen_on_the_other_side() {
    let close = |actual: Point, expected: Point| {
        assert!(
            actual.distance(expected) < 0.0002,
            "{actual:?} != {expected:?}"
        );
    };
    for length in [24_f32, 42., 60.] {
        for degrees in [0_f32, 17.3, 90., 211.] {
            for mirror in [-1_f32, 1.] {
                let (sin, cos) = degrees.to_radians().sin_cos();
                let world = |x: f32, y: f32| {
                    Point::new(
                        137. + x * cos - mirror * y * sin,
                        -91. + x * sin + mirror * y * cos,
                    )
                };
                let dx = 3_f32.sqrt() * length / 2.;
                let (mut app, _) = App::new();
                app.tab.busy = false;
                app.tab.doc = Document::default();
                app.tab.bond_drawing.length = length;
                let first = app.tab.doc.add_atom("C", world(-2. * dx, 0.));
                let previous = app.tab.doc.add_atom("C", world(-dx, length / 2.));
                let target = app.tab.doc.add_atom("C", world(0., 0.));
                app.tab.doc.add_bond(first, previous, 1, "plain");
                app.tab.doc.add_bond(previous, target, 1, "plain");
                let before = app.tab.doc.clone();
                hover(&mut app, world(0., 0.));
                key(&mut app, "2");
                assert!(!app.error, "{length}, {degrees}, {mirror}: {}", app.status);
                let methyl = app
                    .tab
                    .doc
                    .atoms
                    .iter()
                    .find(|atom| before.atom(atom.id).is_none() && atom.element == "C")
                    .unwrap();
                let oxygen = app
                    .tab
                    .doc
                    .atoms
                    .iter()
                    .find(|atom| atom.element == "O")
                    .unwrap();
                close(methyl.position, world(dx, length / 2.));
                close(oxygen.position, world(0., -length));
                assert_eq!(app.tab.selected, vec![methyl.id]);
                let methyl_id = methyl.id;
                let carbonyl = app.tab.doc.clone();
                assert_one_undo(&mut app, &before);
                key(&mut app, "1");
                assert!(!app.error, "Continue carbon chain: {}", app.status);
                let added = app
                    .tab
                    .doc
                    .atoms
                    .iter()
                    .find(|atom| carbonyl.atom(atom.id).is_none())
                    .unwrap();
                assert!(
                    app.tab
                        .doc
                        .bonds
                        .iter()
                        .any(|bond| (bond.a == methyl_id && bond.b == added.id)
                            || (bond.b == methyl_id && bond.a == added.id))
                );
                let continued = app.tab.doc.clone();
                let _ = app.update(Message::Undo);
                assert_eq!(app.tab.doc, carbonyl);
                let _ = app.update(Message::Undo);
                assert_eq!(app.tab.doc, before);
                assert!(!app.tab.history.can_undo());
                let _ = app.update(Message::Redo);
                let _ = app.update(Message::Redo);
                assert_eq!(app.tab.doc, continued);
            }
        }
    }
    // With just a horizontal incoming bond, its normal +60° growth goes to
    // carbon and the remaining -60° direction goes to oxygen.
    let (mut app, a, target, unrelated) = bond_fixture();
    reshiki::atom_labels::refresh::Refresh::calculate(&app.tab.doc, &Default::default())
        .unwrap()
        .apply(&mut app.tab.doc);
    let before = app.tab.doc.clone();
    hover(&mut app, Point::new(42., 0.));
    key(&mut app, "2");
    assert!(!app.error, "{}", app.status);
    let methyl = app
        .tab
        .doc
        .atoms
        .iter()
        .find(|atom| before.atom(atom.id).is_none() && atom.element == "C")
        .unwrap();
    let oxygen = app
        .tab
        .doc
        .atoms
        .iter()
        .find(|atom| atom.element == "O")
        .unwrap();
    close(methyl.position, Point::new(63., 21. * 3_f32.sqrt()));
    close(oxygen.position, Point::new(63., -21. * 3_f32.sqrt()));
    assert_eq!(app.tab.doc.atom(a), before.atom(a));
    assert_eq!(
        app.tab.doc.atom(target).unwrap().position,
        Point::new(42., 0.)
    );
    assert_unrelated(&before, &app.tab.doc, &unrelated);
    assert_one_undo(&mut app, &before);
}

#[test]
fn internal_carbonyl_adds_only_oxygen_and_keeps_the_existing_carbon_hotspot() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::default();
    let target = app.tab.doc.add_atom("C", Point::default());
    for x in [-21. * 3_f32.sqrt(), 21. * 3_f32.sqrt()] {
        let other = app.tab.doc.add_atom("C", Point::new(x, 21.));
        app.tab.doc.add_bond(target, other, 1, "plain");
    }
    let before = app.tab.doc.clone();
    hover(&mut app, Point::default());
    key(&mut app, "2");
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.atoms.len(), before.atoms.len() + 1);
    let oxygen = app
        .tab
        .doc
        .atoms
        .iter()
        .find(|atom| atom.element == "O")
        .unwrap();
    assert!(oxygen.position.distance(Point::new(0., -42.)) < 0.0002);
    assert_eq!(app.tab.selected, vec![target]);
    assert_one_undo(&mut app, &before);
}

#[test]
fn far_hydrogen_label_targets_its_atom_for_growth_replacement_charge_and_properties() {
    for zoom in [0.5, 1., 3.] {
        for shortcut in ["1", "9", "o", "O", "+", "g", "?"] {
            let (mut app, target, unrelated) = fixture("N");
            app.tab.camera.zoom = zoom;
            // A large but valid label makes this independent of the center's
            // zoom-scaled hit radius at every tested zoom.
            app.tab.doc.atom_mut(target).unwrap().text_style =
                Some(reshiki::typography::TextStyle {
                    size_pt: 24.,
                    ..Default::default()
                });
            let point = glyph_center(&app.tab.doc, "2");
            assert!(point.distance(app.tab.doc.atom(target).unwrap().position) > 10. / zoom);
            assert_eq!(
                app.tab.doc.nearest(point, 10. / zoom),
                None,
                "Not a center or abbreviation hit"
            );
            let before = app.tab.doc.clone();
            // An unrelated single-atom selection would have been the fallback
            // target before ordinary label bounds participated in hit testing.
            app.tab.selected = vec![unrelated[0]];
            hover(&mut app, point);
            key(&mut app, shortcut);
            assert!(!app.error, "{zoom}, {shortcut}: {}", app.status);
            assert_unrelated(&before, &app.tab.doc, &unrelated);
            match shortcut {
                "1" => assert!(
                    app.tab
                        .doc
                        .bonds
                        .iter()
                        .any(|bond| (bond.a == target && before.atom(bond.b).is_none())
                            || (bond.b == target && before.atom(bond.a).is_none()))
                ),
                "9" => assert_eq!(app.tab.doc.atoms.len(), before.atoms.len() + 2),
                "o" => assert_eq!(app.tab.doc.atom(target).unwrap().element, "O"),
                "O" => assert_eq!(app.tab.doc.abbreviation(target).unwrap().label, "OMe"),
                "+" => assert_eq!(app.tab.doc.atom(target).unwrap().charge, 1),
                "g" | "?" => {
                    assert_eq!(app.tab.selected, vec![target]);
                    assert_eq!(app.tab.doc, before);
                    assert!(!app.tab.history.can_undo());
                }
                _ => unreachable!(),
            }
            if !matches!(shortcut, "g" | "?") {
                assert_one_undo(&mut app, &before);
            }
        }
    }
}

#[test]
fn clicked_hydrogen_label_targets_its_atom_after_real_mouse_press_and_release() {
    use crate::canvas::label_click_tests::{aniline, click_edits, subscript_ink};
    for zoom in [0.5, 1.99, 3.] {
        for rulers in [false, true] {
            for previously_selected in [false, true] {
                let (mut app, _) = App::new();
                app.tab.busy = false;
                let (doc, target) = aniline();
                let point = subscript_ink(&doc);
                assert!(doc.nearest(point, 10. / zoom).is_none());
                app.tab.doc = doc;
                app.tab.camera = crate::canvas::Camera {
                    center: Point::new(7., -9.),
                    zoom,
                };
                app.tab.selected = if previously_selected {
                    vec![app.tab.doc.atoms[1].id]
                } else {
                    vec![]
                };
                let before = app.tab.doc.clone();
                let edits = click_edits(
                    &app.tab.doc,
                    &app.tab.selected,
                    app.tab.camera,
                    point,
                    rulers,
                );
                assert!(matches!(
                    edits.as_slice(),
                    [Edit::PointerHover(Some(_)), Edit::Hover(None), Edit::Select(ids)]
                        if ids.as_slice() == [target]
                ));
                for edit in edits {
                    let _ = app.update(Message::Canvas(edit));
                }
                assert_eq!(app.tab.doc, before);
                assert_eq!(app.tab.selected, vec![target]);
                assert!(app.tab.hover.is_none(), "Gestures still invalidate hover");
                assert!(!app.tab.history.can_undo(), "Selecting does not edit");
                // No pointer motion after mouse-up: the click's atom selection
                // must carry this key even though the gesture cleared hover.
                key(&mut app, "9");
                assert!(!app.error, "{zoom}, rulers={rulers}: {}", app.status);
                assert_eq!(app.tab.doc.atoms.len(), 9);
                assert_eq!(app.tab.doc.bonds.len(), 9);
                let added: Vec<_> = app
                    .tab
                    .doc
                    .atoms
                    .iter()
                    .filter(|atom| before.atom(atom.id).is_none())
                    .collect();
                assert_eq!(added.len(), 2);
                for atom in added {
                    assert_eq!(atom.element, "C");
                    assert!(app.tab.doc.bonds.iter().any(|bond| {
                        (bond.a == target && bond.b == atom.id)
                            || (bond.b == target && bond.a == atom.id)
                    }));
                }
                for bond in &before.bonds {
                    assert!(app.tab.doc.bonds.contains(bond), "Original ring is intact");
                }
                assert_one_undo(&mut app, &before);
            }
        }
    }
}

#[test]
fn stacked_label_empty_corner_keeps_neighbor_click_and_hover_targets() {
    use crate::canvas::label_click_tests::{click_edits, stacked_label_neighbor, subscript_ink};
    for zoom in [0.5, 1., 3.] {
        for click in [false, true] {
            for shortcut in ["1", "f", "+", "g"] {
                let (mut app, _) = App::new();
                app.tab.busy = false;
                let (doc, nitrogen, oxygen) = stacked_label_neighbor();
                let point = doc.atom(oxygen).unwrap().position;
                assert_eq!(doc.nearest(point, 10. / zoom), Some(oxygen));
                // The visible outer H₂ still belongs to N; only its empty
                // surrounding rectangle must yield to the neighboring O.
                assert_eq!(
                    reshiki::scene::atom_label_hit(&doc, subscript_ink(&doc), 0.),
                    Some(nitrogen)
                );
                app.tab.doc = doc;
                app.tab.camera.zoom = zoom;
                app.tab.selected = vec![nitrogen];
                let before = app.tab.doc.clone();
                if click {
                    for edit in click_edits(&app.tab.doc, &[], app.tab.camera, point, false) {
                        let _ = app.update(Message::Canvas(edit));
                    }
                    assert_eq!(app.tab.selected, vec![oxygen]);
                    assert!(app.tab.hover.is_none());
                } else {
                    hover(&mut app, point);
                }
                key(&mut app, shortcut);
                assert!(
                    !app.error,
                    "{zoom}, click={click}, {shortcut}: {}",
                    app.status
                );
                let nitrogen_after = app.tab.doc.atom(nitrogen).unwrap();
                assert_eq!(nitrogen_after.element, "N");
                assert_eq!(nitrogen_after.explicit_h, 2);
                assert_eq!(nitrogen_after.charge, 0);
                assert_eq!(nitrogen_after.position, Point::default());
                let bonds_at_nitrogen = |doc: &Document| {
                    doc.bonds
                        .iter()
                        .filter(|bond| bond.a == nitrogen || bond.b == nitrogen)
                        .cloned()
                        .collect::<Vec<_>>()
                };
                assert_eq!(bonds_at_nitrogen(&app.tab.doc), bonds_at_nitrogen(&before));
                match shortcut {
                    "1" => assert!(app.tab.doc.bonds.iter().any(|bond| {
                        (bond.a == oxygen && before.atom(bond.b).is_none())
                            || (bond.b == oxygen && before.atom(bond.a).is_none())
                    })),
                    "f" => assert_eq!(app.tab.doc.atom(oxygen).unwrap().element, "F"),
                    "+" => assert_eq!(app.tab.doc.atom(oxygen).unwrap().charge, 1),
                    "g" => {
                        assert_eq!(app.tab.selected, vec![oxygen]);
                        assert_eq!(app.tab.doc, before);
                        assert!(!app.tab.history.can_undo());
                    }
                    _ => unreachable!(),
                }
                if shortcut != "g" {
                    assert_one_undo(&mut app, &before);
                }
            }
        }
    }
}

#[test]
fn clicked_atom_label_does_not_bypass_the_modal_text_editor() {
    use crate::canvas::label_click_tests::{aniline, click_edits, subscript_ink};
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let (doc, target) = aniline();
    app.tab.doc = doc;
    app.tab.camera.zoom = 1.99;
    for edit in click_edits(
        &app.tab.doc,
        &[],
        app.tab.camera,
        subscript_ink(&app.tab.doc),
        false,
    ) {
        let _ = app.update(Message::Canvas(edit));
    }
    assert_eq!(app.tab.selected, vec![target]);
    let before = app.tab.doc.clone();
    let _ = app.update(Message::AtomText(super::super::atom_text::Action::Begin(
        Some(target),
    )));
    assert!(app.tab.atom_text.is_some());
    key(&mut app, "9");
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn label_hotspots_follow_hydrogen_position_isotopes_charge_and_abbreviations() {
    for variant in [
        "left",
        "right",
        "above",
        "below",
        "isotope",
        "charge",
        "carbon",
        "variable",
        "abbreviation",
    ] {
        let (mut app, target, unrelated) = fixture("N");
        let glyph = match variant {
            "carbon" => {
                app.tab.doc = reshiki::atom_text::apply(
                    &app.tab.doc,
                    target,
                    "C",
                    reshiki::atom_text::Mode::Auto,
                )
                .unwrap();
                app.tab.doc.atom_mut(target).unwrap().label_h = 3;
                "3"
            }
            "variable" => {
                app.tab.doc = reshiki::atom_text::apply(
                    &app.tab.doc,
                    target,
                    "Rlong",
                    reshiki::atom_text::Mode::Text,
                )
                .unwrap();
                "g"
            }
            "abbreviation" => {
                app.tab.doc = reshiki::atom_text::apply(
                    &app.tab.doc,
                    target,
                    "OMe",
                    reshiki::atom_text::Mode::Group,
                )
                .unwrap();
                "e"
            }
            "isotope" => {
                app.tab.doc.atom_mut(target).unwrap().isotope = 15;
                "1"
            }
            "charge" => {
                app.tab.doc.atom_mut(target).unwrap().charge = 1;
                "+"
            }
            _ => {
                app.tab
                    .doc
                    .atom_mut(target)
                    .unwrap()
                    .display
                    .hydrogen_position = match variant {
                    "left" => HydrogenPosition::Left,
                    "above" => HydrogenPosition::Above,
                    "below" => HydrogenPosition::Below,
                    _ => HydrogenPosition::Right,
                };
                "2"
            }
        };
        app.tab.doc.atom_mut(target).unwrap().text_style = Some(reshiki::typography::TextStyle {
            size_pt: 24.,
            ..Default::default()
        });
        let before = app.tab.doc.clone();
        let point = glyph_center(&before, glyph);
        assert!(
            point.distance(before.atom(target).unwrap().position) > 10.,
            "{variant}: glyph must extend beyond center target"
        );
        app.tab.selected = vec![unrelated[0]];
        hover(&mut app, point);
        key(&mut app, "g");
        assert_eq!(
            app.tab.selected,
            vec![target],
            "{variant}: visible label owns the hotspot"
        );
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn every_atom_label_key_replaces_the_hovered_atom_and_is_one_undo_step() {
    // Published atom-label contracts, checked through dispatch and the app;
    // this deliberately does not derive expectations from atom_label().
    let elements = [
        ("b", "Br"),
        ("B", "B"),
        ("c", "C"),
        ("C", "Cl"),
        ("l", "Cl"),
        ("f", "F"),
        ("h", "H"),
        ("i", "I"),
        ("L", "Li"),
        ("n", "N"),
        ("w", "N"),
        ("o", "O"),
        ("q", "O"),
        ("p", "P"),
        ("s", "S"),
        ("S", "Si"),
    ];
    let groups = [
        ("A", "Ac"),
        ("e", "Et"),
        ("E", "CO2Me"),
        ("F", "CF3"),
        ("H", "Cbz"),
        ("m", "Me"),
        ("M", "MgBr"),
        ("Z", "N3"),
        ("N", "NO2"),
        ("O", "OMe"),
        ("P", "Ph"),
        ("Q", "Fmoc"),
        ("y", "Boc"),
    ];
    for source in ["C", "N"] {
        for (shortcut, expected, group) in elements
            .into_iter()
            .map(|(key, value)| (key, value, false))
            .chain(groups.into_iter().map(|(key, value)| (key, value, true)))
        {
            let (mut app, target, unrelated) = fixture(source);
            let point = if source == "N" {
                glyph_center(&app.tab.doc, "2")
            } else {
                app.tab.doc.atom(target).unwrap().position
            };
            let before = app.tab.doc.clone();
            let original_atom = before.atom(target).unwrap();
            hover(&mut app, point);
            key(&mut app, shortcut);
            assert!(!app.error, "{source}, {shortcut}: {}", app.status);
            app.tab.doc.validate().unwrap();
            assert_eq!(
                app.tab.doc.atom(target).unwrap().position,
                original_atom.position
            );
            assert_eq!(app.tab.doc.atom(target).unwrap().depth, original_atom.depth);
            if group {
                let abbreviation = app
                    .tab
                    .doc
                    .abbreviation(target)
                    .expect("Real chemical group");
                assert_eq!(abbreviation.label, expected);
                assert!(abbreviation.members.contains(&target));
            } else {
                assert_eq!(app.tab.doc.atom(target).unwrap().element, expected);
                assert_eq!(app.tab.doc.atoms.len(), before.atoms.len());
                assert_eq!(
                    app.tab.doc.bonds, before.bonds,
                    "Element labels retain existing bonds"
                );
            }
            assert_unrelated(&before, &app.tab.doc, &unrelated);
            if app.tab.doc == before {
                assert!(
                    !app.tab.history.can_undo(),
                    "Unchanged labels do not consume history"
                );
            } else {
                assert_one_undo(&mut app, &before);
            }
        }
        for shortcut in ["r", "x", "d", "+", "-"] {
            let (mut app, target, unrelated) = fixture(source);
            let point = app.tab.doc.atom(target).unwrap().position;
            let before = app.tab.doc.clone();
            hover(&mut app, point);
            key(&mut app, shortcut);
            assert!(!app.error, "{source}, {shortcut}: {}", app.status);
            let atom = app.tab.doc.atom(target).unwrap();
            match shortcut {
                "r" | "x" => {
                    assert_eq!(atom.element, "*");
                    assert_eq!(
                        atom.display.variable.as_deref(),
                        Some(if shortcut == "r" { "R" } else { "X" })
                    );
                }
                "d" => {
                    assert_eq!(atom.element, "H");
                    assert_eq!(atom.isotope, 2);
                }
                "+" => assert_eq!(atom.charge, 1),
                "-" => assert_eq!(atom.charge, -1),
                _ => unreachable!(),
            }
            assert_eq!(app.tab.doc.atoms.len(), before.atoms.len());
            assert_eq!(app.tab.doc.bonds, before.bonds);
            assert_unrelated(&before, &app.tab.doc, &unrelated);
            assert_one_undo(&mut app, &before);
        }
    }
}

#[test]
fn all_structural_atom_keys_are_atomic_at_skeletal_element_fixed_and_group_labels() {
    // These are transaction and scope checks, not a claim that every heteroatom
    // outcome matches ChemDraw. Individual chemistry oracles cover confirmed
    // behaviors; unsupported valence/group operations must fail atomically.
    for label in [
        "skeletal",
        "carbon label",
        "nitrogen",
        "fixed NH2",
        "abbreviation",
        "methyl abbreviation",
        "variable",
    ] {
        for shortcut in [
            ",", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "z", "K", "k", "a", "v", "u",
            "j", "J",
        ] {
            let (mut app, target, unrelated) =
                fixture(if matches!(label, "nitrogen" | "fixed NH2") {
                    "N"
                } else {
                    "C"
                });
            match label {
                "carbon label" => {
                    app.tab.doc.atom_mut(target).unwrap().display.carbons =
                        Some(reshiki::atom_labels::Carbons::All)
                }
                "fixed NH2" => {
                    app.tab.doc = reshiki::atom_text::apply(
                        &app.tab.doc,
                        target,
                        "NH2",
                        reshiki::atom_text::Mode::Auto,
                    )
                    .unwrap()
                }
                "abbreviation" => {
                    app.tab.doc = reshiki::atom_text::apply(
                        &app.tab.doc,
                        target,
                        "OMe",
                        reshiki::atom_text::Mode::Group,
                    )
                    .unwrap()
                }
                "methyl abbreviation" => {
                    app.tab.doc = reshiki::atom_text::apply(
                        &app.tab.doc,
                        target,
                        "Me",
                        reshiki::atom_text::Mode::Group,
                    )
                    .unwrap()
                }
                "variable" => {
                    app.tab.doc = reshiki::atom_text::apply(
                        &app.tab.doc,
                        target,
                        "R",
                        reshiki::atom_text::Mode::Text,
                    )
                    .unwrap()
                }
                _ => {}
            }
            let before = app.tab.doc.clone();
            let point = before.atom(target).unwrap().position;
            hover(&mut app, point);
            key(&mut app, shortcut);
            app.tab.doc.validate().unwrap();
            assert_unrelated(&before, &app.tab.doc, &unrelated);
            if app.error {
                assert_eq!(
                    app.tab.doc, before,
                    "{label}, {shortcut}: failure must be atomic"
                );
                assert!(!app.tab.history.can_undo());
            } else {
                assert_ne!(
                    app.tab.doc, before,
                    "{label}, {shortcut}: assigned growth must act or explain rejection"
                );
                if label == "methyl abbreviation" {
                    assert!(
                        app.tab.doc.abbreviation(target).is_none(),
                        "A changed methyl group must expand rather than retain its old label"
                    );
                }
                assert_one_undo(&mut app, &before);
            }
        }
    }
}

#[test]
fn select_and_properties_hotkeys_refresh_the_selected_atom_and_bond_fields() {
    for shortcut in ["g", "?", "/"] {
        let (mut app, a, b, unrelated) = bond_fixture();
        app.tab.doc.bonds[0].color = reshiki::palette::Color::Custom([160, 20, 40]);
        app.tab.doc.bonds[1].color = reshiki::palette::Color::Custom([10, 40, 180]);
        app.edit(Edit::Select(unrelated.clone()));
        assert_eq!(app.tab.bond_color_input, "#0A28B4");
        let before = app.tab.doc.clone();
        hover(&mut app, Point::new(21., 0.));
        key(&mut app, shortcut);
        assert_eq!(app.tab.selected, vec![a, b]);
        assert_eq!(
            app.tab.bond_color_input, "#A01428",
            "{shortcut}: target color replaces the previous selection's field"
        );
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());

        let (mut app, target, unrelated) = fixture("N");
        for (id, number, size) in [(target, "7", 16.), (unrelated[0], "99", 28.)] {
            let atom = app.tab.doc.atom_mut(id).unwrap();
            atom.display.number = Some(reshiki::atom_labels::Number {
                text: number.into(),
                offset: None,
                style: reshiki::atom_labels::number_style(),
            });
            atom.text_style = Some(reshiki::typography::TextStyle {
                size_pt: size,
                ..Default::default()
            });
        }
        app.edit(Edit::Select(vec![unrelated[0]]));
        assert_eq!(app.tab.labels.number, "99");
        let before = app.tab.doc.clone();
        hover(&mut app, before.atom(target).unwrap().position);
        key(&mut app, shortcut);
        assert_eq!(app.tab.selected, vec![target]);
        assert_eq!(app.tab.labels.number, "7", "{shortcut}: atom number field");
        assert_eq!(
            app.tab.font_size_input, "16",
            "{shortcut}: atom typography field"
        );
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

fn bond_fixture() -> (App, u64, u64, Vec<u64>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.bond_drawing.length = 42.;
    app.tab.doc = Document::default();
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("C", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    let c = app.tab.doc.add_atom("C", Point::new(400., 200.));
    let d = app.tab.doc.add_atom("C", Point::new(442., 200.));
    app.tab.doc.add_bond(c, d, 1, "plain");
    app.tab.selected = vec![c, d];
    (app, a, b, vec![c, d])
}

#[test]
fn every_bond_style_and_ring_key_uses_the_hovered_bond_instead_of_selected_atoms() {
    for (shortcut, order, display) in [
        ("1", 1, "plain"),
        ("2", 2, "plain"),
        ("3", 3, "plain"),
        ("b", 1, "bold"),
        ("B", 2, "bold"),
        ("w", 1, "wedge"),
        ("h", 1, "hash"),
        ("W", 1, "hash"),
        ("d", 5, "dashed"),
        ("D", 7, "plain"),
        ("H", 1, "hashed"),
        ("y", 1, "wavy"),
    ] {
        let (mut app, a, b, unrelated) = bond_fixture();
        if shortcut == "1" {
            app.tab.doc.bonds[0].order = 2;
        }
        let before = app.tab.doc.clone();
        hover(&mut app, Point::new(21., 0.));
        key(&mut app, shortcut);
        assert!(!app.error, "{shortcut}: {}", app.status);
        let mut expected_atoms = before.atoms.clone();
        for atom in &mut expected_atoms {
            // Changing the bond order refreshes its molecule's hydrogen labels.
            atom.label_h = app.tab.doc.atom(atom.id).unwrap().label_h;
        }
        assert_eq!(app.tab.doc.atoms, expected_atoms);
        assert_eq!(app.tab.doc.bonds.len(), before.bonds.len());
        let bond = app
            .tab
            .doc
            .bonds
            .iter()
            .find(|bond| bond.a == a && bond.b == b)
            .unwrap();
        assert_eq!(
            (bond.order, bond.display.as_str()),
            (order, display),
            "{shortcut}"
        );
        if shortcut == "D" {
            assert_eq!(bond.secondary_display.as_deref(), Some("dashed"));
        }
        if shortcut == "B" {
            assert_eq!(bond.secondary_display.as_deref(), Some("plain"));
        }
        assert_unrelated(&before, &app.tab.doc, &unrelated);
        assert_one_undo(&mut app, &before);
    }
    for (shortcut, count) in [
        ("v", 3),
        ("4", 4),
        ("5", 5),
        ("6", 6),
        ("7", 7),
        ("8", 8),
        ("a", 6),
        ("z", 5),
        ("9", 6),
        ("0", 6),
    ] {
        let (mut app, a, b, unrelated) = bond_fixture();
        let before = app.tab.doc.clone();
        hover(&mut app, Point::new(21., 0.));
        key(&mut app, shortcut);
        assert!(!app.error, "{shortcut}: {}", app.status);
        assert_eq!(
            app.tab.doc.atoms.len(),
            before.atoms.len() + count - 2,
            "{shortcut}: fuse the existing edge"
        );
        assert_eq!(
            app.tab.doc.bonds.len(),
            before.bonds.len() + count - 1,
            "{shortcut}: close one ring"
        );
        for id in [a, b] {
            let mut expected = before.atom(id).unwrap().clone();
            // Fusing a ring changes the endpoint carbons' hydrogen counts.
            expected.label_h = app.tab.doc.atom(id).unwrap().label_h;
            assert_eq!(app.tab.doc.atom(id), Some(&expected));
        }
        assert_unrelated(&before, &app.tab.doc, &unrelated);
        assert_one_undo(&mut app, &before);
    }
    for (shortcut, position) in [
        ("l", DoublePosition::Left),
        ("c", DoublePosition::Center),
        ("r", DoublePosition::Right),
    ] {
        let (mut app, _, _, unrelated) = bond_fixture();
        app.tab.doc.bonds[0].order = 2;
        let before = app.tab.doc.clone();
        hover(&mut app, Point::new(21., 0.));
        key(&mut app, shortcut);
        assert_eq!(app.tab.doc.bonds[0].double_position, position);
        assert_unrelated(&before, &app.tab.doc, &unrelated);
        assert_one_undo(&mut app, &before);
    }
}

#[test]
fn empty_canvas_tool_aliases_do_not_relabel_or_change_drawing_history() {
    for (shortcut, tool) in [
        ("v", Tool::Select),
        ("l", Tool::Lasso),
        ("1", Tool::Bond(1)),
        ("x", Tool::Bond(1)),
        ("b", Tool::Bond(1)),
        ("2", Tool::Bond(2)),
        ("3", Tool::Bond(3)),
        ("4", Tool::StyledBond(reshiki::bonds::BondPreset::Quadruple)),
        ("X", Tool::Chain(reshiki::chains::ChainMode::Straight)),
        ("r", Tool::Ring),
        ("j", Tool::RingPreset(reshiki::rings::Preset::Benzene)),
        (
            "J",
            Tool::RingPreset(reshiki::rings::Preset::Cyclopentadiene),
        ),
        ("a", Tool::Arrow),
        ("e", Tool::Arrow),
        ("t", Tool::Text),
        ("T", Tool::Graphic(reshiki::graphics::GraphicKind::Brackets)),
        (
            "E",
            Tool::Graphic(reshiki::graphics::GraphicKind::Symbol(
                reshiki::scientific::SymbolKind::CirclePlus,
            )),
        ),
        (
            "G",
            Tool::Graphic(reshiki::graphics::GraphicKind::Orbital(
                reshiki::scientific::OrbitalKind::P,
            )),
        ),
    ] {
        let (mut app, _, _) = fixture("N");
        // Off preserves classic empty-canvas aliases. Hybrid mode uses these
        // contextual atom/ring keys to seed at its blank hotspot.
        let _ = app.update(Message::KeyboardDrawing(
            crate::app::keyboard_drawing::Action::Leave,
        ));
        assert!(!app.tab.keyboard_drawing.enabled());
        app.tab.selected.clear();
        hover(&mut app, Point::new(-400., -400.));
        let before = app.tab.doc.clone();
        key(&mut app, shortcut);
        assert_eq!(app.tool, tool, "{shortcut}");
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
    for (shortcut, element) in [
        ("c", "C"),
        ("C", "Cl"),
        ("f", "F"),
        ("h", "H"),
        ("i", "I"),
        ("L", "Li"),
        ("n", "N"),
        ("w", "N"),
        ("o", "O"),
        ("q", "O"),
        ("p", "P"),
        ("s", "S"),
        ("S", "Si"),
        ("B", "B"),
    ] {
        let (mut app, _, _) = fixture("N");
        // Classic empty-canvas element aliases choose a pointer drawing tool;
        // default hybrid mode intentionally places an atom at its hotspot.
        let _ = app.update(Message::KeyboardDrawing(
            crate::app::keyboard_drawing::Action::Leave,
        ));
        assert!(!app.tab.keyboard_drawing.enabled());
        app.tab.selected.clear();
        hover(&mut app, Point::new(-400., -400.));
        let before = app.tab.doc.clone();
        key(&mut app, shortcut);
        assert_eq!(app.tool, Tool::Atom);
        assert_eq!(app.element, element, "{shortcut}");
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn atom_label_editor_blocks_every_contextual_character_hotkey() {
    let (mut app, target, _) = fixture("N");
    let before = app.tab.doc.clone();
    let point = before.atom(target).unwrap().position;
    hover(&mut app, point);
    let _ = app.update(Message::AtomText(crate::app::atom_text::Action::Begin(
        Some(target),
    )));
    for shortcut in [
        "b", "B", "c", "C", "l", "f", "h", "i", "L", "n", "w", "o", "q", "p", "s", "S", "A", "e",
        "E", "F", "H", "m", "M", "Z", "N", "O", "P", "Q", "y", "r", "x", "d", "+", "-", ",", "0",
        "1", "2", "3", "4", "5", "6", "7", "8", "9", "z", "K", "k", "a", "v", "u", "j", "J", "g",
        "?", "/", "=",
    ] {
        key(&mut app, shortcut);
        assert!(app.tab.atom_text.is_some());
        assert_eq!(
            app.tab.doc, before,
            "{shortcut}: a modal draft must capture drawing edits"
        );
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn question_mark_opens_help_away_from_targets_and_properties_over_them() {
    let (mut app, target, _) = fixture("N");
    hover(&mut app, Point::new(900., 900.));
    key(&mut app, "?");
    assert!(app.help_open, "? over empty canvas opens Help");
    // Inside Help, `?` types into its search field; Escape closes it.
    let _ = app.update(Message::ToggleHelp);

    let position = app.tab.doc.atom(target).unwrap().position;
    hover(&mut app, position);
    key(&mut app, "?");
    assert!(
        !app.help_open,
        "? over an atom keeps opening its properties"
    );
    assert_eq!(app.tab.selected, vec![target]);
}
