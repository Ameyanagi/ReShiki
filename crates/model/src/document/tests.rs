use super::*;

#[test]
fn enhanced_stereo_native_files_use_version_36_and_legacy_atoms_stay_absolute() {
    use crate::stereo_groups::{Kind, StereoGroup};
    let mut source = Document::default();
    let atom = source.add_atom("C", Point::default());
    let legacy = source.file_json().unwrap();
    assert!(!String::from_utf8_lossy(&legacy).contains("stereo_group"));
    let reopened = Document::from_native_file(&legacy).unwrap();
    assert_eq!(reopened.atom(atom).unwrap().stereo_group, None);
    assert_eq!(reopened.file_json().unwrap(), legacy);
    source.atom_mut(atom).unwrap().stereo_group = Some(StereoGroup {
        kind: Kind::And,
        number: 2,
    });
    let saved = source.file_json().unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&saved).unwrap()["version"],
        36
    );
    let reopened = Document::from_native_file(&saved).unwrap();
    assert_eq!(reopened, source.current());
    assert_eq!(reopened.file_json().unwrap(), saved);
    source
        .atom_mut(atom)
        .unwrap()
        .stereo_group
        .as_mut()
        .unwrap()
        .number = 0;
    assert!(source.validate().unwrap_err().contains("start at 1"));
}

#[test]
fn stereo_group_support_keeps_version_34_residue_files_unchanged() {
    let mut source = Document::default();
    source.drawing_style.crossing_clearance_pt = crate::style::LEGACY_CROSSING_CLEARANCE_PT;
    let ids = (0..5)
        .map(|i| source.add_atom("C", Point::new(i as f32 * 42., 0.)))
        .collect::<Vec<_>>();
    for pair in ids.windows(2) {
        source.add_bond(pair[0], pair[1], 1, "plain");
    }
    source.contract(&ids[1..4], "Bridge", "").unwrap();
    let saved = source.file_json().unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&saved).unwrap()["version"],
        34
    );
    assert!(!String::from_utf8_lossy(&saved).contains("stereo_group"));
    let reopened = Document::from_native_file(&saved).unwrap();
    assert!(
        reopened
            .atoms
            .iter()
            .all(|atom| atom.stereo_group.is_none())
    );
    assert_eq!(reopened.file_json().unwrap(), saved);
}

#[test]
fn singlet_atoms_round_trip_and_legacy_atoms_default_to_triplet() {
    let legacy = serde_json::json!({
        "id": 1,
        "element": "C",
        "position": { "x": 0., "y": 0. },
        "radical_electrons": 2
    });
    let atom: Atom = serde_json::from_value(legacy).unwrap();
    assert!(!atom.singlet);
    assert!(
        serde_json::to_value(&atom)
            .unwrap()
            .get("singlet")
            .is_none()
    );
    let mut doc = Document::default();
    doc.atoms.push(atom);
    doc.atoms[0].singlet = true;
    doc.validate().unwrap();
    let json = doc.file_json().unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&json).unwrap()["atoms"][0]["singlet"],
        true
    );
    let reopened = Document::from_native_file(&json).unwrap();
    assert!(reopened.atoms[0].singlet);
    assert_eq!(reopened.atoms[0].radical_electrons, 2);
}

#[test]
fn singlet_requires_two_nonbonding_electrons() {
    let mut doc = Document::default();
    let id = doc.add_atom("C", Point::default());
    for electrons in [0, 1, 3] {
        let atom = doc.atom_mut(id).unwrap();
        atom.radical_electrons = electrons;
        atom.singlet = true;
        assert_eq!(
            doc.validate().unwrap_err(),
            "Invalid atom radical count or mark position"
        );
        assert!(Document::from_native_file(&doc.file_json().unwrap()).is_err());
    }
}

#[test]
fn manual_atom_label_scripts_round_trip_native_files_and_empty_runs_are_omitted()
-> Result<(), String> {
    use crate::typography::{Script, ScriptRun};
    let mut doc = Document::default();
    let id = doc.add_atom("*", Point::default());
    let display = &mut doc.atom_mut(id).ok_or("Atom")?.display;
    display.set_variable(Some("R₁".into()));
    display.label_scripts = vec![ScriptRun {
        start: 1,
        end: 4,
        script: Script::Superscript,
    }];
    doc.validate()?;
    let json = doc.file_json()?;
    assert!(String::from_utf8_lossy(&json).contains("label_scripts"));
    let reopened = Document::from_native_file(&json)?;
    assert_eq!(
        reopened.atom(id).ok_or("Reopened atom")?.display,
        doc.atom(id).ok_or("Atom")?.display
    );
    assert_eq!(reopened.version, MULTI_NODE_ARROWS);
    doc.atom_mut(id)
        .ok_or("Atom")?
        .display
        .label_scripts
        .clear();
    let json = doc.file_json()?;
    assert!(!String::from_utf8_lossy(&json).contains("label_scripts"));
    let reopened = Document::from_native_file(&json)?;
    assert!(
        reopened
            .atom(id)
            .ok_or("Reopened atom")?
            .display
            .label_scripts
            .is_empty()
    );
    assert_eq!(
        crate::typography::effective_label_runs(&reopened.atom(id).ok_or("Reopened atom")?.display),
        crate::typography::label_runs("R₁")
    );
    Ok(())
}

