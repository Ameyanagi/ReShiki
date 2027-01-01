//! Capture the unchanged renderer once, then compare candidate pixels without
//! retaining a second implementation of the production renderer as an oracle.
use super::*;
use iced::advanced::Renderer as _;
use iced::advanced::graphics::geometry::Renderer as _;
use iced::advanced::image::Renderer as _;
use iced::advanced::renderer::Headless;
use iced::widget::canvas::Program;
use reshiki::{
    canvas_theme::CanvasTheme,
    document::{Annotation, Arrow},
    graphics::LinePattern,
    pictures::Picture,
    templates::{Anchor, LIBRARY},
    typography::TextStyle,
};

fn picture() -> Picture {
    let pixels = image::RgbaImage::from_fn(12, 8, |x, y| {
        image::Rgba(match (x < 6, y < 4) {
            (true, true) => [255, 0, 0, 255],
            (false, true) => [0, 255, 0, 255],
            (true, false) => [0, 0, 255, 255],
            (false, false) => [0, 0, 0, 0],
        })
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    pixels
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    Picture::import(bytes.get_ref()).unwrap()
}

fn mixed_primitives() -> Vec<Primitive> {
    let picture = picture();
    let mut upright = picture.graphic(1, World::default());
    upright.origin = World::new(50., 45.);
    upright.axis_x = World::new(190., 20.);
    upright.axis_y = World::new(-10., 110.);
    let mut flipped = picture.graphic(2, World::default());
    flipped.origin = World::new(370., 170.);
    flipped.axis_x = World::new(175., -15.);
    flipped.axis_y = World::new(10., -110.);
    let background = Primitive::Path {
        commands: vec![
            PathCommand::Move(World::new(35., 30.)),
            PathCommand::Line(World::new(560., 30.)),
            PathCommand::Line(World::new(560., 190.)),
            PathCommand::Line(World::new(35., 190.)),
            PathCommand::Close,
        ],
        style: GraphicStyle {
            fill: Some(reshiki::palette::Color::Custom([240, 220, 180])),
            ..Default::default()
        },
        filled: true,
    };
    let dashed = Primitive::Path {
        commands: vec![
            PathCommand::Move(World::new(25., 120.)),
            PathCommand::Cubic(
                World::new(170., -40.),
                World::new(410., 245.),
                World::new(595., 90.),
            ),
        ],
        style: GraphicStyle {
            stroke: reshiki::palette::Color::Custom([100, 40, 160]),
            width_pt: 1.2,
            pattern: LinePattern::Dashed,
            ..Default::default()
        },
        filled: false,
    };
    vec![
        background,
        Primitive::Picture(Box::new(upright)),
        Primitive::Line(World::new(30., 80.), World::new(590., 140.), 0.2),
        Primitive::Polygon(vec![
            World::new(230., 40.),
            World::new(280., 170.),
            World::new(330., 70.),
        ]),
        dashed,
        Primitive::Picture(Box::new(flipped)),
        Primitive::Text {
            position: World::new(70., 240.),
            text: "Underlined NH2 · café".into(),
            size: 28.,
            color: [20, 90, 160],
            style: TextStyle {
                underline: true,
                bold: true,
                ..Default::default()
            },
        },
    ]
}

fn routing_document() -> Document {
    let mut doc = Document::default();
    let a = doc.add_atom("N", World::new(170., 130.));
    let b = doc.add_atom("O", World::new(212., 130.));
    doc.add_bond(a, b, 1, "bold");
    doc.bonds[0].highlight = Some(reshiki::palette::Color::Custom([190, 230, 240]));
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: doc.next_id(),
        position: World::new(125., 240.),
        text: "Editable underlined caption".into(),
        format: Default::default(),
    });
    doc.annotations[0].format.style.underline = true;
    doc.arrows.push(Arrow {
        arc: None,
        start_anchor: None,
        end_anchor: None,
        id: doc.next_id(),
        start: World::new(260., 215.),
        end: World::new(365., 215.),
        kind: "forward".into(),
        control: Some(World::new(305., 160.)),
        cubic: None,
        nodes: Vec::new(),
        style: None,
        purpose: Default::default(),
    });
    for (layer, origin, axis_y) in [
        (-1, World::new(140., 70.), World::new(0., 115.)),
        (1, World::new(445., 180.), World::new(0., -100.)),
    ] {
        let mut g = picture().graphic(doc.next_id(), World::default());
        g.origin = origin;
        g.axis_x = World::new(150., 10.);
        g.axis_y = axis_y;
        g.layer = layer;
        doc.graphics.push(g);
    }
    doc
}

/// A ring, an N–O bond, an arrow, a caption and a rectangle, spread over the
/// 640x400 view. Returns the ring ids and `[n, o, arrow, rectangle]`.
fn paper_document() -> (Document, Vec<u64>, [u64; 4]) {
    let (mut doc, ring) = reshiki::editing::ring_placement(
        &Document::default(),
        World::new(200., 200.),
        6,
        false,
        10.,
        None,
    )
    .unwrap();
    let n = doc.add_atom("N", World::new(380., 120.));
    let o = doc.add_atom("O", World::new(422., 120.));
    doc.add_bond(n, o, 1, "plain");
    let arrow = doc.next_id();
    doc.arrows.push(Arrow {
        arc: None,
        start_anchor: None,
        end_anchor: None,
        id: arrow,
        start: World::new(260., 330.),
        end: World::new(365., 330.),
        kind: "forward".into(),
        control: None,
        cubic: None,
        nodes: Vec::new(),
        style: None,
        purpose: Default::default(),
    });
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: doc.next_id(),
        position: World::new(430., 250.),
        text: "Caption".into(),
        format: Default::default(),
    });
    let rectangle = doc.next_id();
    doc.graphics.push(Graphic::dragged(
        rectangle,
        GraphicKind::Rectangle,
        World::new(470., 290.),
        World::new(560., 360.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    ));
    (doc, ring, [n, o, arrow, rectangle])
}

fn check_pixels(directory: &std::path::Path, name: &str, pixels: &[u8], capture: bool) {
    let path = directory.join(format!("{name}.rgba"));
    if capture {
        std::fs::write(&path, pixels).unwrap();
    } else {
        let expected = std::fs::read(&path)
            .unwrap_or_else(|error| panic!("Read baseline {}: {error}", path.display()));
        assert_same_pixels(name, pixels, &expected);
    }
    println!(
        "PIXEL,{name},{} bytes,{}",
        pixels.len(),
        if capture { "captured" } else { "matched" }
    );
}

