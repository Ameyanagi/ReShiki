use super::*;
use reshiki::document::Document;
use reshiki::models3d::{Display, ForceField, Model3d, Placed, Style, set_display};
use std::collections::HashMap;

#[test]
fn software_tile_drag_rounds_half_samples_consistently_across_the_viewport_edge() {
    let delta = Vector::new(0.25, -0.25);
    for origin in [Point::new(-128., -128.), Point::new(128., 128.)] {
        assert_eq!(
            tile_anchor(origin, delta, 2., true) - origin,
            Vector::new(0.5, -0.5)
        );
        assert_eq!(tile_anchor(origin, delta, 2., false), origin + delta);
    }
}

#[test]
fn half_sample_tile_split_keeps_stationary_tile_position_fixed() {
    let place = |camera: Camera, bounds: Rectangle, origin_x: i64, tile_x: i64, software: bool| {
        let ([ax, _], anchor) = run_anchor(
            [origin_x, 0],
            camera,
            Vector::ZERO,
            bounds,
            OVERSAMPLE,
            software,
        );
        anchor.x + (tile_x - ax) as f32 / OVERSAMPLE
    };
    let cases = [
        (
            Rectangle::new(Point::ORIGIN, Size::new(1024., 512.)),
            Camera {
                center: World::new(0.25, 0.25),
                zoom: 1.,
            },
            -1024,
        ),
        // Fractional zoom + offset: old software origin division rounded -699 / 2.5
        // down by one half-sample, jumping the stationary x=0 tile from 399.5 to 400.0.
        (
            Rectangle::new(Point::ORIGIN, Size::new(800., 512.)),
            Camera {
                center: World::new(0.2, 0.),
                zoom: 1.25,
            },
            -699,
        ),
    ];
    for (bounds, camera, split_x) in cases {
        for software in [false, true] {
            assert_eq!(
                place(camera, bounds, split_x, 0, software),
                place(camera, bounds, 0, 0, software),
                "Splitting off a tile at raster x={split_x} must not shift a stationary tile at x=0 (software={software})"
            );
        }
    }
}

#[test]
fn gpu_tile_grid_snaps_tile_seams_to_integer_logical_pixels() {
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(960., 420.));
    for zoom in [1., 1.25] {
        let scale = zoom * OVERSAMPLE;
        for shift in [0., 0.25, 0.5, 0.75] {
            let camera = Camera {
                center: World::new(85. + shift, 1.35),
                zoom,
            };
            // Odd first-tile bounds and different cell origins must all place
            // TILE-aligned seams on the same integer logical pixel grid.
            let ([ax_a, ay_a], anchor_a) =
                run_anchor([-77, -77], camera, Vector::ZERO, bounds, OVERSAMPLE, false);
            let ([ax_b, ay_b], anchor_b) =
                run_anchor([512, 0], camera, Vector::ZERO, bounds, OVERSAMPLE, false);
            let seam_a =
                anchor_a + Vector::new((512 - ax_a) as f32 / OVERSAMPLE, -ay_a as f32 / OVERSAMPLE);
            let seam_b =
                anchor_b + Vector::new((512 - ax_b) as f32 / OVERSAMPLE, -ay_b as f32 / OVERSAMPLE);
            assert_eq!(seam_a, seam_b, "zoom={zoom} shift={shift}");
            assert_eq!(
                seam_a.x.fract(),
                0.,
                "x seam must be integer at zoom={zoom} shift={shift}: {seam_a:?}"
            );
            assert_eq!(
                seam_a.y.fract(),
                0.,
                "y seam must be integer at zoom={zoom} shift={shift}: {seam_a:?}"
            );

            // Rigidly translated drag tiles must agree with full-redraw tiles
            // at every integer screen displacement.
            for (dx, dy) in [(16., 8.), (360., 8.), (28., 8.)] {
                let delta = Vector::new(dx * zoom, dy * zoom);
                let shifted_x = (dx * scale).round() as i64;
                let shifted_y = (dy * scale).round() as i64;
                let ([ax_drag, ay_drag], anchor_drag) =
                    run_anchor([-77, -77], camera, delta, bounds, OVERSAMPLE, false);
                let ([ax_full, ay_full], anchor_full) = run_anchor(
                    [-77 + shifted_x, -77 + shifted_y],
                    camera,
                    Vector::ZERO,
                    bounds,
                    OVERSAMPLE,
                    false,
                );
                let drag_pos = anchor_drag
                    + Vector::new(
                        (-77 - ax_drag) as f32 / OVERSAMPLE,
                        (-77 - ay_drag) as f32 / OVERSAMPLE,
                    );
                let full_pos = anchor_full
                    + Vector::new(
                        (-77 + shifted_x - ax_full) as f32 / OVERSAMPLE,
                        (-77 + shifted_y - ay_full) as f32 / OVERSAMPLE,
                    );
                assert_eq!(
                    drag_pos, full_pos,
                    "zoom={zoom} shift={shift} dx={dx} dy={dy}"
                );
            }
        }
    }
}

#[test]
fn gpu_half_pixel_drag_anchor_matches_full_redraw_with_drag_origin() {
    // Reproduces rigid_partial_orbital_drag_matches_whole_preview_and_reuses_tiles
    // with dx=12.5, zoom=1.25, width=800, center.x=60: the shifted camera's world
    // origin lands at x=337.5, so omitting drag_origin snaps it to 338.0 (+0.5px).
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800., 500.));
    let camera = Camera {
        center: World::new(60., 0.),
        zoom: 1.25,
    };
    let dx_px = 12.5_f32;
    let dx_world = dx_px / camera.zoom;
    let shifted_camera = Camera {
        center: camera.center.offset(-dx_world, 0.),
        ..camera
    };
    assert_eq!(camera.screen(World::default(), bounds).x, 325.);
    assert_eq!(shifted_camera.screen(World::default(), bounds).x, 337.5);

    let scale = camera.zoom * OVERSAMPLE;
    let shifted_x = (dx_world * scale).round() as i64;
    assert_eq!(shifted_x, 25);

    let ([ax_drag, ay_drag], anchor_drag) = run_anchor(
        [-77, -77],
        camera,
        Vector::new(dx_px, 0.),
        bounds,
        OVERSAMPLE,
        false,
    );
    let ([ax_full, ay_full], anchor_full) = run_anchor(
        [-77 + shifted_x, -77],
        camera,
        Vector::ZERO,
        bounds,
        OVERSAMPLE,
        false,
    );
    let drag_pos = anchor_drag
        + Vector::new(
            (-77 - ax_drag) as f32 / OVERSAMPLE,
            (-77 - ay_drag) as f32 / OVERSAMPLE,
        );
    let full_pos = anchor_full
        + Vector::new(
            (-77 + shifted_x - ax_full) as f32 / OVERSAMPLE,
            (-77 - ay_full) as f32 / OVERSAMPLE,
        );
    assert_eq!(drag_pos, full_pos);

    // Without drag_origin, snapping the shifted camera shifts the tile by +0.5px.
    let ([ax_missing, ay_missing], anchor_missing) = run_anchor(
        [-77, -77],
        shifted_camera,
        Vector::ZERO,
        bounds,
        OVERSAMPLE,
        false,
    );
    let missing_origin_pos = anchor_missing
        + Vector::new(
            (-77 - ax_missing) as f32 / OVERSAMPLE,
            (-77 - ay_missing) as f32 / OVERSAMPLE,
        );
    assert_eq!(missing_origin_pos.x - full_pos.x, 0.5);
}

#[test]
fn surface_tiles_match_when_translated_across_origin() {
    use reshiki::graphics::PathCommand;
    use reshiki::scene::{Outline, SurfaceFill, SurfaceGroup, SurfaceStroke};

    let build = |dx: f32, dy: f32| {
        let p = |x: f32, y: f32| World::new(x + dx, y + dy);
        let region = vec![
            PathCommand::Move(p(-6.005, -5.005)),
            PathCommand::Cubic(p(-2.345, -7.125), p(4.655, -3.455), p(7.005, -0.005)),
            PathCommand::Cubic(p(5.125, 4.345), p(-3.875, 5.125), p(-6.005, -5.005)),
            PathCommand::Close,
        ];
        let tone = vec![
            PathCommand::Move(p(-4.125, -3.005)),
            PathCommand::Line(p(4.375, -1.005)),
            PathCommand::Line(p(2.125, 3.005)),
            PathCommand::Close,
        ];
        let stroke = vec![
            PathCommand::Move(p(-6.005, -5.005)),
            PathCommand::Cubic(p(-2.345, -7.125), p(4.655, -3.455), p(7.005, -0.005)),
        ];
        vec![Primitive::Surface {
            groups: vec![SurfaceGroup {
                alpha: 0.9,
                fills: vec![SurfaceFill {
                    region,
                    color: [90, 140, 200],
                    tones: vec![(tone, [180, 120, 110])],
                    phase: None,
                }],
                strokes: vec![SurfaceStroke {
                    paths: stroke,
                    outline: Outline {
                        color: [40, 50, 70],
                        alpha: 1.,
                        width: 0.8,
                    },
                    phase: None,
                }],
            }],
        }]
    };
    let origin = World::new(-12., -12.);
    for scale in [2., 2.5] {
        let side = (24. * scale) as u32;
        let base = pixels(&build(0., 0.), origin, scale, side, side).unwrap();
        assert!(base.as_chunks::<4>().0.iter().any(|p| p[3] > 0));
        for (dx, dy) in [(16., 8.), (28., 8.), (360., 8.)] {
            let moved = pixels(&build(dx, dy), origin.offset(dx, dy), scale, side, side).unwrap();
            assert_eq!(
                base, moved,
                "surface tile pixels changed at scale={scale} dx={dx} dy={dy}"
            );
        }
    }
}