#[test]
fn element_atoms_cannot_store_manual_label_scripts_even_on_link_nodes() -> Result<(), String> {
    use crate::typography::{Script, ScriptRun};
    let mut source = Document::default();
    let id = source.add_atom("C", Point::default());
    let left = source.add_atom("C", Point::new(-42., 0.));
    let right = source.add_atom("C", Point::new(42., 0.));
    source.add_bond(left, id, 1, "plain");
    source.add_bond(id, right, 1, "plain");
    let mut doc = crate::atom_text::apply(&source, id, "CH2 1-3", crate::atom_text::Mode::Auto)?;
    let atom = doc.atom_mut(id).ok_or("Atom")?;
    assert_ne!(atom.element, "*");
    atom.display.label_scripts = vec![ScriptRun {
        start: 2,
        end: 3,
        script: Script::Subscript,
    }];
    assert_eq!(
        doc.validate(),
        Err("Atom label scripts require wildcard atoms".into())
    );
    assert!(Document::from_native_file(&doc.file_json()?).is_err());
    Ok(())
}

#[test]
fn point_lerp_matches_endpoints_and_midpoint() {
    let a = Point::new(-4., 6.);
    let b = Point::new(8., -2.);
    assert_eq!(a.lerp(b, 0.), a);
    assert_eq!(a.lerp(b, 1.), b);
    assert_eq!(a.lerp(b, 0.5), Point::new(2., 2.));
}

#[test]
fn point_is_finite_rejects_nan_and_infinity() {
    assert!(Point::default().is_finite());
    assert!(Point::new(f32::MIN, f32::MAX).is_finite());
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(!Point::new(value, 0.).is_finite());
        assert!(!Point::new(0., value).is_finite());
    }
}

#[test]
fn drawable_id_order_excludes_groups_but_next_id_includes_them() {
    let mut doc = Document::default();
    doc.add_atom("C", Point::default());
    doc.add_atom("O", Point::new(42., 0.));
    doc.atoms[0].id = 10;
    doc.atoms[1].id = 2;
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: 7,
        position: Point::default(),
        text: "caption".into(),
        format: Default::default(),
    });
    doc.arrows.push(Arrow {
        arc: None,
        start_anchor: None,
        end_anchor: None,
        id: 6,
        start: Point::default(),
        end: Point::new(42., 0.),
        kind: "forward".into(),
        control: None,
        cubic: None,
        nodes: Vec::new(),
        style: None,
        purpose: Default::default(),
    });
    doc.graphics.push(crate::graphics::Graphic::dragged(
        4,
        crate::graphics::GraphicKind::Rectangle,
        Point::default(),
        Point::new(42., 42.),
        Default::default(),
        Default::default(),
        false,
    ));
    doc.groups.push(crate::grouping::Group {
        id: 40,
        members: vec![10, 7],
        integral: false,
        layout: None,
    });
    assert_eq!(doc.all_ids(), [10, 2, 7, 6, 4]);
    assert_eq!(doc.object_ids().collect::<Vec<_>>(), doc.all_ids());
    assert_eq!(doc.next_id(), 41);
    doc.validate().unwrap();
    doc.groups[0].id = u64::MAX;
    assert_eq!(doc.next_id(), u64::MAX);
    assert!(Document::default().all_ids().is_empty());
    assert_eq!(Document::default().next_id(), 1);
    doc.groups.clear();
    doc.atoms[1].id = 10;
    doc.atoms[0].position.x = f32::NAN;
    assert_eq!(doc.validate().unwrap_err(), "Duplicate or zero object ID");
}
#[test]
fn replacing_a_bond_keeps_paint_and_indicators_and_resets_chemical_fields() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(42., 0.));
    let c = doc.add_atom("C", Point::new(84., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, c, 1, "plain");
    let bond = &mut doc.bonds[0];
    bond.highlight = Some(crate::palette::Color::Custom([10, 20, 30]));
    bond.highlight_style = Some(crate::highlights::HighlightStyle::Glow);
    bond.z_order = -4;
    bond.indicator.show = Some(false);
    bond.indicator.offset = Some(Point::new(3., -2.));
    bond.indicator.style.bold = true;
    bond.double_position = crate::bonds::DoublePosition::Right;
    bond.color = crate::palette::Color::Custom([90, 80, 70]);
    bond.ring_arc = true;
    bond.projection = true;
    bond.cip_label = Some("E".into());
    bond.stereo = Some("E".into());
    bond.stereo_atoms = vec![a, c];
    bond.secondary_display = Some("Dash".into());
    let old = bond.clone();
    let untouched = doc.bonds[1].clone();
    doc.add_bond(b, a, 2, "bold");
    let replaced = &doc.bonds[0];
    assert_eq!((replaced.a, replaced.b, replaced.order), (b, a, 2));
    assert_eq!(replaced.display, "bold");
    assert_eq!(replaced.highlight, old.highlight);
    assert_eq!(replaced.highlight_style, old.highlight_style);
    assert_eq!(replaced.z_order, old.z_order);
    assert_eq!(replaced.indicator, old.indicator);
    assert_eq!(replaced.double_position, old.double_position);
    assert_eq!(replaced.color, old.color);
    assert!(!replaced.ring_arc && !replaced.projection);
    assert_eq!(replaced.cip_label, None);
    assert_eq!(replaced.stereo, None);
    assert!(replaced.stereo_atoms.is_empty());
    assert_eq!(replaced.stereo_atoms.capacity(), 0);
    assert_eq!(replaced.secondary_display, None);
    assert_eq!(doc.bonds.len(), 2);
    assert_eq!(doc.bonds[1], untouched);
    let before = doc.clone();
    for (a, b) in [(a, a), (a, 999), (999, b)] {
        doc.add_bond(a, b, 1, "plain");
        assert_eq!(doc, before);
    }
}
#[test]
fn capped_history_keeps_chronology_noops_and_continuous_gestures() {
    let mut doc = Document::default();
    doc.add_atom("C", Point::default());
    let mut history = History::default();
    for value in 1..=101 {
        let before = doc.clone();
        doc.atoms[0].position.x = value as f32;
        assert!(history.commit(before, &doc));
    }
    for value in (1..101).rev() {
        assert!(history.undo(&mut doc));
        assert_eq!(doc.atoms[0].position.x, value as f32);
    }
    assert!(!history.undo(&mut doc));
    assert!(!history.commit(doc.clone(), &doc));
    assert!(history.can_redo());
    for value in 2..=101 {
        assert!(history.redo(&mut doc));
        assert_eq!(doc.atoms[0].position.x, value as f32);
    }
    assert!(!history.redo(&mut doc));
    assert!(history.undo(&mut doc));
    let before = doc.clone();
    doc.atoms[0].position.x = 200.;
    assert!(history.commit(before, &doc));
    assert!(!history.can_redo());
    let before = doc.clone();
    doc.atoms[0].position.x = 201.;
    assert!(history.commit_continuing(before, &doc, true));
    assert!(history.undo(&mut doc));
    assert_eq!(doc.atoms[0].position.x, 100.);
    let mut fresh = History::default();
    let before = doc.clone();
    doc.atoms[0].position.x = 300.;
    assert!(fresh.commit_continuing(before.clone(), &doc, true));
    assert!(fresh.undo(&mut doc));
    assert_eq!(doc, before);
}
#[test]
fn history_operation_names_follow_their_frames_through_undo_and_redo() {
    let mut doc = Document::default();
    let atom = doc.add_atom("C", Point::default());
    let mut history = History::default();
    let before = doc.clone();
    doc.atom_mut(atom).unwrap().position.x = 10.;
    assert!(history.commit(before, &doc));
    history.set_last_operation("Place charges");
    assert_eq!(history.operation(false), Some("Place charges"));

    let before = doc.clone();
    doc.atom_mut(atom).unwrap().position.x = 20.;
    assert!(history.commit(before, &doc));
    assert_eq!(history.operation(false), None);
    assert!(history.undo(&mut doc));
    assert_eq!(history.operation(true), None);
    assert_eq!(history.operation(false), Some("Place charges"));
    assert!(history.undo(&mut doc));
    assert_eq!(history.operation(true), Some("Place charges"));
    assert!(history.redo(&mut doc));
    assert_eq!(history.operation(false), Some("Place charges"));
    assert_eq!(history.operation(true), None);
    assert!(history.redo(&mut doc));
    assert_eq!(history.operation(false), None);
}

