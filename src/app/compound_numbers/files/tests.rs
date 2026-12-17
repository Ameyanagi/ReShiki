use super::*;
use reshiki::{
    compound_numbers::{self, CompoundReference},
    document::{Point, VERSION},
};

fn drawing(element: &str, label: Option<&str>) -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom(element, Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    match label {
        None => (),
        Some("") => compound_numbers::number(&mut doc, &[a, b], TextFormat::default()).unwrap(),
        Some(text) => compound_numbers::set_reference(
            &mut doc,
            &[a, b],
            TextFormat::default(),
            CompoundReference {
                label: text.into(),
                before: "(".into(),
                after: "), 93%".into(),
                automatic: false,
                local: false,
            },
        )
        .unwrap(),
    }
    doc
}

fn save(path: &Path, doc: &Document) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, doc.file_json().unwrap()).unwrap();
}

fn batch(paths: Vec<PathBuf>, scope: SeriesScope<'_>) -> Plan {
    prepare(
        paths,
        CompoundSeries::new(3).unwrap(),
        scope,
        TextFormat::default(),
        &AtomicBool::new(false),
    )
    .unwrap()
}

fn load(path: &Path) -> Document {
    Document::from_json(&fs::read(path).unwrap()).unwrap()
}

#[tokio::test]
async fn preview_reserves_later_manual_labels_and_publishes_only_confirmed_changes() {
    let root = tempfile::tempdir().unwrap();
    let drawings = root.path().join("figures");
    let first = drawings.join("a.rsk");
    let next = drawings.join("nested/b.RSK");
    let manual = drawings.join("z.rsk");
    save(&manual, &drawing("O", Some("3a")));
    save(&next, &drawing("N", Some("")));
    save(&drawings.join("blank.rsk"), &drawing("Cl", None));
    save(&drawings.join("source-match.rsk"), &drawing("F", Some("")));
    let source = drawing("F", Some("37"));
    let mut original = drawing("O", Some(""));
    original.annotations[0].format.style.italic = true;
    let view = View {
        center: Point::new(21., 1.),
        zoom: 1.5,
    };
    let mut json: serde_json::Value =
        serde_json::from_slice(&original.file_json_with_view(Some(view)).unwrap()).unwrap();
    json["version"] = VERSION.into();
    let source_bytes = serde_json::to_vec(&json).unwrap();
    fs::write(&first, &source_bytes).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let plan = preview(
        vec![manual.clone(), drawings.clone(), first.clone()],
        CompoundSeries::from_source(&source, 3).unwrap(),
        SeriesScope::default(),
        TextFormat::default(),
        cancel.clone(),
    )
    .await
    .unwrap();
    assert_eq!(plan.summary.inputs, 5);
    assert_eq!(plan.summary.drawings, 5);
    assert_eq!(plan.summary.changed_files, 3);
    assert_eq!(plan.summary.updated, 3);
    assert_eq!(plan.summary.added, 0);
    assert!(plan.can_write());
    assert!(
        plan.details
            .iter()
            .any(|s| s.contains("a.rsk") && s.contains("1 → 3a"))
    );
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    let output = write(plan, root.path().to_owned(), cancel).await.unwrap();
    assert_eq!(fs::read(&first).unwrap(), source_bytes);
    assert_eq!(load(&manual).compound_numbers[0].text, "(3a), 93%");
    assert!(!output.join("figures/z.rsk").exists());
    assert!(!output.join("figures/blank.rsk").exists());
    let updated = output.join("figures/a.rsk");
    let changed = load(&updated);
    assert_eq!(changed.compound_numbers[0].text, "3a");
    assert_eq!(changed.version, VERSION);
    assert!(changed.annotations[0].format.style.italic);
    assert_eq!(View::read(&fs::read(&updated).unwrap()), Some(view));
    assert_eq!(
        load(&output.join("figures/nested/b.RSK")).compound_numbers[0].text,
        "4"
    );
    assert_eq!(
        load(&output.join("figures/source-match.rsk")).compound_numbers[0].text,
        "37"
    );
}

