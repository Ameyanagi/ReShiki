//! A preview over a large drawing redraws the molecules it changes, not the drawing.
use crate::canvas::tests::chain_canvas;
use crate::canvas::{Camera, Gesture, State, Tool, World, render};
use iced::widget::canvas::Program;
use iced::{Point, Rectangle, Renderer, Theme, Vector, mouse};
use reshiki::chains::ChainMode;
use reshiki::document::Document;

#[test]
fn drawing_an_unrelated_rectangle_preserves_a_legacy_caption_in_preview() {
    use reshiki::document::Annotation;
    use reshiki::graphics::{Graphic, GraphicKind, GraphicStyle};

    let mut doc = Document::default();
    let mut holder = Graphic::dragged(
        1,
        GraphicKind::Rectangle,
        World::new(-120., -75.),
        World::new(-45., -30.),
        GraphicStyle::default(),
        Default::default(),
        false,
    );
    holder.text = Some(2);
    doc.graphics.push(holder);
    doc.annotations.push(Annotation {
        background: None,
        id: 2,
        position: World::new(-118., -73.),
        text: "A saved caption with its original layout".into(),
        angle: 0.73,
        format: Default::default(),
    });
    let mut old_preview = doc.clone();
    reshiki::shape_text::reconcile(&mut old_preview);
    assert_ne!(old_preview.annotations, doc.annotations);

    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Graphic(GraphicKind::Rectangle);
    let bounds = Rectangle::with_size(iced::Size::new(400., 300.));
    let state = State {
        gesture: Some(Gesture::Graphic {
            start: World::new(20., 25.),
            hydrogens: Default::default(),
        }),
        cursor: Some(canvas.camera.screen(World::new(120., 95.), bounds)),
        ..Default::default()
    };
    let preview = canvas.pointer_preview_document(&state, bounds);
    assert_eq!(preview.graphics.len(), 2);
    assert_eq!(preview.annotations, doc.annotations);
}

fn gallery(copies: usize) -> Document {
    let original: Document = serde_json::from_str(include_str!(
        "../../../assets/examples/shortcut-examples.rsk"
    ))
    .unwrap();
    let mut doc = original.clone();
    let (lo, hi) = original.bounds();
    for copy in 1..copies {
        reshiki::editing::append(
            &mut doc,
            &original,
            World::new((hi.x - lo.x + 100.) * copy as f32, 0.),
        );
    }
    doc
}

/// The lowest end carbon and its neighbor.
fn chain_end(doc: &Document) -> (u64, u64) {
    let degree = |id| doc.bonds.iter().filter(|b| b.a == id || b.b == id).count();
    let end = doc
        .atoms
        .iter()
        .filter(|a| a.element == "C" && degree(a.id) == 1)
        .max_by(|a, b| a.position.y.total_cmp(&b.position.y))
        .unwrap()
        .id;
    let neighbor = doc
        .bonds
        .iter()
        .find_map(|b| match (b.a == end, b.b == end) {
            (true, _) => Some(b.b),
            (_, true) => Some(b.a),
            _ => None,
        })
        .unwrap();
    (end, neighbor)
}

/// The preview cases the canvas benchmark measures, at `hover` (paper below
/// the gallery) and from the chain end `start`.
fn cases() -> [&'static str; 4] {
    ["ring_preset", "template", "bond", "partial_move"]
}

fn set_case(
    canvas: &mut crate::canvas::MoleculeCanvas<'_>,
    state: &mut State,
    case: &str,
    (end, neighbor): (u64, u64),
    moving: &'static [u64],
) {
    let end_position = canvas.doc.atom(end).unwrap().position;
    state.gesture = None;
    canvas.template = None;
    canvas.selected = &[];
    match case {
        "ring_preset" => canvas.tool = Tool::RingPreset(reshiki::rings::Preset::Benzene),
        "template" => {
            canvas.tool = Tool::Template;
            canvas.template = Some((
                reshiki::templates::LIBRARY
                    .iter()
                    .find(|t| t.name == "Cyclohexane")
                    .unwrap(),
                reshiki::templates::Anchor::Auto,
            ));
        }
        "bond" => {
            canvas.tool = Tool::Bond(1);
            state.gesture = Some(Gesture::Draw {
                start: end_position,
                pressed: end_position,
                id: Some(end),
                text: None,
            });
        }
        _ => {
            canvas.tool = Tool::Select;
            canvas.selected = moving;
            state.gesture = Some(Gesture::Move {
                start: end_position,
                ids: vec![end, neighbor],
                clicked: vec![end, neighbor],
            });
        }
    }
}

