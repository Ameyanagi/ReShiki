use super::*;
use crate::{
    compound_numbers::{number, set_reference},
    document::{Annotation, History, Point},
    transaction,
    typography::StyleChange,
};

fn pair(doc: &mut Document, x: f32, element: &str) -> [u64; 2] {
    let a = doc.add_atom("C", Point::new(x, 0.));
    let b = doc.add_atom(element, Point::new(x + 42., 0.));
    doc.add_bond(a, b, 1, "plain");
    [a, b]
}

fn reference(text: &str, automatic: bool) -> CompoundReference {
    CompoundReference {
        label: text.into(),
        automatic,
        local: false,
        before: String::new(),
        after: String::new(),
    }
}

fn caption<'a>(doc: &'a Document, atoms: &[u64]) -> &'a Annotation {
    let id = label(doc, atoms).unwrap().annotation;
    doc.annotations.iter().find(|a| a.id == id).unwrap()
}

#[test]
fn reading_order_includes_unlabeled_and_renumbers_legacy_duplicates_once() {
    let mut doc = Document::default();
    let right = pair(&mut doc, 400., "O");
    let middle = pair(&mut doc, 200., "N");
    let left = pair(&mut doc, 0., "O");
    for atoms in [&right, &left] {
        number(&mut doc, atoms, TextFormat::default()).unwrap();
    }
    assert!(CompoundSeries::from_source(&doc, 8).is_err());
    let mut series = CompoundSeries::new(8).unwrap();
    let counts = series
        .apply(&mut doc, SeriesScope::All, TextFormat::default())
        .unwrap();
    assert_eq!(
        counts,
        SeriesChanges {
            added: 1,
            updated: 2
        }
    );
    assert_eq!(series.len(), 2);
    assert_eq!(caption(&doc, &left).text, "8");
    assert_eq!(caption(&doc, &middle).text, "9");
    assert_eq!(caption(&doc, &right).text, "8");
    let before = doc.clone();
    assert_eq!(
        series
            .apply(&mut doc, SeriesScope::All, TextFormat::default())
            .unwrap()
            .changed(),
        0
    );
    assert_eq!(doc, before);
}

#[test]
fn batch_reserves_later_manual_families_and_reuses_sparse_source() {
    let mut source = Document::default();
    let parent = pair(&mut source, 0., "F");
    set_reference(
        &mut source,
        &parent,
        TextFormat::default(),
        reference("98765", true),
    )
    .unwrap();
    let mut first = Document::default();
    let a = pair(&mut first, 0., "O");
    let b = pair(&mut first, 200., "N");
    let c = pair(&mut first, 400., "F");
    let blank = pair(&mut first, 600., "C");
    for atoms in [&a, &b, &c] {
        number(&mut first, atoms, TextFormat::default()).unwrap();
    }
    let mut later = Document::default();
    let d = pair(&mut later, 0., "O");
    let e = pair(&mut later, 200., "Cl");
    let f = pair(&mut later, 400., "N");
    number(&mut later, &d, TextFormat::default()).unwrap();
    later.annotations[0].text = "3a".into();
    set_reference(
        &mut later,
        &e,
        TextFormat::default(),
        reference("3b", false),
    )
    .unwrap();
    set_reference(&mut later, &f, TextFormat::default(), reference("21", true)).unwrap();

    let mut series = CompoundSeries::from_source(&source, 3).unwrap();
    for target in [&first, &later] {
        series.reserve_manual(target).unwrap();
    }
    assert_eq!(series.len(), 3);
    for target in [&mut first, &mut later] {
        series
            .apply(target, SeriesScope::default(), TextFormat::default())
            .unwrap();
    }
    assert_eq!(caption(&first, &a).text, "3a");
    assert_eq!(caption(&first, &b).text, "4");
    assert_eq!(caption(&first, &c).text, "98765");
    assert!(label(&first, &blank).is_none());
    assert_eq!(caption(&later, &d).text, "3a");
    assert_eq!(caption(&later, &e).text, "3b");
    assert_eq!(caption(&later, &f).text, "4");
}