fn assert_same_pixels(name: &str, pixels: &[u8], expected: &[u8]) {
    assert_eq!(
        pixels.len(),
        expected.len(),
        "{name}: image dimensions changed"
    );
    let different = pixels.iter().zip(expected).filter(|(a, b)| a != b).count();
    let first = pixels
        .iter()
        .zip(expected)
        .position(|(a, b)| a != b)
        .map(|i| {
            let pixel = i / 4;
            format!(
                "({}, {}), actual {:?}, expected {:?}",
                pixel % 640,
                pixel / 640,
                &pixels[pixel * 4..pixel * 4 + 4],
                &expected[pixel * 4..pixel * 4 + 4]
            )
        });
    assert_eq!(
        different, 0,
        "{name}: {different} different channels; first pixel {first:?}"
    );
}

#[tokio::test]
async fn placed_mo_thumbnails_show_on_both_canvas_themes() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").unwrap_or_else(|_| "tiny-skia".into());
    let mut renderer =
        <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some(&backend))
            .await
            .expect("Headless renderer");
    let size = iced::Size::new(2280, 1540);
    let bounds = Rectangle::with_size(iced::Size::new(size.width as f32, size.height as f32));
    let camera = Camera {
        center: World::new(75., -65.),
        zoom: 1.,
    };
    let mut doc = Document::from_json(include_bytes!(
        "../../tests/fixtures/canvas-performance/placed-figures.rsk"
    ))
    .unwrap();
    // The Light fixture provides the four expected picture locations even if
    // the Dark scene drops them entirely.
    let thumbnails: Vec<_> = reshiki::scene::primitives(&doc)
        .iter()
        .filter(|primitive| matches!(primitive, Primitive::Surface { .. }))
        .map(|primitive| {
            let (lo, hi) = reshiki::scene::bounds(std::slice::from_ref(primitive));
            (camera.screen(lo, bounds), camera.screen(hi, bounds))
        })
        .collect();
    assert_eq!(thumbnails.len(), 4);

    let evidence = std::env::var_os("RESHIKI_MO_THUMBNAIL_EVIDENCE").map(std::path::PathBuf::from);
    let mut counts = Vec::new();
    let state = State::default();
    for theme in CanvasTheme::ALL {
        doc.canvas_theme = theme;
        renderer.reset(bounds);
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.camera = camera;
        for geometry in canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        ) {
            renderer.draw_geometry(geometry);
        }
        let rgba = Headless::screenshot(&mut renderer, size, 1., Color::WHITE);
        let canvas = image::RgbaImage::from_raw(size.width, size.height, rgba).unwrap();
        for (lo, hi) in &thumbnails {
            let blue_pixels = (lo.y.floor() as u32..hi.y.ceil() as u32)
                .flat_map(|y| (lo.x.floor() as u32..hi.x.ceil() as u32).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let [r, g, b, _] = canvas.get_pixel(x, y).0;
                    i16::from(b) - i16::from(r) > 35 && i16::from(b) - i16::from(g) > 12
                })
                .count();
            counts.push((theme, blue_pixels));
        }
        if let Some(directory) = &evidence {
            std::fs::create_dir_all(directory).unwrap();
            let theme = theme.to_string().to_lowercase();
            canvas
                .save(directory.join(format!("{backend}-{theme}.png")))
                .unwrap();
            let export = reshiki::export::png_preview(
                &doc,
                reshiki::export::Background::Canvas,
                (size.width, size.height),
                None,
            )
            .unwrap();
            image::RgbaImage::from_raw(export.pixels.0, export.pixels.1, export.rgba)
                .unwrap()
                .save(directory.join(format!("export-{theme}.png")))
                .unwrap();
        }
    }
    for (theme, count) in counts {
        assert!(
            count > 40,
            "{backend} {theme} is missing an orbital lobe ({count} blue pixels)"
        );
    }
}

// Iced decodes Bytes handles asynchronously during ordinary image preparation.
// Explicit loading synchronously decodes/uploads these tiny fixtures, so the
// cold frame contains its pictures and can be compared exactly with warm frames.
fn load_pictures(
    renderer: &Renderer,
    graphics: impl IntoIterator<Item = Graphic>,
) -> Vec<iced::advanced::image::Allocation> {
    graphics
        .into_iter()
        .filter_map(|g| {
            let picture = g.picture.as_ref()?;
            let flip = g.axis_x.x * g.axis_y.y - g.axis_x.y * g.axis_y.x < 0.;
            Some(renderer.load_image(&picture.handle(flip).unwrap()).unwrap())
        })
        .collect()
}