/// The audit's P1: every preview frame rebuilt and redrew the whole drawing.
#[tokio::test]
#[ignore = "Preview geometry reuse; requires a headless renderer"]
async fn preview_frames_draw_only_the_changed_molecules() {
    let renderer = <Renderer as iced::advanced::renderer::Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let doc = gallery(4);
    let whole = reshiki::scene::primitives(&doc).len();
    let (end, neighbor) = chain_end(&doc);
    let moving: &'static [u64] = Box::leak(Box::new([end, neighbor]));
    let (_, hi) = doc.bounds();
    let end_position = doc.atom(end).unwrap().position;
    let bounds = Rectangle::with_size(iced::Size::new(1066., 570.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.camera = Camera {
        center: World::new(end_position.x, hi.y),
        zoom: 0.5,
    };
    let length = doc.drawing_style.bond_length_world;
    let hover = canvas
        .camera
        .screen(World::new(end_position.x, hi.y + 4. * length), bounds);
    let start = canvas.camera.screen(end_position, bounds);
    let mut redrawn = Vec::new();
    for case in cases() {
        let mut state = State::default();
        set_case(&mut canvas, &mut state, case, (end, neighbor), moving);
        let at = if matches!(case, "bond" | "partial_move") {
            start + Vector::new(30., -10.)
        } else {
            hover
        };
        let mut drawn = |point: Point| {
            state.cursor = Some(point);
            render::DRAWN_PRIMITIVES.with(|n| n.set(0));
            let _ = canvas.draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Available(point),
            );
            render::DRAWN_PRIMITIVES.with(std::cell::Cell::get)
        };
        drawn(at);
        let next = drawn(at + Vector::new(3., 1.));
        println!("COUNT,{case},{next},{whole}");
        redrawn.push((case, next));
    }
    assert!(
        redrawn.iter().all(|(_, next)| next * 20 < whole),
        "of the drawing's {whole} primitives, previews redrew {redrawn:?}"
    );
}

/// Drawing the changed molecules over the retained rest gives exactly the
/// pixels of drawing the whole preview, wherever the pointer goes.
#[tokio::test]
#[ignore = "Pixel regression check; requires a headless renderer"]
async fn preview_fragments_match_whole_previews() {
    use iced::advanced::Renderer as _;
    use iced::advanced::graphics::geometry::Renderer as _;
    use iced::advanced::renderer::Headless;
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let doc = gallery(1);
    let ends = chain_end(&doc);
    let moving: &'static [u64] = Box::leak(Box::new([ends.0, ends.1]));
    let size = iced::Size::new(800, 500);
    let bounds = Rectangle::with_size(iced::Size::new(800., 500.));
    let (_, hi) = doc.bounds();
    let end = doc.atom(ends.0).unwrap().position;
    let mut shot = |canvas: &crate::canvas::MoleculeCanvas<'_>, state: &State, split: bool| {
        super::fragment::SPLIT.with(|s| s.set(split));
        render::DRAWN_PRIMITIVES.with(|n| n.set(0));
        renderer.reset(bounds);
        let cursor = mouse::Cursor::Available(state.cursor.unwrap());
        let layers = canvas.draw(state, &renderer, &Theme::Light, bounds, cursor);
        let shifts = state.shifts();
        for (i, layer) in layers.into_iter().enumerate() {
            let shift = shifts.iter().find(|(range, _)| range.contains(&i));
            if let Some((_, shift)) = shift {
                renderer.with_translation(*shift, |r| r.draw_geometry(layer));
            } else {
                renderer.draw_geometry(layer);
            }
        }
        let drawn = render::DRAWN_PRIMITIVES.with(std::cell::Cell::get);
        super::fragment::SPLIT.with(|s| s.set(true));
        (
            Headless::screenshot(&mut renderer, size, 1., iced::Color::WHITE),
            drawn,
        )
    };
    let (mut frames, mut split) = (0, 0);
    for zoom in [0.5, 1.25] {
        for center in [World::new(378., 294.), World::new(end.x, hi.y)] {
            for case in cases() {
                let mut canvas = chain_canvas(&doc, ChainMode::Straight);
                canvas.camera = Camera { center, zoom };
                let mut state = State::default();
                set_case(&mut canvas, &mut state, case, ends, moving);
                for x in 0..6 {
                    for y in 0..4 {
                        let point = Point::new(60. + x as f32 * 135., 50. + y as f32 * 130.);
                        state.cursor = Some(point);
                        let (fragment, partial) = shot(&canvas, &state, true);
                        let (whole, full) = shot(&canvas, &state, false);
                        assert!(
                            fragment == whole,
                            "{case} at {point:?}, zoom {zoom}, center {center:?}"
                        );
                        frames += 1;
                        split += usize::from(partial < full);
                        // One split frame per case, for review.
                        if let Some(directory) = std::env::var_os("RESHIKI_PREVIEW_EVIDENCE")
                            && partial < full
                            && zoom == 1.25
                            && (x, y) == (3, 1)
                        {
                            let directory = std::path::PathBuf::from(directory);
                            std::fs::create_dir_all(&directory).unwrap();
                            for (name, pixels) in [("split", &fragment), ("whole", &whole)] {
                                image::RgbaImage::from_raw(size.width, size.height, pixels.clone())
                                    .unwrap()
                                    .save(
                                        directory
                                            .join(format!("{case}-{}-{name}.png", center.y as i32)),
                                    )
                                    .unwrap();
                            }
                        }
                    }
                }
            }
        }
    }
    println!("SPLIT,{split} of {frames} frames");
    assert!(split * 2 > frames, "only {split} of {frames} frames split");

    // An automatic attached number makes room for every atom, even one that
    // draws nothing: moving an anonymous dummy next to it moves the number.
    let mut doc = Document::default();
    let nitrogen = doc.add_atom("N", World::new(0., 0.));
    doc.atom_mut(nitrogen).unwrap().display.number = Some(reshiki::atom_labels::Number {
        text: "7".into(),
        offset: None,
        style: reshiki::atom_labels::number_style(),
    });
    let dummy = doc.add_atom("*", World::new(500., 0.));
    let ids = [dummy];
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.camera = Camera {
        center: World::default(),
        zoom: 1.25,
    };
    canvas.tool = Tool::Select;
    canvas.smart_guides = false;
    canvas.selected = &ids;
    let state = State {
        gesture: Some(Gesture::Move {
            start: World::new(500., 0.),
            ids: vec![dummy],
            clicked: vec![dummy],
        }),
        cursor: Some(canvas.camera.screen(World::new(-25., 0.), bounds)),
        ..State::default()
    };
    let ((fragment, _), (whole, _)) = (shot(&canvas, &state, true), shot(&canvas, &state, false));
    assert!(fragment == whole, "the attached number stayed where it was");

    // A translucent foreground shape must still paint over a moving molecule.
    // Reuse one canvas state through redraws, an ink edit and undo so the retained
    // index cannot make the preview use a stale separation decision.
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-240., 0.));
    let b = doc.add_atom("N", World::new(-200., 0.));
    doc.add_bond(a, b, 1, "plain");
    for i in 0..80 {
        doc.add_atom("*", World::new(2000. + i as f32 * 40., 2000.));
    }
    let mut foreground = reshiki::graphics::Graphic::dragged(
        doc.next_id(),
        reshiki::graphics::GraphicKind::Rectangle,
        World::new(-20., -40.),
        World::new(80., 40.),
        Default::default(),
        Default::default(),
        false,
    );
    foreground.layer = 1;
    foreground.style.fill = Some(reshiki::palette::Color::Custom([220, 70, 40]));
    foreground.style.effects.opacity = Some(0.4);
    doc.graphics.push(foreground);
    let original = doc.clone();
    let selected = [a, b];
    let camera = Camera {
        center: World::default(),
        zoom: 1.25,
    };
    let mut state = State {
        gesture: Some(Gesture::Move {
            start: World::new(-240., 0.),
            ids: selected.to_vec(),
            clicked: selected.to_vec(),
        }),
        ..Default::default()
    };
    for stage in 0..5 {
        match stage {
            3 => doc.graphics[0].origin = doc.graphics[0].origin.offset(0., 200.),
            4 => doc = original.clone(),
            _ => {}
        }
        let mut canvas = chain_canvas(&doc, ChainMode::Straight);
        canvas.camera = camera;
        canvas.tool = Tool::Select;
        canvas.smart_guides = false;
        canvas.selected = &selected;
        let target = World::new(if stage == 0 { -140. } else { 0. }, 0.);
        state.cursor = Some(camera.screen(target, bounds));
        let (cold, _) = shot(&canvas, &state, true);
        let (warm, _) = shot(&canvas, &state, true);
        let (whole, _) = shot(&canvas, &state, false);
        assert!(cold == whole, "foreground stage {stage}, first draw");
        assert!(warm == whole, "foreground stage {stage}, retained redraw");
    }
}

