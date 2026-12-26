use super::*;
use reshiki::document::{Annotation, History, Point};

fn drawing() -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("N", Point::new(0., 0.));
    let b = doc.add_atom("O", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: 100,
        position: Point::new(0., 60.),
        text: "Caption H2O".into(),
        format: Default::default(),
    });
    doc
}

#[test]
fn repeated_hover_keeps_selection_geometry_and_tracks_in_place_edits() {
    let mut doc = drawing();
    let mut cache = SceneCache::default();
    let (a, b) = (doc.atoms[0].id, doc.atoms[1].id);
    let selected = cache.markers(&doc, &[a]);
    let bond = cache.hover_markers(&doc, vec![a, b]);
    assert!(Rc::ptr_eq(&bond, &cache.hover_markers(&doc, vec![a, b])));
    let atom = cache.hover_markers(&doc, vec![b]);
    assert_ne!(bond, atom);
    assert!(Rc::ptr_eq(&selected, &cache.markers(&doc, &[a])));
    doc.atoms[1].position.x += 40.;
    let moved = cache.hover_markers(&doc, vec![b]);
    assert_ne!(moved, atom);
    assert_eq!(*moved, super::super::markers::Markers::hover(&doc, &[b]));
}

#[test]
fn caption_hit_sizes_invalidate_on_edits_undo_reordering_and_font_changes() {
    let mut doc = drawing();
    let mut cache = SceneCache::default();
    let first = cache.caption_sizes(&doc).unwrap();
    let mut history = History::default();
    let before = doc.clone();
    doc.annotations[0].text = "A wider edited caption\nwith a second line".into();
    doc.annotations[0].format.style.size_pt = 24.;
    doc.annotations[0].format.width_pt = Some(50.);
    doc.annotations[0].angle = 43.;
    assert!(history.commit(before, &doc));
    let changed = cache.caption_sizes(&doc).unwrap();
    assert!(!Rc::ptr_eq(&first, &changed));
    for point in [
        Point::new(0., 60.),
        Point::new(30., 100.),
        Point::new(300., 300.),
    ] {
        assert_eq!(
            super::super::hit::hit_selection_cached(&doc, point, 12., &mut cache),
            super::super::hit::hit_selection(&doc, point, 12.),
        );
    }
    assert!(history.undo(&mut doc));
    assert!(!Rc::ptr_eq(&changed, &cache.caption_sizes(&doc).unwrap()));
    assert!(history.redo(&mut doc));
    doc.annotations.push(Annotation {
        id: 200,
        text: "Top".into(),
        ..doc.annotations[0].clone()
    });
    let ordered = cache.caption_sizes(&doc).unwrap();
    doc.annotations.reverse();
    assert!(!Rc::ptr_eq(&ordered, &cache.caption_sizes(&doc).unwrap()));
    let fonts = reshiki::style::font_generation();
    cache.caption_sizes.as_mut().unwrap().0 = fonts.wrapping_sub(1);
    let stale = cache
        .caption_sizes
        .as_ref()
        .unwrap()
        .1
        .as_ref()
        .unwrap()
        .clone();
    assert!(!Rc::ptr_eq(&stale, &cache.caption_sizes(&doc).unwrap()));
    // A load may reuse every ID, but its caption dimensions still change.
    let loaded = cache.caption_sizes(&doc).unwrap();
    doc.annotations[0].text = "Different loaded text".into();
    assert!(!Rc::ptr_eq(&loaded, &cache.caption_sizes(&doc).unwrap()));
}

const PUBLISH_DURING_CAPTION_HIT: &str = "RESHIKI_TEST_PUBLISH_DURING_CAPTION_HIT";

#[test]
fn caption_hit_font_change_refreshes_bond_targets_before_the_next_draw() {
    let publish = std::env::var_os(PUBLISH_DURING_CAPTION_HIT).is_some();
    for attempt in 0..32 {
        if check_caption_hit_sample(publish && attempt == 0) {
            assert!(
                !publish || attempt > 0,
                "the forced mesh must interrupt the first sample"
            );
            return;
        }
    }
    panic!("mesh or font registration interrupted 32 consecutive caption-hit samples");
}

