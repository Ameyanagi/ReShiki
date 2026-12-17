use super::*;
use crate::{document::History, editing, transaction};

/// Phenol as a Kekulé ring: C6H6O.
fn phenol(doc: &mut Document, x: f32) -> Vec<u64> {
    let ring: Vec<_> = (0..6)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::PI / 3.;
            doc.add_atom("C", Point::new(x + 30. * angle.cos(), 30. * angle.sin()))
        })
        .collect();
    for i in 0..6 {
        doc.add_bond(
            ring[i],
            ring[(i + 1) % 6],
            if i % 2 == 0 { 2 } else { 1 },
            "plain",
        );
    }
    let oxygen = doc.add_atom("O", Point::new(x + 60., 0.));
    doc.add_bond(ring[0], oxygen, 1, "plain");
    let mut atoms = ring;
    atoms.push(oxygen);
    atoms
}

fn shown_doc(properties: &[Property], two: bool) -> (Document, Vec<u64>) {
    let mut doc = Document::default();
    let atoms = phenol(&mut doc, 0.);
    for &p in properties {
        toggle(&mut doc, &atoms, p, TextFormat::default(), two).unwrap();
    }
    (doc, atoms)
}

fn text(doc: &Document) -> &str {
    let id = doc.property_captions[0].annotation;
    &doc.annotations
        .iter()
        .find(|a| Some(a.id) == id)
        .unwrap()
        .text
}

/// Apply an edit the way the editor does, with undo.
fn edit(doc: &mut Document, history: &mut History, change: impl FnOnce(&mut Document)) {
    let before = doc.clone();
    change(doc);
    transaction::apply(doc, history, before, false).unwrap();
}

#[test]
fn lines_use_short_labels_in_panel_order() {
    let (doc, _) = shown_doc(
        &[
            Property::Analysis,
            Property::Tpsa,
            Property::LogP,
            Property::ExactMass,
            Property::Weight,
            Property::Formula,
        ],
        true,
    );
    assert_eq!(
        text(&doc),
        "Formula: C6H6O\nMol. Wt.: 94.11\nExact Mass: 94.0419\ncLogP: 1.39\nTPSA: 20.23\nAnal. Calcd for C6H6O: C, 76.57; H, 6.43"
    );
    // The formula shows real subscripts: its runs use the formula style.
    let caption = &doc.annotations[0];
    let formulas: Vec<_> = caption
        .format
        .spans
        .iter()
        .filter(|s| s.style.formula)
        .map(|s| &caption.text[s.start..s.end])
        .collect();
    assert_eq!(formulas, ["C6H6O", "C6H6O"]);
    assert_eq!(caption.format.alignment, TextAlign::Center);
}

#[test]
fn weight_follows_the_two_decimal_setting() {
    assert_eq!(
        text(&shown_doc(&[Property::Weight], false).0),
        "Mol. Wt.: 94.113"
    );
    assert_eq!(
        text(&shown_doc(&[Property::Weight], true).0),
        "Mol. Wt.: 94.11"
    );
}

#[test]
fn link_survives_save_and_load_and_older_files_still_open() {
    let (doc, atoms) = shown_doc(&[Property::Weight, Property::Formula], true);
    let file = doc.file_json().unwrap();
    let loaded = Document::from_json(&file).unwrap();
    assert_eq!(loaded.version, crate::document::PROPERTY_CAPTIONS);
    assert_eq!(loaded.property_captions, doc.property_captions);
    assert_eq!(loaded.property_captions[0].atoms, atoms);
    // A version 37 file has no links and opens as before.
    let mut older = Document::default();
    phenol(&mut older, 0.);
    let file = older.file_json().unwrap();
    assert!(!String::from_utf8_lossy(&file).contains("property_captions"));
    assert!(
        Document::from_json(&file)
            .unwrap()
            .property_captions
            .is_empty()
    );
}

#[test]
fn structure_edits_update_the_text_in_the_same_undoable_step() {
    let (mut doc, atoms) = shown_doc(&[Property::Formula, Property::Weight], true);
    let mut history = History::default();
    let before_edit = doc.clone();
    let mut methyl = 0;
    edit(&mut doc, &mut history, |doc| {
        methyl = doc.add_atom("C", Point::new(-60., 0.));
        doc.add_bond(atoms[3], methyl, 1, "plain");
    });
    assert_eq!(text(&doc), "Formula: C7H8O\nMol. Wt.: 108.14");
    assert!(doc.property_captions[0].atoms.contains(&methyl));
    let edited = doc.clone();
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before_edit);
    assert!(history.redo(&mut doc));
    assert_eq!(doc, edited);
}