#[test]
fn moving_a_mapped_cube_across_a_tile_boundary_preserves_every_sample() {
    let doc = crate::canvas::performance::placed_cube_figure();
    let ids = doc.models[0].linked_ids(&doc);
    let bounds = Rectangle::with_size(Size::new(1400., 500.));
    for zoom in [1., 1.25] {
        let samples = |doc: &Document| {
            let scene = scene::primitives(doc);
            // A mapped field and both panels have distinct origins. Render
            // each contiguous run with the same atoms and bonds as the GPU.
            scene
                .chunk_by(|a, b| is_model(a) == is_model(b))
                .filter(|run| is_model(&run[0]))
                .map(|run| {
                    let tiles = plan(
                        run,
                        Camera {
                            zoom,
                            ..Default::default()
                        },
                        bounds,
                    );
                    assert_eq!(tiles.len(), 1);
                    let [x, y, right, bottom] = tiles[0].rect;
                    let scale = zoom * OVERSAMPLE;
                    pixels(
                        run,
                        World::new(x as f32 / scale, y as f32 / scale),
                        scale,
                        (right - x) as u32,
                        (bottom - y) as u32,
                    )
                    .unwrap()
                })
                .collect::<Vec<_>>()
        };
        let original = samples(&doc);
        assert_eq!(original.len(), 3);
        assert!(
            original
                .iter()
                .all(|image| image.as_chunks::<4>().0.iter().any(|p| p[3] != 0))
        );
        for dx in [16., 360., 28.] {
            let mut moved = doc.clone();
            reshiki::models3d::translate(&mut moved, &ids, World::new(dx, 8.));
            assert!(original == samples(&moved), "dx={dx}, zoom={zoom}");
            // Fitted contours are cached per thread. A fresh renderer must
            // reproduce the moved field and both panels without that cache.
            let fresh = std::thread::scope(|scope| scope.spawn(|| samples(&moved)).join().unwrap());
            assert!(original == fresh, "fresh fit, dx={dx}, zoom={zoom}");
        }
    }
}

#[test]
fn surface_tile_keeps_paint_order_and_the_upload_budget() {
    let first = Tile {
        key: 1,
        rect: [0, 0, TILE, 128],
        parts: vec![(0, None), (1, Some(1)), (2, None)],
    };
    let second = Tile {
        key: 2,
        rect: [TILE, 0, 2 * TILE, 128],
        parts: vec![(1, Some(0)), (2, None), (3, None)],
    };
    let merged = surface_tile(&[first.clone(), second.clone()]).unwrap();
    assert_eq!(merged.rect, [0, 0, 2 * TILE, 128]);
    assert_eq!(
        merged.parts,
        [(0, None), (1, Some(0)), (1, Some(1)), (2, None), (3, None)]
    );
    let too_large = Tile {
        rect: [TILE, 0, 2 * TILE, TILE],
        ..second
    };
    assert!(surface_tile(&[first, too_large]).is_none());
}

#[test]
fn path_motion_only_merges_orbital_tiles_while_turning_the_picture() {
    begin(&Document::default());
    for turning in [true, false] {
        coarse(turning, || {
            assert_eq!(SAMPLES.get(), TURNING);
            assert_eq!(ROTATING.get(), turning);
        });
        assert_eq!(SAMPLES.get(), OVERSAMPLE);
        assert!(!ROTATING.get());
    }
    end();
}

#[test]
fn turning_an_orbital_diagram_uses_the_coarse_tile_grid_until_release() {
    use crate::canvas::{State, Tool, performance::placed_figures, tests::chain_canvas};

    let doc = placed_figures();
    let scene = scene::primitives(&doc);
    let surface = scene
        .iter()
        .find(|p| matches!(p, Primitive::Surface { .. }))
        .unwrap();
    let run = std::slice::from_ref(surface);
    let (lo, hi) = scene::bounds(run);
    let picture = World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
    let mut canvas = chain_canvas(&doc, reshiki::chains::ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.camera.center = picture;
    let bounds = Rectangle::with_size(Size::new(400., 300.));
    let mut state = State::default();
    let _ = canvas
        .press_mo_picture(&mut state, picture, bounds.center())
        .unwrap();
    state.cursor = Some(bounds.center() + Vector::new(24., 0.));
    let preview = canvas.model_preview_document(&state, bounds);
    assert!(preview.models.iter().all(|model| !model.turning));

    let mut prepared = PreparedRun::new(run);
    for (drawing, samples) in [(&doc, OVERSAMPLE), (&preview, TURNING), (&doc, OVERSAMPLE)] {
        begin(drawing);
        let tiles = prepared.plan(canvas.camera, bounds, doc.canvas_theme, SAMPLES.get());
        assert!(!tiles.is_empty());
        assert_eq!(
            prepared.plan.as_ref().unwrap().0.scale,
            (canvas.camera.zoom * samples).to_bits()
        );
        assert_eq!(ROTATING.get(), samples == TURNING);
        end();
        assert_eq!(SAMPLES.get(), OVERSAMPLE);
        assert!(!ROTATING.get());
    }

    // The detached diagram has its own pictures. Its resting surface stays
    // on the fine grid even though another diagram is actively turning.
    let unchanged = scene::primitives(&preview);
    let sibling = scene
        .iter()
        .find(|p| matches!(p, Primitive::Surface { .. }) && *p != surface && unchanged.contains(p))
        .unwrap();
    let (lo, hi) = scene::bounds(std::slice::from_ref(sibling));
    canvas.camera.center = lo.lerp(hi, 0.5);
    let mut sibling = PreparedRun::new(std::slice::from_ref(sibling));
    let fine = sibling.plan(canvas.camera, bounds, doc.canvas_theme, OVERSAMPLE);
    assert!(!fine.is_empty());
    warm_tiles(&fine);
    begin(&preview);
    let mut grids = Vec::new();
    sibling.grids(
        canvas.camera,
        bounds,
        doc.canvas_theme,
        |tiles, samples, _| {
            grids.push((tiles.to_vec(), samples));
        },
    );
    assert_eq!(grids, [(fine.to_vec(), OVERSAMPLE)]);
    end();
}

// Grid choice depends only on a matching content key. The headless test
// below also checks the actual handles and the pixels they produce.
fn warm_tiles(tiles: &[Tile]) {
    TILES.with_borrow_mut(|cache| {
        *cache = Cache::default();
        for tile in tiles {
            cache.get(tile.key, 0, [1, 1], || Some(vec![0; 4])).unwrap();
        }
    });
}

fn sample_grids(
    run: &[Primitive],
    camera: Camera,
    bounds: Rectangle,
    theme: reshiki::canvas_theme::CanvasTheme,
) -> Vec<(Vec<Tile>, f32)> {
    let mut grids = Vec::new();
    PreparedRun::new(run).grids(camera, bounds, theme, |tiles, samples, _| {
        grids.push((tiles.to_vec(), samples));
    });
    grids
}

#[test]
fn native_table_tiles_share_export_clips_wrapped_fonts_and_canvas_colors() {
    use reshiki::{
        canvas_theme::CanvasTheme,
        document::Annotation,
        graphics::{
            Graphic, GraphicKind,
            table::{Cell, Table},
        },
        palette::Color,
        typography::{TextFormat, TextSpan, TextStyle},
    };
    for theme in CanvasTheme::ALL {
        let mut doc = Document {
            canvas_theme: theme,
            ..Document::default()
        };
        let text = "wrapped table text preserves every hidden word";
        doc.annotations.push(Annotation {
            background: None,
            id: 1,
            position: World::new(5., 5.),
            text: text.into(),
            format: TextFormat {
                spans: vec![TextSpan {
                    start: 0,
                    end: 7,
                    style: TextStyle {
                        color: Color::Custom([210, 10, 60]),
                        ..Default::default()
                    },
                }],
                ..Default::default()
            },
            angle: 0.,
        });
        let mut g = Graphic::dragged(
            2,
            GraphicKind::Rectangle,
            World::default(),
            World::new(100., 65.),
            Default::default(),
            Default::default(),
            false,
        );
        g.kind = GraphicKind::Table;
        g.table = Some(Box::new(Table {
            cells: vec![Cell {
                id: 1,
                lo: World::default(),
                hi: World::new(1., 1.),
                members: vec![1],
                borders: vec![],
            }],
        }));
        doc.graphics.push(g);
        doc.validate().unwrap();
        let scene = scene::primitives(&doc);
        assert!(
            scene.iter().all(is_model),
            "Native cell groups must take the shared SVG tile path"
        );
        let bounds = scene::bounds(&scene);
        let (width, height) = (
            (bounds.1.x - bounds.0.x).ceil() as u32,
            (bounds.1.y - bounds.0.y).ceil() as u32,
        );
        let actual = pixels_on(&scene, bounds.0, 1., width, height, theme).unwrap();
        let exported = registered_svg(&scene::svg(&doc), bounds);
        let tree = reshiki::export::parse_svg(exported).unwrap();
        let mut expected = resvg::tiny_skia::Pixmap::new(width, height).unwrap();
        resvg::render(&tree, Default::default(), &mut expected.as_mut());
        assert!(
            actual.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
            "Wrapped font glyphs disappeared"
        );
        assert!(
            worst_difference(&actual, &expected) <= 1,
            "Cell canvas and export pixels differ on {theme:?}"
        );
        let camera = Camera {
            zoom: 1.,
            ..Camera::default()
        };
        let viewport = Rectangle::with_size(Size::new(300., 300.));
        let light = plan_on(&scene, camera, viewport, CanvasTheme::Light);
        let dark = plan_on(&scene, camera, viewport, CanvasTheme::Dark);
        assert_eq!(light.len(), dark.len());
        assert!(
            light.iter().zip(dark).all(|(a, b)| a.key != b.key),
            "Theme changes must invalidate native cell tiles"
        );
    }
}

/// Ethanol at `x`, shown only as a 3D model.
fn add_ethanol(doc: &mut Document, x: f32) {
    let c1 = doc.add_atom("C", World::new(x, 0.));
    let c2 = doc.add_atom("C", World::new(x + 36., -21.));
    let o = doc.add_atom("O", World::new(x + 72., 0.));
    doc.add_bond(c1, c2, 1, "plain");
    doc.add_bond(c2, o, 1, "plain");
    let atoms = [
        (c1, [-1.2, -0.2, 0.1]),
        (c2, [0.1, 0.5, -0.1]),
        (o, [1.2, -0.3, 0.2]),
    ]
    .map(|(id, xyz)| Placed { id, xyz })
    .to_vec();
    doc.models
        .push(Model3d::new(doc, atoms, vec![], ForceField::Mmff94s));
    set_display(doc, doc.models.len() - 1, Display::ThreeD);
}

/// Ethanol shown only as a 3D model, in `style`.
fn model(style: Style) -> Document {
    let mut doc = Document::default();
    add_ethanol(&mut doc, 0.);
    doc.models[0].style = style;
    doc
}

/// Keep the actual exported viewBox and paint body, while registering its
/// physical viewport in world units for pixel comparison. Independent f32 pt
/// conversions and xMidYMid meet can otherwise move an antialias sample.
fn registered_svg(svg: &str, (lo, hi): (World, World)) -> String {
    let xml = roxmltree::Document::parse(svg).unwrap();
    let root = xml.root_element();
    let view_box: Vec<_> = root
        .attribute("viewBox")
        .unwrap()
        .split_whitespace()
        .collect();
    assert_eq!(view_box.len(), 4);
    assert_eq!(
        view_box
            .iter()
            .map(|value| value.parse::<f32>().unwrap())
            .collect::<Vec<_>>(),
        [lo.x, lo.y, hi.x - lo.x, hi.y - lo.y],
        "The export viewBox must match the canvas bounds"
    );
    let mut replacements = vec![];
    for (attribute, extent) in [("width", view_box[2]), ("height", view_box[3])] {
        let attribute = root.attribute_node(attribute).unwrap();
        let physical: f32 = attribute
            .value()
            .strip_suffix("pt")
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(
            physical,
            extent.parse::<f32>().unwrap() * reshiki::style::DEFAULT.points_per_world(),
            "The original export must retain both physical dimensions"
        );
        replacements.push((attribute.range_value(), extent));
    }
    replacements.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut normalized = svg.to_string();
    for (range, extent) in replacements {
        normalized.replace_range(range, extent);
    }
    normalized
}

fn render_export(
    svg: &str,
    bounds: (World, World),
    scale: f32,
    width: u32,
    height: u32,
) -> resvg::tiny_skia::Pixmap {
    let tree =
        resvg::usvg::Tree::from_str(&registered_svg(svg, bounds), &Default::default()).unwrap();
    let mut image = resvg::tiny_skia::Pixmap::new(width, height).unwrap();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut image.as_mut(),
    );
    image
}