// A concurrent mesh or font can clear the same cache as our font. Return
// false when it interrupts the sample, including after we load the fixture.
fn check_caption_hit_sample(publish_mesh: bool) -> bool {
    let generations = || {
        (
            reshiki::models3d::surface::draw::generation(),
            reshiki::style::font_generation(),
        )
    };
    let mut doc = Document::default();
    let source = doc.add_atom("C", Point::default());
    let mut caption = Annotation {
        background: None,
        id: 10,
        text: "O".into(),
        position: Point::new(200., 20.),
        angle: 0.,
        format: Default::default(),
    };
    caption.format.style.family = "ReShiki Font Export Fixture".into();
    doc.annotations.push(caption);
    let (meshes, fonts) = generations();
    let pointer = reshiki::atom_text::text_first_glyph_center(&doc.annotations[0]).unwrap();
    let mut cache = SceneCache::default();
    let resolve = |cache: &mut SceneCache, point| {
        cache.bond_target(
            &doc,
            (Point::default(), point),
            (Some(source), None),
            12.,
            reshiki::chains::BondDrawing::default(),
            super::super::Tool::Bond(1),
        )
    };
    resolve(&mut cache, pointer).unwrap();
    if publish_mesh {
        reshiki::models3d::surface::draw::register_path(
            "path:caption-hit-regression".into(),
            Default::default(),
        );
    }
    resolve(&mut cache, pointer.offset(100., 100.)).unwrap();
    resolve(&mut cache, pointer).unwrap();
    let old_sizes = cache.caption_sizes(&doc).unwrap();
    if generations() != (meshes, fonts) {
        return false;
    }
    assert_eq!(cache.bond_target.target_builds, 3);
    reshiki::style::add_font(
        include_bytes!("../../../tests/fixtures/font-export-103/cff-static-400.subset.otf")
            .to_vec(),
    )
    .unwrap();
    assert!(reshiki::style::font_generation() > fonts);
    // No Program::draw occurs between adding the font and resolving this hit.
    let actual = resolve(&mut cache, pointer).map(|target| (target.end, target.atom, target.text));
    let new_sizes = cache.caption_sizes(&doc).unwrap();
    let expected = super::super::hit::bond_target_with_text(
        &doc,
        Point::default(),
        pointer,
        (Some(source), None),
        12.,
        reshiki::chains::BondDrawing::default(),
        super::super::Tool::Bond(1),
    );
    if generations() != (meshes, fonts + 1) {
        return false;
    }
    assert_eq!(cache.bond_target.target_builds, 1);
    assert!(!Rc::ptr_eq(&old_sizes, &new_sizes));
    assert_eq!(actual, expected);
    true
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn caption_hit_shares_a_process_with_cube_mesh_publishers() {
    let caption = "caption_hit_font_change_refreshes_bond_targets_before_the_next_draw";
    let publisher = "app::cube::tests::a_placed_panel_reveals_its_legend_when_the_mesh_arrives";
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "app::cube::tests::",
            caption,
            "--test-threads=4",
            "--color=never",
            "--format=pretty",
        ])
        .env(PUBLISH_DURING_CAPTION_HIT, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success()
            && stdout.contains(&format!("::{caption} ... ok"))
            && stdout.contains(&format!("test {publisher} ... ok")),
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn bond_targets_invalidate_on_edits_undo_and_reused_document_ids() {
    let mut doc = reshiki::rings::Preset::Benzene.document(42., false);
    let source = doc.atoms[1].id;
    let original = doc.clone();
    let mut history = History::default();
    let mut cache = SceneCache::default();
    let cursor = Point::new(100., 50.);
    let resolve = |cache: &mut SceneCache, doc: &Document| {
        cache
            .bond_target(
                doc,
                (doc.atom(source).unwrap().position, cursor),
                (Some(source), None),
                12.,
                reshiki::chains::BondDrawing::default(),
                super::super::Tool::Bond(1),
            )
            .unwrap()
    };
    let first = resolve(&mut cache, &doc);
    assert!(first.plane.is_some());
    assert_eq!(resolve(&mut cache, &doc), first);
    assert_eq!(cache.bond_target.plane_builds, 1);
    doc.atoms[3].depth = 20.;
    assert!(history.commit(original.clone(), &doc));
    let changed = resolve(&mut cache, &doc);
    assert_eq!(changed.plane, None);
    assert_eq!(changed, resolve(&mut SceneCache::default(), &doc));
    assert!(history.undo(&mut doc));
    assert_eq!(resolve(&mut cache, &doc), first);
    assert!(history.redo(&mut doc));
    assert_eq!(resolve(&mut cache, &doc), changed);
    doc = reshiki::rings::Preset::Regular.document(42., false);
    assert_eq!(resolve(&mut cache, &doc).plane, None);
    assert_eq!(
        resolve(&mut cache, &doc),
        resolve(&mut SceneCache::default(), &doc)
    );
}

fn check(cache: &mut SceneCache, doc: &Document, ids: &[u64]) {
    let (markers, primitives) = cache.render(doc, ids, &[]);
    assert_eq!(
        format!("{primitives:?}"),
        format!("{:?}", scene::primitives(doc)),
    );
    assert_eq!(*markers, super::super::markers::Markers::new(doc, ids));
    for (zoom, x, width) in [(1., 0., 400.), (0.5, 150., 800.), (2., -20., 300.)] {
        let camera = Camera {
            center: Point::new(x, -15.),
            zoom,
        };
        let bounds = Rectangle::with_size(iced::Size::new(width, 300.));
        assert_eq!(
            format!("{:?}", cache.selection(doc, ids, camera, bounds)),
            format!("{:?}", SelectionBox::new(doc, ids, camera, bounds)),
        );
    }
}

#[test]
fn rear_opacity_is_shared_by_render_and_hover_until_the_document_changes() {
    let mut cache = SceneCache::default();
    let mut doc = drawing();
    let ids = doc.all_ids();
    let paint = cache.opacity(&doc);
    assert!(Rc::ptr_eq(&paint, &cache.opacity(&doc.clone())));
    check(&mut cache, &doc, &ids);
    assert!(Rc::ptr_eq(&paint, &cache.opacity(&doc)));
    check(&mut cache, &doc, &[]);
    assert!(Rc::ptr_eq(&paint, &cache.opacity(&doc)));

    doc.atoms[0].position.x -= 25.;
    check(&mut cache, &doc, &ids);
    let changed = cache.opacity(&doc);
    assert!(!Rc::ptr_eq(&paint, &changed));
    assert!(Rc::ptr_eq(&changed, &cache.opacity(&doc)));
}

#[test]
fn document_edits_loads_and_history_cannot_reuse_stale_geometry() {
    let mut cache = SceneCache::default();
    let mut doc = drawing();
    let ids = doc.all_ids();
    check(&mut cache, &doc, &ids);
    let first = cache.render(&doc, &ids, &[]).1;
    let markers = cache.render(&doc, &ids, &[]).0;
    assert!(Rc::ptr_eq(&markers, &cache.render(&doc, &ids, &[]).0));
    assert!(Rc::ptr_eq(&first, &cache.render(&doc, &ids, &[]).1));
    // The UI may mutate the same document allocation without changing IDs.
    let before = doc.clone();
    doc.atoms[0].position.x -= 25.;
    doc.bonds[0].order = 2;
    doc.annotations[0].text = "A longer edited caption".into();
    doc.annotations[0].format.style.bold = true;
    doc.annotations[0].format.style.size_pt = 18.;
    let mut history = History::default();
    assert!(history.commit(before, &doc));
    check(&mut cache, &doc, &ids);
    assert!(!Rc::ptr_eq(&first, &cache.render(&doc, &ids, &[]).1));
    assert!(!Rc::ptr_eq(&markers, &cache.render(&doc, &ids, &[]).0));
    assert!(history.undo(&mut doc));
    check(&mut cache, &doc, &ids);
    assert!(history.redo(&mut doc));
    check(&mut cache, &doc, &ids);
    // Load another drawing with reused IDs, then load an empty drawing.
    doc = drawing();
    doc.atoms[0].element = "Cl".into();
    check(&mut cache, &doc, &ids);
    check(&mut cache, &Document::default(), &[]);
    assert!(cache.render(&Document::default(), &[], &[]).1.is_empty());
}

#[test]
fn selection_changes_do_not_invalidate_scene_or_claim_partial_moves_are_rigid() {
    let doc = drawing();
    let ids = doc.all_ids();
    let mut cache = SceneCache::default();
    let scene = cache.render(&doc, &ids, &[]).1;
    for selection in [&ids[..], &ids[..1], &ids[1..], &[][..], &ids[..]] {
        check(&mut cache, &doc, selection);
        assert_eq!(cache.whole_document(&doc, selection), selection == ids);
        assert!(Rc::ptr_eq(&scene, &cache.render(&doc, selection, &[]).1));
    }
    assert!(!cache.whole_document(&doc, &[ids[0], ids[0], 999]));
    assert!(!cache.whole_document(&Document::default(), &[]));
}

#[test]
fn guide_layouts_outlive_other_selection_reads_but_not_edits() {
    let mut doc = drawing();
    let ids = doc.all_ids();
    let mut cache = SceneCache::default();
    let dragged = &ids[..2];
    let first = cache.guides(&doc, dragged).unwrap();
    // The pointer reads the current selection's box on every event of a drag.
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let _ = cache.selection(&doc, &ids[2..], Camera::default(), bounds);
    assert!(Rc::ptr_eq(&first, &cache.guides(&doc, dragged).unwrap()));
    doc.atoms[0].position.x -= 25.;
    assert!(!Rc::ptr_eq(&first, &cache.guides(&doc, dragged).unwrap()));
}

#[test]
fn single_bonded_atom_move_delta_skips_guide_layout_unless_copying_lone_or_abbreviated() {
    use crate::canvas::{State, Tool, movement, tests::chain_canvas};
    use iced::keyboard::Modifiers;

    let mut doc = drawing();
    let (a, b) = (doc.atoms[0].id, doc.atoms[1].id);
    let lone = doc.add_atom("F", Point::new(100., 0.));
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let mut canvas = chain_canvas(&doc, reshiki::chains::ChainMode::Straight);
    canvas.tool = Tool::Select;

    // Non-copy plain and Shift drags of a single bonded atom keep constraints and leave guides cold.
    let mut state = State::default();
    let requested = Point::new(-39., -80.);
    let (delta, guides) = canvas.move_delta(&state, &[b], requested, bounds);
    let expected = movement::delta(&doc, &[b], requested, canvas.bond_drawing);
    assert!(delta.distance(expected) < 1e-4 && guides.is_empty());
    assert!(state.scene.borrow().guides.is_none());

    state.modifiers = Modifiers::SHIFT;
    let shift_req = Point::new(-126., 10.);
    let (delta, guides) = canvas.move_delta(&state, &[b], shift_req, bounds);
    let expected = movement::axis_delta(&doc, &[b], shift_req, canvas.bond_drawing);
    assert!(delta.distance(expected) < 1e-4 && guides.is_empty());
    assert!(state.scene.borrow().guides.is_none());

    // Ctrl/Cmd copy of the same bonded atom remains eligible for smart guides.
    state.modifiers = Modifiers::COMMAND;
    let (_, guides) = canvas.move_delta(&state, &[b], Point::new(56., 2.), bounds);
    assert!(state.scene.borrow().guides.is_some() && !guides.is_empty());

    // An isolated atom is a whole object, so non-copy move_delta still builds guide layout.
    let lone_state = State::default();
    let (_, guides) = canvas.move_delta(&lone_state, &[lone], Point::new(-56., 2.), bounds);
    assert!(lone_state.scene.borrow().guides.is_some() && !guides.is_empty());

    // A single bonded atom inside an abbreviation expands before whole-object checks.
    doc.abbreviations
        .push(reshiki::abbreviations::Abbreviation {
            exit: None,
            label_style: None,
            label_color_override: false,
            highlight: None,
            highlight_style: None,
            label: "NO".into(),
            reverse_label: "ON".into(),
            anchor: a,
            members: vec![a, b],
            alignment: Default::default(),
        });
    let mut abbr_canvas = chain_canvas(&doc, reshiki::chains::ChainMode::Straight);
    abbr_canvas.tool = Tool::Select;
    let abbr_state = State::default();
    let _ = abbr_canvas.move_delta(&abbr_state, &[a], Point::new(10., 2.), bounds);
    assert!(matches!(
        &abbr_state.scene.borrow().guides,
        Some((_, Some(layout))) if layout.whole
    ));
}

fn nmr_drawing() -> (Document, reshiki::nmr::Report) {
    let doc = Document::from_json(include_bytes!(
        "../../../tests/fixtures/nmr/ethyl-acetate.rsk"
    ))
    .unwrap();
    let request = reshiki::nmr::prepare(&doc, &[]).unwrap();
    let report = reshiki::nmr::predict(&request, reshiki::nmr::Nucleus::C13).unwrap();
    (doc, report)
}

fn nmr_context(report: &reshiki::nmr::Report) -> super::super::nmr::Context<'_> {
    super::super::nmr::Context {
        report,
        mode: super::super::nmr::LabelMode::Atom,
        supported: None,
    }
}