#[test]
fn all_scope_orders_duplicate_names_and_ignores_generated_copies() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a/same.rsk");
    let b = root.path().join("b/same.rsk");
    save(&b, &drawing("F", None));
    save(&a, &drawing("O", None));
    let plan = batch(vec![b.clone(), a.clone(), a], SeriesScope::All);
    assert_eq!(plan.summary.added, 2);
    let output = publish(&plan, root.path(), &AtomicBool::new(false)).unwrap();
    assert_eq!(load(&output.join("same.rsk")).compound_numbers[0].text, "3");
    assert_eq!(
        load(&output.join("same (2).rsk")).compound_numbers[0].text,
        "4"
    );
    let repeated = batch(vec![root.path().into()], SeriesScope::All);
    assert_eq!(repeated.summary.inputs, 2);
    assert_eq!(repeated.summary.drawings, 2);
    assert_eq!(repeated.summary.skipped, 1);
    assert_eq!(repeated.summary.added, 2);

    let explicit = batch(vec![output.clone()], SeriesScope::Existing);
    assert_eq!(explicit.summary.drawings, 2);
    assert_eq!(explicit.summary.skipped, 0);
    let copy = output.join("same (2).rsk");
    let individual = batch(vec![copy.clone()], SeriesScope::Existing);
    assert_eq!(individual.summary.updated, 1);
    let second = publish(&individual, &output, &AtomicBool::new(false)).unwrap();
    assert_eq!(load(&copy).compound_numbers[0].text, "4");
    assert_eq!(
        load(&second.join("same (2).rsk")).compound_numbers[0].text,
        "3"
    );
    let nested = batch(vec![output], SeriesScope::Existing);
    assert_eq!(nested.summary.drawings, 2);
    assert_eq!(nested.summary.skipped, 1);
}

#[test]
fn conflicting_manual_labels_block_the_batch_and_name_the_offending_file() {
    let root = tempfile::tempdir().unwrap();
    for (name, element) in [("a", "N"), ("b", "O")] {
        save(
            &root.path().join(format!("{name}.rsk")),
            &drawing(element, Some("7")),
        );
    }
    save(&root.path().join("c.rsk"), &drawing("F", None));
    let plan = batch(vec![root.path().into()], SeriesScope::All);
    assert_eq!(plan.summary.conflicts, 1);
    assert!(!plan.can_write());
    assert!(
        plan.details
            .iter()
            .any(|s| s.contains("b.rsk") && s.contains("7"))
    );
    assert!(publish(&plan, root.path(), &AtomicBool::new(false)).is_err());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
}

#[test]
fn cancelling_stale_reservations_and_failed_saves_leave_no_partial_output() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path();
    save(&parent.join("a.rsk"), &drawing("N", None));
    save(&parent.join("b.rsk"), &drawing("C", None));
    let manual = parent.join("z.rsk");
    save(&manual, &drawing("O", Some("1")));
    let mut plan = batch(vec![parent.into()], SeriesScope::All);
    assert!(publish(&plan, parent, &AtomicBool::new(true)).is_err());
    let cancel = AtomicBool::new(false);
    let files = Arc::get_mut(&mut plan.files).unwrap();
    files[1].relative = files[0].relative.clone();
    assert!(publish(&plan, parent, &cancel).is_err());
    assert_eq!(fs::read_dir(parent).unwrap().count(), 3);
    let fresh = batch(vec![parent.into()], SeriesScope::All);
    save(&manual, &drawing("O", Some("2")));
    assert!(
        publish(&fresh, parent, &cancel)
            .unwrap_err()
            .contains("changed")
    );
    assert_eq!(fs::read_dir(parent).unwrap().count(), 3);
}

#[test]
fn skips_unsupported_malformed_and_oversized_files_without_following_links() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    save(&dir.join("valid.rsk"), &drawing("N", None));
    save(&dir.join(format!("{OUTPUT}lab.rsk")), &drawing("O", None));
    fs::write(dir.join("other.txt"), b"text").unwrap();
    fs::write(dir.join("invalid.rsk"), b"not a document").unwrap();
    fs::File::create(dir.join("large.rsk"))
        .unwrap()
        .set_len(MAX_FILE as u64 + 1)
        .unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir, dir.join("loop")).unwrap();
        std::os::unix::fs::symlink(dir.join("valid.rsk"), dir.join("link.rsk")).unwrap();
    }
    let plan = batch(vec![dir.into()], SeriesScope::All);
    assert_eq!(plan.summary.skipped, if cfg!(unix) { 5 } else { 3 });
    assert_eq!(plan.summary.changed_files, 2);
    assert_eq!(plan.summary.drawings, 2);
}

const WORD: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/office-numbering/two-figures.docx"
));