fn worst_difference(canvas: &[u8], export: &resvg::tiny_skia::Pixmap) -> u8 {
    canvas
        .chunks(4)
        .zip(export.pixels())
        .flat_map(|(a, b)| {
            let b = b.demultiply();
            a.iter()
                .zip([b.red(), b.green(), b.blue(), b.alpha()])
                .map(|(a, b)| a.abs_diff(b))
                .collect::<Vec<_>>()
        })
        .max()
        .unwrap()
}

#[test]
fn pixel_registration_preserves_export_paint_and_detects_a_real_displacement() {
    let doc = model(Style::Stick);
    let svg = scene::svg(&doc);
    let run = scene::primitives(&doc);
    let (lo, hi) = scene::bounds(&run);
    let start = svg.find('>').unwrap() + 1;
    let end = svg.rfind("</svg>").unwrap();
    let normalized = registered_svg(&svg, (lo, hi));
    assert_eq!(
        &normalized[normalized.find('>').unwrap() + 1..],
        &svg[start..]
    );
    let displaced = format!(
        "{}<g transform=\"translate(1 0)\">{}</g>{}",
        &svg[..start],
        &svg[start..end],
        &svg[end..]
    );
    let scale = 4. * OVERSAMPLE;
    let (width, height) = (
        ((hi.x - lo.x) * scale).ceil() as u32,
        ((hi.y - lo.y) * scale).ceil() as u32,
    );
    let canvas = pixels(&run, lo, scale, width, height).unwrap();
    assert!(
        worst_difference(
            &canvas,
            &render_export(&displaced, (lo, hi), scale, width, height)
        ) > 6,
        "Viewport registration must not hide a visible paint/position error"
    );
}

#[test]
#[should_panic(expected = "The export viewBox must match the canvas bounds")]
fn pixel_registration_rejects_coupled_viewbox_and_physical_width_changes() {
    let doc = model(Style::Stick);
    let svg = scene::svg(&doc);
    let (lo, hi) = scene::bounds(&scene::primitives(&doc));
    let xml = roxmltree::Document::parse(&svg).unwrap();
    let root = xml.root_element();
    let width = hi.x - lo.x + 1.;
    let mut replacements = [
        (
            root.attribute_node("viewBox").unwrap().range_value(),
            format!("{} {} {width} {}", lo.x, lo.y, hi.y - lo.y),
        ),
        (
            root.attribute_node("width").unwrap().range_value(),
            format!("{}pt", width * reshiki::style::DEFAULT.points_per_world()),
        ),
    ];
    replacements.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    let mut inflated = svg.clone();
    for (range, value) in replacements {
        inflated.replace_range(range, &value);
    }
    let _ = registered_svg(&inflated, (lo, hi));
}

/// The canvas image of a model is the figure export's rendering of it, and
/// smooth at 400%: no banding rings inside the balls.
#[test]
fn model_images_match_figure_export_and_are_smooth() {
    for style in Style::ALL {
        let doc = model(style);
        let run = scene::primitives(&doc);
        assert!(run.iter().all(is_model), "{style:?}");
        let (lo, hi) = scene::bounds(&run);
        let scale = 4. * OVERSAMPLE;
        let (width, height) = (
            ((hi.x - lo.x) * scale).ceil() as u32,
            ((hi.y - lo.y) * scale).ceil() as u32,
        );
        let canvas = pixels(&run, lo, scale, width, height).unwrap();

        let export = render_export(&scene::svg(&doc), (lo, hi), scale, width, height);
        let worst = worst_difference(&canvas, &export);
        // Anti-aliased edges may round differently under the two transforms.
        assert!(
            worst <= 6,
            "{style:?}: canvas differs from export by {worst}"
        );

        // Across the front ball's middle row, neighbouring pixels differ by
        // at most a few levels: the gradient is continuous. A ball meeting
        // others has its seams across it instead.
        let front = run.iter().rev().find_map(|p| match p {
            Primitive::Sphere {
                center,
                radius,
                contact: None,
                ..
            } => Some((center, radius)),
            _ => None,
        });
        if let Some((center, radius)) = front {
            let y = ((center.y - lo.y) * scale) as u32;
            let (from, to) = (
                ((center.x - radius * 0.85 - lo.x) * scale) as u32,
                ((center.x + radius * 0.85 - lo.x) * scale) as u32,
            );
            let row = |x: u32| &canvas[((y * width + x) * 4) as usize..][..3];
            for x in from..to {
                let step = row(x)
                    .iter()
                    .zip(row(x + 1))
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                assert!(step <= 4, "{style:?}: step {step} at {x}");
            }
        }
    }
}