fn nmr_camera() -> Camera {
    Camera {
        center: Point::new(282.8, 219.),
        zoom: 2.5,
    }
}

#[test]
fn nmr_assignments_follow_the_linked_model_display_without_a_new_prediction() {
    use reshiki::models3d::{self, Display, ForceField, Model3d, Placed};
    let (mut doc, report) = nmr_drawing();
    let sites = doc
        .atoms
        .iter()
        .map(|atom| Placed {
            id: atom.id,
            xyz: [atom.position.x / 30., -atom.position.y / 30., 0.],
        })
        .collect();
    doc.models
        .push(Model3d::new(&doc, sites, vec![], ForceField::Mmff94s));
    let mut cache = SceneCache::default();
    let bounds = Rectangle::with_size(iced::Size::new(900., 600.));
    let labels = |cache: &mut SceneCache, doc: &Document| {
        cache.nmr_assignments(doc, nmr_context(&report), nmr_camera(), bounds)
    };
    let visible = labels(&mut cache, &doc);
    assert!(!visible.is_empty());
    assert!(models3d::set_display(&mut doc, 0, Display::ThreeD));
    assert!(labels(&mut cache, &doc).is_empty());
    assert!(
        super::super::nmr::placements(&doc, nmr_context(&report), nmr_camera(), bounds).is_empty()
    );
    assert!(models3d::set_display(&mut doc, 0, Display::Both));
    assert_eq!(labels(&mut cache, &doc).len(), visible.len());
}