#[tokio::test]
#[ignore = "Opt-in real renderer attachment geometry and pending-source highlight regression"]
async fn mechanism_attachment_92_native_renderer_uses_resolved_curve_and_clear_source_highlight() {
    use reshiki::{
        arrow_anchors,
        arrows::{ArrowStyle, Preset},
    };
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let bounds = Rectangle::with_size(iced::Size::new(640., 400.));
    let mut doc = Document::from_native_file(include_bytes!(
        "../../tests/fixtures/mechanism-attachments-92/before.rsk"
    ))
    .unwrap();
    let source = arrow_anchors::pick(&doc, World::new(0., -29.166668), 2.).unwrap();
    let camera = Camera {
        center: World::new(-18., -20.),
        zoom: 2.5,
    };
    let mut render = |doc: &Document, pending: bool| {
        renderer.reset(bounds);
        let mut canvas = tests::chain_canvas(doc, ChainMode::Straight);
        canvas.camera = camera;
        canvas.tool = if pending { Tool::Arrow } else { Tool::Select };
        canvas.arrows.preset = Preset::Curved;
        canvas.arrows.source = pending.then_some(&source);
        for geometry in canvas.draw(
            &State::default(),
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        ) {
            renderer.draw_geometry(geometry);
        }
        Headless::screenshot(&mut renderer, iced::Size::new(640, 400), 1., Color::WHITE)
    };
    let before = render(&doc, false);
    let highlighted = render(&doc, true);
    assert_ne!(
        before, highlighted,
        "the pending source is visibly highlighted"
    );
    for (plain, selected) in before
        .as_chunks::<4>()
        .0
        .iter()
        .zip(highlighted.as_chunks::<4>().0.iter())
    {
        if plain[..3].iter().all(|channel| *channel < 40) {
            assert_eq!(
                plain, selected,
                "source highlight must leave lone-pair ink legible"
            );
        }
    }
    arrow_anchors::create(
        &mut doc,
        &source,
        &arrow_anchors::Pick::Atom(1),
        Preset::Curved,
        ArrowStyle::preset(Preset::Curved),
    )
    .unwrap();
    let mut expected = doc.clone();
    for arrow in &mut expected.arrows {
        arrow.start_anchor = None;
        arrow.end_anchor = None;
    }
    let (dx, dy) = (-15., -7.);
    let atom = expected.atom_mut(2).unwrap();
    atom.position = atom.position.offset(dx, dy);
    let arrow = &mut expected.arrows[0];
    arrow.start = arrow.start.offset(dx, dy);
    arrow.cubic.as_mut().unwrap()[0] = arrow.cubic.unwrap()[0].offset(dx, dy);
    doc.translate(&[2], dx, dy);
    let actual = render(&doc, false);
    assert_same_pixels(
        "target move paints exactly the resolved independent curve",
        &actual,
        &render(&expected, false),
    );
    if let Some(directory) = std::env::var_os("RESHIKI_ATTACHMENT_EVIDENCE") {
        let directory = std::path::PathBuf::from(directory);
        for (name, pixels) in [
            ("native-source-highlight", highlighted),
            ("native-target-moved", actual),
        ] {
            image::RgbaImage::from_raw(640, 400, pixels)
                .unwrap()
                .save(directory.join(format!("{name}.png")))
                .unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "Baseline/candidate pixel comparison; requires a headless renderer and artifact directory"]
async fn manual_renderer_matches_captured_baseline() {
    let directory = std::path::PathBuf::from(
        std::env::var("RESHIKI_CANVAS_PIXELS")
            .expect("Set RESHIKI_CANVAS_PIXELS to the baseline artifact directory"),
    );
    let capture = std::env::var("RESHIKI_CANVAS_CAPTURE_BASELINE").as_deref() == Ok("1");
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let bounds = Rectangle::with_size(iced::Size::new(640., 400.));
    let camera = Camera {
        center: World::new(320., 200.),
        zoom: 1.,
    };
    let primitives = mixed_primitives();
    let _allocations = load_pictures(
        &renderer,
        primitives.iter().filter_map(|primitive| {
            if let Primitive::Picture(g) = primitive {
                Some((**g).clone())
            } else {
                None
            }
        }),
    );
    let metadata = serde_json::json!({
        "renderer": renderer.name(), "width": 640, "height": 400,
        "font": reshiki::style::ui_font_family(),
        "fixture": format!("{primitives:?}"),
        "routing_document": routing_document(),
    });
    if capture {
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("metadata.json"),
            serde_json::to_vec_pretty(&metadata).unwrap(),
        )
        .unwrap();
    } else {
        let expected: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.join("metadata.json")).unwrap())
                .unwrap();
        assert_eq!(
            metadata, expected,
            "Use the same renderer, fonts and fixtures as the baseline"
        );
    }
    for theme in CanvasTheme::ALL {
        for minimum in [0., 0.6] {
            let mut render = || {
                renderer.reset(bounds);
                let mut frame = layered::Frame::new(&renderer, bounds.size()).with_canvas(theme);
                frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
                draw_primitives(&mut frame, &primitives, camera, bounds, minimum);
                for geometry in frame.finish() {
                    renderer.draw_geometry(geometry);
                }
                Headless::screenshot(&mut renderer, iced::Size::new(640, 400), 1., Color::WHITE)
            };
            let pixels = render();
            assert_same_pixels("Primitive cold/warm rendering", &pixels, &render());
            for (x, y) in [(86, 71), (421, 138)] {
                let offset = (y * 640 + x) * 4;
                assert_eq!(
                    &pixels[offset..offset + 4],
                    &[255, 0, 0, 255],
                    "Picture quadrant missing at ({x}, {y}); covers upright and flipped pictures"
                );
            }
            check_pixels(
                &directory,
                &format!("primitives_{theme:?}_{minimum}"),
                &pixels,
                capture,
            );
        }
        let mut doc = routing_document();
        doc.canvas_theme = theme;
        let _allocations = load_pictures(&renderer, doc.graphics.iter().cloned());
        let all = doc.all_ids();
        let partial = &all[..1];
        let point = Point::new(185., 130.);
        for mode in [
            "idle",
            "selected",
            "hidden",
            "whole_drag",
            "hidden_drag",
            "partial_drag",
            "copy_drag",
            "resize",
        ] {
            let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
            canvas.tool = Tool::Select;
            canvas.camera = camera;
            canvas.selected = if mode == "idle" {
                &[]
            } else if mode == "partial_drag" {
                partial
            } else {
                &all
            };
            canvas.hidden_annotation =
                matches!(mode, "hidden" | "hidden_drag").then_some(doc.annotations[0].id);
            let mut state = State::default();
            if mode.ends_with("drag") {
                state.cursor = Some(point + Vector::new(28., 19.));
                let ids = canvas.selected.to_vec();
                state.gesture = Some(Gesture::Move {
                    start: camera.world(point, bounds),
                    clicked: vec![ids[0]],
                    ids,
                });
                if mode == "partial_drag" {
                    state.modifiers = iced::keyboard::Modifiers::ALT;
                }
                if mode == "copy_drag" {
                    state.modifiers =
                        iced::keyboard::Modifiers::CTRL | iced::keyboard::Modifiers::LOGO;
                }
            } else if mode == "resize" {
                let selection = SelectionBox::new(&doc, &all, camera, bounds).unwrap();
                let start = World::new(600., 300.);
                state.gesture = Some(Gesture::Transform(Box::new(TransformDrag::new(
                    selection,
                    Handle::Resize(2),
                    start,
                    &all,
                ))));
                state.cursor = Some(camera.screen(start.offset(35., 25.), bounds));
            }
            let mut render = || {
                renderer.reset(bounds);
                for geometry in canvas.draw(
                    &state,
                    &renderer,
                    &Theme::Light,
                    bounds,
                    mouse::Cursor::Unavailable,
                ) {
                    renderer.draw_geometry(geometry);
                }
                Headless::screenshot(&mut renderer, iced::Size::new(640, 400), 1., Color::WHITE)
            };
            let pixels = render();
            assert_same_pixels(&format!("{mode}: cold/warm routing"), &pixels, &render());
            check_pixels(
                &directory,
                &format!("routing_{theme:?}_{mode}"),
                &pixels,
                capture,
            );
        }
    }
}