#[test]
fn caption_follows_its_molecule_unless_moved_with_it() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    let mut history = History::default();
    let start = doc.annotations[0].position;
    edit(&mut doc, &mut history, |doc| {
        doc.translate(&atoms, 40., 10.)
    });
    assert_eq!(doc.annotations[0].position, start.offset(40., 10.));
    let caption = doc.annotations[0].id;
    let mut all = atoms.clone();
    all.push(caption);
    edit(&mut doc, &mut history, |doc| doc.translate(&all, 5., 0.));
    assert_eq!(doc.annotations[0].position, start.offset(45., 10.));
    assert_eq!(doc.property_captions.len(), 1);
}

#[test]
fn editing_the_text_unlinks_it() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        doc.annotations[0].text = "Mol. Wt.: about 94".into()
    });
    assert!(doc.property_captions.is_empty());
    edit(&mut doc, &mut history, |doc| {
        let carbon = doc.add_atom("C", Point::new(-60., 0.));
        doc.add_bond(atoms[3], carbon, 1, "plain");
    });
    assert_eq!(doc.annotations[0].text, "Mol. Wt.: about 94");
}

#[test]
fn styling_keeps_the_link() {
    let (mut doc, _) = shown_doc(&[Property::Formula], true);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        let caption = &mut doc.annotations[0];
        let text = caption.text.clone();
        caption
            .format
            .apply(&text, None, &crate::typography::StyleChange::Size(14.));
    });
    assert_eq!(doc.property_captions.len(), 1);
    assert_eq!(doc.annotations[0].format.style.size_pt, 14.);
}

#[test]
fn deleting_the_structure_removes_the_caption() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| doc.delete(&atoms));
    assert!(doc.annotations.is_empty());
    assert!(doc.property_captions.is_empty());
}

#[test]
fn a_salt_counter_ion_is_its_own_molecule() {
    let mut doc = Document::default();
    let anion = phenol(&mut doc, 0.);
    let oxygen = *anion.last().unwrap();
    doc.atom_mut(oxygen).unwrap().charge = -1;
    let sodium = doc.add_atom("Na", Point::new(120., 0.));
    doc.atom_mut(sodium).unwrap().charge = 1;
    let whole = crate::molecule_names::component(&doc, oxygen);
    assert_eq!(whole, anion);
    toggle(
        &mut doc,
        &whole,
        Property::Formula,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(text(&doc), "Formula: C6H5O⁻");
    assert!(
        toggle(
            &mut doc,
            &[oxygen, sodium],
            Property::Weight,
            TextFormat::default(),
            true
        )
        .is_err()
    );
    toggle(
        &mut doc,
        &[sodium],
        Property::Formula,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(doc.property_captions.len(), 2);
}

#[test]
fn hiding_the_last_property_removes_the_caption() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight, Property::Tpsa], true);
    assert!(shown(&doc, &atoms, Property::Tpsa));
    toggle(
        &mut doc,
        &atoms,
        Property::Tpsa,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(text(&doc), "Mol. Wt.: 94.11");
    assert!(!shown(&doc, &atoms, Property::Tpsa));
    toggle(
        &mut doc,
        &atoms,
        Property::Weight,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert!(doc.annotations.is_empty() && doc.property_captions.is_empty());
}

#[test]
fn copying_the_molecule_copies_the_link() {
    let (doc, atoms) = shown_doc(&[Property::Weight], true);
    let ids = crate::molecule_names::include_annotations(&doc, &atoms);
    assert_eq!(ids.len(), atoms.len() + 1);
    let copy = editing::selection(&doc, &ids);
    assert_eq!(copy.property_captions, doc.property_captions);
    // The caption alone is plain text.
    let caption = editing::selection(&doc, &[doc.annotations[0].id]);
    assert!(caption.property_captions.is_empty());
    assert_eq!(caption.annotations.len(), 1);
}

#[test]
fn joining_two_captioned_molecules_keeps_one_caption() {
    let mut doc = Document::default();
    let first = phenol(&mut doc, 0.);
    let second = phenol(&mut doc, 200.);
    for atoms in [&first, &second] {
        toggle(
            &mut doc,
            atoms,
            Property::Weight,
            TextFormat::default(),
            true,
        )
        .unwrap();
    }
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        doc.add_bond(first[6], second[3], 1, "plain")
    });
    assert_eq!(doc.property_captions.len(), 1);
    assert_eq!(doc.annotations.len(), 1);
    assert_eq!(text(&doc), "Mol. Wt.: 186.21");
}