#[test]
fn illustration_captions_neither_supply_nor_receive_compound_numbers() {
    use crate::purpose::{self, Purpose};
    let mut doc = Document::default();
    let art = pair(&mut doc, 0., "O");
    let blank_art = pair(&mut doc, 200., "O");
    let example = pair(&mut doc, 400., "O");
    let real = pair(&mut doc, 600., "O");
    set_reference(
        &mut doc,
        &art,
        TextFormat::default(),
        reference("99", false),
    )
    .unwrap();
    purpose::set(&mut doc, &art, Purpose::Illustration);
    purpose::set(&mut doc, &blank_art, Purpose::Illustration);
    purpose::set(&mut doc, &example, Purpose::Reference);
    assert!(identity(&doc, &art).is_err());
    assert!(CompoundSeries::from_source(&doc, 1).is_err());
    let mut series = CompoundSeries::new(1).unwrap();
    series.reserve_manual(&doc).unwrap();
    assert!(series.is_empty());
    assert!(
        series
            .apply(&mut doc, SeriesScope::Selected(&art), TextFormat::default())
            .is_err()
    );
    let changes = series
        .apply(&mut doc, SeriesScope::All, TextFormat::default())
        .unwrap();
    assert_eq!(changes.added, 2);
    assert_eq!(caption(&doc, &art).text, "99");
    assert!(label(&doc, &blank_art).is_none());
    assert_eq!(caption(&doc, &example).text, "1");
    assert_eq!(caption(&doc, &real).text, "1");
    assert_eq!(series.len(), 1);
}

#[test]
fn selected_components_respect_outside_automatic_labels_and_pinned_siblings() {
    let mut doc = Document::default();
    let outside = pair(&mut doc, 0., "C");
    let pin = pair(&mut doc, 200., "O");
    let copy = pair(&mut doc, 400., "O");
    let chosen = pair(&mut doc, 600., "N");
    let blank = pair(&mut doc, 800., "N");
    number(&mut doc, &outside, TextFormat::default()).unwrap();
    set_reference(
        &mut doc,
        &pin,
        TextFormat::default(),
        reference("2b", false),
    )
    .unwrap();
    let mut series = CompoundSeries::new(1).unwrap();
    let selected = [chosen[1], copy[0], chosen[0]];
    let changes = series
        .apply(
            &mut doc,
            SeriesScope::Selected(&selected),
            TextFormat::default(),
        )
        .unwrap();
    assert_eq!(changes.added, 2);
    assert_eq!(caption(&doc, &outside).text, "1");
    assert!(label(&doc, &outside).unwrap().reference.is_none());
    assert_eq!(caption(&doc, &copy).text, "2b");
    assert_eq!(caption(&doc, &chosen).text, "3");
    assert!(label(&doc, &blank).is_none());
}