#[tokio::test]
#[ignore = "Text-placement baseline/candidate pixels; requires a renderer and artifact directory"]
async fn manual_text_placement_matches_captured_baseline() {
    let directory = std::path::PathBuf::from(
        std::env::var("RESHIKI_CANVAS_PIXELS")
            .expect("Set RESHIKI_CANVAS_PIXELS to the baseline artifact directory"),
    );
    let capture = std::env::var("RESHIKI_CANVAS_CAPTURE_BASELINE").as_deref() == Ok("1");
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let bounds = Rectangle::with_size(iced::Size::new(640., 400.));
    let mut primitives = mixed_primitives();
    for (index, family) in ["Arial", "Times New Roman", "Courier New"]
        .into_iter()
        .enumerate()
    {
        primitives.insert(
            index * 2 + 1,
            Primitive::Text {
                position: World::new(
                    79.123 + index as f32 * 91.317,
                    61.731 + index as f32 * 66.193,
                ),
                text: "AV office fi α β 日本語 العربية 🧪\nSecond line".into(),
                size: 17.317,
                color: [127, 45, 190],
                style: TextStyle {
                    family: family.into(),
                    bold: index == 0,
                    italic: index == 1,
                    underline: true,
                    ..Default::default()
                },
            },
        );
    }
    let _allocations = load_pictures(
        &renderer,
        primitives.iter().filter_map(|primitive| match primitive {
            Primitive::Picture(graphic) => Some((**graphic).clone()),
            _ => None,
        }),
    );
    let views = [
        Camera {
            center: World::new(320., 200.),
            zoom: 1.,
        },
        Camera {
            center: World::new(318.371, 198.619),
            zoom: 0.455,
        },
        Camera {
            center: World::new(306.127, 184.913),
            zoom: 1.25,
        },
    ];
    let metadata = serde_json::json!({
        "renderer": renderer.name(), "width": 640, "height": 400,
        "font": reshiki::style::ui_font_family(), "fixture": format!("{primitives:?}"),
        "views": views.map(|camera| [camera.center.x, camera.center.y, camera.zoom]),
    });
    let metadata_path = directory.join("text_placement_metadata.json");
    if capture {
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            &metadata_path,
            serde_json::to_vec_pretty(&metadata).unwrap(),
        )
        .unwrap();
    } else {
        let expected: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&metadata_path).unwrap()).unwrap();
        assert_eq!(
            metadata, expected,
            "Use the same renderer, fonts and fixtures"
        );
    }
    for theme in CanvasTheme::ALL {
        for rulers in [false, true] {
            let paper = guides::Guides {
                rulers,
                ..Default::default()
            }
            .paper(bounds);
            let offset = Vector::new(paper.x, paper.y);
            for (index, camera) in views.into_iter().enumerate() {
                let cache = std::cell::RefCell::new(text_cache::TextCache::default());
                let mut render = |cached| {
                    renderer.reset(bounds);
                    let mut frame =
                        layered::Frame::clipped(&renderer, paper, offset).with_canvas(theme);
                    if cached {
                        frame = frame.with_text_cache(&cache);
                    }
                    frame.fill_rectangle(Point::ORIGIN, paper.size(), Color::WHITE);
                    draw_primitives(&mut frame, &primitives, camera, paper, 0.6);
                    for geometry in frame.finish() {
                        renderer.draw_geometry(geometry);
                    }
                    Headless::screenshot(&mut renderer, iced::Size::new(640, 400), 1., Color::WHITE)
                };
                let pixels = render(true);
                assert_same_pixels("Text placement cold/warm", &pixels, &render(true));
                assert_same_pixels("Text placement cached/fresh", &pixels, &render(false));
                check_pixels(
                    &directory,
                    &format!("text_placement_{theme:?}_{rulers}_{index}"),
                    &pixels,
                    capture,
                );
            }
        }
    }
}

#[tokio::test]
#[ignore = "Preview cache theme/viewport pixels; requires a headless renderer"]
async fn drawing_preview_matches_fresh_theme_and_size() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let mut doc = routing_document();
    let _allocations = load_pictures(&renderer, doc.graphics.iter().cloned());
    let state = PreviewState::default();
    for theme in CanvasTheme::ALL {
        doc.canvas_theme = theme;
        for size in [iced::Size::new(640., 400.), iced::Size::new(596.5, 361.25)] {
            let bounds = Rectangle::with_size(size);
            let mut render = |state| {
                renderer.reset(bounds);
                for geometry in DrawingPreview(&doc).draw(
                    state,
                    &renderer,
                    &Theme::Light,
                    bounds,
                    mouse::Cursor::Unavailable,
                ) {
                    renderer.draw_geometry(geometry);
                }
                Headless::screenshot(&mut renderer, iced::Size::new(640, 400), 1., Color::WHITE)
            };
            let pixels = render(&state);
            assert_same_pixels("Preview cold/warm", &pixels, &render(&state));
            assert_same_pixels(
                "Preview warmed/fresh theme and viewport",
                &pixels,
                &render(&PreviewState::default()),
            );
        }
    }
}