#[test]
fn history_limits_and_exposes_frames_oldest_first() {
    assert_eq!(History::default().limit(), 100);
    assert_eq!(History::with_limit(0).limit(), 1);
    let x = |doc: &Document| doc.atoms[0].position.x;
    let mut doc = Document::default();
    doc.add_atom("C", Point::default());
    let mut history = History::with_limit(3);
    assert_eq!(history.limit(), 3);
    assert!(history.peek(false).is_none() && history.peek(true).is_none());
    for value in 1..=5 {
        let before = doc.clone();
        doc.atoms[0].position.x = value as f32;
        assert!(history.commit(before, &doc));
    }
    assert_eq!(history.frames(), 3);
    assert_eq!(
        history.undo_frames().map(x).collect::<Vec<_>>(),
        [2., 3., 4.]
    );
    assert_eq!(history.peek(false).map(x), Some(4.));
    assert!(history.undo(&mut doc));
    assert!(history.undo(&mut doc));
    assert_eq!(x(&doc), 3.);
    assert_eq!(history.undo_frames().map(x).collect::<Vec<_>>(), [2.]);
    assert_eq!(history.redo_frames().map(x).collect::<Vec<_>>(), [5., 4.]);
    assert_eq!(history.peek(true).map(x), Some(4.));
    assert_eq!(history.peek(false).map(x), Some(2.));
    assert_eq!(history.frames(), 3);
    assert!(history.redo(&mut doc));
    assert_eq!(x(&doc), 4.);
}
#[test]
fn history_caps_estimated_bytes_but_keeps_the_minimum_steps() {
    let edits = |doc: &mut Document, history: &mut History| {
        for _ in 0..100 {
            let before = doc.clone();
            doc.atoms[0].position.x += 1.;
            assert!(history.commit(before, doc));
        }
    };
    let mut small: Document = serde_json::from_str(include_str!(
        "../../../../assets/examples/shortcut-examples.rsk"
    ))
    .unwrap();
    let mut history = History::default();
    edits(&mut small, &mut history);
    assert_eq!(history.undo_frames().len(), 100);

    let mut large = Document::default();
    large.add_atom("C", Point::default());
    large.atoms = vec![large.atoms[0].clone(); 10_000];
    let mut history = History::default();
    edits(&mut large, &mut history);
    let kept = history.undo_frames().len();
    assert!((History::MIN_STEPS..100).contains(&kept), "{kept}");
    assert!(history.undo_frames().map(frame_bytes).sum::<usize>() <= history.max_bytes);
    // The newest frames remain, and redo still replays them.
    let last = large.clone();
    while history.undo(&mut large) {}
    assert_eq!(large.atoms[0].position.x, (100 - kept) as f32);
    while history.redo(&mut large) {}
    assert_eq!(large, last);

    history.max_bytes = 0;
    edits(&mut large, &mut history);
    assert_eq!(history.undo_frames().len(), History::MIN_STEPS);
}
#[test]
fn history_releases_its_oldest_frames_down_to_the_steps_to_keep() {
    let mut doc = Document::default();
    doc.add_atom("C", Point::default());
    let mut history = History::default();
    for _ in 0..30 {
        let before = doc.clone();
        doc.atoms[0].position.x += 1.;
        assert!(history.commit(before, &doc));
    }
    let frame = frame_bytes(&doc);
    assert_eq!(history.bytes(), 30 * frame);
    assert_eq!(history.release(0, 5), 0);
    assert_eq!(history.release(frame + 1, 5), 2 * frame);
    assert_eq!(history.undo_frames().len(), 28);
    assert_eq!(history.release(usize::MAX, 5), 23 * frame);
    assert_eq!(history.undo_frames().len(), 5);
    assert_eq!(history.release(1, 5), 0);
    // The newest step is the one that remains to undo.
    assert!(history.undo(&mut doc));
    assert_eq!(doc.atoms[0].position.x, 29.);
}
#[test]
fn history_counts_redo_frames_and_releases_the_furthest_after_the_undo_frames() {
    let mut doc = Document::default();
    doc.add_atom("C", Point::default());
    let mut history = History::default();
    for _ in 0..10 {
        let before = doc.clone();
        doc.atoms[0].position.x += 1.;
        assert!(history.commit(before, &doc));
    }
    let frame = frame_bytes(&doc);
    for _ in 0..6 {
        assert!(history.undo(&mut doc));
    }
    // Undoing moves frames to the redo side. They still count.
    assert_eq!(history.bytes(), 10 * frame);
    assert_eq!(
        (history.undo_frames().len(), history.redo_frames().len()),
        (4, 6)
    );
    assert_eq!(history.release(usize::MAX, 3), 7 * frame);
    assert_eq!(
        (history.undo_frames().len(), history.redo_frames().len()),
        (0, 3)
    );
    // The nearest redo steps remain.
    assert!(!history.undo(&mut doc));
    while history.redo(&mut doc) {}
    assert_eq!(doc.atoms[0].position.x, 7.);

    // The limit of one history counts them as well.
    history.max_bytes = 25 * frame;
    for _ in 0..30 {
        let before = doc.clone();
        doc.atoms[0].position.x += 1.;
        assert!(history.commit(before, &doc));
    }
    for _ in 0..25 {
        assert!(history.undo(&mut doc));
    }
    history.max_bytes = 22 * frame;
    assert!(history.redo(&mut doc));
    assert_eq!(history.frames(), 22);
    assert_eq!(history.redo_frames().len(), 22);
}
#[test]
fn history_frames_count_arrow_node_buffers() {
    let mut doc = Document::default();
    doc.arrows.push(crate::document::Arrow::new(
        1,
        Point::default(),
        Point::new(120., 0.),
        crate::arrows::Preset::Forward,
        crate::arrows::ArrowStyle::default(),
    ));
    let without = frame_bytes(&doc);
    let node = crate::document::ArrowNode {
        point: Point::new(60., 0.),
        controls: [Point::new(50., 0.), Point::new(70., 0.)],
        kind: crate::graphics::PathNodeType::Corner,
    };
    doc.arrows[0].nodes = vec![node; 1000];
    assert_eq!(
        frame_bytes(&doc) - without,
        1000 * std::mem::size_of_val(&node)
    );
}
#[test]
fn history_counts_owned_ir_parameters_and_budgets_their_frames() {
    use crate::graphics::{Graphic, GraphicStyle, IrFigure, Journal};
    use std::mem::{size_of, size_of_val};
    let mut doc = Document::default();
    doc.graphics.push(Graphic::pen_curve(
        1,
        Point::default(),
        Point::new(100., 50.),
        GraphicStyle::default(),
    ));
    let without = frame_bytes(&doc);
    let mut figure = IrFigure::with_defaults(
        "酢酸".into(),
        "GFN2-xTB".into(),
        vec![[1700., 120.]; 1000],
        Journal::Acs,
    );
    figure.hidden_labels = vec![1; 64];
    let owned = size_of::<IrFigure>()
        + figure.name.len()
        + figure.method.len()
        + size_of_val(&figure.bands[..])
        + size_of_val(&figure.hidden_labels[..]);
    doc.graphics[0].ir = Some(Box::new(figure));
    assert_eq!(frame_bytes(&doc) - without, owned);
    let frame = frame_bytes(&doc);
    let kept = History::MIN_STEPS + 2;
    let mut history = History {
        max_bytes: frame * kept,
        ..History::default()
    };
    for _ in 0..30 {
        let before = doc.clone();
        doc.graphics[0].origin.x += 1.;
        assert!(history.commit(before, &doc));
    }
    assert_eq!(history.undo_frames().len(), kept);
    assert_eq!(history.bytes(), frame * kept);
}
#[test]
fn native_files_open_at_version_15_or_later_without_computed_labels() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.atoms[0].cip_label = Some("R".into());
    doc.bonds[0].cip_label = Some("E".into());
    for version in [14, 15, VERSION] {
        doc.version = version;
        let opened = Document::from_native_file(&serde_json::to_vec(&doc).unwrap()).unwrap();
        assert_eq!(opened.version, version.max(15));
        assert!(opened.atoms[0].cip_label.is_none() && opened.bonds[0].cip_label.is_none());
    }
    assert!(Document::from_native_file(b"not JSON").is_err());
}
#[test]
fn newer_drawings_are_reported_before_parsing_and_saves_use_the_current_version() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    let saved = doc.file_json().unwrap();
    let reopened = Document::from_json(&saved).unwrap();
    assert_eq!(reopened.version, MULTI_NODE_ARROWS);
    assert_eq!(
        doc.version, 15,
        "saving leaves the drawing in memory unchanged"
    );
    assert_eq!(
        Document {
            version: 15,
            ..reopened
        },
        doc
    );
    // Earlier drawings keep loading.
    for (file, version) in [
        (
            &include_bytes!("../../../../tests/fixtures/legacy-drawing.moruno")[..],
            1,
        ),
        (
            include_bytes!("../../../../tests/fixtures/palette/legacy-light.rsk"),
            15,
        ),
    ] {
        assert_eq!(Document::from_json(file).unwrap().version, version);
    }
    for version in 1..=VERSION {
        let mut value = serde_json::to_value(&doc).unwrap();
        value["version"] = version.into();
        let bytes = serde_json::to_vec(&value).unwrap();
        assert_eq!(Document::from_json(&bytes).unwrap().version, version);
    }
    // A newer drawing with content this build cannot parse.
    let mut value = serde_json::to_value(&doc).unwrap();
    value["bonds"][0]["color"] = serde_json::json!({"gradient": ["red", "blue"]});
    for version in [u64::from(VERSION) + 1, u64::from(u32::MAX) + 1] {
        value["version"] = version.into();
        assert_eq!(
            Document::from_json(&serde_json::to_vec(&value).unwrap()).unwrap_err(),
            format!(
                "This drawing was made with a newer version of ReShiki (document version {version}). Update ReShiki to open it."
            )
        );
    }
    doc.version = VERSION + 1;
    assert!(
        doc.validate()
            .unwrap_err()
            .contains("newer version of ReShiki")
    );
    doc.version = 0;
    assert!(doc.validate().is_err());
    let error = Document::from_json(b"{\"version\": 17, \"atoms\": 3}").unwrap_err();
    assert!(!error.contains("newer"), "{error}");
    assert!(Document::from_json(b"not a drawing").is_err());
}
#[test]
fn deleting_atom_removes_bonds_and_undo_restores_exact_document() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("O", Point::new(40.0, 0.0));
    doc.add_bond(a, b, 1, "plain");
    let original = doc.clone();
    let mut history = History::default();
    doc.delete(&[a]);
    history.commit(original.clone(), &doc);
    assert!(doc.bonds.is_empty());
    assert!(doc.validate().is_ok());
    assert!(history.undo(&mut doc));
    assert_eq!(doc, original);
    assert!(history.redo(&mut doc));
    assert_eq!(doc.atoms.len(), 1);
}
#[test]
fn rejects_dangling_bond_and_duplicate_ids() {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    doc.bonds.push(Bond {
        distance_derived: false,
        highlight: None,
        highlight_style: None,
        ring_arc: false,
        projection: false,
        stereo_authoritative: false,
        z_order: 0,
        indicator: Default::default(),
        cip_label: None,
        smarts: None,
        undefined_stereo: false,
        a,
        b: 50,
        order: 1,
        display: plain(),
        stereo: None,
        stereo_atoms: vec![],
        double_position: Default::default(),
        secondary_display: None,
        color: Default::default(),
    });
    assert!(doc.validate().is_err());
    doc.bonds.clear();
    doc.atoms.push(doc.atoms[0].clone());
    assert!(doc.validate().is_err());
}