#[test]
fn explicit_and_automatic_edits_keep_peer_format_and_support_undo_reapply() {
    let mut doc = Document::default();
    let outside = pair(&mut doc, 0., "C");
    let peer = pair(&mut doc, 200., "O");
    let selected = pair(&mut doc, 400., "O");
    let blank = pair(&mut doc, 600., "O");
    number(&mut doc, &outside, TextFormat::default()).unwrap();
    number(&mut doc, &selected, TextFormat::default()).unwrap();
    let mut old = reference("17", true);
    old.after = ", 95%".into();
    set_reference(&mut doc, &peer, TextFormat::default(), old).unwrap();
    let id = caption(&doc, &peer).id;
    doc.translate(&[id], 33., 14.);
    let a = doc.annotations.iter_mut().find(|a| a.id == id).unwrap();
    a.format
        .apply(&a.text, Some(4..7), &StyleChange::Italic(true));
    let centre = a.centre();
    let before = doc.clone();
    let mut local = reference("3a", false);
    local.before = "(".into();
    local.after = "), 82%".into();
    let mut history = History::default();
    let mut series = CompoundSeries::new(1).unwrap();
    let changes = series
        .edit(&mut doc, &selected, TextFormat::default(), local.clone())
        .unwrap();
    assert_eq!(
        changes,
        SeriesChanges {
            added: 1,
            updated: 2
        }
    );
    transaction::apply(&mut doc, &mut history, before.clone(), false).unwrap();
    assert_eq!(caption(&doc, &selected).text, "(3a), 82%");
    assert_eq!(caption(&doc, &blank).text, "3a");
    let other = caption(&doc, &peer);
    assert_eq!(other.text, "3a, 95%");
    assert_eq!(other.id, id);
    assert!(other.centre().distance(centre) < 0.001);
    assert!(other.format.at(4).italic);
    let applied = doc.clone();
    assert!(history.undo(&mut doc));
    assert_eq!(doc, before);
    series
        .edit(&mut doc, &selected, TextFormat::default(), local.clone())
        .unwrap();
    transaction::apply(&mut doc, &mut history, before, false).unwrap();
    assert_eq!(doc, applied);
    local.automatic = true;
    CompoundSeries::new(1)
        .unwrap()
        .edit(&mut doc, &selected, TextFormat::default(), local)
        .unwrap();
    assert_eq!(caption(&doc, &selected).text, "(2), 82%");
    assert_eq!(caption(&doc, &peer).text, "2, 95%");
    assert_eq!(caption(&doc, &outside).text, "1");
}

#[test]
fn failed_reservation_preserves_the_old_family_and_releases_new_labels() {
    let mut source = Document::default();
    let original = pair(&mut source, 0., "F");
    set_reference(
        &mut source,
        &original,
        TextFormat::default(),
        reference("3a", false),
    )
    .unwrap();
    let mut series = CompoundSeries::from_source(&source, 3).unwrap();
    let before = series.clone();

    // Reserve a sibling of 3a and an occurrence-only 4a before the conflict.
    let mut later = Document::default();
    for (x, element, text, local) in [
        (0., "O", "3b", false),
        (200., "N", "4a", true),
        (400., "Cl", "3a", false),
    ] {
        let atoms = pair(&mut later, x, element);
        let mut manual = reference(text, false);
        manual.local = local;
        set_reference(&mut later, &atoms, TextFormat::default(), manual).unwrap();
    }
    assert!(series.reserve_manual(&later).unwrap_err().contains("3a"));
    assert_eq!(series, before);

    let mut retry = Document::default();
    let oxygen = pair(&mut retry, 0., "O");
    series
        .apply(&mut retry, SeriesScope::All, TextFormat::default())
        .unwrap();
    assert_eq!(caption(&retry, &oxygen).text, "4");
}