#[tokio::test]
#[ignore = "Retained paper scene pixels and invalidation; requires a headless renderer"]
async fn retained_paper_scene_matches_live_layers_and_invalidates_draw_inputs() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let mut doc = routing_document();
    let _allocations = load_pictures(&renderer, doc.graphics.iter().cloned());
    let mut all = doc.all_ids();
    all.sort_unstable();
    let mut scene_cache = cache::SceneCache::default();
    let mut geometry = paper::SceneGeometryCache::default();
    let text = std::cell::RefCell::default();
    let mut camera = Camera {
        center: World::new(320., 200.),
        zoom: 1.,
    };
    let mut bounds = Rectangle::with_size(iced::Size::new(640., 400.));
    let mut offset = Vector::ZERO;
    let mut selected = &[][..];
    let mut nmr_ids = &[][..];
    let mut reviewing_pair = false;
    // A pan within the margin the first pan retained shifts that geometry.
    let shifted = 5;
    let mut previous = Vec::new();
    for case in 0..13 {
        match case {
            0 => {}
            1 => selected = &all,
            2 => nmr_ids = &all,
            3 => reviewing_pair = true,
            4 => camera.center.x += 5.,
            5 => camera.center = camera.center.offset(-60., 25.),
            6 => camera.zoom = 1.125,
            7 => {
                bounds.x = 20.;
                bounds.y = 40.;
            }
            8 => {
                bounds.width = 596.5;
                bounds.height = 361.25;
            }
            9 => offset = Vector::new(guides::RULER_WIDTH, guides::RULER_HEIGHT),
            10 => doc.canvas_theme = CanvasTheme::Dark,
            11 => doc.atoms[0].position.x += 12.,
            12 => selected = &[],
            _ => unreachable!(),
        }
        let (markers, scene) = scene_cache.render(&doc, selected, &[]);
        let mut render = |cache: Option<&mut paper::SceneGeometryCache>| {
            render::DRAWN_PRIMITIVES.with(|n| n.set(0));
            renderer.reset(Rectangle::with_size(iced::Size::new(760., 480.)));
            let mut frame = layered::Frame::clipped(
                &renderer,
                Rectangle {
                    x: offset.x,
                    y: offset.y,
                    ..Rectangle::with_size(bounds.size())
                },
                offset,
            )
            .with_canvas(doc.canvas_theme)
            .with_text_cache(&text);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
            if let Some(cache) = cache {
                cache.draw(
                    &mut frame,
                    (markers.clone(), scene.clone()),
                    (camera, bounds),
                    None,
                    nmr_ids,
                    reviewing_pair,
                );
            } else {
                if !reviewing_pair {
                    markers.draw_with_nmr(&mut frame, camera, bounds, true, nmr_ids);
                }
                render::draw_primitives(&mut frame, &scene, camera, bounds, 0.);
            }
            frame.stroke(
                &Path::line(Point::new(120., 80.), Point::new(560., 220.)),
                Stroke::default()
                    .with_color(Color::from_rgba8(190, 50, 90, 0.5))
                    .with_width(3.),
            );
            let drawn = render::DRAWN_PRIMITIVES.with(std::cell::Cell::get);
            let paper = Rectangle {
                x: offset.x,
                y: offset.y,
                ..Rectangle::with_size(bounds.size())
            };
            let (layers, shifts) = frame.finish_shifted();
            for (i, layer) in layers.into_iter().enumerate() {
                let shift = shifts
                    .iter()
                    .find(|(layers, _)| layers.contains(&i))
                    .map_or(Vector::ZERO, |(_, shift)| *shift);
                // Draw the pan case as the canvas widget does: each layer in
                // order, clipped to the paper, shifted if it was retained.
                if case == shifted {
                    renderer.with_layer(paper, |renderer| {
                        renderer.with_translation(shift, |renderer| renderer.draw_geometry(layer));
                    });
                } else {
                    renderer.draw_geometry(layer);
                }
            }
            (
                Headless::screenshot(&mut renderer, iced::Size::new(760, 480), 1., Color::WHITE),
                drawn,
            )
        };
        let (live, _) = render(None);
        let (cold, drawn) = render(Some(&mut geometry));
        // Selection, NMR halos and hiding markers for pair review must each
        // change the image, even when no document primitive is redrawn.
        if matches!(case, 1..=3) {
            assert!(
                cold != previous,
                "case {case} did not update the highlights"
            );
        }
        // Shifted geometry was tessellated at other, algebraically equivalent
        // coordinates, so antialiased edges may differ by floating-point ulps.
        let same: fn(&str, &[u8], &[u8]) = if case == shifted {
            assert_eq!(drawn, 0, "case {case} must shift the retained scene");
            assert_close_pixels
        } else {
            if matches!(case, 1 | 2 | 12) {
                assert_eq!(drawn, 0, "case {case} must retain the drawing geometry");
            } else {
                assert!(drawn > 0, "case {case} must invalidate the retained scene");
            }
            assert_same_pixels
        };
        same(&format!("case {case}: live/cold retained"), &live, &cold);
        let (warm, drawn) = render(Some(&mut geometry));
        assert_eq!(drawn, 0, "case {case} must reuse the retained scene");
        same(&format!("case {case}: live/warm retained"), &live, &warm);
        previous = warm;
    }
}

/// The drag preview's tolerance (`docs/performance/loaded-canvas.md`): under
/// 0.1% of pixels differ by more than eight levels, mean error under 0.1.
fn assert_close_pixels(name: &str, pixels: &[u8], expected: &[u8]) {
    assert_eq!(pixels.len(), expected.len(), "{name}: image size changed");
    let changed = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(expected.as_chunks::<4>().0)
        .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
        .count();
    let error: u64 = pixels
        .iter()
        .zip(expected)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    assert!(
        changed * 4 * 1000 < pixels.len(),
        "{name}: {changed} significantly different pixels"
    );
    assert!(
        (error as f64 / pixels.len() as f64) < 0.1,
        "{name}: mean channel error {error}"
    );
}