#[tokio::test]
#[ignore = "Opt-in native renderer and export comparison for 3D atom labels"]
async fn models3d_labels_keep_native_and_export_paint_order() {
    use iced::advanced::Renderer as _;
    use iced::advanced::graphics::geometry::Renderer as _;
    use iced::advanced::renderer::Headless;
    use reshiki::models3d::Labels;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let bounds = Rectangle::with_size(Size::new(640., 400.));
    for style in Style::ALL {
        let mut doc = model(style);
        let (lo, hi) = reshiki::models3d::frame(&doc, &doc.models[0]).unwrap();
        let camera = Camera {
            center: lo.lerp(hi, 0.5),
            zoom: 2.,
        };
        let mut previous = None;
        for labels in Labels::ALL {
            doc.models[0].labels = labels;
            let run = scene::primitives(&doc);
            renderer.reset(bounds);
            let mut frame = layered::Frame::new(&renderer, bounds.size());
            frame.fill_rectangle(Point::ORIGIN, bounds.size(), iced::Color::WHITE);
            crate::canvas::render::draw_primitives(&mut frame, &run, camera, bounds, 0.);
            for geometry in frame.finish() {
                renderer.draw_geometry(geometry);
            }
            let native =
                Headless::screenshot(&mut renderer, Size::new(1280, 800), 2., iced::Color::WHITE);
            if let Some(previous) = previous {
                assert_ne!(native, previous, "{style:?} {labels:?}");
            }
            previous = Some(native.clone());
            let lo = camera.world(Point::ORIGIN, bounds);
            let hi = camera.world(Point::new(bounds.width, bounds.height), bounds);
            let svg = scene::svg_part(&run, lo, hi);
            let tree = reshiki::export::parse_svg(svg).unwrap();
            let mut export = resvg::tiny_skia::Pixmap::new(1280, 800).unwrap();
            export.fill(resvg::tiny_skia::Color::WHITE);
            resvg::render(
                &tree,
                resvg::tiny_skia::Transform::from_scale(4., 4.),
                &mut export.as_mut(),
            );
            let difference: u64 = native
                .iter()
                .zip(export.data())
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            let mean = difference as f64 / native.len() as f64;
            assert!(
                mean < 1.5,
                "{style:?} {labels:?}: average channel difference {mean}"
            );
        }
    }
}

/// A model zoomed in far enough for a multi-megabyte image appears in the
/// first frame, not after iced's background upload, and is drawn whole.
#[tokio::test]
#[ignore = "Opt-in real renderer 3D model image check"]
async fn a_zoomed_model_appears_in_its_first_frame() {
    use iced::advanced::Renderer as _;
    use iced::advanced::graphics::geometry::Renderer as _;
    use iced::advanced::renderer::Headless;
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let doc = model(Style::SpaceFilling);
    let (lo, hi) = reshiki::models3d::frame(&doc, &doc.models[0]).unwrap();
    let bounds = Rectangle::with_size(Size::new(640., 400.));
    let camera = Camera {
        center: World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.),
        zoom: 6.,
    };
    let mut render = || {
        renderer.reset(bounds);
        let mut frame = layered::Frame::new(&renderer, bounds.size());
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), iced::Color::WHITE);
        crate::canvas::render::draw_primitives(
            &mut frame,
            &scene::primitives(&doc),
            camera,
            bounds,
            0.,
        );
        for geometry in frame.finish() {
            renderer.draw_geometry(geometry);
        }
        Headless::screenshot(&mut renderer, Size::new(1280, 800), 2., iced::Color::WHITE)
    };
    let cold = render();
    assert!(
        cold.chunks(4).any(|p| p[0] < 200),
        "the model is drawn in the first frame"
    );
    assert_eq!(cold, render(), "cold and warm frames match");
}

/// Tiles sit on a grid fixed to the drawing: a pan reuses the tiles still in
/// view, the gap between two models has none, and editing one model leaves
/// the other's tiles cached.
#[test]
fn tiles_survive_a_pan_and_another_models_edit() {
    let mut doc = Document::default();
    add_ethanol(&mut doc, 0.);
    add_ethanol(&mut doc, 600.);
    let bounds = Rectangle::with_size(Size::new(1600., 900.));
    let camera = Camera {
        center: World::new(300., 0.),
        zoom: 1.5,
    };
    let keys = |doc: &Document, camera| -> HashMap<_, _> {
        plan(&scene::primitives(doc), camera, bounds)
            .into_iter()
            .map(|tile| (tile.rect, tile.key))
            .collect()
    };
    let before = keys(&doc, camera);
    let panned = Camera {
        center: World::new(313.7, 5.3),
        ..camera
    };
    assert_eq!(keys(&doc, panned), before);
    let middle = (300. * camera.zoom * OVERSAMPLE) as i64;
    assert!(
        before.keys().all(|r| r[2] < middle || r[0] > middle),
        "no tile spans the gap: {before:?}"
    );

    doc.models[1].rotation = [0., 0., 1., 0.];
    let edited = keys(&doc, camera);
    let left = |keys: &HashMap<[i64; 4], u64>| -> Vec<_> {
        let mut left: Vec<_> = keys.iter().filter(|(r, _)| r[2] < middle).collect();
        left.sort();
        left.into_iter().map(|(r, k)| (*r, *k)).collect()
    };
    assert!(!left(&before).is_empty());
    assert_eq!(left(&edited), left(&before));
    assert_ne!(edited, before);
}

#[test]
fn turning_or_morphing_one_model_reuses_the_other_models_tiles_in_the_same_run() {
    let mut doc = model(Style::Stick);
    add_ethanol(&mut doc, 600.);
    let bounds = Rectangle::with_size(Size::new(1600., 900.));
    let camera = Camera {
        center: World::new(300., 0.),
        zoom: 1.5,
    };
    let rest = scene::primitives(&doc);
    assert!(rest.iter().all(is_model));
    let fine = plan(&rest, camera, bounds);
    for turning in [true, false] {
        let mut preview = doc.clone();
        let active = &mut preview.models[1];
        if turning {
            active.turning = true;
            active.rotation = reshiki::models3d::turn(active.rotation, 30., 11., false);
        } else {
            active.morph = Some(0.6);
        }
        let mut run = scene::primitives(&preview);
        // The last visible coarse cell extends past the last fine cell.
        // Keep the full contents of that cell for a subsequent pan.
        let edge = (run.len(), None);
        run.push(Primitive::Wire {
            from: World::new(900., 20.),
            to: World::new(940., 30.),
            width: 2.,
            color: [40; 3],
            dash: 0.,
        });
        assert!(
            !plan(&run, camera, bounds)
                .iter()
                .any(|t| t.parts.contains(&edge))
        );
        warm_tiles(&fine);
        begin(&preview);
        let grids = sample_grids(&run, camera, bounds, doc.canvas_theme);
        let left: Vec<_> = fine.iter().filter(|t| t.rect[2] < 900).cloned().collect();
        let right: Vec<_> = plan(&run, camera, bounds)
            .into_iter()
            .filter(|t| t.rect[0] > 450)
            .collect();
        assert!(!left.is_empty() && right.iter().any(|t| t.parts.contains(&edge)));
        assert_eq!(grids, [(left, OVERSAMPLE), (right, TURNING)]);
        end();
    }
}

#[test]
fn panned_image_tiles_share_exact_edges_including_the_last_partial_tile() {
    // The first pose straddled a DX12 pixel boundary. In the second,
    // subtracting two ideal edges and adding back the start rounds down.
    for (origin, ratio) in [(-10.737_85, 0.538_567_6), (-52.817_463, 0.534_803_3)] {
        let spans = image_tile_spans(15..1847, 1847, origin, ratio).collect::<Vec<_>>();
        assert_eq!(spans.len(), 4);
        assert_eq!(spans[0].2, origin);
        for pair in spans.windows(2) {
            let (_, end, start, width) = pair[0];
            assert_eq!(end, pair[1].0);
            assert_eq!(start + width, pair[1].2);
        }
        let (lo, hi, start, width) = spans[3];
        assert_eq!((lo, hi), (1536, 1847));
        assert!((start + width - (origin + 1847. * ratio)).abs() < 0.0001);
    }
    let clipped = image_tile_spans(830..1310, 2048, -400., 0.5).collect::<Vec<_>>();
    assert_eq!(
        clipped,
        [(512, 1024, -144., 256.), (1024, 1536, 112., 256.)]
    );
}