#[test]
fn conflicts_and_late_failures_leave_document_and_series_unchanged() {
    assert!(CompoundSeries::new(0).is_err());
    let mut doc = Document::default();
    assert!(CompoundSeries::from_source(&doc, 1).is_err());
    let a = pair(&mut doc, 0., "C");
    let b = pair(&mut doc, 200., "N");
    number(&mut doc, &a, TextFormat::default()).unwrap();
    let before = doc.clone();
    let mut series = CompoundSeries::new(1).unwrap();
    assert!(
        series
            .edit(&mut doc, &b, TextFormat::default(), reference("1", false))
            .unwrap_err()
            .contains("different compounds")
    );
    assert_eq!(series, CompoundSeries::new(1).unwrap());
    assert_eq!(doc, before);
    let mut exhausted = CompoundSeries::new(u64::MAX).unwrap();
    assert!(
        exhausted
            .apply(&mut doc, SeriesScope::All, TextFormat::default())
            .is_err()
    );
    assert_eq!(exhausted, CompoundSeries::new(u64::MAX).unwrap());
    assert_eq!(doc, before);

    // The failed two-compound edit must leave the last number available.
    let mut retry = Document::default();
    let only = pair(&mut retry, 0., "N");
    exhausted
        .apply(&mut retry, SeriesScope::All, TextFormat::default())
        .unwrap();
    assert_eq!(caption(&retry, &only).text, u64::MAX.to_string());
    assert_eq!(exhausted.next, None);
    assert_eq!(
        exhausted
            .apply(&mut retry, SeriesScope::All, TextFormat::default())
            .unwrap()
            .changed(),
        0
    );

    for atoms in [&a, &b] {
        set_reference(
            &mut doc,
            atoms,
            TextFormat::default(),
            reference("3a", false),
        )
        .unwrap();
    }
    assert!(series.reserve_manual(&doc).is_err());
    assert!(series.is_empty());
    assert!(CompoundSeries::from_source(&doc, 1).is_err());

    let mut unknown = Document::default();
    pair(&mut unknown, 0., "O");
    pair(&mut unknown, 200., "*");
    let before = unknown.clone();
    assert!(
        series
            .apply(&mut unknown, SeriesScope::All, TextFormat::default())
            .is_err()
    );
    assert!(series.is_empty());
    assert_eq!(unknown, before);
}

#[test]
fn source_cannot_take_an_outside_number_or_replace_a_manual_assignment() {
    let mut parent = Document::default();
    let molecule = pair(&mut parent, 0., "O");
    number(&mut parent, &molecule, TextFormat::default()).unwrap();
    let source = CompoundSeries::from_source(&parent, 1).unwrap();
    let mut series = source.clone();

    let mut doc = Document::default();
    let outside = pair(&mut doc, 0., "N");
    let selected = pair(&mut doc, 200., "O");
    number(&mut doc, &outside, TextFormat::default()).unwrap();
    let before = doc.clone();
    assert!(
        series
            .apply(
                &mut doc,
                SeriesScope::Selected(&selected),
                TextFormat::default()
            )
            .is_err()
    );
    assert_eq!(doc, before);
    assert_eq!(series, source);

    series
        .apply(&mut doc, SeriesScope::All, TextFormat::default())
        .unwrap();
    assert_eq!(caption(&doc, &outside).text, "2");
    assert_eq!(caption(&doc, &selected).text, "1");
    set_reference(
        &mut doc,
        &selected,
        TextFormat::default(),
        reference("4a", false),
    )
    .unwrap();
    let mut retry = source.clone();
    assert!(
        retry
            .reserve_manual(&doc)
            .unwrap_err()
            .contains("same compound")
    );
    assert_eq!(retry, source);
}

#[test]
fn another_drawing_reuses_only_the_label_even_with_recycled_atom_ids() {
    let mut source = Document::default();
    let oxygen = pair(&mut source, 0., "O");
    let mut master = reference("3a", false);
    master.after = ", 82%".into();
    set_reference(&mut source, &oxygen, TextFormat::default(), master).unwrap();

    let mut target = Document::default();
    let nitrogen = pair(&mut target, -100., "N");
    assert_eq!(nitrogen, oxygen);
    let o = target.add_atom("O", Point::new(100., 0.));
    let c = target.add_atom("C", Point::new(142., 0.));
    target.add_bond(o, c, 1, "plain");
    let mut local = reference("17", true);
    local.before = "(".into();
    local.after = "), 95%".into();
    set_reference(&mut target, &[o, c], TextFormat::default(), local).unwrap();

    let mut series = CompoundSeries::from_source(&source, 3).unwrap();
    series
        .apply(&mut target, SeriesScope::All, TextFormat::default())
        .unwrap();
    assert_eq!(caption(&source, &oxygen).text, "3a, 82%");
    assert_eq!(caption(&target, &[o, c]).text, "(3a), 95%");
    assert_eq!(caption(&target, &nitrogen).text, "4");
}