#[tokio::test]
#[ignore = "Paper layer baseline/candidate pixels; requires a headless renderer and artifact directory"]
async fn manual_paper_layers_match_captured_baseline() {
    let directory = std::path::PathBuf::from(
        std::env::var("RESHIKI_CANVAS_PIXELS")
            .expect("Set RESHIKI_CANVAS_PIXELS to the baseline artifact directory"),
    );
    let capture = std::env::var("RESHIKI_CANVAS_CAPTURE_BASELINE").as_deref() == Ok("1");
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let bounds = Rectangle::with_size(iced::Size::new(640., 400.));
    let camera = Camera {
        center: World::new(320., 200.),
        zoom: 1.,
    };
    let (paper, ring, [n, o, arrow, rectangle]) = paper_document();
    let metadata = serde_json::json!({
        "renderer": renderer.name(), "width": 640, "height": 400,
        "font": reshiki::style::ui_font_family(), "paper_document": paper,
    });
    let metadata_path = directory.join("paper_metadata.json");
    if capture {
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            &metadata_path,
            serde_json::to_vec_pretty(&metadata).unwrap(),
        )
        .unwrap();
    } else {
        let expected: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&metadata_path).unwrap()).unwrap();
        assert_eq!(
            metadata, expected,
            "Use the same renderer, fonts and fixtures"
        );
    }
    let all = paper.all_ids();
    let arrow_only = [arrow];
    let edit_points = [rectangle, arrow];
    let ring_atom = *ring.iter().find(|id| paper.atom(**id).is_some()).unwrap();
    let position = |id| paper.atom(id).unwrap().position;
    let screen = |p| camera.screen(p, bounds);
    let at = |x, y| screen(World::new(x, y));
    let offset = |p, x, y| screen(p) + Vector::new(x, y);
    // The ring is centered on (200, 200): a chain from its atom to the opposite
    // vertex crosses the ring.
    let across = World::new(400. - position(ring_atom).x, 400. - position(ring_atom).y);
    let command = iced::keyboard::Modifiers::CTRL | iced::keyboard::Modifiers::LOGO;
    let template = LIBRARY.iter().find(|t| t.name == "Cyclohexane").unwrap();
    let chain = |start| Gesture::Chain {
        start,
        pressed: start,
        source: None,
        source_text: None,
        points: vec![start],
        snaking: false,
        dragged: true,
    };
    let transform = |handle| {
        let selection = SelectionBox::new(&paper, &all, camera, bounds).unwrap();
        Gesture::Transform(Box::new(TransformDrag::new(
            selection,
            handle,
            World::new(300., 200.),
            &all,
        )))
    };
    let mut idle = None;
    let mut line_short = None;
    for mode in [
        "idle",
        "selected",
        "hover",
        "select_rect",
        "lasso",
        "move",
        "copy_move",
        "rotate",
        "edge",
        "tilt",
        "chain",
        "chain_overlap",
        "ring_drag",
        "ring_hover",
        "ring_preset",
        "ring_delocalized",
        "template",
        "bond",
        "dotted",
        "atom",
        "arrow_draw",
        "arrow_selected",
        "arrow_handle",
        "graphic",
        "edit_points",
        "erase",
        "line_short",
        "line_long",
        "keyboard_target",
        "pages_grid",
        "dark_grid_move",
    ] {
        let mut doc = paper.clone();
        match mode {
            "pages_grid" => doc.page_layout = Some(Default::default()),
            "dark_grid_move" => doc.canvas_theme = CanvasTheme::Dark,
            _ => {}
        }
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.camera = camera;
        let mut state = State::default();
        state.cursor = match mode {
            "idle" => None,
            "selected" => {
                canvas.selected = &all;
                None
            }
            "hover" => Some(screen(position(ring_atom))),
            "select_rect" => {
                state.gesture = Some(Gesture::Select {
                    start: World::new(150., 150.),
                });
                Some(at(260., 260.))
            }
            "lasso" => {
                state.gesture = Some(Gesture::Lasso {
                    points: vec![
                        World::new(150., 150.),
                        World::new(270., 150.),
                        World::new(270., 270.),
                    ],
                });
                Some(at(150., 270.))
            }
            "move" | "copy_move" | "dark_grid_move" => {
                canvas.selected = &ring;
                canvas.grid = mode == "dark_grid_move";
                state.gesture = Some(Gesture::Move {
                    start: position(ring_atom),
                    ids: ring.clone(),
                    clicked: vec![ring_atom],
                });
                if mode == "copy_move" {
                    state.modifiers = command;
                }
                Some(offset(position(ring_atom), 30., 20.))
            }
            "rotate" | "edge" => {
                canvas.selected = &all;
                state.gesture = Some(transform(if mode == "rotate" {
                    Handle::Rotate
                } else {
                    Handle::Edge(1)
                }));
                Some(at(325., 235.))
            }
            "tilt" => {
                canvas.tool = Tool::Tilt;
                canvas.selected = &ring;
                let start = at(200., 200.);
                state.gesture = Some(Gesture::Tilt(tilt::TiltDrag {
                    ids: ring.clone(),
                    start,
                }));
                Some(start + Vector::new(30., -20.))
            }
            "chain" => {
                canvas.tool = Tool::Chain(ChainMode::Straight);
                state.gesture = Some(chain(World::new(300., 380.)));
                Some(at(400., 380.))
            }
            "chain_overlap" => {
                canvas.tool = Tool::Chain(ChainMode::Straight);
                state.gesture = Some(chain(position(ring_atom)));
                Some(screen(across))
            }
            "ring_drag" => {
                canvas.tool = Tool::Ring;
                state.gesture = Some(Gesture::Ring {
                    start: position(n),
                    attached: true,
                });
                Some(offset(position(n), 0., -40.))
            }
            // O already has its bond to N, so a spiro ring there is rejected:
            // the hover draws the rejection outline, atom marker and badge.
            "ring_hover" => {
                canvas.tool = Tool::Ring;
                let rejection = reshiki::editing::ring_placement(
                    &doc,
                    position(o),
                    canvas.ring_size,
                    canvas.aromatic_ring,
                    10.,
                    None,
                )
                .expect_err("ring_hover must hover a rejected ring attachment");
                assert!(
                    !rejection.outline.is_empty() && rejection.atom == Some(o),
                    "ring_hover rejection must draw its outline and atom marker"
                );
                Some(screen(position(o)))
            }
            "ring_preset" | "ring_delocalized" => {
                canvas.tool = Tool::RingPreset(reshiki::rings::Preset::Benzene);
                if mode == "ring_delocalized" {
                    state.modifiers = command;
                }
                Some(at(560., 120.))
            }
            "template" => {
                canvas.tool = Tool::Template;
                canvas.template = Some((template, Anchor::Auto));
                Some(screen(position(o)))
            }
            "bond" => {
                canvas.tool = Tool::Bond(1);
                state.gesture = Some(Gesture::Draw {
                    start: position(o),
                    pressed: position(o),
                    id: Some(o),
                    text: None,
                });
                Some(offset(position(o), 40., -25.))
            }
            "dotted" => {
                canvas.tool = Tool::StyledBond(reshiki::bonds::BondPreset::Dotted);
                let start = World::new(560., 200.);
                state.gesture = Some(Gesture::Draw {
                    start,
                    pressed: start,
                    id: None,
                    text: None,
                });
                Some(offset(start, 40., 0.))
            }
            "atom" => {
                canvas.tool = Tool::Atom;
                state.gesture = Some(Gesture::Draw {
                    start: position(n),
                    pressed: position(n),
                    id: Some(n),
                    text: None,
                });
                Some(offset(position(n), 0., 45.))
            }
            "arrow_draw" => {
                canvas.tool = Tool::Arrow;
                let start = World::new(300., 40.);
                state.gesture = Some(Gesture::Draw {
                    start,
                    pressed: start,
                    id: None,
                    text: None,
                });
                Some(offset(start, 80., 10.))
            }
            "arrow_selected" => {
                canvas.selected = &arrow_only;
                None
            }
            "arrow_handle" => {
                canvas.selected = &arrow_only;
                state.gesture = Some(Gesture::ArrowHandle {
                    id: arrow,
                    index: 1,
                    free: false,
                    grab: World::default(),
                });
                Some(at(430., 320.))
            }
            "graphic" => {
                canvas.tool = Tool::Graphic(GraphicKind::Ellipse);
                state.gesture = Some(Gesture::Graphic {
                    start: World::new(80., 320.),
                    hydrogens: Default::default(),
                });
                Some(at(150., 380.))
            }
            "edit_points" => {
                canvas.tool = Tool::EditPoints;
                canvas.selected = &edit_points;
                None
            }
            "erase" => {
                canvas.tool = Tool::Erase;
                Some(at(300., 200.))
            }
            // Tool::Select passes the gesture overlay guard, and the selection box
            // drawn after its early return distinguishes a short drag from a long one.
            "line_short" | "line_long" => {
                canvas.selected = &all;
                let start = World::new(560., 250.);
                state.gesture = Some(Gesture::Draw {
                    start,
                    pressed: start,
                    id: None,
                    text: None,
                });
                Some(offset(
                    start,
                    if mode == "line_short" { 1. } else { 40. },
                    0.,
                ))
            }
            "keyboard_target" => {
                canvas.keyboard_target = Some(World::new(300., 200.));
                canvas.keyboard_marker = true;
                None
            }
            "pages_grid" => {
                canvas.grid = true;
                None
            }
            _ => unreachable!("unknown paper mode {mode}"),
        };
        let pointer = match state.cursor {
            Some(point)
                if matches!(
                    mode,
                    "hover"
                        | "ring_hover"
                        | "ring_preset"
                        | "ring_delocalized"
                        | "template"
                        | "erase"
                ) =>
            {
                mouse::Cursor::Available(point)
            }
            _ => mouse::Cursor::Unavailable,
        };
        let mut render = || {
            renderer.reset(bounds);
            for geometry in canvas.draw(&state, &renderer, &Theme::Light, bounds, pointer) {
                renderer.draw_geometry(geometry);
            }
            Headless::screenshot(&mut renderer, iced::Size::new(640, 400), 1., Color::WHITE)
        };
        let pixels = render();
        assert_same_pixels(&format!("{mode}: cold/warm paper"), &pixels, &render());
        check_pixels(&directory, &format!("paper_{mode}"), &pixels, capture);
        if let Some(idle) = &idle {
            assert!(
                pixels != *idle,
                "mode {mode} does not reach its draw branch"
            );
        }
        match mode {
            "idle" => idle = Some(pixels),
            "line_short" => line_short = Some(pixels),
            "line_long" => assert!(
                line_short.as_ref() != Some(&pixels),
                "line_long does not draw past line_short's early return"
            ),
            _ => {}
        }
    }
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "Windows GPU canvas antialiasing; requires a WGPU adapter"]
async fn windows_half_pixel_bond_edges_keep_their_contrast() {
    let mut renderer =
        <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("wgpu"))
            .await
            .expect("The Windows bond contrast test requires WGPU");
    let bounds = Rectangle::with_size(iced::Size::new(16., 16.));
    renderer.reset(bounds);
    let mut frame = layered::Frame::new(&renderer, bounds.size());
    // A one-pixel bond centered on the boundary between columns 7 and 8.
    let camera = Camera {
        center: World::default(),
        zoom: 0.55,
    };
    let bond = Primitive::Line(World::new(0., -10.), World::new(0., 10.), 1. / camera.zoom);
    draw_primitives(&mut frame, &[bond], camera, bounds, 0.);
    for geometry in frame.finish() {
        renderer.draw_geometry(geometry);
    }
    let pixels = Headless::screenshot(&mut renderer, iced::Size::new(16, 16), 1., Color::WHITE);
    for x in [7, 8] {
        let red = pixels[(8 * 16 + x) * 4];
        assert!(
            (120..=136).contains(&red),
            "half-covered bond at x={x}: {red}"
        );
    }
}