#[tokio::test]
#[ignore = "Equipment preview cache and pixel regression check; requires a headless renderer"]
async fn equipment_preview_reuses_the_draft_and_retains_separated_ink() {
    use crate::canvas::performance::drag_audit::in_one_canvas_generation;
    use iced::advanced::Renderer as _;
    use iced::advanced::renderer::Headless;
    use iced::advanced::{
        Layout, Widget, layout, renderer,
        widget::{Tree, tree},
    };
    use std::rc::Rc;

    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("Headless renderer");
    let piece = reshiki::equipment::builtin::find("reshiki/mass-flow-controller").unwrap();
    let mut doc = Document::default();
    let a = doc.add_atom("C", World::new(-240., 0.));
    let b = doc.add_atom("N", World::new(-210., 0.));
    doc.add_bond(a, b, 1, "");

    let size = iced::Size::new(800, 500);
    let bounds = Rectangle::with_size(iced::Size::new(800., 500.));
    let mut canvas = chain_canvas(&doc, ChainMode::Straight);
    canvas.camera = Camera {
        center: World::default(),
        zoom: 1.,
    };
    canvas.tool = Tool::Equipment;
    canvas.piece = Some(&piece);
    let state = State {
        cursor: Some(canvas.camera.screen(World::new(80., 0.), bounds)),
        ..State::default()
    };
    let mut tree = Tree {
        tag: tree::Tag::of::<State>(),
        state: tree::State::new(state),
        children: Vec::new(),
    };
    let mut shot = |canvas: &crate::canvas::MoleculeCanvas<'_>, tree: &Tree, split: bool| {
        super::fragment::SPLIT.with(|allow| allow.set(split));
        render::DRAWN_PRIMITIVES.with(|count| count.set(0));
        renderer.reset(bounds);
        let state = tree.state.downcast_ref::<State>();
        let cursor = mouse::Cursor::Available(state.cursor.unwrap());
        let widget = super::layered::canvas(canvas).shifted(State::shifts);
        let node = layout::Node::new(bounds.size());
        let clip = Rectangle {
            x: 24.,
            y: 16.,
            width: 720.,
            height: 450.,
        };
        widget.draw(
            tree,
            &mut renderer,
            &Theme::Light,
            &renderer::Style::default(),
            Layout::new(&node),
            cursor,
            &clip,
        );
        super::fragment::SPLIT.with(|allow| allow.set(true));
        let drawn = render::DRAWN_PRIMITIVES.with(std::cell::Cell::get);
        (
            Headless::screenshot(&mut renderer, size, 1., iced::Color::WHITE),
            drawn,
        )
    };
    let cached = |tree: &Tree| {
        tree.state
            .downcast_ref::<State>()
            .scene
            .borrow()
            .preview
            .clone()
            .unwrap()
    };
    // Mesh publication in a concurrent test legitimately expires the preview.
    // Compare pointer identity only across frames with the same resources.
    let (cold, first, warm, reduced, second) = in_one_canvas_generation(|| {
        let (cold, _) = shot(&canvas, &tree, true);
        let first = cached(&tree);
        let (warm, reduced) = shot(&canvas, &tree, true);
        (cold, first, warm, reduced, cached(&tree))
    });
    assert!(Rc::ptr_eq(&first, &second));
    assert!(first.fragment.get().unwrap().is_some());
    assert!(
        cold == warm,
        "an unchanged preview must preserve every pixel"
    );
    let (whole, full) = shot(&canvas, &tree, false);
    let compare = |name: &str, retained: &[u8], full: &[u8]| {
        if let Some(directory) = std::env::var_os("RESHIKI_PREVIEW_EVIDENCE") {
            let directory = std::path::PathBuf::from(directory);
            std::fs::create_dir_all(&directory).unwrap();
            for (suffix, pixels) in [("retained", retained), ("full", full)] {
                image::RgbaImage::from_raw(size.width, size.height, pixels.to_vec())
                    .unwrap()
                    .save(directory.join(format!("{name}-{suffix}.png")))
                    .unwrap();
            }
        }
        let (mut changed, mut largest, mut error, mut coverage) = (0, 0, 0, 0);
        let mut rect = [size.width as usize, size.height as usize, 0, 0];
        for (index, (a, b)) in retained
            .as_chunks::<4>()
            .0
            .iter()
            .zip(full.as_chunks::<4>().0.iter())
            .enumerate()
        {
            let differences: [u8; 4] = std::array::from_fn(|i| a[i].abs_diff(b[i]));
            let delta = differences.into_iter().max().unwrap();
            error += differences.into_iter().map(usize::from).sum::<usize>();
            let blank = |pixel: &[u8]| pixel == [255; 4];
            coverage += usize::from(a[3] != b[3] || blank(a) != blank(b));
            if delta > 0 {
                let (x, y) = (index % size.width as usize, index / size.width as usize);
                changed += 1;
                largest = largest.max(delta);
                rect = [
                    rect[0].min(x),
                    rect[1].min(y),
                    rect[2].max(x),
                    rect[3].max(y),
                ];
            }
        }
        // Drawing paths in separate GPU layers has slightly different
        // antialias rounding. Compare the full destination, including its
        // clipping, and reject differences above two 8-bit levels.
        assert_eq!(retained.len(), full.len());
        assert!(
            largest <= 2 && coverage == 0 && error <= retained.len() / 100,
            "{name}: {changed} changed pixels, bounds {rect:?}, max channel difference {largest}, coverage differences {coverage}, total channel difference {error}"
        );
    };
    compare("equipment", &warm, &whole);
    assert!(
        reduced < full,
        "a warm frame drew {reduced} of {full} primitives"
    );
    assert!(
        tree.state
            .downcast_ref::<State>()
            .scene
            .borrow()
            .preview
            .is_none()
    );

    canvas.piece = None;
    let (base, _) = shot(&canvas, &tree, false);
    let changed_pixels = (180..320)
        .flat_map(|y| (410..620).map(move |x| 4 * (y * 800 + x)))
        .filter(|&i| warm[i..i + 4] != base[i..i + 4])
        .count();
    assert!(
        changed_pixels > 100,
        "the ghost contributed only {changed_pixels} pixels"
    );
    canvas.piece = Some(&piece);

    shot(&canvas, &tree, true);
    let previous = cached(&tree);
    let state = tree.state.downcast_mut::<State>();
    state.cursor = Some(state.cursor.unwrap() + Vector::new(8., 0.));
    shot(&canvas, &tree, true);
    let next = cached(&tree);
    assert!(!Rc::ptr_eq(&previous, &next));

    // The first pan fills the expanded cache. The second reuses its shifted
    // layers through the same widget viewport.
    canvas.camera.center = World::new(16., 8.);
    shot(&canvas, &tree, true);
    canvas.camera.center = World::new(32., 16.);
    let (panned, _) = shot(&canvas, &tree, true);
    assert!(!tree.state.downcast_ref::<State>().shifts().is_empty());
    let (panned_whole, _) = shot(&canvas, &tree, false);
    compare("equipment-panned", &panned, &panned_whole);

    canvas.camera.zoom *= 1.25;
    shot(&canvas, &tree, true);
    let zoomed = cached(&tree);
    assert!(!Rc::ptr_eq(&next, &zoomed));

    tree.state.downcast_mut::<State>().cursor =
        Some(canvas.camera.screen(World::new(-225., 0.), bounds));
    let (near, overlap, near_warm, next) = in_one_canvas_generation(|| {
        let (near, _) = shot(&canvas, &tree, true);
        let overlap = cached(&tree);
        let (warm, _) = shot(&canvas, &tree, true);
        (near, overlap, warm, cached(&tree))
    });
    assert!(overlap.fragment.get().unwrap().is_none());
    assert!(Rc::ptr_eq(&overlap, &next));
    assert!(overlap.whole.get().is_some());
    let (near_whole, _) = shot(&canvas, &tree, false);
    compare("equipment-overlap", &near, &near_whole);
    compare("equipment-overlap-warm", &near_warm, &near_whole);
    assert!(
        near_warm == near_whole,
        "the overlapping preview replays in the enclosing frame"
    );

    shot(&canvas, &tree, true);
    let before_edit = cached(&tree);
    let mut edited = doc.clone();
    edited.add_atom("O", World::new(90., 80.));
    canvas.doc = &edited;
    shot(&canvas, &tree, true);
    assert!(!Rc::ptr_eq(&before_edit, &cached(&tree)));
}