#[test]
fn occurrence_only_labels_reserve_numbers_without_becoming_matching_rules() {
    let mut parent = Document::default();
    let local = pair(&mut parent, 0., "O");
    let shared = pair(&mut parent, 200., "N");
    let mut exception = reference("1a", false);
    exception.local = true;
    set_reference(&mut parent, &local, TextFormat::default(), exception).unwrap();
    set_reference(
        &mut parent,
        &shared,
        TextFormat::default(),
        reference("5", false),
    )
    .unwrap();
    let mut series = CompoundSeries::from_source(&parent, 1).unwrap();
    assert_eq!(series.len(), 1);
    let mut other = Document::default();
    let same = pair(&mut other, 0., "O");
    let amine = pair(&mut other, 200., "N");
    series
        .apply(&mut other, SeriesScope::All, TextFormat::default())
        .unwrap();
    assert_eq!(caption(&other, &same).text, "2");
    assert_eq!(caption(&other, &amine).text, "5");
    assert_eq!(caption(&parent, &local).text, "1a");
    // Even an unmatchable occurrence must not block numbering the rest.
    parent.atom_mut(local[0]).unwrap().element = "*".into();
    let mut series = CompoundSeries::from_source(&parent, 1).unwrap();
    assert_eq!(
        series
            .apply(&mut parent, SeriesScope::All, TextFormat::default())
            .unwrap()
            .changed(),
        0
    );
}

#[test]
fn typed_parentheses_and_yield_stay_on_the_original_figure() {
    let mut parent = Document::default();
    let atoms = pair(&mut parent, 0., "O");
    number(&mut parent, &atoms, TextFormat::default()).unwrap();
    parent.annotations[0].text = "(3a), 82%".into();
    let pending = CompoundSeries::from_source(&parent, 3).unwrap();
    pin_edits(&mut parent);
    let mut series = CompoundSeries::from_source(&parent, 3).unwrap();
    assert_eq!(pending, series);
    let mut target = Document::default();
    let peer = pair(&mut target, 0., "O");
    let next = pair(&mut target, 200., "N");
    let mut style = reference("2", true);
    style.before = "(".into();
    style.after = "), 90%".into();
    set_reference(&mut target, &peer, TextFormat::default(), style).unwrap();
    series
        .apply(&mut target, SeriesScope::All, TextFormat::default())
        .unwrap();
    assert_eq!(caption(&target, &peer).text, "(3a), 90%");
    assert_eq!(caption(&target, &next).text, "4");
    assert_eq!(caption(&parent, &atoms).text, "(3a), 82%");
    parent.annotations[0].text = "isolate (3a), 82%".into();
    pin_edits(&mut parent);
    assert!(
        CompoundSeries::from_source(&parent, 3)
            .unwrap_err()
            .contains("separate the label")
    );
}

#[test]
fn an_occurrence_only_label_cannot_silently_shadow_a_shared_label() {
    let mut parent = Document::default();
    let a = pair(&mut parent, 0., "N");
    set_reference(
        &mut parent,
        &a,
        TextFormat::default(),
        reference("3a", false),
    )
    .unwrap();
    let mut target = Document::default();
    let b = pair(&mut target, 0., "O");
    pair(&mut target, 200., "N");
    let mut exception = reference("3a", false);
    exception.local = true;
    set_reference(&mut target, &b, TextFormat::default(), exception).unwrap();
    let original = target.clone();
    let mut inherited = CompoundSeries::from_source(&parent, 1).unwrap();
    assert!(
        inherited
            .apply(&mut target, SeriesScope::All, TextFormat::default())
            .unwrap_err()
            .contains("3a")
    );
    assert_eq!(target, original);
    let mut other = CompoundSeries::new(1).unwrap();
    other.reserve_manual(&target).unwrap();
    assert!(other.reserve_manual(&parent).is_err());
    assert!(other.is_empty());
}