#[test]
fn nmr_cache_respects_the_precision_of_the_active_nucleus() {
    let (doc, mut report) = nmr_drawing();
    let mut cache = SceneCache::default();
    let bounds = Rectangle::with_size(iced::Size::new(900., 600.));
    let labels = |cache: &mut SceneCache, report: &reshiki::nmr::Report| {
        cache.nmr_assignments(
            &doc,
            nmr::Context {
                mode: nmr::LabelMode::Shift,
                ..nmr_context(report)
            },
            nmr_camera(),
            bounds,
        )
    };
    let carbon = labels(&mut cache, &report);
    report.nucleus = reshiki::nmr::Nucleus::H1;
    let hydrogen = labels(&mut cache, &report);
    assert_ne!(carbon[0].text, hydrogen[0].text);
    assert_eq!(
        hydrogen.as_ref(),
        nmr::placements(
            &doc,
            nmr::Context {
                mode: nmr::LabelMode::Shift,
                ..nmr_context(&report)
            },
            nmr_camera(),
            bounds
        )
    );
}

#[test]
fn nmr_pan_and_zoom_reuse_world_ink_until_the_drawing_or_fonts_change() {
    let (mut doc, report) = nmr_drawing();
    let cache = RefCell::new(SceneCache::default());
    let bounds = Rectangle::with_size(iced::Size::new(900., 600.));
    let context = nmr_context(&report);
    let mut camera = nmr_camera();
    {
        let _frame = Frame::begin(&cache, &doc);
        let mut cache = cache.borrow_mut();
        let first = cache.nmr_assignments(&doc, context, camera, bounds);
        camera.center.x += 22.;
        camera.zoom *= 1.2;
        let moved = cache.nmr_assignments(&doc, context, camera, bounds);
        assert_ne!(first[0].anchor, moved[0].anchor);
        assert_eq!(cache.nmr.ink_builds, 1);
        // Simulate the next draw after a font change without registering a
        // global test font in other threads.
        cache.model_fonts = usize::MAX;
    }
    let mut cache = cache.into_inner();
    let _ = cache.nmr_assignments(&doc, context, camera, bounds);
    assert_eq!(cache.nmr.ink_builds, 2);
    doc.atoms[0].position.x += 5.;
    let _ = cache.nmr_assignments(&doc, context, camera, bounds);
    assert_eq!(cache.nmr.ink_builds, 3);
}