#[test]
fn merging_atoms_updates_the_caption() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(40., 0.));
    let c = doc.add_atom("C", Point::new(80., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    toggle(
        &mut doc,
        &[a, b, c],
        Property::Formula,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let (merged, _) = crate::joining::merge_atoms(&doc, &[a, b, c]).unwrap();
    assert_eq!(merged.property_captions[0].atoms.len(), 1);
    assert_eq!(text(&merged), "Formula: CH4");
}

#[test]
fn merging_into_another_atom_keeps_the_caption() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(40., 0.));
    let c = doc.add_atom("C", Point::new(80., 0.));
    toggle(
        &mut doc,
        &[b],
        Property::Formula,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let (merged, survivors) = crate::joining::merge_atoms(&doc, &[a, b, c]).unwrap();
    assert_ne!(survivors, [b]);
    assert_eq!(merged.property_captions[0].atoms, survivors);
    assert_eq!(text(&merged), "Formula: CH4");
}

#[test]
fn equal_split_follows_the_first_original_atom_even_after_reordering() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    toggle(
        &mut doc,
        &[a, b],
        Property::Formula,
        TextFormat::default(),
        false,
    )
    .unwrap();
    let other = phenol(&mut doc, 320.);
    toggle(
        &mut doc,
        &other,
        Property::Formula,
        TextFormat::default(),
        false,
    )
    .unwrap();
    let before = doc.clone();
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        doc.atoms.swap(0, 1);
        doc.bonds.retain(|bond| bond.a != a);
    });
    assert_eq!(doc.property_captions[0].atoms, [a]);
    assert_eq!(text(&doc), "Formula: CH4");
    assert_eq!(doc.annotations[1], before.annotations[1]);
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
}

#[test]
fn a_split_molecule_keeps_its_caption_on_the_largest_piece() {
    let mut doc = Document::default();
    let atoms = phenol(&mut doc, 0.);
    let methyl = doc.add_atom("C", Point::new(-60., 0.));
    doc.add_bond(atoms[3], methyl, 1, "plain");
    let mut whole = atoms.clone();
    whole.push(methyl);
    toggle(
        &mut doc,
        &whole,
        Property::Formula,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        doc.bonds.retain(|b| b.b != methyl);
    });
    assert_eq!(doc.property_captions.len(), 1);
    assert_eq!(doc.property_captions[0].atoms, atoms);
    assert_eq!(text(&doc), "Formula: C6H6O");
    assert!(shown(&doc, &atoms, Property::Formula));
    // The other piece gets its own caption; the first one stays.
    toggle(
        &mut doc,
        &[methyl],
        Property::Weight,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(doc.property_captions.len(), 2);
    assert!(shown(&doc, &atoms, Property::Formula));
    assert!(shown(&doc, &[methyl], Property::Weight));
}

#[test]
fn toggle_takes_one_molecule() {
    let mut doc = Document::default();
    let first = phenol(&mut doc, 0.);
    let second = phenol(&mut doc, 200.);
    let both: Vec<_> = first.iter().chain(&second).copied().collect();
    assert!(
        toggle(
            &mut doc,
            &both,
            Property::Weight,
            TextFormat::default(),
            true
        )
        .is_err()
    );
}

#[test]
fn styling_part_of_the_caption_keeps_it() {
    let (mut doc, _) = shown_doc(&[Property::Weight], true);
    let mut history = History::default();
    let number = "Mol. Wt.: ".len().."Mol. Wt.: 94.11".len();
    edit(&mut doc, &mut history, |doc| {
        let caption = &mut doc.annotations[0];
        let text = caption.text.clone();
        caption.format.apply(
            &text,
            Some(number.clone()),
            &crate::typography::StyleChange::Bold(true),
        );
    });
    assert_eq!(doc.property_captions.len(), 1);
    let caption = &doc.annotations[0];
    assert!(caption.format.at(number.start).bold);
    assert!(!caption.format.at(0).bold);
}

#[test]
fn analysis_without_values_uses_its_caption_label() {
    let link = PropertyCaption {
        properties: vec![Property::Analysis],
        ..Default::default()
    };
    let (text, _) = write(None, &link);
    assert_eq!(text, "Anal. Calcd: –");
}

#[test]
fn styled_parts_stay_styled_when_the_values_change() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    let mut history = History::default();
    let number = "Mol. Wt.: ".len().."Mol. Wt.: 94.11".len();
    edit(&mut doc, &mut history, |doc| {
        let caption = &mut doc.annotations[0];
        let text = caption.text.clone();
        caption.format.apply(
            &text,
            Some(number.clone()),
            &crate::typography::StyleChange::Bold(true),
        );
    });
    edit(&mut doc, &mut history, |doc| {
        let methyl = doc.add_atom("C", Point::new(-60., 0.));
        doc.add_bond(atoms[3], methyl, 1, "plain");
    });
    // A line shown above it keeps the number's styling on its own line.
    let anisole = doc.property_captions[0].atoms.clone();
    toggle(
        &mut doc,
        &anisole,
        Property::Formula,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let caption = &doc.annotations[0];
    assert_eq!(caption.text, "Formula: C7H8O\nMol. Wt.: 108.14");
    let weight = caption.text.find("108.14").unwrap();
    assert!((weight..caption.text.len()).all(|i| caption.format.at(i).bold));
    assert!(!caption.format.at(weight - 1).bold);
    assert!(!caption.format.at(0).bold);
    assert!(caption.format.at("Formula: ".len()).formula);
}

