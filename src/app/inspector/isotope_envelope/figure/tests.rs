use super::*;
use reshiki::scene;
use reshiki_chemistry::isotopes::Peak;

const PEAKS: &[Peak] = &[
    Peak {
        offset: -1,
        mass: 183.9234567,
        relative: 0.012,
    },
    Peak {
        offset: 0,
        mass: 184.922222,
        relative: 100.,
    },
    Peak {
        offset: 2,
        mass: 186.919272,
        relative: 50.,
    },
];

fn signal() -> Signal {
    Signal {
        ion: Ion::AsDrawn,
        mass: PEAKS[1].mass,
        peaks: PEAKS.into(),
    }
}

#[test]
fn native_table_keeps_all_peaks_and_round_trips_with_the_plot() {
    let mut doc = Document::default();
    let title = "1 · C₆H₂Cl₃ · Radical";
    let ids = insert(
        &mut doc,
        Point::default(),
        title,
        &signal(),
        50,
        InsertKind::Both,
    )
    .unwrap();
    let saved = Document::from_json(&doc.file_json().unwrap()).unwrap();
    assert_eq!(saved.groups, doc.groups);
    assert_eq!(saved.graphics, doc.graphics);
    assert_eq!(saved.annotations, doc.annotations);
    let table = saved
        .graphics
        .iter()
        .find_map(|g| g.table.as_ref())
        .unwrap();
    let entries: Vec<_> = table
        .cells
        .iter()
        .map(|cell| {
            assert_eq!(cell.members.len(), 1);
            let id = cell.members[0];
            assert!(ids.contains(&id));
            saved
                .annotations
                .iter()
                .find(|a| a.id == id)
                .unwrap()
                .text
                .as_str()
        })
        .collect();
    assert_eq!(
        &entries[3..],
        [
            "M−1",
            "183.923457",
            "0.012",
            "M",
            "184.922222",
            "100.000",
            "M+2",
            "186.919272",
            "50.000"
        ]
    );
    let svg = scene::svg(&saved);
    assert!(svg.contains("183.923457") && svg.contains("M+2"));
    assert!(saved.annotations.iter().any(|a| a.text == title));
    assert!(
        saved
            .annotations
            .iter()
            .any(|a| a.text == "Exact mass  184.922222 Da")
    );
}

#[test]
fn the_ion_is_editable_at_the_upper_right_of_each_exported_result() {
    let title = "2  ·  C₁₂H₅Cl₅  ·  Radical";
    for mode in [InsertKind::Spectrum, InsertKind::Table, InsertKind::Both] {
        let mut doc = Document::default();
        let mut ion = signal();
        ion.ion = Ion::Ammonium;
        let start = Point::new(30., 42.);
        let (width, height) = size(&doc, title, &ion, mode);
        let ids = insert(&mut doc, start, title, &ion, 50, mode).unwrap();
        let saved = Document::from_json(&doc.file_json().unwrap()).unwrap();
        let (lo, hi) = scene::selection_bounds(&saved, &ids).unwrap();
        assert!(lo.x >= start.x && lo.y >= start.y);
        assert!(hi.x <= start.x + width && hi.y <= start.y + height);
        let tags: Vec<_> = saved
            .annotations
            .iter()
            .filter(|a| a.text == "[M+NH₄]⁺")
            .collect();
        assert_eq!(tags.len(), if mode == InsertKind::Both { 2 } else { 1 });
        let heading = saved.annotations.iter().find(|a| a.text == title).unwrap();
        assert!(heading.position.x + layout(title, &heading.format).width < tags[0].position.x);
        let right = start.x + width - doc.drawing_style.world(PAD_PT);
        for tag in &tags {
            assert!(ids.contains(&tag.id));
            assert!(tag.format.style.bold);
            assert!((tag.position.x + layout(&tag.text, &tag.format).width - right).abs() < 0.01);
        }
        assert!((tags[0].position.y - heading.position.y).abs() < doc.drawing_style.world(1.));
        if mode == InsertKind::Both {
            let grid = saved.graphics.iter().find(|g| g.table.is_some()).unwrap();
            assert!(tags[1].position.y > tags[0].position.y + doc.drawing_style.world(PLOT_PT));
            assert!(tags[1].position.y < grid.origin.y);
        }
        let svg = scene::svg(&saved);
        // The subscript and superscript can be separate text runs in the SVG.
        let xml = roxmltree::Document::parse(&svg).unwrap();
        let text: String = xml
            .descendants()
            .filter(|node| node.has_tag_name("text"))
            .filter_map(|node| node.text())
            .collect();
        assert_eq!(text.matches("[M+NH₄]⁺").count(), tags.len(), "{text}");
        assert_eq!(text.contains(PEAK_REFERENCE), mode != InsertKind::Spectrum);
    }
}

#[test]
fn cutoff_only_affects_stick_labels_and_includes_the_boundary() {
    let mut doc = Document::default();
    insert(
        &mut doc,
        Point::default(),
        "Fragment",
        &signal(),
        50,
        InsertKind::Spectrum,
    )
    .unwrap();
    assert!(doc.graphics.iter().all(|g| g.table.is_none()));
    let sticks: Vec<_> = doc
        .graphics
        .iter()
        .filter(|g| g.style.stroke != Color::Ink)
        .collect();
    assert_eq!(sticks.len(), PEAKS.len());
    let gap = sticks[1].origin.x - sticks[0].origin.x;
    assert!(((sticks[2].origin.x - sticks[1].origin.x) / gap - 2.).abs() < 0.01);
    assert!((sticks[2].axis_x.y / sticks[1].axis_x.y - 0.5).abs() < 0.001);
    let labels: Vec<_> = doc
        .annotations
        .iter()
        .filter(|a| a.text.contains('\n'))
        .map(|a| a.text.as_str())
        .collect();
    assert_eq!(labels, ["184.922\n100.0%", "186.919\n50.0%"]);
}

#[test]
fn successive_results_move_independently_and_fit_their_allocated_space() {
    let mut doc = Document::default();
    let at = Point::new(90., -30.);
    let molecule = doc.add_atom("C", at);
    let mut start = at;
    for mode in [InsertKind::Table, InsertKind::Spectrum, InsertKind::Both] {
        let title = "C₁₂H₅Cl₅";
        let (width, height) = size(&doc, title, &signal(), mode);
        let ids = insert(&mut doc, start, title, &signal(), 50, mode).unwrap();
        assert!(!ids.contains(&molecule));
        assert_eq!(doc.expand_groups(&[ids[0]]), ids);
        let (lo, hi) = scene::selection_bounds(&doc, &ids).unwrap();
        assert!(lo.x >= start.x && lo.y >= start.y);
        assert!(hi.x <= start.x + width && hi.y <= start.y + height);
        start = start.offset(0., height);
    }
    doc.validate().unwrap();
    let before = doc.clone();
    let first = before.groups[0].members.clone();
    doc.translate(&first, 20., 30.);
    assert_eq!(doc.atoms, before.atoms);
    for (a, b) in doc.annotations.iter().zip(&before.annotations) {
        let expected = if first.contains(&a.id) {
            b.position.offset(20., 30.)
        } else {
            b.position
        };
        assert_eq!(a.position, expected);
    }
}