#[test]
fn three_or_four_radical_electrons_raise_the_saved_version() {
    let mut doc = Document::default();
    doc.drawing_style.crossing_clearance_pt = crate::style::LEGACY_CROSSING_CLEARANCE_PT;
    let id = doc.add_atom("C", Point::default());
    doc.atom_mut(id).unwrap().no_implicit = true;
    for (electrons, version) in [
        (0, DISTANCE_BONDS),
        (2, DISTANCE_BONDS),
        (3, RADICAL_ELECTRONS),
        (4, RADICAL_ELECTRONS),
    ] {
        doc.atom_mut(id).unwrap().radical_electrons = electrons;
        doc.validate().unwrap();
        assert_eq!(doc.file_version(), version, "{electrons}");
        let json = doc.file_json().unwrap();
        let reopened = Document::from_native_file(&json).unwrap();
        assert_eq!(reopened.version, version);
        assert_eq!(reopened.atoms[0].radical_electrons, electrons);
    }
    doc.atom_mut(id).unwrap().radical_electrons = 5;
    assert_eq!(
        doc.validate().unwrap_err(),
        "Invalid atom radical count or mark position"
    );
}

#[test]
fn new_document_writes_its_crossing_clearance_explicitly() {
    let doc = Document::default();
    assert_eq!(doc.drawing_style.crossing_clearance_pt, 0.8);
    let bytes = doc.file_json().unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains(r#""crossing_clearance_pt": 0.8"#));
    let reopened = Document::from_native_file(&bytes).unwrap();
    assert_eq!(reopened.version, MULTI_NODE_ARROWS);
    assert_eq!(reopened.drawing_style, doc.drawing_style);
}

#[test]
fn placed_orbital_path_without_calculations_raises_the_saved_version() {
    let bytes = include_bytes!(
        "../../../../tests/fixtures/canvas-performance/placed-irc-correlation-diagram.rsk"
    );
    let doc = Document::from_native_file(bytes).unwrap();
    assert_eq!(doc.version, FORMING_DISTANCE_SCAN);
    let graphic = doc
        .graphics
        .iter()
        .find(|g| g.orbital_path.is_some())
        .unwrap();
    let selection = crate::editing::selection(&doc, &[graphic.id]);
    for drawing in [&doc, &selection] {
        assert!(drawing.science.is_empty());
        assert_eq!(drawing.file_version(), FORMING_DISTANCE_SCAN);
        let saved = Document::from_native_file(&drawing.file_json().unwrap()).unwrap();
        assert_eq!(saved.version, FORMING_DISTANCE_SCAN);
        let saved_graphic = saved.graphics.iter().find(|g| g.id == graphic.id).unwrap();
        assert_eq!(saved_graphic.orbital_path, graphic.orbital_path);
    }
}

#[test]
fn imported_model_frame_atom_order_raises_the_saved_version() {
    let bytes = include_bytes!("../../../../website/public/examples/diruthenium-gfn2.rsk");
    let doc = Document::from_native_file(bytes).unwrap();
    assert_eq!(doc.version, ENERGY_PROFILES);
    assert!(doc.science.is_empty());
    let model = &doc.models[0];
    assert!(!model.frame_atom_order.is_empty());
    assert!(!model.manual_frame);
    assert_eq!(doc.file_version(), ENERGY_PROFILES);
    let saved = Document::from_native_file(&doc.file_json().unwrap()).unwrap();
    assert_eq!(saved.version, ENERGY_PROFILES);
    assert_eq!(saved.models[0].frame_atom_order, model.frame_atom_order);
}

#[test]
fn native_crossing_clearance_keeps_legacy_omissions_and_explicit_values() {
    let legacy = br#"{"version":30,"atoms":[],"bonds":[]}"#;
    let doc = Document::from_native_file(legacy).unwrap();
    assert_eq!(doc.drawing_style.crossing_clearance_pt, 1.1);
    assert_eq!(doc.file_version(), DISTANCE_BONDS);
    let saved = doc.file_json().unwrap();
    assert!(!String::from_utf8_lossy(&saved).contains("drawing_style"));

    for clearance in [None, Some(1.1), Some(0.4)] {
        let mut style = serde_json::to_value(&doc.drawing_style).unwrap();
        if let Some(clearance) = clearance {
            style["crossing_clearance_pt"] = clearance.into();
        }
        let mut drawing: serde_json::Value = serde_json::from_slice(legacy).unwrap();
        drawing["drawing_style"] = style;
        let reopened = Document::from_native_file(&serde_json::to_vec(&drawing).unwrap()).unwrap();
        assert_eq!(
            reopened.drawing_style.crossing_clearance_pt,
            clearance.unwrap_or(1.1) as f32
        );
        assert_eq!(
            reopened.file_version(),
            if clearance == Some(0.4) {
                MULTI_NODE_ARROWS
            } else {
                DISTANCE_BONDS
            }
        );
        let saved = Document::from_native_file(&reopened.file_json().unwrap()).unwrap();
        assert_eq!(saved.drawing_style, reopened.drawing_style);
    }
}

#[test]
fn annotation_text_is_capped_per_text_box_and_per_drawing() {
    let mut doc = Document::default();
    let add = |doc: &mut Document, bytes: usize| {
        let id = doc.next_id();
        doc.annotations.push(Annotation {
            background: None,
            angle: 0.,
            id,
            position: Point::default(),
            text: "x".repeat(bytes),
            format: Default::default(),
        });
    };
    add(&mut doc, MAX_ANNOTATION_TEXT);
    assert_eq!(doc.validate(), Ok(()));
    doc.annotations[0].text.push('x');
    assert_eq!(
        doc.validate().unwrap_err(),
        "A text box can hold at most 64 KB of text"
    );
    let json = serde_json::to_vec(&doc).unwrap();
    assert_eq!(
        Document::from_json(&json).unwrap_err(),
        "A text box can hold at most 64 KB of text"
    );
    doc.annotations[0].text.pop();
    for _ in 1..MAX_DRAWING_TEXT / MAX_ANNOTATION_TEXT {
        add(&mut doc, MAX_ANNOTATION_TEXT);
    }
    assert_eq!(doc.validate(), Ok(()));
    add(&mut doc, 1);
    assert_eq!(
        doc.validate().unwrap_err(),
        "A drawing can hold at most 1 MB of text"
    );
}

fn passive_fixture() -> Document {
    let doc: Document = serde_json::from_slice(include_bytes!(
        "../../../../tests/fixtures/passive-drawing-geometry/unsettled-native.rsk"
    ))
    .unwrap();
    doc.validate().unwrap();
    doc
}

#[test]
fn passive_native_open_preserves_authored_geometry_and_links() {
    let source = passive_fixture();
    let bytes = source.file_json().unwrap();
    let opened = Document::from_json(&bytes).unwrap();
    assert_eq!(opened, source.current());
    let reopened = Document::from_native_file(&bytes).unwrap();
    assert_eq!(reopened.arrows, source.arrows);
    assert_eq!(reopened.annotations, source.annotations);
    assert_eq!(reopened.graphics, source.graphics);
    assert_eq!(reopened.arrow_labels, source.arrow_labels);
    assert_eq!(reopened.property_captions, source.property_captions);
    assert_eq!(reopened.molecule_names, source.molecule_names);
    assert_eq!(reopened.file_json().unwrap(), bytes);
}

#[test]
fn passive_label_cache_updates_do_not_repair_anchors_or_conditions() {
    let source = passive_fixture();
    let mut snapshot = source.clone();
    snapshot.atoms[0].cip_label = Some("R".into());
    crate::atom_labels::clear_computed(&mut snapshot);
    assert!(snapshot.atoms.iter().all(|a| a.cip_label.is_none()));
    assert_eq!(snapshot.arrows, source.arrows);
    assert_eq!(snapshot.annotations, source.annotations);
    crate::atom_labels::refresh_computed(&mut snapshot, &source);
    assert_eq!(snapshot, source);
}

#[test]
fn passive_partial_selection_preserves_points_and_detaches_missing_targets() {
    let source = passive_fixture();
    let part = crate::editing::selection(&source, &[1, 2, 10, 11, 12, 30]);
    part.validate().unwrap();
    assert_eq!(part.atoms.len(), 2);
    assert_eq!(part.arrows, source.arrows);
    assert_eq!(part.annotations, source.annotations);
    assert_eq!(part.graphics, source.graphics);
    assert_eq!(part.molecule_names, source.molecule_names);
    assert_eq!(part.property_captions, source.property_captions);
    let detached = crate::editing::selection(&source, &[10]);
    let mut expected = source.arrows[0].clone();
    expected.start_anchor = None;
    assert_eq!(detached.arrows, [expected]);
    detached.validate().unwrap();
}

#[test]
fn passive_append_translates_once_and_keeps_ordinary_stereo_and_display_remapping() {
    use crate::stereo_groups::{Kind, StereoGroup};
    let mut source = passive_fixture();
    source.atoms[0].stereo_group = Some(StereoGroup {
        kind: Kind::And,
        number: 1,
    });
    source.atom_labels.carbons = crate::atom_labels::Carbons::All;
    let mut destination = passive_fixture();
    destination.atoms[0].stereo_group = Some(StereoGroup {
        kind: Kind::And,
        number: 1,
    });
    let before = destination.clone();
    let offset = Point::new(729.25, -391.5);
    let ids = crate::editing::append_preserving_layout(&mut destination, &source, offset);
    assert_eq!(ids.len(), source.all_ids().len());
    destination.validate().unwrap();
    assert_eq!(&destination.arrows[..before.arrows.len()], &before.arrows);
    assert_eq!(
        &destination.annotations[..before.annotations.len()],
        &before.annotations
    );
    for (actual, expected) in destination.atoms[before.atoms.len()..]
        .iter()
        .zip(&source.atoms)
    {
        assert_eq!(
            actual.position,
            expected.position.offset(offset.x, offset.y)
        );
        assert_eq!(actual.display.carbons, Some(source.atom_labels.carbons));
    }
    assert_eq!(
        destination.atoms[before.atoms.len()]
            .stereo_group
            .unwrap()
            .number,
        2
    );
    for (actual, expected) in destination.arrows[before.arrows.len()..]
        .iter()
        .zip(&source.arrows)
    {
        assert_eq!(actual.start, expected.start.offset(offset.x, offset.y));
        assert_eq!(actual.end, expected.end.offset(offset.x, offset.y));
        assert_eq!(
            actual.control,
            expected.control.map(|p| p.offset(offset.x, offset.y))
        );
        assert_eq!(
            actual.cubic,
            expected
                .cubic
                .map(|v| v.map(|p| p.offset(offset.x, offset.y)))
        );
        if let Some(anchor) = &expected.start_anchor {
            assert_eq!(actual.start_anchor.as_ref().unwrap().offset, anchor.offset);
        }
    }
    for (actual, expected) in destination.annotations[before.annotations.len()..]
        .iter()
        .zip(&source.annotations)
    {
        assert_eq!(
            actual.position,
            expected.position.offset(offset.x, offset.y)
        );
    }
    let graphic = destination.graphics.last().unwrap();
    assert_eq!(
        graphic.origin,
        source.graphics[0].origin.offset(offset.x, offset.y)
    );
    assert_eq!(graphic.axis_x, source.graphics[0].axis_x);
    assert_eq!(graphic.axis_y, source.graphics[0].axis_y);
    assert_eq!(destination.property_captions.len(), 2);
    assert_eq!(destination.molecule_names.len(), 2);
    assert_eq!(destination.arrow_labels.len(), 2);
}

#[test]
fn passive_snapshot_adoption_still_allows_real_edits_to_follow_links() {
    let source = passive_fixture();
    let mut document = Document::default();
    crate::transaction::replace(&mut document, source.clone()).commit(
        &mut document,
        &mut History::default(),
        false,
    );
    assert_eq!(document.arrows, source.arrows);
    assert_eq!(document.annotations, source.annotations);
    let before = document.clone();
    document.atom_mut(1).unwrap().position = Point::new(-50., 35.);
    crate::transaction::apply(&mut document, &mut History::default(), before, false).unwrap();
    assert_ne!(document.arrows[0].start, source.arrows[0].start);
    assert!(document.arrows[0].start_anchor.is_some());
    assert!(document.arrows[0].cubic.is_some());
    assert_eq!(document.property_captions.len(), 1);
    assert_ne!(
        document
            .annotations
            .iter()
            .find(|a| a.id == 22)
            .unwrap()
            .position,
        source
            .annotations
            .iter()
            .find(|a| a.id == 22)
            .unwrap()
            .position
    );
}

#[test]
fn a_saved_view_reopens_without_raising_the_version_or_changing_the_drawing() {
    let mut source = Document::default();
    source.add_atom("C", Point::default());
    let plain = source.file_json().unwrap();
    let view = View {
        center: Point::new(120.5, -40.),
        zoom: 0.76,
    };
    let saved = source.file_json_with_view(Some(view)).unwrap();
    let json = serde_json::from_slice::<serde_json::Value>(&saved).unwrap();
    let plain_json = serde_json::from_slice::<serde_json::Value>(&plain).unwrap();
    assert_eq!(json["version"], plain_json["version"]);
    assert_eq!(View::read(&saved), Some(view));
    assert_eq!(View::read(&plain), None);
    // The drawing reads as if the view were not there, as older ReShiki reads it.
    let reopened = Document::from_native_file(&saved).unwrap();
    assert_eq!(reopened, Document::from_native_file(&plain).unwrap());
    assert_eq!(reopened.file_json().unwrap(), plain);
    // An unusable view is dropped; the drawing still opens.
    for bad in [
        r#""view":{"center":{"x":0,"y":0},"zoom":0},"#,
        r#""view":7,"#,
    ] {
        let text = String::from_utf8(plain.clone()).unwrap();
        let broken = text.replacen('{', &format!("{{{bad}"), 1);
        assert_eq!(View::read(broken.as_bytes()), None);
        assert!(Document::from_native_file(broken.as_bytes()).is_ok());
    }
}

#[test]
fn history_estimates_only_newly_stored_frames_and_keeps_cached_totals_exact() {
    let mut doc = Document::default();
    doc.add_atom("C", Point::default());
    doc.annotations.push(Annotation {
        background: None,
        id: 99,
        position: Point::default(),
        text: String::new(),
        format: Default::default(),
        angle: 0.,
    });
    let mut history = History::with_limit(4);
    let consistent = |history: &History| {
        assert_eq!(
            history.bytes(),
            history
                .undo_frames()
                .chain(history.redo_frames())
                .map(frame_bytes)
                .sum::<usize>()
        );
    };
    for length in 1..=8 {
        let before = doc.clone();
        doc.annotations[0].text = "x".repeat(length * 23);
        FRAME_ESTIMATES.with(|count| count.set(0));
        assert!(history.commit(before, &doc));
        assert_eq!(FRAME_ESTIMATES.with(|count| count.get()), 1);
        let _ = history.bytes();
        let _ = history.bytes();
        assert_eq!(FRAME_ESTIMATES.with(|count| count.get()), 1);
        consistent(&history);
    }
    for redo in [false, false, true, false, true, true] {
        FRAME_ESTIMATES.with(|count| count.set(0));
        assert!(if redo {
            history.redo(&mut doc)
        } else {
            history.undo(&mut doc)
        });
        assert_eq!(FRAME_ESTIMATES.with(|count| count.get()), 1);
        consistent(&history);
    }
    assert!(history.undo(&mut doc));
    let before = doc.clone();
    doc.annotations[0].text.push('y');
    FRAME_ESTIMATES.with(|count| count.set(0));
    assert!(history.commit_continuing(before, &doc, true));
    assert!(!history.can_redo());
    assert_eq!(FRAME_ESTIMATES.with(|count| count.get()), 0);
    let _ = history.release(usize::MAX, 1);
    assert_eq!(FRAME_ESTIMATES.with(|count| count.get()), 0);
    consistent(&history);
    let before = doc.clone();
    FRAME_ESTIMATES.with(|count| count.set(0));
    assert!(!history.commit(before, &doc));
    assert_eq!(FRAME_ESTIMATES.with(|count| count.get()), 0);
    assert_eq!(history.bytes(), history.peek(false).map_or(0, frame_bytes));
}