#[test]
fn moved_atoms_invalidate_nmr_placements_without_changing_the_report() {
    let (mut doc, report) = nmr_drawing();
    let mut cache = SceneCache::default();
    let bounds = Rectangle::with_size(iced::Size::new(900., 600.));
    let context = nmr_context(&report);
    let first = cache.nmr_assignments(&doc, context, nmr_camera(), bounds);
    assert_eq!(
        first.as_ref(),
        super::super::nmr::placements(&doc, context, nmr_camera(), bounds)
    );
    assert!(Rc::ptr_eq(
        &first,
        &cache.nmr_assignments(&doc, context, nmr_camera(), bounds)
    ));
    doc.atom_mut(2).unwrap().position.x += 30.;
    let moved = cache.nmr_assignments(&doc, context, nmr_camera(), bounds);
    assert!(!Rc::ptr_eq(&first, &moved));
    assert_eq!(
        moved.as_ref(),
        super::super::nmr::placements(&doc, context, nmr_camera(), bounds)
    );
    let before = first.iter().find(|label| label.atom_id == 2).unwrap();
    let after = moved.iter().find(|label| label.atom_id == 2).unwrap();
    assert_eq!(after.anchor, before.anchor + iced::Vector::new(75., 0.));
    assert_eq!(
        reshiki::nmr::fingerprint(&doc, &report.atom_ids).unwrap(),
        report.fingerprint
    );
}