#[test]
fn occurrence_only_edits_check_the_displayed_number_before_changing_a_caption() {
    let mut doc = Document::default();
    let amine = pair(&mut doc, 0., "N");
    let alcohol = pair(&mut doc, 220., "O");
    let other_amine = pair(&mut doc, 440., "N");
    number(&mut doc, &amine, TextFormat::default()).unwrap();
    // The annotation changed immediately before the dialog opened.
    doc.annotations[0].text = "(3a), 82%".into();
    let mut local = reference("3a", false);
    local.local = true;
    let previous = doc.clone();
    let error =
        set_reference(&mut doc, &alcohol, TextFormat::default(), local.clone()).unwrap_err();
    assert!(error.contains("3a"));
    assert_eq!(doc, previous);

    local.before = "(".into();
    local.after = "), 93%".into();
    set_reference(&mut doc, &other_amine, TextFormat::default(), local.clone()).unwrap();
    assert_eq!(caption(&doc, &other_amine).text, "(3a), 93%");
    local.label = "3b".into();
    set_reference(&mut doc, &other_amine, TextFormat::default(), local).unwrap();
    assert_eq!(caption(&doc, &other_amine).text, "(3b), 93%");
    assert!(CompoundSeries::from_source(&doc, 1).is_ok());
}

#[test]
fn local_labels_leave_unrelated_prose_alone_but_still_detect_a_matching_caption() {
    let mut doc = Document::default();
    let amine = pair(&mut doc, 0., "N");
    let other = pair(&mut doc, 220., "O");
    number(&mut doc, &amine, TextFormat::default()).unwrap();
    doc.annotations[0].text = "isolate (3a), 82%".into();
    let mut local = reference("4b", false);
    local.local = true;
    set_reference(&mut doc, &other, TextFormat::default(), local.clone()).unwrap();
    assert_eq!(caption(&doc, &other).text, "4b");
    assert_eq!(caption(&doc, &amine).text, "isolate (3a), 82%");
    pin_edits(&mut doc);
    let prior = doc.clone();
    local.label = "3a".to_owned();
    assert!(set_reference(&mut doc, &other, TextFormat::default(), local).is_err());
    assert_eq!(doc, prior);
    assert!(
        CompoundSeries::from_source(&doc, 1)
            .unwrap_err()
            .contains("separate the label")
    );
}

#[test]
fn renaming_from_a_peer_keeps_exceptions_and_refuses_conflicts() {
    let mut doc = Document::default();
    let first = pair(&mut doc, 0., "O");
    let other = pair(&mut doc, 200., "O");
    let local = pair(&mut doc, 400., "O");
    let different = pair(&mut doc, 600., "N");
    let mut special = reference("3a", false);
    special.local = true;
    set_reference(&mut doc, &local, TextFormat::default(), special).unwrap();
    set_reference(
        &mut doc,
        &different,
        TextFormat::default(),
        reference("4", false),
    )
    .unwrap();
    let mut primary = reference("3a", false);
    primary.before = "Product ".into();
    primary.after = " (81%, R=Me)".into();
    let rename = |doc: &mut Document, ids: &[u64], request| {
        CompoundSeries::new(1)
            .unwrap()
            .edit(doc, ids, TextFormat::default(), request)
    };
    rename(&mut doc, &first, primary).unwrap();
    let before = doc.clone();
    assert!(rename(&mut doc, &other, reference("4", false)).is_err());
    assert_eq!(doc, before);
    let report = rename(&mut doc, &other, reference("7b", false)).unwrap();
    assert_eq!(report.updated, 2);
    assert_eq!(caption(&doc, &first).text, "Product 7b (81%, R=Me)");
    assert_eq!(caption(&doc, &other).text, "7b");
    assert_eq!(caption(&doc, &local).text, "3a");
    assert_eq!(caption(&doc, &different).text, "4");
    // Importing the old series does not amount to an explicit rename.
    let mut old = CompoundSeries::from_source(&before, 1).unwrap();
    assert!(old.reserve_manual(&doc).is_err());
}