#[tokio::test]
#[ignore = "Requires a headless WGPU adapter"]
async fn wgpu_keeps_shared_tile_edges_filled_and_clips_rotated_images() {
    use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};

    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("wgpu"))
            .await
            .expect("Headless WGPU renderer");
    let bounds = Rectangle::with_size(Size::new(960., 700.));
    let side = 512. * 0.502_381_9;
    let tiles: [_; 4] =
        std::array::from_fn(|_| Handle::from_rgba(512, 512, [0, 0, 0, 255].repeat(512 * 512)));
    let mut check = |origin_y: f32, order: [usize; 4]| {
        renderer.reset(bounds);
        let mut frame = canvas::Frame::new(&renderer, bounds.size());
        for (cell, tile) in order.into_iter().enumerate() {
            let x = 159.167_51 + (cell % 2) as f32 * side;
            let y = origin_y + (cell / 2) as f32 * side;
            frame.draw_image(
                Rectangle::new(Point::new(x, y), Size::new(side, side)),
                canvas::Image::new(tiles[tile].clone()),
            );
        }
        // A magnified single texel has opaque padding around it. Only the
        // rotated image mask can keep the diamond's corners clear.
        frame.draw_image(
            Rectangle::new(Point::new(752., 224.), Size::new(96., 96.)),
            canvas::Image::new(Handle::from_rgba(1, 1, vec![0, 0, 0, 255]))
                .rotation(std::f32::consts::FRAC_PI_4),
        );
        renderer.draw_geometry(frame.into_geometry());
        let pixels =
            Headless::screenshot(&mut renderer, Size::new(960, 700), 1., iced::Color::WHITE);
        let red = |x: usize, y: usize| pixels[4 * (y * 960 + x)];
        for y in 269..=271 {
            for x in 161..672 {
                assert_eq!(
                    red(x, y),
                    0,
                    "gap at ({x}, {y}) for y={origin_y}, {order:?}"
                );
            }
        }
        assert_eq!(red(800, 272), 0, "missing rotated image");
        assert_eq!(red(756, 228), 255, "paint outside the rotated image");
    };

    // Exchange the two rows' atlas allocations without changing the image.
    for order in [[0, 1, 2, 3], [2, 3, 0, 1]] {
        // Studio orbit where interpolated UVs can round outside a tile.
        check(13.280_636, order);
        // At a DX12 subpixel rounding boundary, reconstructing the tile
        // bounds can separate the two edges and leave row 270 uncovered.
        check(270.5 + 1.0 / 512.0 - side, order);
    }
}

#[tokio::test]
#[ignore = "Requires a headless WGPU adapter"]
async fn translated_tiles_match_one_clipped_image_at_multiple_scales() {
    use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};

    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("wgpu"))
            .await
            .expect("Headless WGPU renderer");
    // The shared corner is 426.50198 before the Canvas widget translates
    // it. Translating the origin first puts the far edge at 497.50195
    // instead of 497.50198, on opposite sides of the DX12 rounding cutoff.
    let start = 191.501_97_f32;
    let side = 235.000_02_f32;
    let edge = start + side;
    assert_ne!((start + 71.) + side, edge + 71.);
    // Translucency catches double coverage as well as gaps.
    let handle = Handle::from_rgba(512, 512, [0, 0, 0, 128].repeat(512 * 512));
    for scale in [1., 1.25, 1.5, 2.] {
        let mut render = |starts: &[f32], span| {
            renderer.reset(Rectangle::with_size(Size::new(960., 700.)));
            // Both outer edges extend beyond the Canvas clip.
            let mut frame = canvas::Frame::new(&renderer, Size::new(610., 610.));
            for &y in starts {
                for &x in starts {
                    frame.draw_image(
                        Rectangle::new(Point::new(x, y), Size::new(span, span)),
                        canvas::Image::new(handle.clone()),
                    );
                }
            }
            renderer.with_translation(Vector::new(71., 71.), |r| {
                r.draw_geometry(frame.into_geometry());
            });
            let size = Size::new((960. * scale) as u32, (700. * scale) as u32);
            Headless::screenshot(&mut renderer, size, scale, iced::Color::WHITE)
        };
        let reference = render(&[start], side * 2.);
        let tiled = render(&[start, edge], side);
        assert!(reference.as_chunks::<4>().0.iter().any(|p| p[0] < 240));
        assert!(reference == tiled, "translated tile seam at {scale}x");
    }
}

#[tokio::test]
#[ignore = "Mixed model rotation pixels and cache misses; requires a headless renderer"]
async fn turning_one_model_keeps_stationary_pixels_and_only_rasterizes_the_turn() {
    use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let mut doc = model(Style::Stick);
    add_ethanol(&mut doc, 600.);
    let bounds = Rectangle::with_size(Size::new(1024., 320.));
    let camera = Camera {
        center: World::new(300.25, 0.25),
        zoom: 1.125,
    };
    TILES.take();
    let mut render = |doc: &Document| {
        let run = scene::primitives(doc);
        renderer.reset(bounds);
        let mut frame = layered::Frame::new(&renderer, bounds.size());
        begin(doc);
        TILE_RENDERS.set(0);
        crate::canvas::render::draw_primitives(&mut frame, &run, camera, bounds, 0.);
        end();
        for geometry in frame.finish() {
            renderer.draw_geometry(geometry);
        }
        let pixels =
            Headless::screenshot(&mut renderer, Size::new(2048, 640), 2., iced::Color::WHITE);
        let left: Vec<_> = pixels
            .as_chunks::<{ 2048 * 4 }>()
            .0
            .iter()
            .flat_map(|row| row[..1024 * 4].iter().copied())
            .collect();
        (left, pixels, TILE_RENDERS.get())
    };
    let (rest, before, _) = render(&doc);
    assert!(rest.iter().any(|&v| v < 200));
    let active = &mut doc.models[1];
    active.turning = true;
    active.rotation = reshiki::models3d::turn(active.rotation, 30., 11., false);
    let (still, during, rendered) = render(&doc);
    assert!(during != before && still == rest);
    let mut only_active = doc.clone();
    only_active.models.remove(0);
    let mut active = PreparedRun::new(&reshiki::models3d::primitives(&only_active));
    let expected = active.plan(camera, bounds, doc.canvas_theme, TURNING);
    assert!(!expected.is_empty());
    assert_eq!(rendered, expected.len());
    doc.models[1].turning = false;
    let (after, _, _) = render(&doc);
    assert!(after == rest);
}

#[test]
fn a_change_at_one_end_keeps_the_entire_crossing_wire_on_one_grid() {
    let mut doc = model(Style::Wireframe);
    add_ethanol(&mut doc, 600.);
    doc.models[1].turning = true;
    let camera = Camera {
        center: World::new(360., 30.),
        zoom: 1.,
    };
    let bounds = Rectangle::with_size(Size::new(800., 100.));
    let wire = |x, y| Primitive::Wire {
        from: World::new(x, 30.),
        to: World::new(710., y),
        width: 2.,
        color: [40; 3],
        dash: 0.,
    };
    let rest = plan(&[wire(10., 30.), wire(680., 40.)], camera, bounds);
    let run = [wire(10., 30.), wire(680., 50.)];
    let changed = plan(&run, camera, bounds);
    // A miss at the right end must propagate through several untouched
    // cells of the long wire, including those beyond its immediate neighbor.
    let unchanged = changed
        .iter()
        .take_while(|tile| rest.contains(tile))
        .count();
    assert!(unchanged >= 2 && unchanged < changed.len());
    warm_tiles(&rest);
    begin(&doc);
    let grids = sample_grids(&run, camera, bounds, doc.canvas_theme);
    assert_eq!(grids, [(plan(&run, camera, bounds), TURNING)]);
    end();
}

#[test]
fn motion_reuses_equal_raster_scales_and_keeps_cold_or_evicted_runs_coarse() {
    let mut doc = model(Style::Stick);
    add_ethanol(&mut doc, 600.);
    doc.models[1].turning = true;
    let camera = Camera {
        center: World::new(200., 100.),
        zoom: 1.,
    };
    let bounds = Rectangle::with_size(Size::new(400., 200.));
    let run = [Primitive::Wire {
        from: World::new(60., 100.),
        to: World::new(340., 100.),
        width: 2.,
        color: [40; 3],
        dash: 0.,
    }];
    let fine = plan(&run, camera, bounds);
    assert!(fine.len() > 1);
    begin(&doc);
    let coarse = plan(&run, camera, bounds);
    let grids = || sample_grids(&run, camera, bounds, doc.canvas_theme);
    for cache in [&fine[..0], &fine[1..]] {
        warm_tiles(cache);
        assert_eq!(grids(), [(coarse.clone(), TURNING)]);
    }
    // At twice the zoom, a turning tile has exactly the same device pixels
    // and drawing coordinates as this resting tile.
    let previous = plan(
        &run,
        Camera { zoom: 2., ..camera },
        Rectangle::with_size(Size::new(800., 400.)),
    );
    assert_eq!(previous, fine);
    warm_tiles(&previous);
    assert_eq!(grids(), [(fine, OVERSAMPLE)]);
    end();
}

#[test]
fn the_tile_cache_keeps_to_its_budget() {
    let mut cache = Cache::default();
    let bytes = (TILE * TILE * 4) as usize;
    let count = (BUDGET / bytes + 20) as u64;
    for key in 0..count {
        let tile = cache.get(key, 0, [TILE as u32; 2], || Some(vec![0; bytes]));
        assert!(tile.is_some() && cache.bytes <= BUDGET);
        // The first tile stays in use, so it outlives the ones after it.
        let _ = cache.get(0, 0, [TILE as u32; 2], || None);
    }
    assert!(cache.tiles.contains_key(&0) && cache.tiles.contains_key(&(count - 1)));
    assert!(!cache.tiles.contains_key(&1));
}

/// An image another box draws again is that box's: forgetting the first box
/// keeps it, forgetting the second frees it.
#[test]
fn a_shared_model_image_goes_with_the_box_that_drew_it_last() {
    let (key, first, second) = (u64::MAX - 7, u64::MAX - 1, u64::MAX - 2);
    let draw = |owner| {
        MODEL_IMAGES.with_borrow_mut(|cache| cache.get(key, owner, [1, 1], || Some(vec![0; 4])))
    };
    let held = |owner| MODEL_IMAGES.with_borrow(|cache| cache.tiles.values().any(|t| t.3 == owner));
    assert!(draw(first).is_some() && draw(second).is_some());
    forget_model_images(first);
    assert!(held(second), "the second box still shows it");
    forget_model_images(second);
    assert!(MODEL_IMAGES.with_borrow(|cache| !cache.tiles.contains_key(&key)));
}