#[test]
fn nmr_placements_use_mode_camera_bits_full_bounds_and_report_values() {
    let (doc, mut report) = nmr_drawing();
    let mut cache = SceneCache::default();
    let bounds = Rectangle::with_size(iced::Size::new(900., 600.));
    let camera = nmr_camera();
    let first = cache.nmr_assignments(&doc, nmr_context(&report), camera, bounds);
    // Selection and equivalent reports do not affect assignment geometry.
    let _ = cache.render(&doc, &[2], &[]);
    let equivalent = report.clone();
    assert!(Rc::ptr_eq(
        &first,
        &cache.nmr_assignments(&doc, nmr_context(&equivalent), camera, bounds)
    ));
    for changed in [
        Camera {
            center: camera.center.offset(1., 0.),
            ..camera
        },
        Camera {
            center: camera.center.offset(0., 1.),
            ..camera
        },
        Camera { zoom: 3., ..camera },
    ] {
        let before = cache.nmr_assignments(&doc, nmr_context(&report), camera, bounds);
        let after = cache.nmr_assignments(&doc, nmr_context(&report), changed, bounds);
        assert!(!Rc::ptr_eq(&before, &after));
        assert_eq!(
            after.as_ref(),
            super::super::nmr::placements(&doc, nmr_context(&report), changed, bounds)
        );
    }
    let zero_camera = Camera {
        center: Point::new(0., 0.),
        ..camera
    };
    for changed in [
        Camera {
            center: Point::new(-0., 0.),
            ..zero_camera
        },
        Camera {
            center: Point::new(0., -0.),
            ..zero_camera
        },
    ] {
        let before = cache.nmr_assignments(&doc, nmr_context(&report), zero_camera, bounds);
        let after = cache.nmr_assignments(&doc, nmr_context(&report), changed, bounds);
        assert!(!Rc::ptr_eq(&before, &after));
    }
    for changed in [
        Rectangle { x: -0., ..bounds },
        Rectangle { y: -0., ..bounds },
        Rectangle {
            width: 901.,
            ..bounds
        },
        Rectangle {
            height: 601.,
            ..bounds
        },
    ] {
        let before = cache.nmr_assignments(&doc, nmr_context(&report), camera, bounds);
        let after = cache.nmr_assignments(&doc, nmr_context(&report), camera, changed);
        assert!(!Rc::ptr_eq(&before, &after));
        assert_eq!(
            after.as_ref(),
            super::super::nmr::placements(&doc, nmr_context(&report), camera, changed)
        );
    }
    for mode in [
        super::super::nmr::LabelMode::Shift,
        super::super::nmr::LabelMode::Both,
    ] {
        let before = cache.nmr_assignments(&doc, nmr_context(&report), camera, bounds);
        let context = super::super::nmr::Context {
            mode,
            ..nmr_context(&report)
        };
        let after = cache.nmr_assignments(&doc, context, camera, bounds);
        assert!(!Rc::ptr_eq(&before, &after));
        assert_eq!(
            after.as_ref(),
            super::super::nmr::placements(&doc, context, camera, bounds)
        );
    }
    let before = cache.nmr_assignments(&doc, nmr_context(&report), camera, bounds);
    report.rows[0].statistics.as_mut().unwrap().median += 1.;
    let after = cache.nmr_assignments(&doc, nmr_context(&report), camera, bounds);
    assert!(!Rc::ptr_eq(&before, &after));
    assert_eq!(
        after.as_ref(),
        super::super::nmr::placements(&doc, nmr_context(&report), camera, bounds)
    );
    let before = after;
    report.rows.swap(0, 1);
    let reordered = cache.nmr_assignments(&doc, nmr_context(&report), camera, bounds);
    assert!(!Rc::ptr_eq(&before, &reordered));
    assert_eq!(
        reordered.as_ref(),
        super::super::nmr::placements(&doc, nmr_context(&report), camera, bounds)
    );
}