#[test]
fn unsupported_office_cache_skips_the_file_before_reserving_labels() {
    use std::io::Cursor;

    // The first object would reserve 7 for C–N. The second has two caches,
    // so neither drawing should contribute to the batch.
    let mut input = zip::ZipArchive::new(Cursor::new(WORD)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let mut part = input.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        output.start_file(&name, part.options()).unwrap();
        if !name.starts_with("word/embeddings/") {
            std::io::copy(&mut part, &mut output).unwrap();
            continue;
        }
        let mut bytes = Vec::new();
        part.read_to_end(&mut bytes).unwrap();
        let mut object = cfb::CompoundFile::open_strict(Cursor::new(bytes)).unwrap();
        if name.ends_with("oleObject1.bin") {
            object
                .create_stream("ReShiki.Drawing")
                .unwrap()
                .write_all(&drawing("N", Some("7")).file_json().unwrap())
                .unwrap();
        } else {
            object.create_stream("\x02OlePres001").unwrap();
        }
        output.write_all(&object.into_inner().into_inner()).unwrap();
    }
    let damaged = output.finish().unwrap().into_inner();
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("a.docx");
    let good = dir.path().join("b.rsk");
    fs::write(&bad, &damaged).unwrap();
    save(&good, &drawing("N", Some("")));

    let plan = batch(vec![bad.clone(), good], SeriesScope::Existing);
    assert_eq!(plan.summary.skipped, 1);
    assert_eq!(plan.summary.drawings, 1);
    assert_eq!(plan.summary.changed_files, 1);
    assert!(
        plan.details.iter().any(
            |line| line.contains("a.docx") && line.contains("Multiple OLE presentation caches")
        )
    );
    let out = publish(&plan, dir.path(), &AtomicBool::new(false)).unwrap();
    assert_eq!(load(&out.join("b.rsk")).compound_numbers[0].text, "3");
    assert!(!out.join("a.docx").exists());
    assert_eq!(fs::read(&bad).unwrap(), damaged);
}