#[test]
fn moving_a_molecule_does_not_recalculate_it() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    let mut history = History::default();
    CALCULATIONS.with(|c| c.set(0));
    edit(&mut doc, &mut history, |doc| {
        doc.translate(&atoms, 40., 10.)
    });
    assert_eq!(CALCULATIONS.with(|c| c.get()), 0);
    edit(&mut doc, &mut history, |doc| {
        doc.atom_mut(atoms[6]).unwrap().element = "N".into();
    });
    assert_eq!(CALCULATIONS.with(|c| c.get()), 1);
    assert_eq!(text(&doc), "Mol. Wt.: 93.13");
}

#[test]
fn a_caption_merged_onto_another_atom_shows_its_values() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("O", Point::new(40., 0.));
    let c = doc.add_atom("N", Point::new(80., 0.));
    toggle(
        &mut doc,
        &[b],
        Property::Formula,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let (merged, survivors) = crate::joining::merge_atoms(&doc, &[a, b, c]).unwrap();
    assert_eq!(merged.property_captions[0].atoms, survivors);
    assert_ne!(text(&merged), "Formula: H2O");
}

#[test]
fn an_attachment_to_the_molecule_recalculates_it() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(0., 0.));
    let b = doc.add_atom("C", Point::new(40., 0.));
    doc.add_bond(a, b, 1, "plain");
    toggle(
        &mut doc,
        &[a, b],
        Property::Formula,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        crate::attachments::add(doc, &[a, b], crate::attachments::Kind::MultiCenter).unwrap();
    });
    assert_eq!(text(&doc), "Formula: –");
}

/// The bold characters of the caption.
fn bold(doc: &Document) -> String {
    let caption = &doc.annotations[0];
    caption
        .text
        .char_indices()
        .filter(|(i, _)| caption.format.at(*i).bold)
        .map(|(_, c)| c)
        .collect()
}

/// Type over the caption the way the text editor does, keeping styles in place.
fn retype(doc: &mut Document, text: &str) {
    let caption = &mut doc.annotations[0];
    let old = std::mem::replace(&mut caption.text, text.into());
    caption.format.edited(&old, text, old.len()..old.len());
}

#[test]
fn the_name_is_the_first_line_and_bold() {
    let (mut doc, _) = shown_doc(
        &[Property::ExactMass, Property::Name, Property::Weight],
        false,
    );
    let link = &doc.property_captions[0];
    assert_eq!(link.properties[0], Property::Name);
    assert!(link.needs_name());
    // Until the generator answers, the name line is a dash.
    assert_eq!(text(&doc), "–\nMol. Wt.: 94.113\nExact Mass: 94.0419");
    let smiles = link.smiles.clone();
    assert!(named(&mut doc, &smiles, "phenol"));
    assert_eq!(text(&doc), "phenol\nMol. Wt.: 94.113\nExact Mass: 94.0419");
    assert_eq!(bold(&doc), "phenol");
    assert!(!doc.property_captions[0].needs_name());
    // Another structure's name changes nothing, and neither does a second
    // answer for a caption that has its name.
    assert!(!named(&mut doc, "CCO", "ethanol"));
    assert!(!named(&mut doc, &smiles, "hydroxybenzene"));
    // Hiding the name row forgets the automatic name, which would go stale.
    let atoms = doc.property_captions[0].atoms.clone();
    toggle(
        &mut doc,
        &atoms,
        Property::Name,
        TextFormat::default(),
        false,
    )
    .unwrap();
    assert_eq!(doc.property_captions[0].name, "");
    assert_eq!(text(&doc), "Mol. Wt.: 94.113\nExact Mass: 94.0419");
}

#[test]
fn a_custom_name_from_the_panel_or_the_canvas_is_one_value() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    let smiles = crate::molecule_names::identity(&doc, &atoms).unwrap();
    // Naming a molecule shows the name line.
    rename(
        &mut doc,
        &atoms,
        " Compound   3a ",
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(text(&doc), "Compound 3a\nMol. Wt.: 94.11");
    assert_eq!(bold(&doc), "Compound 3a");
    named(&mut doc, &smiles, "phenol");
    // The automatic name waits behind the custom one.
    assert_eq!(text(&doc), "Compound 3a\nMol. Wt.: 94.11");
    // Typing over the name line on the canvas sets the same value and keeps the link.
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        retype(doc, "Aspirin precursor\nMol. Wt.: 94.11")
    });
    let link = &doc.property_captions[0];
    assert_eq!(link.custom_name, "Aspirin precursor");
    assert_eq!(text(&doc), "Aspirin precursor\nMol. Wt.: 94.11");
    // A line break typed at the end of the name stays one line.
    edit(&mut doc, &mut history, |doc| {
        retype(doc, "3a\n\nMol. Wt.: 94.11")
    });
    assert_eq!(doc.property_captions[0].custom_name, "3a");
    assert_eq!(text(&doc), "3a\nMol. Wt.: 94.11");
    // Clearing the name, or ↺, returns to the automatic name.
    edit(&mut doc, &mut history, |doc| {
        retype(doc, "\nMol. Wt.: 94.11")
    });
    assert_eq!(doc.property_captions[0].custom_name, "");
    assert_eq!(text(&doc), "phenol\nMol. Wt.: 94.11");
    assert_eq!(bold(&doc), "phenol");
    rename(&mut doc, &atoms, "3a", TextFormat::default(), true).unwrap();
    rename(&mut doc, &atoms, "", TextFormat::default(), true).unwrap();
    assert_eq!(text(&doc), "phenol\nMol. Wt.: 94.11");
    // Typing the automatic name is not a custom name.
    rename(&mut doc, &atoms, "phenol", TextFormat::default(), true).unwrap();
    assert_eq!(doc.property_captions[0].custom_name, "");
    // Editing a property line still makes the caption plain text.
    edit(&mut doc, &mut history, |doc| retype(doc, "phenol\nMW 94"));
    assert!(doc.property_captions.is_empty());
}