#[test]
fn cached_foreground_orbitals_follow_edits_and_preserve_hit_selection() {
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind, GraphicStyle};
    let mut doc = drawing();
    let mut cache = SceneCache::default();
    assert!(!cache.foreground_orbital(&doc));
    let mut orbital = Graphic::dragged(
        doc.next_id(),
        GraphicKind::Orbital(reshiki::scientific::OrbitalKind::S),
        Point::default(),
        Point::new(0., -42.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    );
    orbital.layer = 1;
    doc.graphics.push(orbital);
    for layer in [1, -1, 0] {
        doc.graphics[0].layer = layer;
        let flag = cache.foreground_orbital(&doc);
        assert_eq!(flag, layer >= 0);
        assert_eq!(cache.foreground_orbital(&doc), flag);
        for p in [Point::default(), Point::new(-30., 0.), Point::new(42., 0.)] {
            assert_eq!(
                super::super::hit::hit_selection_with_orbital(&doc, p, 1., flag),
                super::super::hit::hit_selection(&doc, p, 1.)
            );
        }
    }
    doc.graphics.clear();
    assert!(!cache.foreground_orbital(&doc));
}

#[test]
fn retained_ring_hits_reuse_geometry_and_invalidate_on_real_document_changes() {
    let mut doc = Document::default();
    let ids = reshiki::editing::ring(&mut doc, Point::default(), 6, false, 42.);
    assert_eq!(ids.len(), 6);
    let mut cache = SceneCache::default();
    let center = reshiki::editing::center(&doc, &ids);
    assert_eq!(
        cache.ring_at(&doc, center),
        reshiki::editing::ring_at(&doc, center)
    );
    let first = cache.ring_interiors.as_ref().unwrap().clone();
    assert_eq!(
        cache.ring_at(&doc.clone(), center.offset(1., 2.)),
        reshiki::editing::ring_at(&doc, center.offset(1., 2.))
    );
    assert!(Rc::ptr_eq(&first, cache.ring_interiors.as_ref().unwrap()));

    let mut history = History::default();
    let before = doc.clone();
    doc.translate(&ids, 200., 100.);
    assert!(history.commit(before, &doc));
    assert_eq!(cache.ring_at(&doc, center), None);
    assert!(!Rc::ptr_eq(&first, cache.ring_interiors.as_ref().unwrap()));
    let moved = center.offset(200., 100.);
    assert_eq!(
        cache.ring_at(&doc, moved),
        reshiki::editing::ring_at(&doc, moved)
    );
    assert!(history.undo(&mut doc));
    assert_eq!(
        cache.ring_at(&doc, center),
        reshiki::editing::ring_at(&doc, center)
    );
    assert!(history.redo(&mut doc));
    assert_eq!(
        cache.ring_at(&doc, moved),
        reshiki::editing::ring_at(&doc, moved)
    );

    let before = doc.clone();
    doc.bonds.remove(0);
    assert_eq!(cache.ring_at(&doc, moved), None);
    doc = before;
    assert!(cache.ring_at(&doc, moved).is_some());
    doc.abbreviations
        .push(reshiki::abbreviations::Abbreviation {
            exit: None,
            label: "Cy".into(),
            reverse_label: String::new(),
            anchor: ids[0],
            members: ids.clone(),
            alignment: Default::default(),
            label_style: None,
            label_color_override: false,
            highlight: None,
            highlight_style: None,
        });
    assert_eq!(cache.ring_at(&doc, moved), None);
    doc.abbreviations.clear();
    assert!(cache.ring_at(&doc, moved).is_some());
    let atoms = ids
        .iter()
        .map(|id| {
            let p = doc.atom(*id).unwrap().position;
            reshiki::models3d::Placed {
                id: *id,
                xyz: [p.x, p.y, 0.],
            }
        })
        .collect();
    let mut model = reshiki::models3d::Model3d::new(
        &doc,
        atoms,
        vec![],
        reshiki::models3d::ForceField::Mmff94s,
    );
    model.display = reshiki::models3d::Display::ThreeD;
    doc.models.push(model);
    assert_eq!(cache.ring_at(&doc, moved), None);
    doc.models[0].display = reshiki::models3d::Display::TwoD;
    assert!(cache.ring_at(&doc, moved).is_some());
}