/// Tiles render only the primitives reaching them, yet each matches the
/// whole model rendered over it, and no ink lies outside them.
#[test]
fn tiles_together_match_the_whole_model() {
    for style in Style::ALL {
        let doc = model(style);
        let run = scene::primitives(&doc);
        let (lo, hi) = scene::bounds(&run);
        let camera = Camera {
            center: World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.),
            zoom: 6.,
        };
        let tiles = plan(&run, camera, Rectangle::with_size(Size::new(2000., 2000.)));
        assert!(tiles.len() > 4, "{style:?}");
        let scale = camera.zoom * OVERSAMPLE;
        let world = |x: i64, y: i64| World::new(x as f32 / scale, y as f32 / scale);
        for tile in &tiles {
            let [x0, y0, x1, y1] = tile.rect;
            let part = primitives(&run, &tile.parts);
            let size = ((x1 - x0) as u32, (y1 - y0) as u32);
            let image = pixels(&part, world(x0, y0), scale, size.0, size.1).unwrap();
            let whole = pixels(&run, world(x0, y0), scale, size.0, size.1).unwrap();
            assert_eq!(image, whole, "{style:?} {:?}", tile.rect);
        }
        // Every inked pixel of the model lies in some tile.
        let (x, y) = (
            (lo.x * scale).floor() as i64 - 4,
            (lo.y * scale).floor() as i64 - 4,
        );
        let (w, h) = (
            ((hi.x - lo.x) * scale) as u32 + 8,
            ((hi.y - lo.y) * scale) as u32 + 8,
        );
        let whole = pixels(&run, world(x, y), scale, w, h).unwrap();
        for (i, pixel) in whole.chunks(4).enumerate() {
            let (px, py) = (x + (i as u32 % w) as i64, y + (i as u32 / w) as i64);
            assert!(
                pixel[3] == 0
                    || tiles.iter().any(|t| {
                        let [x0, y0, x1, y1] = t.rect;
                        (x0..x1).contains(&px) && (y0..y1).contains(&py)
                    }),
                "{style:?}: ink outside the tiles at {px},{py}"
            );
        }
    }
}

/// A tile's contour holds exactly the bond outlines reaching it, as one
/// stroke: flat sticks draw every outline in one contour, and no tile copies
/// them all.
#[test]
fn a_tile_contour_holds_only_the_outlines_reaching_it() {
    let doc = model(Style::Stick);
    let run = scene::primitives(&doc);
    let (index, all) = run
        .iter()
        .enumerate()
        .find_map(|(i, p)| contour(p).map(|polygons| (i, polygons.to_vec())))
        .expect("flat sticks draw a contour");
    let (lo, hi) = scene::bounds(&run);
    let camera = Camera {
        center: World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.),
        zoom: 6.,
    };
    let scale = camera.zoom * OVERSAMPLE;
    let tiles = plan(&run, camera, Rectangle::with_size(Size::new(2000., 2000.)));
    let mut fewer = false;
    for tile in &tiles {
        let [x0, y0, x1, y1] = tile.rect.map(|v| v as f32);
        let contours: Vec<_> = primitives(&run, &tile.parts)
            .into_iter()
            .filter(|p| contour(p).is_some())
            .collect();
        assert!(contours.len() <= 1, "one stroke per tile: {:?}", tile.rect);
        let kept = contours.first().and_then(contour).unwrap_or_default();
        for (j, polygon) in all.iter().enumerate() {
            let (lo, hi) = scene::bounds(&[keep_polygons(&run[index], &[j])]);
            let reaches = ((lo.x - MARGIN) * scale).floor() < x1
                && ((hi.x + MARGIN) * scale).ceil() + 1. > x0
                && ((lo.y - MARGIN) * scale).floor() < y1
                && ((hi.y + MARGIN) * scale).ceil() + 1. > y0;
            assert_eq!(
                kept.contains(polygon),
                reaches,
                "{:?} polygon {j}",
                tile.rect
            );
        }
        fewer |= !kept.is_empty() && kept.len() < all.len();
    }
    assert!(fewer, "some tile holds fewer outlines than the model");
}

/// During the 2D → 3D morph the fading hydrogens stay in the model's run of
/// tiles in every style, and render.
#[test]
fn a_morphing_model_draws_as_tiles_in_every_style() {
    for style in Style::ALL {
        let mut doc = model(style);
        let o = doc.models[0].atoms[2].id;
        doc.models[0].hydrogens.push(reshiki::models3d::Hydrogen {
            parent: o,
            xyz: [1.8, 0.4, 0.3],
        });
        // Far enough out that a space-filling hydrogen is no longer hidden
        // inside its atom.
        doc.models[0].morph = Some(0.8);
        let run = scene::primitives(&doc);
        assert!(run.iter().all(is_model), "{style:?}");
        assert!(
            run.iter().any(|p| matches!(p, Primitive::Opacity { .. })),
            "{style:?}: the hydrogen fades in"
        );
        let (lo, hi) = scene::bounds(&run);
        let image = pixels(
            &run,
            lo,
            OVERSAMPLE,
            ((hi.x - lo.x) * OVERSAMPLE).ceil() as u32,
            ((hi.y - lo.y) * OVERSAMPLE).ceil() as u32,
        )
        .unwrap();
        assert!(image.chunks(4).any(|p| p[3] > 0), "{style:?}");
    }
}

/// Crystal repeats keep the same translucent paint when split into tiles,
/// including the shared outline contours of flat sticks.
#[test]
fn crystal_copies_keep_their_opacity_in_tiles_in_every_style() {
    use reshiki::models3d::{Adp, Cell, Site};
    for style in Style::ALL {
        let mut doc = model(style);
        let sites = doc.models[0]
            .linked_ids(&doc)
            .into_iter()
            .map(|id| Site {
                id,
                label: String::new(),
                adp: Some(Adp::Iso(0.09)),
                asymmetric: true,
            })
            .collect();
        let mut crystal = doc.models[0].clone().with_cell(
            &doc,
            Some(Cell {
                vectors: [[8., 0., 0.], [0., 7., 0.], [0., 0., 6.]],
                crossing: vec![],
            }),
            sites,
        );
        for atom in &mut crystal.atoms {
            atom.xyz = atom.xyz.map(|x| x + 2.);
        }
        crystal.rotation = [1., 0., 0., 0.];
        crystal.perspective = 0.;
        crystal.repeat = [2, 1, 1];
        doc.models[0] = crystal;
        let before = doc.clone();
        let run: Vec<_> = scene::primitives(&doc)
            .into_iter()
            .filter(is_model)
            .collect();
        assert!(
            run.iter()
                .any(|p| matches!(p, Primitive::Opacity { alpha, .. } if *alpha == 0.55)),
            "{style:?}: the shared scene includes translucent copies"
        );
        let opaque: Vec<_> = run
            .iter()
            .map(|p| match p {
                Primitive::Opacity { alpha, primitive } if *alpha == 0.55 => {
                    primitive.as_ref().clone()
                }
                p => p.clone(),
            })
            .collect();
        let (lo, hi) = scene::bounds(&run);
        let camera = Camera {
            center: lo.lerp(hi, 0.5),
            zoom: 4.,
        };
        let bounds = Rectangle::with_size(Size::new(2000., 2000.));
        let tiles = plan(&run, camera, bounds);
        assert!(tiles.len() > 1, "{style:?}");
        assert_ne!(
            tiles.iter().map(|tile| tile.key).collect::<Vec<_>>(),
            plan(&opaque, camera, bounds)
                .iter()
                .map(|tile| tile.key)
                .collect::<Vec<_>>(),
            "{style:?}: opacity participates in the tile cache key"
        );
        let scale = camera.zoom * OVERSAMPLE;
        let mut faded = false;
        for tile in tiles {
            let [x0, y0, x1, y1] = tile.rect;
            let origin = World::new(x0 as f32 / scale, y0 as f32 / scale);
            let (width, height) = ((x1 - x0) as u32, (y1 - y0) as u32);
            let image =
                pixels(&primitives(&run, &tile.parts), origin, scale, width, height).unwrap();
            assert_eq!(
                image,
                pixels(&run, origin, scale, width, height).unwrap(),
                "{style:?} {:?}",
                tile.rect
            );
            faded |= image != pixels(&opaque, origin, scale, width, height).unwrap();
        }
        assert!(faded, "{style:?}: the copies visibly retain their opacity");
        assert_eq!(doc, before, "rendering never stores the copies");
    }
}