#[test]
fn a_structure_edit_clears_an_automatic_name_and_keeps_a_custom_one() {
    let (mut doc, atoms) = shown_doc(&[Property::Name, Property::Weight], true);
    let phenol_smiles = doc.property_captions[0].smiles.clone();
    named(&mut doc, &phenol_smiles, "phenol");
    let mut history = History::default();
    let named_doc = doc.clone();
    let mut methyl = 0;
    edit(&mut doc, &mut history, |doc| {
        methyl = doc.add_atom("C", Point::new(-60., 0.));
        doc.add_bond(atoms[3], methyl, 1, "plain");
    });
    // In the edit's own Undo step: new values, and the old name is gone.
    let link = &doc.property_captions[0];
    assert_ne!(link.smiles, phenol_smiles);
    assert!(link.needs_name());
    assert_eq!(text(&doc), "–\nMol. Wt.: 108.14");
    // The app writes the new name into the same step.
    let cresol = link.smiles.clone();
    named(&mut doc, &cresol, "4-methylphenol");
    assert_eq!(text(&doc), "4-methylphenol\nMol. Wt.: 108.14");
    assert!(history.undo(&mut doc));
    assert_eq!(doc, named_doc);
    // A custom name stays, with the note that the structure changed.
    rename(&mut doc, &atoms, "3a", TextFormat::default(), true).unwrap();
    assert!(!doc.property_captions[0].renamed_structure_changed());
    edit(&mut doc, &mut history, |doc| {
        let methyl = doc.add_atom("C", Point::new(-60., 0.));
        doc.add_bond(atoms[3], methyl, 1, "plain");
    });
    assert_eq!(text(&doc), "3a\nMol. Wt.: 108.14");
    assert!(doc.property_captions[0].renamed_structure_changed());
    assert!(history.undo(&mut doc));
    assert!(!doc.property_captions[0].renamed_structure_changed());
    // Moving the molecule keeps the automatic name.
    let before = doc.property_captions[0].clone();
    edit(&mut doc, &mut history, |doc| doc.translate(&atoms, 30., 0.));
    assert_eq!(doc.property_captions[0].name, before.name);
}

#[test]
fn names_save_as_version_39_only_when_used() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    let file = doc.file_json().unwrap();
    assert_eq!(
        Document::from_json(&file).unwrap().version,
        crate::document::PROPERTY_CAPTIONS
    );
    rename(&mut doc, &atoms, "3a", TextFormat::default(), true).unwrap();
    let smiles = doc.property_captions[0].smiles.clone();
    named(&mut doc, &smiles, "phenol");
    let loaded = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(loaded.version, crate::document::CAPTION_NAMES);
    assert_eq!(loaded.property_captions, doc.property_captions);
    assert_eq!(loaded.property_captions[0].custom_name, "3a");
    assert_eq!(loaded.property_captions[0].name, "phenol");
    assert_eq!(loaded.annotations, doc.annotations);
}

#[test]
fn reshaping_a_double_bond_renames_but_moving_the_molecule_does_not() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::new(-20., -20.));
    let b = doc.add_atom("C", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(30., 0.));
    let d = doc.add_atom("C", Point::new(50., 20.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 2, "plain");
    doc.add_bond(c, d, 1, "plain");
    let atoms = vec![a, b, c, d];
    toggle(
        &mut doc,
        &atoms,
        Property::Name,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let trans = doc.property_captions[0].smiles.clone();
    named(&mut doc, &trans, "(2E)-but-2-ene");
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| doc.translate(&atoms, 15., 5.));
    assert_eq!(doc.property_captions[0].name, "(2E)-but-2-ene");
    // Dragging one end across the double bond makes the Z isomer.
    edit(&mut doc, &mut history, |doc| doc.translate(&[d], 0., -40.));
    assert_ne!(doc.property_captions[0].smiles, trans);
    assert!(doc.property_captions[0].needs_name());
    // The E name leaves the caption in the same step.
    assert_eq!(text(&doc), "–");
}