#[test]
fn a_draw_compares_the_drawing_once_and_the_next_one_sees_an_edit() {
    let cache = RefCell::new(SceneCache::default());
    let mut doc = drawing();
    let ids = doc.all_ids();
    let camera = Camera {
        center: Point::default(),
        zoom: 1.,
    };
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let draw = |doc: &Document| {
        let _frame = Frame::begin(&cache, doc);
        let scene = cache.borrow_mut().render(doc, &ids, &[]).1;
        cache.borrow_mut().opacity(doc);
        cache.borrow_mut().selection(doc, &ids, camera, bounds);
        cache.borrow_mut().foreground_orbital(doc);
        scene
    };
    let first = draw(&doc);
    assert_eq!(cache.borrow().comparisons, 1);
    assert!(Rc::ptr_eq(&first, &draw(&doc)));
    assert_eq!(cache.borrow().comparisons, 2);
    // Between draws every call compares again, as an event handler needs.
    cache.borrow_mut().opacity(&doc);
    assert_eq!(cache.borrow().comparisons, 3);
    doc.atoms[0].position.x -= 25.;
    let edited = draw(&doc);
    assert!(!Rc::ptr_eq(&first, &edited));
    assert_eq!(
        format!("{edited:?}"),
        format!("{:?}", scene::primitives(&doc))
    );
}