/// The two halves of a bond meet without a pale anti-aliasing seam: at
/// 1200 dpi every pixel along the C–C stick across its middle is opaque, in
/// each style with sticks, whatever the view.
#[test]
fn a_stick_has_no_seam_where_its_halves_meet() {
    for style in [Style::BallStick, Style::Stick] {
        let mut doc = model(style);
        for rotation in [
            doc.models[0].rotation,
            reshiki::models3d::turn(doc.models[0].rotation, 37., 11., false),
            reshiki::models3d::turn(doc.models[0].rotation, -23., 52., true),
        ] {
            doc.models[0].rotation = rotation;
            let (balls, sticks) =
                reshiki::models3d::balls_and_sticks(&doc, &doc.models[0]).unwrap();
            // The half from C1 ends at the C1–C2 middle.
            let c1 = balls[0].0;
            let &(_, middle, width) = sticks
                .iter()
                .find(|(a, e, _)| {
                    a.distance(c1) < 1e-3 && e.distance(balls[1].0) < c1.distance(balls[1].0)
                })
                .unwrap();
            let d = c1.distance(middle);
            let along = ((middle.x - c1.x) / d, (middle.y - c1.y) / d);
            let across = (-along.1, along.0);
            let run = scene::primitives(&doc);
            let scale = 1200. / 72.;
            let lo = middle.offset(-4. * width, -4. * width);
            let side = (8. * width * scale).ceil() as u32;
            let image = pixels(&run, lo, scale, side, side).unwrap();
            let alpha = |p: World| {
                let (x, y) = (((p.x - lo.x) * scale) as u32, ((p.y - lo.y) * scale) as u32);
                image[((y * side + x) * 4 + 3) as usize]
            };
            for i in -20..=20 {
                for j in -5..=5 {
                    let (u, v) = (i as f32 * 0.02 * width, j as f32 * 0.1 * width);
                    let p = middle.offset(along.0 * u + across.0 * v, along.1 * u + across.1 * v);
                    assert_eq!(alpha(p), 255, "{style:?} {rotation:?} at {i}, {j}");
                }
            }
        }
    }
}

/// Neighbouring sticks meet at a joint without a pale seam along their
/// shared border: at 1200 dpi every pixel around the middle carbon is
/// opaque, whatever the view.
#[test]
fn a_stick_joint_has_no_seam_between_its_sticks() {
    let mut doc = model(Style::Stick);
    for rotation in [
        doc.models[0].rotation,
        reshiki::models3d::turn(doc.models[0].rotation, 37., 11., false),
        reshiki::models3d::turn(doc.models[0].rotation, -23., 52., true),
    ] {
        doc.models[0].rotation = rotation;
        let (balls, sticks) = reshiki::models3d::balls_and_sticks(&doc, &doc.models[0]).unwrap();
        let joint = balls[1].0;
        let width = sticks
            .iter()
            .find(|(a, ..)| a.distance(joint) < 1e-3)
            .unwrap()
            .2;
        let run = scene::primitives(&doc);
        let scale = 1200. / 72.;
        let lo = joint.offset(-2. * width, -2. * width);
        let side = (4. * width * scale).ceil() as u32;
        let image = pixels(&run, lo, scale, side, side).unwrap();
        for i in -9..=9 {
            for j in -9..=9 {
                let p = joint.offset(i as f32 * 0.1 * width, j as f32 * 0.1 * width);
                if p.distance(joint) > 0.9 * width {
                    continue;
                }
                let (x, y) = (((p.x - lo.x) * scale) as u32, ((p.y - lo.y) * scale) as u32);
                let alpha = image[((y * side + x) * 4 + 3) as usize];
                assert_eq!(alpha, 255, "{rotation:?} at {i}, {j}");
            }
        }
    }
}

// Keep the previous part-by-cell scan as an independent planner oracle.
fn reference_plan_on(
    run: &[Primitive],
    camera: Camera,
    bounds: Rectangle,
    theme: reshiki::canvas_theme::CanvasTheme,
) -> Vec<Tile> {
    let scale = camera.zoom * SAMPLES.get();
    let device = |p: World| [p.x * scale, p.y * scale];
    // A contour strokes every bond's outline at once; each polygon is its own
    // part so a tile copies and renders only the outlines reaching it.
    let parts: Vec<_> = run
        .iter()
        .enumerate()
        .flat_map(|(i, p)| match contour(p) {
            Some(polygons) => (0..polygons.len())
                .map(|j| ((i, Some(j)), Cow::Owned(keep_polygons(p, &[j]))))
                .collect(),
            None => vec![((i, None), Cow::Borrowed(p))],
        })
        .map(|(part, p)| {
            let (lo, hi) = scene::bounds(std::slice::from_ref(&*p));
            let ([x0, y0], [x1, y1]) = (
                device(lo.offset(-MARGIN, -MARGIN)),
                device(hi.offset(MARGIN, MARGIN)),
            );
            let mut hasher = DefaultHasher::new();
            key(&p, &mut hasher);
            (
                [x0.floor(), y0.floor(), x1.ceil() + 1., y1.ceil() + 1.].map(|v| v as i64),
                hasher.finish(),
                part,
            )
        })
        .collect();
    let [lo, hi] = [Point::ORIGIN, Point::new(bounds.width, bounds.height)]
        .map(|p| device(camera.world(p, bounds)).map(|v| (v.floor() as i64).div_euclid(TILE)));
    let mut tiles = vec![];
    for ty in lo[1]..=hi[1] {
        for tx in lo[0]..=hi[0] {
            let cell = [tx * TILE, ty * TILE, (tx + 1) * TILE, (ty + 1) * TILE];
            let mut hasher = DefaultHasher::new();
            scale.to_bits().hash(&mut hasher);
            theme.is_dark().hash(&mut hasher);
            let mut rect = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
            let mut reaching = vec![];
            for (b, key, part) in &parts {
                if b[0] < cell[2] && b[2] > cell[0] && b[1] < cell[3] && b[3] > cell[1] {
                    key.hash(&mut hasher);
                    rect = [
                        rect[0].min(b[0]),
                        rect[1].min(b[1]),
                        rect[2].max(b[2]),
                        rect[3].max(b[3]),
                    ];
                    reaching.push(*part);
                }
            }
            if reaching.is_empty() {
                continue;
            }
            let rect = [
                rect[0].max(cell[0]),
                rect[1].max(cell[1]),
                rect[2].min(cell[2]),
                rect[3].min(cell[3]),
            ];
            rect.hash(&mut hasher);
            tiles.push(Tile {
                key: hasher.finish(),
                rect,
                parts: reaching,
            });
        }
    }
    tiles
}

#[test]
fn prepared_tile_plans_match_the_previous_scan_and_reuse_unchanged_inputs() {
    use reshiki::canvas_theme::CanvasTheme;
    let bounds = Rectangle::with_size(Size::new(2000., 1300.));
    for style in [Style::BallStick, Style::Stick, Style::SpaceFilling] {
        let mut doc = model(style);
        add_ethanol(&mut doc, -600.);
        let run = scene::primitives(&doc);
        let mut prepared = PreparedRun::new(&run);
        for samples in [OVERSAMPLE, TURNING] {
            SAMPLES.set(samples);
            for zoom in [0.3, 1., 1.125, 3.] {
                for center in [
                    World::new(15., 17.),
                    World::new(-250., 150.),
                    World::new(2000., -2500.),
                ] {
                    let camera = Camera { center, zoom };
                    for theme in CanvasTheme::ALL {
                        let actual = prepared.plan(camera, bounds, theme, samples);
                        assert_eq!(&*actual, reference_plan_on(&run, camera, bounds, theme));
                        let count = prepared.plans;
                        let warm = prepared.plan(camera, bounds, theme, samples);
                        assert!(std::rc::Rc::ptr_eq(&actual, &warm));
                        assert_eq!(count, prepared.plans);
                    }
                }
            }
        }
        SAMPLES.set(OVERSAMPLE);
        let camera = Camera {
            center: World::new(15., 17.),
            zoom: 1.,
        };
        let first = prepared.plan(camera, bounds, CanvasTheme::Light, OVERSAMPLE);
        let panned = prepared.plan(
            Camera {
                center: camera.center.offset(1., -1.),
                ..camera
            },
            bounds,
            CanvasTheme::Light,
            OVERSAMPLE,
        );
        assert!(
            std::rc::Rc::ptr_eq(&first, &panned),
            "A pan within the same cells reuses its plan"
        );
    }
    SAMPLES.set(OVERSAMPLE);
}