#[test]
fn typing_over_the_bold_name_keeps_it_bold() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    rename(&mut doc, &atoms, "3a", TextFormat::default(), true).unwrap();
    let mut history = History::default();
    // The text editor gives the replacement's first letter the selection's
    // style and the rest the caption's own.
    edit(&mut doc, &mut history, |doc| {
        let caption = &mut doc.annotations[0];
        let text = "Compound 3a\nMol. Wt.: 94.11";
        let styles = text
            .char_indices()
            .map(|(i, _)| {
                let mut style = caption.format.style.clone();
                style.bold = i == 0;
                style
            })
            .collect();
        caption.text = text.into();
        caption.format.pack(text, styles);
    });
    assert_eq!(doc.property_captions[0].custom_name, "Compound 3a");
    assert_eq!(bold(&doc), "Compound 3a");
}

/// The caption's rows as laid out, after wrapping.
fn rows(caption: &Annotation) -> Vec<String> {
    let mut rows: Vec<(f32, String)> = vec![];
    for fragment in crate::typography::layout(&caption.text, &caption.format).fragments {
        // Subscripts sit lower on the same row.
        let near = crate::style::DEFAULT.world(caption.format.style.size_pt) * 0.5;
        match rows
            .iter_mut()
            .find(|(y, _)| (y - fragment.position.y).abs() < near)
        {
            Some((_, row)) => row.push_str(&fragment.text),
            None => rows.push((fragment.position.y, fragment.text)),
        }
    }
    rows.into_iter().map(|(_, row)| row).collect()
}

#[test]
fn the_name_line_wraps_like_a_shown_chemical_name() {
    const NAME: &str = "2-(acetyloxy)benzoic acid";
    let (mut doc, atoms) = shown_doc(&[Property::Name, Property::Weight], true);
    let smiles = doc.property_captions[0].smiles.clone();
    named(&mut doc, &smiles, NAME);
    // Show chemical name wrapped the name to the molecule this way before
    // the name joined the property caption.
    let mut shown = doc.clone();
    shown.property_captions.clear();
    shown.annotations.clear();
    crate::molecule_names::show(
        &mut shown,
        &atoms,
        NAME.into(),
        smiles,
        TextFormat::default(),
        false,
    )
    .unwrap();
    let name = rows(&shown.annotations[0]);
    assert_eq!(name, ["2-(acetyloxy)", "benzoic acid"]);
    assert_eq!(
        rows(&doc.annotations[0]),
        [&name[..], &["Mol. Wt.: 94.11".into()]].concat()
    );
    // A property line wider than the name widens the caption instead of wrapping.
    toggle(
        &mut doc,
        &atoms,
        Property::Analysis,
        TextFormat::default(),
        true,
    )
    .unwrap();
    let last = |doc: &Document| {
        let rows = rows(&doc.annotations[0]);
        rows[rows.len() - 2..].to_vec()
    };
    let expected = [
        "Mol. Wt.: 94.11",
        "Anal. Calcd for C6H6O: C, 76.57; H, 6.43",
    ];
    assert_eq!(last(&doc), expected);
    // Larger text widens it again.
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        let caption = &mut doc.annotations[0];
        let text = caption.text.clone();
        caption
            .format
            .apply(&text, None, &crate::typography::StyleChange::Size(20.));
    });
    assert_eq!(last(&doc), expected);
    // So does a larger property line alone.
    edit(&mut doc, &mut history, |doc| {
        let caption = &mut doc.annotations[0];
        let text = caption.text.clone();
        let line = text.rfind('\n').unwrap() + 1..text.len();
        caption.format.apply(
            &text,
            Some(line),
            &crate::typography::StyleChange::Size(24.),
        );
    });
    assert_eq!(last(&doc), expected);
    // Hiding the name unwraps the caption.
    toggle(
        &mut doc,
        &atoms,
        Property::Name,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(doc.annotations[0].format.width_pt, None);
    assert!(!doc.annotations[0].format.name_breaks);
}