#[tokio::test]
async fn word_document_numbers_related_drawings_without_overwriting_the_source() {
    use super::super::office_package;
    let source = WORD;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Figures.DOCX");
    fs::write(&path, source).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let plan = preview(
        vec![path.clone()],
        CompoundSeries::new(1).unwrap(),
        SeriesScope::Existing,
        TextFormat::default(),
        cancel.clone(),
    )
    .await
    .unwrap();
    assert!(plan.can_write(), "{:?}", plan.details);
    assert_eq!(plan.summary.drawings, 2);
    assert_eq!(plan.summary.changed_files, 1);
    assert_eq!(plan.summary.updated, 3);
    assert!(plan.summary.office_background.is_some());
    assert!(
        !plan
            .details
            .iter()
            .any(|line| line.contains("native Word add-in"))
    );
    assert!(plan.details.iter().any(|line| line.contains("Drawing 2")
        && line.contains("2 → 1")
        && line.contains("1 → 2")));
    let out = write(plan, dir.path().to_owned(), cancel).await.unwrap();
    assert_eq!(fs::read(&path).unwrap(), source);
    let copy = out.join("Figures.DOCX");
    let bytes = fs::read(&copy).unwrap();
    let mut reopened = office_package::read(&bytes).unwrap();
    let mut original = office_package::read(source).unwrap();
    for (old, new) in original
        .documents_mut()
        .iter()
        .zip(reopened.documents_mut())
    {
        assert_eq!(old.atoms, new.atoms);
        assert_eq!(old.bonds, new.bonds);
        for link in &new.compound_numbers {
            let nitrogen = link
                .atoms
                .iter()
                .any(|&id| new.atom(id).unwrap().element == "N");
            assert_eq!(link.label_text(), if nitrogen { "2" } else { "1" });
            assert!(link.is_automatic());
            assert_eq!(
                new.annotations
                    .iter()
                    .find(|a| a.id == link.annotation)
                    .unwrap()
                    .text,
                link.text
            );
        }
    }
    let again = prepare(
        vec![copy],
        CompoundSeries::new(1).unwrap(),
        SeriesScope::Existing,
        TextFormat::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(again.summary.changed_files, 0);
    assert_eq!(again.summary.drawings, 2);
}

#[test]
fn one_number_replaces_only_the_reference_inside_each_figure() {
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("parent.rsk");
    let product = root.path().join("product.rsk");
    let yield_figure = root.path().join("yield.rsk");
    save(&parent, &drawing("O", Some("3a")));
    for (file, before, after) in [
        (&product, "Product ", " (R=Me)"),
        (&yield_figure, "", " (81%)"),
    ] {
        let mut doc = drawing("O", None);
        let ids: Vec<_> = doc.atoms.iter().map(|a| a.id).collect();
        compound_numbers::set_reference(
            &mut doc,
            &ids,
            TextFormat::default(),
            CompoundReference {
                label: "1".into(),
                before: before.into(),
                after: after.into(),
                automatic: true,
                local: false,
            },
        )
        .unwrap();
        save(file, &doc);
    }
    let plan = batch(
        vec![product.clone(), yield_figure.clone(), parent.clone()],
        SeriesScope::Existing,
    );
    assert_eq!(plan.summary.updated, 2);
    let output = publish(&plan, root.path(), &AtomicBool::new(false)).unwrap();
    for (name, expected) in [
        ("product.rsk", "Product 3a (R=Me)"),
        ("yield.rsk", "3a (81%)"),
    ] {
        let updated = load(&output.join(name));
        assert_eq!(updated.compound_numbers[0].label_text(), "3a");
        assert_eq!(updated.annotations[0].text, expected);
    }
    assert_eq!(load(&product).annotations[0].text, "Product 1 (R=Me)");
    assert_eq!(load(&yield_figure).annotations[0].text, "1 (81%)");
    assert_eq!(load(&parent).annotations[0].text, "(3a), 93%");
    assert!(!output.join("parent.rsk").exists());
}

#[test]
fn a_shared_number_inside_a_custom_word_caption_updates_only_the_reference() {
    use super::super::office_package;
    let mut package = office_package::read(WORD).unwrap();
    for (index, doc) in package.documents_mut().iter_mut().enumerate() {
        // Both Word objects contain ethanol. The first fixes its number and
        // the second uses it between two pieces of figure-specific text.
        let atoms = doc
            .compound_numbers
            .iter()
            .find(|link| {
                link.atoms
                    .iter()
                    .any(|&id| doc.atom(id).unwrap().element == "O")
            })
            .unwrap()
            .atoms
            .clone();
        let (label, before, after) = if index == 0 {
            ("3a", "(", ")")
        } else {
            ("2", "Product ", " (81%)")
        };
        compound_numbers::set_reference(
            doc,
            &atoms,
            TextFormat::default(),
            CompoundReference {
                label: label.into(),
                before: before.into(),
                after: after.into(),
                automatic: index != 0,
                local: false,
            },
        )
        .unwrap();
    }
    let input = package
        .write(&crate::appearance::Settings::default())
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Products.docx");
    fs::write(&path, &input).unwrap();
    let plan = batch(vec![path.clone()], SeriesScope::Existing);
    assert!(plan.can_write(), "{:?}", plan.details);
    assert_eq!(plan.summary.drawings, 2);
    let output = publish(&plan, root.path(), &AtomicBool::new(false)).unwrap();
    let copy = output.join("Products.docx");
    let bytes = fs::read(&copy).unwrap();
    assert_eq!(fs::read(&path).unwrap(), input);
    let mut updated = office_package::read(&bytes).unwrap();
    let mut original = office_package::read(&input).unwrap();
    for (i, (old, new)) in original
        .documents_mut()
        .iter()
        .zip(updated.documents_mut())
        .enumerate()
    {
        assert_eq!(old.atoms, new.atoms);
        assert_eq!(old.bonds, new.bonds);
        let link = new
            .compound_numbers
            .iter()
            .find(|n| n.label_text() == "3a")
            .unwrap();
        let expected = if i == 0 { "(3a)" } else { "Product 3a (81%)" };
        assert_eq!(link.text, expected);
        assert_eq!(
            new.annotations
                .iter()
                .find(|a| a.id == link.annotation)
                .unwrap()
                .text,
            expected
        );
        assert_eq!(link.is_automatic(), i != 0);
    }
    assert_eq!(
        batch(vec![copy], SeriesScope::Existing)
            .summary
            .changed_files,
        0
    );
}

#[test]
fn word_preview_names_only_drawings_without_a_separate_snapshot() {
    use super::super::office_package;
    let controls = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/office-numbering/word-addin.docx"
    ));
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("Controls.docx");
    fs::write(&path, controls).unwrap();
    let checked = batch(vec![path.clone()], SeriesScope::Existing);
    assert!(
        !checked
            .details
            .iter()
            .any(|s| s.contains("native Word add-in"))
    );

    // Save just the second figure with a plain preview. The add-in still
    // supplies its revision hash and matching native drawing.
    let mut package = office_package::read(controls).unwrap();
    let doc = &mut package.documents_mut()[1];
    let atoms = doc.compound_numbers[0].atoms.clone();
    compound_numbers::set_reference(
        doc,
        &atoms,
        TextFormat::default(),
        CompoundReference {
            label: "9".into(),
            before: "Product ".into(),
            after: " (81%)".into(),
            automatic: true,
            local: false,
        },
    )
    .unwrap();
    let input = package
        .write(&crate::appearance::Settings::default())
        .unwrap();
    fs::write(&path, &input).unwrap();
    let plan = batch(vec![path.clone()], SeriesScope::Existing);
    assert!(plan.can_write(), "{:?}", plan.details);
    assert_eq!(plan.summary.skipped, 0);
    assert!(plan.details.iter().any(|s| {
        s.contains("Controls.docx · Drawing 2 · Using native Word add-in")
            && s.contains("out of date")
    }));
    let out = publish(&plan, root.path(), &AtomicBool::new(false)).unwrap();
    let copy = fs::read(out.join("Controls.docx")).unwrap();
    let mut result = office_package::read(&copy).unwrap();
    assert_eq!(
        result.documents_mut()[1].compound_numbers[0].text,
        "Product 4 (81%)"
    );
    assert_eq!(fs::read(path).unwrap(), input);
    let unchanged = batch(vec![out.join("Controls.docx")], SeriesScope::Existing);
    assert!(
        unchanged
            .details
            .iter()
            .any(|s| s.contains("Drawings 1, 2 · Using native Word add-in"))
    );
    assert_eq!(unchanged.summary.changed_files, 0);
}