#[test]
fn studio_pose_keeps_the_export_shading_in_every_display_style() {
    use resvg::tiny_skia::{Pixmap, Transform};
    for style in [
        Style::BallStick,
        Style::Stick,
        Style::Wireframe,
        Style::SpaceFilling,
    ] {
        let mut doc = model(style);
        doc.models[0].labels = reshiki::models3d::Labels::None;
        // Span multiple raster bands with translucent periodic copies.
        if style == Style::BallStick {
            let model = &mut doc.models[0];
            model.cell = Some(reshiki::models3d::Cell {
                vectors: [[4., 0., 0.], [0., 4., 0.], [0., 0., 4.]],
                crossing: vec![],
            });
            model.hide_cell_outline = true;
            model.repeat = [4, 4, 1];
            model.rotation = [1., 0., 0., 0.];
            for atom in &mut model.atoms {
                atom.xyz = atom.xyz.map(|x| x + 2.);
            }
        }
        let run = reshiki::models3d::primitives(&doc);
        let (lo, hi) = scene::bounds(&run);
        let scale = 560. / (hi.y - lo.y);
        let width = ((hi.x - lo.x) * scale).ceil() as u32;
        let height = ((hi.y - lo.y) * scale).ceil() as u32;
        if style == Style::BallStick {
            assert!(
                height >= 512 && run.len() >= 64,
                "{height}px, {} shapes",
                run.len()
            );
            assert!(run.iter().any(|p| matches!(p, Primitive::Opacity { .. })));
        }
        let mut pose = Pixmap::new(width, height).unwrap();
        let camera = Transform::from_row(scale, 0., 0., scale, -lo.x * scale, -lo.y * scale);
        assert!(raster::paint(&mut pose, &run, camera), "{style:?}");
        let reference = render_export(&scene::svg(&doc), (lo, hi), scale, width, height);
        // SVG rounds path coordinates before antialiasing. Compare the
        // average error across the ink, excluding the transparent background.
        let mut ink = 0;
        let mut error = 0;
        for (&a, &b) in pose.data().iter().zip(reference.data()) {
            if b != 0 || a != 0 {
                ink += 1;
                error += usize::from(a.abs_diff(b));
            }
        }
        assert!(ink > 0 && error < 2 * ink, "{style:?}: {error} / {ink}");
    }
}

#[test]
fn studio_axis_halo_clears_the_rasterized_model() {
    use reshiki::canvas_theme::CanvasTheme;
    use resvg::tiny_skia::Pixmap;

    let label = Primitive::Text {
        position: World::new(15., 10.),
        text: "a".into(),
        size: 24.,
        color: [0; 3],
        style: Default::default(),
    };
    let run = vec![
        Primitive::Wire {
            from: World::new(0., 25.),
            to: World::new(50., 25.),
            width: 48.,
            color: [200, 100, 50],
            dash: 0.,
        },
        Primitive::Halo {
            radius: 4.,
            primitives: vec![label.clone()],
        },
        label,
    ];
    let lo = World::new(0., 0.);
    let hi = World::new(50., 50.);
    let render = |image: ModelImage| {
        let mut pixels = Pixmap::new(100, 100).unwrap();
        image
            .paint_region(&mut pixels, lo, hi, 2., CanvasTheme::Light)
            .unwrap();
        pixels
    };
    let expected = render(ModelImage::new(run.clone(), lo, hi));
    let studio = render(ModelImage::studio(run, lo, hi, 0, 0));
    let holes = |image: &Pixmap| {
        image
            .pixels()
            .iter()
            .enumerate()
            .filter(|(i, p)| (10..90).contains(&(i / 100)) && p.alpha() == 0)
            .count()
    };
    assert!(holes(&expected) > 100);
    assert!(holes(&expected).abs_diff(holes(&studio)) < 10);
}

#[tokio::test]
async fn cold_warm_and_mixed_multitile_draws_match_sequential_pixels_and_order() {
    use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};

    let doc = model(Style::SpaceFilling);
    let run = scene::primitives(&doc);
    let (lo, hi) = scene::bounds(&run);
    let bounds = Rectangle::with_size(Size::new(800., 600.));
    let camera = Camera {
        center: lo.lerp(hi, 0.5),
        zoom: 6.,
    };
    let theme = doc.canvas_theme;
    let mut prepared = PreparedRun::new(&run);
    let tiles = prepared.plan(camera, bounds, theme, OVERSAMPLE);
    assert!(
        tiles.len() >= 4,
        "expected >= 4 visible tiles for multi-tile cold draw, got {}",
        tiles.len()
    );

    let scale = camera.zoom * OVERSAMPLE;
    let expected: Vec<(u64, [u32; 2], Vec<u8>)> = tiles
        .iter()
        .map(|tile| {
            let [x0, y0, x1, y1] = tile.rect;
            let size = [(x1 - x0) as u32, (y1 - y0) as u32];
            let rgba = pixels_on(
                &primitives(&run, &tile.parts),
                World::new(x0 as f32 / scale, y0 as f32 / scale),
                scale,
                size[0],
                size[1],
                theme,
            )
            .expect("sequential reference tile");
            (tile.key, size, rgba)
        })
        .collect();

    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("tiny-skia"),
    )
    .await
    .expect("tiny-skia headless renderer");
    let mut render_frame = |prepared: &mut PreparedRun| {
        renderer.reset(bounds);
        let mut frame = layered::Frame::new(&renderer, bounds.size()).with_canvas(theme);
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), iced::Color::WHITE);
        begin(&doc);
        TILE_RENDERS.set(0);
        prepared.draw(&mut frame, &run, camera, bounds, 1., None);
        end();
        for geometry in frame.finish() {
            renderer.draw_geometry(geometry);
        }
        let screenshot = Headless::screenshot(
            &mut renderer,
            Size::new(bounds.width as u32, bounds.height as u32),
            1.,
            iced::Color::WHITE,
        );
        (screenshot, TILE_RENDERS.get())
    };
    let verify_cache = || {
        TILES.with_borrow(|cache| {
            assert_eq!(cache.tiles.len(), expected.len());
            let mut clocks = Vec::with_capacity(expected.len());
            let mut ids = Vec::with_capacity(expected.len());
            for (key, size, rgba) in &expected {
                let (handle, bytes, clock, _) = cache.tiles.get(key).expect("tile cached");
                assert_eq!(*bytes, rgba.len());
                let Handle::Rgba {
                    id,
                    width,
                    height,
                    pixels,
                    ..
                } = handle
                else {
                    panic!("expected RGBA handle for tile {key}");
                };
                assert_eq!([*width, *height], *size);
                assert_eq!(pixels.as_ref(), rgba.as_slice());
                clocks.push(*clock);
                ids.push(*id);
            }
            assert!(
                clocks.windows(2).all(|pair| pair[0] < pair[1]),
                "cache order must follow planned tile order: {clocks:?}"
            );
            ids
        })
    };

    // 1. Cold draw rasterizes every tile, admits exact sequential pixels in order.
    TILES.take();
    #[cfg(not(target_arch = "wasm32"))]
    let multicore = std::thread::available_parallelism().is_ok_and(|n| n.get() >= 2);
    #[cfg(not(target_arch = "wasm32"))]
    if multicore {
        let cold_batch = render_cold(&run, &tiles[..2], scale, theme);
        assert_eq!(
            cold_batch,
            vec![Some(expected[0].2.clone()), Some(expected[1].2.clone())]
        );
    }
    let (cold_shot, cold_renders) = render_frame(&mut prepared);
    assert_eq!(cold_renders, tiles.len());
    assert!(cold_shot.chunks(4).any(|p| p[0] < 200));
    let cold_ids = verify_cache();

    // 2. Second draw reuses every cached handle with zero rasterizations.
    #[cfg(not(target_arch = "wasm32"))]
    assert!(render_cold(&run, &tiles, scale, theme).is_empty());
    let (warm_shot, warm_renders) = render_frame(&mut prepared);
    assert_eq!(warm_renders, 0);
    assert_eq!(warm_shot, cold_shot);
    assert_eq!(verify_cache(), cold_ids);

    // 3. Mixed hit/miss draw reuses surviving handles and rasterizes only misses.
    let evicted: Vec<u64> = tiles
        .iter()
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, tile)| tile.key)
        .collect();
    assert!(evicted.len() >= 2);
    TILES.with_borrow_mut(|cache| {
        for key in &evicted {
            if let Some((_, bytes, ..)) = cache.tiles.remove(key) {
                cache.bytes -= bytes;
            }
        }
    });
    #[cfg(not(target_arch = "wasm32"))]
    if multicore {
        let mixed_batch = render_cold(&run, &tiles[..4], scale, theme);
        assert_eq!(
            mixed_batch,
            vec![
                None,
                Some(expected[1].2.clone()),
                None,
                Some(expected[3].2.clone()),
            ]
        );
    }
    let (mixed_shot, mixed_renders) = render_frame(&mut prepared);
    assert_eq!(mixed_renders, evicted.len());
    assert_eq!(mixed_shot, cold_shot);
    let mixed_ids = verify_cache();
    for (i, (before, after)) in cold_ids.iter().zip(&mixed_ids).enumerate() {
        if i % 2 == 0 {
            assert_eq!(after, before, "cached hit tile {i} must keep its handle");
        } else {
            assert_ne!(after, before, "evicted miss tile {i} was re-created");
        }
    }
}

#[test]
fn demultiply_matches_tiny_skia_over_all_valid_channel_alpha_pairs() {
    let mut rgba = Vec::with_capacity(256 * 257 * 2);
    let mut expected = Vec::with_capacity(256 * 257 * 2);
    for a in 0..=u8::MAX {
        for c in 0..=a {
            let (r, g, b) = (c, a - c, c / 2);
            rgba.extend_from_slice(&[r, g, b, a]);
            let straight = resvg::tiny_skia::PremultipliedColorU8::from_rgba(r, g, b, a)
                .expect("valid premultiplied pixel")
                .demultiply();
            expected.extend_from_slice(&[
                straight.red(),
                straight.green(),
                straight.blue(),
                straight.alpha(),
            ]);
        }
    }
    assert_eq!(demultiply(&mut rgba), Some(()));
    assert_eq!(rgba, expected);
    assert_eq!(demultiply(&mut [10, 0, 0, 5]), None);
}