#[test]
fn hiding_every_row_keeps_a_custom_name() {
    let mut doc = Document::default();
    let atoms = phenol(&mut doc, 0.);
    rename(&mut doc, &atoms, "Compound 3a", TextFormat::default(), true).unwrap();
    assert_eq!(text(&doc), "Compound 3a");
    toggle(
        &mut doc,
        &atoms,
        Property::Name,
        TextFormat::default(),
        true,
    )
    .unwrap();
    // No caption, but the molecule keeps its name, in files and copies too.
    assert!(doc.annotations.is_empty());
    let link = caption(&doc, &atoms).unwrap();
    assert_eq!(
        (link.annotation, &link.custom_name[..]),
        (None, "Compound 3a")
    );
    assert!(!shown(&doc, &atoms, Property::Name));
    validate(&doc).unwrap();
    let loaded = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(loaded.property_captions, doc.property_captions);
    assert_eq!(
        editing::selection(&doc, &atoms).property_captions,
        doc.property_captions
    );
    // A name generated meanwhile waits for the caption.
    let smiles = doc.property_captions[0].smiles.clone();
    assert!(!named(&mut doc, &smiles, "phenol"));
    // Showing a row again shows the name.
    toggle(
        &mut doc,
        &atoms,
        Property::Name,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(text(&doc), "Compound 3a");
    assert_eq!(bold(&doc), "Compound 3a");
    // Deleting the caption keeps the name too; deleting the molecule does not.
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        let id = doc.annotations[0].id;
        doc.delete(&[id]);
    });
    assert_eq!(doc.property_captions[0].custom_name, "Compound 3a");
    toggle(
        &mut doc,
        &atoms,
        Property::Weight,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(text(&doc), "Mol. Wt.: 94.11");
    edit(&mut doc, &mut history, |doc| doc.delete(&atoms));
    assert!(doc.property_captions.is_empty() && doc.annotations.is_empty());
}

#[test]
fn editing_another_line_keeps_a_custom_name() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], true);
    rename(&mut doc, &atoms, "Compound 3a", TextFormat::default(), true).unwrap();
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        retype(doc, "Compound 3a\nMol. Wt.: 94.11 measured")
    });
    // The caption is plain text; the molecule keeps its name.
    assert_eq!(
        doc.annotations[0].text,
        "Compound 3a\nMol. Wt.: 94.11 measured"
    );
    let link = caption(&doc, &atoms).unwrap();
    assert_eq!(
        (link.annotation, &link.custom_name[..]),
        (None, "Compound 3a")
    );
    // It follows its molecule through edits.
    edit(&mut doc, &mut history, |doc| {
        let carbon = doc.add_atom("C", Point::new(-60., 0.));
        doc.add_bond(atoms[3], carbon, 1, "plain");
    });
    let link = &doc.property_captions[0];
    assert_eq!(
        (link.atoms.len(), link.custom_name.as_str()),
        (8, "Compound 3a")
    );
    assert!(link.renamed_structure_changed());
    let atoms = link.atoms.clone();
    toggle(
        &mut doc,
        &atoms,
        Property::Name,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert_eq!(text(&doc), "Compound 3a");
    assert_eq!(
        doc.annotations[0].text,
        "Compound 3a\nMol. Wt.: 94.11 measured"
    );
}

#[test]
fn joining_a_hidden_name_onto_a_caption_keeps_the_caption() {
    let mut doc = Document::default();
    let named = phenol(&mut doc, 0.);
    let other = phenol(&mut doc, 200.);
    rename(&mut doc, &named, "3a", TextFormat::default(), true).unwrap();
    toggle(
        &mut doc,
        &named,
        Property::Name,
        TextFormat::default(),
        true,
    )
    .unwrap();
    toggle(
        &mut doc,
        &other,
        Property::Weight,
        TextFormat::default(),
        true,
    )
    .unwrap();
    // The hidden name comes first, the shown caption second.
    assert_eq!(doc.property_captions[0].annotation, None);
    let mut history = History::default();
    edit(&mut doc, &mut history, |doc| {
        doc.add_bond(named[6], other[3], 1, "plain");
    });
    assert_eq!(doc.property_captions.len(), 1);
    assert_eq!(text(&doc), "Mol. Wt.: 186.21");
}

#[test]
fn mass_lines_use_the_decimal_places_chosen_for_the_caption() {
    let (mut doc, _) = shown_doc(&[Property::Weight, Property::ExactMass], true);
    assert_eq!(text(&doc), "Mol. Wt.: 94.11\nExact Mass: 94.0419");
    let mut history = History::default();
    let before = doc.clone();
    edit(&mut doc, &mut history, |doc| {
        doc.property_captions[0].set_places(Property::ExactMass, 5, true);
        doc.property_captions[0].set_places(Property::Weight, 0, true);
    });
    assert_eq!(text(&doc), "Mol. Wt.: 94\nExact Mass: 94.04186");
    // One Undo step restores both lines.
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    assert!(history.redo(&mut doc));
    // A chosen Mol. Wt. stays when the Settings choice changes.
    edit(&mut doc, &mut history, |doc| {
        doc.property_captions[0].two_decimal_weight = false;
    });
    assert_eq!(text(&doc), "Mol. Wt.: 94\nExact Mass: 94.04186");
    // Choosing the default again keeps no choice.
    edit(&mut doc, &mut history, |doc| {
        doc.property_captions[0].set_places(Property::ExactMass, 4, false);
        doc.property_captions[0].set_places(Property::Weight, 3, false);
    });
    assert_eq!(text(&doc), "Mol. Wt.: 94.113\nExact Mass: 94.0419");
    let link = &doc.property_captions[0];
    assert_eq!((link.weight_places, link.exact_mass_places), (None, None));
}