#[test]
fn preview_keeps_the_live_number_inside_long_unicode_captions() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("product.rsk");
    let mut doc = drawing("O", None);
    let ids: Vec<_> = doc.atoms.iter().map(|a| a.id).collect();
    // Both numbers also appear in the note. Neither is the live field.
    let before = format!("From 12 and 3 in series {} #", "e\u{301}".repeat(30));
    let after = format!(" (81%) {}", "👩‍🔬".repeat(20));
    compound_numbers::set_reference(
        &mut doc,
        &ids,
        TextFormat::default(),
        CompoundReference {
            label: "12".into(),
            before: before.clone(),
            after: after.clone(),
            automatic: true,
            local: false,
        },
    )
    .unwrap();
    save(&file, &doc);
    let plan = batch(vec![file.clone()], SeriesScope::Existing);
    assert_eq!(plan.summary.updated, 1);
    let example = plan.details[0].rsplit(" · ").next().unwrap();
    let (old, new) = example.split_once(" → ").unwrap();
    for (excerpt, number) in [(old, "#12 (81%)"), (new, "#3 (81%)")] {
        assert!(excerpt.contains(number), "{excerpt}");
        assert!(excerpt.starts_with("…e\u{301}"));
        assert!(excerpt.ends_with("👩‍🔬…"));
        assert!(excerpt.graphemes(true).count() <= 24);
    }
    let copy = Document::from_json(plan.files[0].output.as_ref().unwrap()).unwrap();
    assert_eq!(copy.annotations[0].text, format!("{before}3{after}"));
    assert_eq!(
        load(&file).annotations[0].text,
        format!("{before}12{after}")
    );
}

#[test]
fn preview_distinguishes_long_captions_when_the_number_is_unchanged() {
    let mut doc = drawing("O", Some("3a"));
    let link = &mut doc.compound_numbers[0];
    let note = " (isolated product after purification, ";
    let reference = link.reference.as_mut().unwrap();
    reference.after = format!("){note}92%)");
    link.text = reference.text();
    let old = format!("(3a){note}81%)");
    let example = changed_caption(&old, number_span(link).as_ref(), link);
    assert!(example.contains("81%) → …"), "{example}");
    assert!(example.ends_with("92%)"), "{example}");
}

#[test]
fn preview_keeps_short_and_legacy_link_examples() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("legacy.rsk");
    save(&file, &drawing("O", Some("")));
    let plan = prepare(
        vec![file],
        CompoundSeries::new(1).unwrap(),
        SeriesScope::Existing,
        TextFormat::default(),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(plan.details[0].ends_with(" · linked 1"));
    assert_eq!(excerpt("Product (3a), 93%", None), "Product (3a), 93%");
    assert!(excerpt(&"x".repeat(25), None).ends_with('…'));
}