#[tokio::test]
async fn extending_a_bond_keeps_the_free_tip_round_on_the_canvas() {
    let mut renderer =
        <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("tiny-skia"))
            .await
            .expect("Software renderer");
    let bounds = Rectangle::with_size(iced::Size::new(96., 96.));
    let camera = Camera {
        center: World::default(),
        zoom: 24.,
    };
    let mut render = |doc: &Document| {
        renderer.reset(bounds);
        let mut frame = layered::Frame::new(&renderer, bounds.size());
        draw_primitives(
            &mut frame,
            &reshiki::scene::primitives(doc),
            camera,
            bounds,
            0.,
        );
        for geometry in frame.finish() {
            renderer.draw_geometry(geometry);
        }
        Headless::screenshot(&mut renderer, iced::Size::new(96, 96), 1., Color::WHITE)
    };
    for color in [
        reshiki::palette::Color::Ink,
        reshiki::palette::Color::Custom([26, 85, 185]),
    ] {
        let mut doc = Document::default();
        let tip = doc.add_atom("C", World::default());
        let joint = doc.add_atom("C", World::new(42., 0.));
        doc.add_bond(tip, joint, 1, "plain");
        doc.bonds[0].color = color;
        let isolated = render(&doc);
        let next = doc.add_atom("C", World::new(63., 36.373));
        doc.add_bond(joint, next, 1, "plain");
        let chain = render(&doc);
        let r = doc.drawing_style.line_width() * camera.zoom * 0.5;
        let ink = |pixels: &[u8], dx: f32, dy: f32| {
            let x = (48. + dx * r) as usize;
            let y = (48. + dy * r) as usize;
            pixels[(y * 96 + x) * 4] < 100
        };
        for pixels in [&isolated, &chain] {
            assert!(ink(pixels, -0.75, 0.), "the tip reaches past the atom");
            assert!(
                !ink(pixels, -0.85, 0.85),
                "the corner of a square cap stays clear"
            );
        }
    }
}