#[test]
fn chosen_places_save_as_version_40_only_when_set() {
    let (mut doc, atoms) = shown_doc(&[Property::ExactMass], true);
    doc.property_captions[0].set_places(Property::ExactMass, 4, false);
    let file = doc.file_json().unwrap();
    assert!(!String::from_utf8_lossy(&file).contains("places"));
    assert_eq!(
        Document::from_json(&file).unwrap().version,
        crate::document::PROPERTY_CAPTIONS
    );
    edit(&mut doc, &mut History::default(), |doc| {
        doc.property_captions[0].set_places(Property::ExactMass, 5, true);
    });
    assert_eq!(text(&doc), "Exact Mass: 94.04186");
    let loaded = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(loaded.version, crate::document::CAPTION_PLACES);
    assert_eq!(loaded.property_captions, doc.property_captions);
    assert_eq!(text(&loaded), "Exact Mass: 94.04186");
    // A copy keeps the choice.
    let copy = editing::selection(&doc, &doc.all_ids());
    assert_eq!(copy.property_captions, doc.property_captions);
    // More places than the menu offers is not a valid file.
    let mut json: serde_json::Value = serde_json::from_slice(&doc.file_json().unwrap()).unwrap();
    json["property_captions"][0]["exact_mass_places"] = 9.into();
    assert!(Document::from_json(json.to_string().as_bytes()).is_err());
    // Hiding the last line drops the choice with the caption.
    toggle(
        &mut doc,
        &atoms,
        Property::ExactMass,
        TextFormat::default(),
        true,
    )
    .unwrap();
    assert!(doc.property_captions.is_empty());
}

#[test]
fn show_adds_formula_and_masses_once_in_panel_order() {
    let (mut doc, atoms) = shown_doc(&[Property::Weight], false);
    let masses = [Property::Formula, Property::Weight, Property::ExactMass];
    show(&mut doc, &atoms, &masses, TextFormat::default(), false).unwrap();
    assert_eq!(
        text(&doc),
        "Formula: C6H6O\nMol. Wt.: 94.113\nExact Mass: 94.0419"
    );
    let shown = doc.clone();
    show(&mut doc, &atoms, &masses, TextFormat::default(), false).unwrap();
    assert_eq!(doc, shown);
}

#[test]
fn preview_follows_partial_moves_and_rewraps_an_explicitly_moved_name() {
    let (mut before, first) = shown_doc(&[Property::Formula], false);
    let second = phenol(&mut before, 400.);
    let third = phenol(&mut before, 1200.);
    rename(
        &mut before,
        &second,
        "2-(acetyloxy)benzoic acid",
        TextFormat::default(),
        false,
    )
    .unwrap();
    toggle(
        &mut before,
        &third,
        Property::Weight,
        TextFormat::default(),
        false,
    )
    .unwrap();
    let first_id = before.annotations[0].id;
    let second_id = before.annotations[1].id;
    before.translate(&[first_id], 8., 16.);
    let mut preview = before.clone();
    preview.translate(&[first[6]], 31., 60.);
    preview.translate(&[second[6]], 380., 0.);
    preview.translate(&[second_id], 15., 22.);
    let mut committed = preview.clone();
    reconcile(&mut committed, &before);
    preview_layout(&mut preview, &before);
    assert_eq!(preview.annotations, committed.annotations);
    assert_ne!(
        preview.annotations[0].position,
        before.annotations[0].position
    );
    assert_ne!(
        preview.annotations[1].format.width_pt,
        before.annotations[1].format.width_pt
    );
    assert_eq!(preview.annotations[2], before.annotations[2]);
}

#[test]
fn preview_follows_a_shared_model_frame_for_each_caption() {
    use crate::models3d::{self, Display, ForceField, Model3d, Placed};
    let mut before = Document::default();
    let a = before.add_atom("C", Point::new(0., 0.));
    let b = before.add_atom("C", Point::new(80., 0.));
    let mut model = Model3d::new(
        &before,
        vec![
            Placed {
                id: a,
                xyz: [0.; 3],
            },
            Placed {
                id: b,
                xyz: [3., 0., 0.],
            },
        ],
        vec![],
        ForceField::default(),
    );
    model.display = Display::Both;
    model.offset = Point::new(0., 200.);
    before.models.push(model);
    for id in [a, b] {
        toggle(
            &mut before,
            &[id],
            Property::Formula,
            TextFormat::default(),
            false,
        )
        .unwrap();
    }
    let mut preview = before.clone();
    models3d::translate(&mut preview, &[a], Point::new(0., 45.));
    preview_layout(&mut preview, &before);
    for (i, id) in [a, b].into_iter().enumerate() {
        let from = anchor(&before, &[id]).unwrap();
        let to = anchor(&preview, &[id]).unwrap();
        assert!((to.y - from.y - 45.).abs() < 0.001);
        assert_eq!(
            preview.annotations[i].position,
            before.annotations[i]
                .position
                .offset(to.x - from.x, to.y - from.y)
        );
    }
}