#[tokio::test]
async fn fill_only_paths_keep_their_edges_clear_with_a_minimum_preview_stroke() {
    let mut renderer =
        <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("tiny-skia"))
            .await
            .expect("Software renderer");
    let bounds = Rectangle::with_size(iced::Size::new(32., 16.));
    renderer.reset(bounds);
    let camera = Camera {
        center: World::new(16., 8.),
        zoom: 1.,
    };
    let square = |x: f32, width_pt| Primitive::Path {
        commands: vec![
            PathCommand::Move(World::new(x, 4.)),
            PathCommand::Line(World::new(x + 8., 4.)),
            PathCommand::Line(World::new(x + 8., 12.)),
            PathCommand::Line(World::new(x, 12.)),
            PathCommand::Close,
        ],
        style: GraphicStyle {
            fill: Some(reshiki::palette::Color::Ink),
            width_pt,
            ..Default::default()
        },
        filled: true,
    };
    let mut frame = layered::Frame::new(&renderer, bounds.size());
    draw_primitives(
        &mut frame,
        &[square(4., 0.), square(20., 0.1)],
        camera,
        bounds,
        2.,
    );
    for geometry in frame.finish() {
        renderer.draw_geometry(geometry);
    }
    let pixels = Headless::screenshot(&mut renderer, iced::Size::new(32, 16), 1., Color::WHITE);
    let red = |x: usize| pixels[(8 * 32 + x) * 4];
    assert_eq!(red(8), 0, "The fill is visible");
    assert_eq!(red(3), 255, "The fill has no outline");
    assert_eq!(red(19), 0, "A narrow outline uses the preview minimum");
}

#[tokio::test]
#[ignore = "Actual native renderer alpha pixels; requires a headless renderer"]
async fn rear_opacity_canvas_matches_reference_alpha_and_keeps_cage_rim_and_marks_clean() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let bounds = Rectangle::with_size(iced::Size::new(640., 600.));
    let camera = Camera {
        center: World::new(0., 0.),
        zoom: 2.,
    };
    for theme in CanvasTheme::ALL {
        for alpha in [0., 0.25, 0.5, 1.] {
            let mut doc = Document::from_json(include_bytes!(
                "../../tests/fixtures/rear-opacity/c60-rear-opacity-25.rsk"
            ))
            .unwrap();
            doc.canvas_theme = theme;
            let ids = doc.all_ids();
            let mark_anchor = doc.atom(52).unwrap().position;
            reshiki::scientific::attach(
                doc.atom_mut(52).unwrap(),
                reshiki::scientific::SymbolKind::LonePair,
                World::new(-100., 0.),
            )
            .unwrap();
            reshiki::depth_appearance::set_rear_opacity(&mut doc, &ids, alpha).unwrap();
            renderer.reset(bounds);
            let mut frame = layered::Frame::new(&renderer, bounds.size()).with_canvas(theme);
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
            // Use the current backend's blend space as the reference for
            // applying the document opacity once.
            frame.fill_rectangle(
                Point::new(16., 16.),
                iced::Size::new(16., 16.),
                Color::from_rgba(0., 0., 0., alpha),
            );
            draw_primitives(
                &mut frame,
                &reshiki::scene::primitives(&doc),
                camera,
                bounds,
                0.,
            );
            for geometry in frame.finish() {
                renderer.draw_geometry(geometry);
            }
            let pixels =
                Headless::screenshot(&mut renderer, iced::Size::new(640, 600), 1., Color::WHITE);
            let darkness = |point: World| {
                let screen = camera.screen(point, bounds);
                let x = screen.x.round() as usize;
                let y = screen.y.round() as usize;
                (x.saturating_sub(2)..=(x + 2).min(639))
                    .flat_map(|x| {
                        (y.saturating_sub(2)..=(y + 2).min(599)).map(move |y| (y * 640 + x) * 4)
                    })
                    .map(|offset| {
                        let channel = pixels[offset];
                        if theme.is_light() {
                            255 - channel
                        } else {
                            channel
                        }
                    })
                    .max()
                    .unwrap()
            };
            let reference = pixels[(24 * 640 + 24) * 4];
            let expected = i16::from(if theme.is_light() {
                255 - reference
            } else {
                reference
            });
            if alpha > 0. && alpha < 1. {
                assert!(
                    (1..255).contains(&expected),
                    "Partial native reference alpha"
                );
            }
            eprintln!(
                "Rear pixel measurements {theme:?} alpha {alpha}: rear={}, front={}, filled_mark={}",
                darkness(World::new(-8.102754, -18.966398)),
                darkness(World::new(-69.3732, 73.96892)),
                darkness(mark_anchor.offset(-102.1, 0.)),
            );
            // Full opacity returns the cage to its automatic drawing style.
            // The rear stroke uses #9a9a9a on Light and #656565 on Dark.
            let expected_rear = if alpha == 1. { 101 } else { expected };
            assert!(
                (i16::from(darkness(World::new(-8.102754, -18.966398))) - expected_rear).abs() <= 2,
                "Rear ink alpha {alpha} {theme:?} must have darkness {expected_rear}"
            );
            assert_eq!(
                darkness(World::new(-69.3732, 73.96892)),
                255,
                "Front ink changed"
            );
            assert!(
                (i16::from(darkness(mark_anchor.offset(-102.1, 0.))) - expected).abs() <= 3,
                "Filled lone-pair alpha blended twice"
            );
        }
    }
}

/// Skipping shapes outside the viewport must not change a pixel, also for
/// shapes and label halos that only reach in at the edges.
#[tokio::test]
#[ignore = "Viewport culling pixels; requires a headless renderer"]
async fn off_screen_culling_matches_unculled_pixels() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let doc: Document =
        serde_json::from_str(include_str!("../../assets/examples/shortcut-examples.rsk")).unwrap();
    let mixed: Vec<_> = mixed_primitives()
        .into_iter()
        .filter(|p| !matches!(p, Primitive::Picture(_)))
        .collect();
    let mut primitives = reshiki::scene::primitives(&doc);
    primitives.push(Primitive::Halo {
        radius: 3.,
        primitives: mixed.clone(),
    });
    primitives.extend(mixed);
    let bounds = Rectangle::with_size(iced::Size::new(640., 400.));
    let cache = std::cell::RefCell::new(text_cache::TextCache::default());
    for zoom in [0.3, 1., 2.5] {
        for x in (-200..=900).step_by(110) {
            for y in (-150..=700).step_by(85) {
                let camera = Camera {
                    center: World::new(x as f32, y as f32),
                    zoom,
                };
                let mut render = |cull| {
                    render::CULL.with(|c| c.set(cull));
                    renderer.reset(bounds);
                    let mut frame = layered::Frame::new(&renderer, bounds.size());
                    frame.text_cache = Some(&cache);
                    draw_primitives(&mut frame, &primitives, camera, bounds, 0.6);
                    for geometry in frame.finish() {
                        renderer.draw_geometry(geometry);
                    }
                    Headless::screenshot(&mut renderer, iced::Size::new(640, 400), 1., Color::WHITE)
                };
                let reference = render(false);
                assert_same_pixels(&format!("Culled at {camera:?}"), &render(true), &reference);
            }
        }
    }
    render::CULL.with(|c| c.set(true));
}
