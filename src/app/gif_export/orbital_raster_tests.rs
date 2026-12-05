use super::*;
use crate::app::xtb::ts::{orbital_diagram, path_animation as animation};
use reshiki::graphics::PathOrbital;

fn fixture(count: usize) -> (Source, Vec<OrbitalPanel>) {
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    let _ = app.update(animation::send(animation::Action::Place));
    let id = app.selected_path_animation().unwrap().0.id;
    let mut panels = Vec::new();
    for i in 0..count {
        let _ = app.update(animation::send(animation::Action::Edit(
            id,
            animation::Edit::Orbital(Some(PathOrbital::Canonical(
                orbital_diagram::tests::HOMO + i,
            ))),
        )));
        let Motion::Path(path) = app.placed_export_source(id).unwrap().motion else {
            panic!("expected saved path")
        };
        panels.push(OrbitalPanel {
            label: format!("Orbital {} · π & σ", i + 1),
            path: *path,
        });
    }
    (app.placed_export_source(id).unwrap(), panels)
}

#[test]
fn panels_use_one_row_through_three_then_a_centered_square_grid() {
    for count in 1..=12 {
        let slots = orbital_raster::layout(count);
        assert_eq!(slots.len(), count);
        let columns = if count <= 3 {
            count
        } else {
            (count as f32).sqrt().ceil() as usize
        };
        let rows = count.div_ceil(columns);
        for row in slots.chunks(columns) {
            let first = row.first().unwrap();
            let last = row.last().unwrap();
            assert!((first.center.x + last.center.x - 720.).abs() < 0.01);
            for slot in row {
                assert!(slot.side > 0.);
                assert!(slot.center.x - slot.side / 2. >= 12.);
                assert!(slot.center.x + slot.side / 2. <= 708.);
                assert!(slot.center.y - slot.side / 2. >= 12.);
                assert!(slot.label_y > slot.center.y + slot.side / 2.);
                assert!(slot.label_y < 652.);
            }
        }
        let distinct_y: std::collections::HashSet<_> =
            slots.iter().map(|slot| slot.center.y.to_bits()).collect();
        assert_eq!(distinct_y.len(), rows);
    }
}

#[test]
fn composed_svg_contains_every_label_and_only_one_shared_readout() {
    let (source, panels) = fixture(3);
    let work = Work::default();
    let options = Options {
        plot: true,
        ..Options::default()
    };
    let mut renderer =
        orbital_raster::renderer(&panels, &source, options, Format::Gif, 0., &work).unwrap();
    let svg = renderer(0, 1).unwrap();
    for i in 1..=3 {
        assert_eq!(svg.matches(&format!("Orbital {i} · π &amp; σ")).count(), 1);
    }
    assert_eq!(svg.matches("ΔE").count(), 1);
    assert_eq!(svg.matches("frame 2 / 3").count(), 1);
    reshiki::export::parse_svg(svg).unwrap();
}

fn ink_in(
    pixels: &[u8],
    side: usize,
    x: std::ops::Range<usize>,
    y: std::ops::Range<usize>,
    background: Background,
) -> usize {
    y.flat_map(|row| x.clone().map(move |column| (row * side + column) * 4))
        .filter(|&offset| {
            let pixel = &pixels[offset..offset + 4];
            pixel[3] > 100
                && match background.rgb() {
                    Some(rgb) => pixel[..3].iter().zip(rgb).any(|(&a, b)| a.abs_diff(b) > 30),
                    None => true,
                }
        })
        .count()
}

#[test]
fn real_raster_keeps_all_orbitals_and_legible_labels_on_each_background() {
    let (source, panels) = fixture(3);
    let slots = orbital_raster::layout(panels.len());
    for background in [Background::White, Background::Dark, Background::Transparent] {
        let options = Options {
            size: 480,
            background,
            plot: true,
            ..Options::default()
        };
        let work = Work::default();
        let mut renderer =
            orbital_raster::renderer(&panels, &source, options, Format::Gif, 0., &work).unwrap();
        let pixels = crate::app::models3d::thumbnail::raster_animation_frame(
            renderer(0, 1).unwrap(),
            480,
            720.,
            true,
        )
        .unwrap();
        for slot in &slots {
            let x = ((slot.center.x - slot.width / 2.) * 2. / 3.) as usize
                ..((slot.center.x + slot.width / 2.) * 2. / 3.) as usize;
            let model_y = ((slot.center.y - slot.side / 2.) * 2. / 3.) as usize
                ..((slot.center.y + slot.side / 2.) * 2. / 3.) as usize;
            let label_y = ((slot.label_y - 22.) * 2. / 3.) as usize
                ..((slot.label_y + 26.) * 2. / 3.) as usize;
            assert!(
                ink_in(&pixels, 480, x.clone(), model_y, background) > 100,
                "missing molecule/orbital panel"
            );
            assert!(
                ink_in(&pixels, 480, x, label_y, background) > 60,
                "missing rendered orbital label"
            );
        }
        assert!(
            ink_in(&pixels, 480, 10..470, 445..475, background) > 100,
            "missing shared readout"
        );
        assert_eq!(
            pixels[3],
            if background == Background::Transparent {
                0
            } else {
                255
            }
        );
    }
}

#[test]
fn real_five_panel_grid_places_its_final_two_orbitals_in_the_center() {
    let (source, panels) = fixture(5);
    let slots = orbital_raster::layout(panels.len());
    let work = Work::default();
    let mut renderer =
        orbital_raster::renderer(&panels, &source, Options::default(), Format::Gif, 0., &work)
            .unwrap();
    let pixels = crate::app::models3d::thumbnail::raster_animation_frame(
        renderer(0, 1).unwrap(),
        480,
        720.,
        true,
    )
    .unwrap();
    assert!((slots[3].center.x + slots[4].center.x - 720.).abs() < 0.01);
    for slot in &slots {
        let x = ((slot.center.x - slot.width / 2.) * 2. / 3.) as usize
            ..((slot.center.x + slot.width / 2.) * 2. / 3.) as usize;
        let y = ((slot.center.y - slot.side / 2.) * 2. / 3.) as usize
            ..((slot.center.y + slot.side / 2.) * 2. / 3.) as usize;
        assert!(
            ink_in(&pixels, 480, x, y, Background::White) > 100,
            "missing rendered grid panel"
        );
    }
}

#[test]
fn composed_gif_reuses_complete_frames_on_holds_and_returns() {
    let (source, panels) = fixture(2);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("orbitals.gif");
    assert!(
        orbital_raster::save(
            &panels,
            &source,
            Options {
                size: 160,
                plot: true,
                ..Options::default()
            },
            Format::Gif,
            &[0, 1, 1, 0],
            0.,
            &Work::default(),
            &path
        )
        .unwrap()
    );
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut movie = options
        .read_info(std::fs::File::open(path).unwrap())
        .unwrap();
    let mut frames = Vec::new();
    while let Some(frame) = movie.read_next_frame().unwrap() {
        frames.push(frame.buffer.to_vec());
    }
    assert_eq!(frames.len(), 4);
    assert_ne!(frames[0], frames[1]);
    assert_eq!(frames[1], frames[2]);
    assert_eq!(frames[0], frames[3]);
}

#[test]
fn single_panel_exports_keep_the_orbital_label_and_camera_turn() {
    let (source, mut panels) = fixture(1);
    panels[0].path.animation.rotation = reshiki::models3d::turn([1., 0., 0., 0.], 38., 17., false);
    let options = Options::default();
    let work = Work::default();
    let mut renderer =
        orbital_raster::renderer(&panels, &source, options, Format::Gif, 60., &work).unwrap();
    let first = renderer(0, 1).unwrap();
    let turned = renderer(20, 1).unwrap();
    assert!(first.contains("Orbital 1 · π &amp; σ"));
    assert_ne!(first, turned);
    let mut still =
        orbital_raster::renderer(&panels, &source, options, Format::Gif, 0., &work).unwrap();
    assert_eq!(first, still(0, 1).unwrap());
}

#[test]
fn unsupported_dock_styles_export_visible_orbitals_at_the_exact_box_rotation() {
    use reshiki::models3d::Style;
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    let _ = app.update(orbital_diagram::select_for_export(
        PathOrbital::Canonical(orbital_diagram::tests::HOMO),
        true,
    ));
    let rotation = reshiki::models3d::turn([1., 0., 0., 0.], 27., -13., false);
    // The export shows the path as the dock's box does.
    for style in [Style::Wireframe, Style::Ellipsoids] {
        app.xtb_set_box_view(|view| {
            view.style = style;
            view.rotation = rotation;
        });
        let source = app.orbital_export_source().unwrap();
        let Motion::Orbitals(panels) = &source.motion else {
            panic!("expected orbital panels")
        };
        assert_eq!(panels[0].path.animation.style, Style::BallStick);
        assert_eq!(panels[0].path.animation.rotation, rotation);
        let work = Work::default();
        let options = Options::default();
        let mut draw =
            orbital_raster::renderer(panels, &source, options, Format::Gif, 0., &work).unwrap();
        let with_orbital = crate::app::models3d::thumbnail::raster_animation_frame(
            draw(0, 1).unwrap(),
            480,
            720.,
            true,
        )
        .unwrap();
        // Match the fitted scale and camera exactly, then remove only the
        // orbital. Changed model-area pixels therefore establish orbital ink.
        let path = &panels[0].path;
        let sequence: Vec<_> = (0..path.animation.frames()).collect();
        let prepared = placed::prepare_artwork(path, &sequence, &work).unwrap();
        let slots = orbital_raster::layout(1);
        let slot = &slots[0];
        let mut molecule = placed::artwork_prepared(
            path,
            placed::drawing_document(&source, options.background),
            options,
            Format::Gif,
            0.,
            &work,
            slot.center,
            slot.side,
            prepared,
        );
        let without_orbital = crate::app::models3d::thumbnail::raster_animation_frame(
            placed::frame_svg(&molecule(0, 1).unwrap(), options.background, "").unwrap(),
            480,
            720.,
            true,
        )
        .unwrap();
        let lo = slot.center.offset(-slot.side / 2., -slot.side / 2.);
        let hi = slot.center.offset(slot.side / 2., slot.side / 2.);
        let changed = with_orbital
            .as_chunks::<4>()
            .0
            .iter()
            .zip(without_orbital.as_chunks::<4>().0)
            .enumerate()
            .filter(|(index, (with, without))| {
                let x = (index % 480) as f32 * 1.5;
                let y = (index / 480) as f32 * 1.5;
                x >= lo.x && x <= hi.x && y >= lo.y && y <= hi.y && with != without
            })
            .count();
        assert!(
            changed > 100,
            "{style:?} exported no visible orbital ink ({changed} pixels)"
        );
    }
}

#[test]
fn diffuse_lobes_fit_before_clipping_and_keep_one_scale_through_camera_turns() {
    let (source, panels) = fixture(1);
    let path = &panels[0].path;
    let work = Work::default();
    let mut prepared = placed::prepare_artwork(path, &[0, 1, 2], &work).unwrap();
    for (&index, geometry) in &prepared.geometry {
        let (_, meshes) = path.orbital(index, &mut prepared.orbitals).unwrap();
        assert!(prepared.reach >= placed::orbital_reach(geometry, &meshes).unwrap());
    }
    // Deliberately diffuse lobes reproduce the case where molecular reach is
    // much smaller than the orbital. Retain these exact meshes for painting.
    for meshes in prepared.orbitals.values_mut() {
        for mesh in Arc::make_mut(meshes).iter_mut() {
            for point in &mut mesh.positions {
                *point = point.map(|coordinate| coordinate * 8.);
            }
        }
    }
    let surface_reach = prepared
        .geometry
        .values()
        .flat_map(|geometry| {
            prepared
                .orbitals
                .values()
                .map(move |meshes| placed::orbital_reach(geometry, meshes).unwrap())
        })
        .fold(0_f32, f32::max);
    assert!(surface_reach > path.animation.reach * 2.);
    prepared.reach = prepared.reach.max(surface_reach);
    let expected = prepared.reach;
    let center = reshiki::document::Point::new(360., 300.);
    let side = 240.;
    let mut molecular_fit = placed::artwork_prepared(
        path,
        placed::drawing_document(&source, Background::White),
        Options {
            orbital: true,
            ..Options::default()
        },
        Format::Gif,
        60.,
        &work,
        center,
        side,
        placed::PreparedArtwork {
            reach: path.animation.reach,
            orbitals: prepared.orbitals.clone(),
            geometry: prepared.geometry.clone(),
        },
    );
    let (lo, hi) = primitive_ink_bounds(&molecular_fit(0, 1).unwrap());
    assert!(
        lo.x < center.x - side / 2.
            || hi.x > center.x + side / 2.
            || lo.y < center.y - side / 2.
            || hi.y > center.y + side / 2.,
        "the diffuse fixture must reproduce the original panel bleed"
    );
    let mut painter = placed::artwork_prepared(
        path,
        placed::drawing_document(&source, Background::White),
        Options {
            orbital: true,
            ..Options::default()
        },
        Format::Gif,
        60.,
        &work,
        center,
        side,
        prepared,
    );
    for ordinal in [0, 20, 40, 60, 80, 100] {
        for index in [0, 1, 2] {
            let artwork = painter(ordinal, index).unwrap();
            let (lo, hi) = primitive_ink_bounds(&artwork);
            assert!(lo.x >= center.x - side / 2., "left lobe exceeds slot");
            assert!(hi.x <= center.x + side / 2., "right lobe exceeds slot");
            assert!(lo.y >= center.y - side / 2., "upper lobe exceeds slot");
            assert!(hi.y <= center.y + side / 2., "lower lobe exceeds slot");
            // Test actual un-clipped ink as well as the conservative path and
            // stroke bounds. A slot clip must never conceal a fitting error.
            let pixels = crate::app::models3d::thumbnail::raster_animation_frame(
                placed::frame_svg(&artwork, Background::Transparent, "").unwrap(),
                720,
                720.,
                true,
            )
            .unwrap();
            let mut visible = 0;
            for (pixel_index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
                if pixel[3] == 0 {
                    continue;
                }
                visible += 1;
                let x = (pixel_index % 720) as f32;
                let y = (pixel_index / 720) as f32;
                assert!(
                    x + 1. >= center.x - side / 2.
                        && x <= center.x + side / 2.
                        && y + 1. >= center.y - side / 2.
                        && y <= center.y + side / 2.,
                    "diffuse orbital ink leaves its slot at frame {index}, turn {ordinal}: ({x}, {y})"
                );
            }
            assert!(
                visible > 100,
                "diffuse fixture must paint visible orbital ink"
            );
        }
    }
    assert!(expected.is_finite());
    let mut renderer = orbital_raster::renderer(
        &panels,
        &source,
        Options::default(),
        Format::Gif,
        60.,
        &work,
    )
    .unwrap();
    assert!(renderer(0, 1).unwrap().contains("<clipPath"));
}

#[test]
fn dock_middle_frame_keeps_precomputed_panel_scale() {
    let width = dock_panel_ink_width(reshiki::models3d::Style::BallStick);
    assert!(width.abs_diff(203) <= 2, "expected 203 ±2 px, got {width}");
}

#[test]
fn space_filling_dock_panel_keeps_precomputed_scale() {
    let width = dock_panel_ink_width(reshiki::models3d::Style::SpaceFilling);
    // Applying the style growth twice shrank this panel to 158 px.
    assert!(width >= 195, "SpaceFilling panel shrank to {width} px");
}

#[test]
fn space_filling_turntable_keeps_the_wider_endpoint_fit() {
    use reshiki::graphics::path_animation::frame_reach;
    use reshiki::models3d::Style;
    let (source, mut panels) = fixture(1);
    let options = Options {
        turntable: true,
        orbital: true,
        ..Options::default()
    };
    let sequence = multi::sequence(&panels, &source, options);
    let path = &mut panels[0].path;
    path.animation.style = Style::SpaceFilling;
    path.animation.surface = None;
    let ts = path.animation.ts;
    assert!(sequence.iter().all(|&index| index == ts));
    // Enlarge the last endpoint of the saved path. Its ball-and-stick radius
    // sets the full-path fit, although the movie only turns the saddle.
    let frames = &mut path.animation.path;
    let width = frames.numbers.len() * 3;
    let positions = Arc::make_mut(&mut frames.positions);
    let last = positions.len() - width;
    for coordinate in &mut positions[last..] {
        *coordinate *= 2.;
    }
    path.animation.source = frames.fingerprint();
    let endpoint = path.geometry(path.animation.frames() - 1).unwrap();
    let end_base = frame_reach(&endpoint, Style::BallStick).unwrap();
    path.animation.reach = end_base;
    let work = Work::default();
    let prepared = placed::prepare_artwork(path, &sequence, &work).unwrap();
    let saddle = &prepared.geometry[&ts];
    let saddle_base = frame_reach(saddle, Style::BallStick).unwrap();
    let saddle_styled = frame_reach(saddle, Style::SpaceFilling).unwrap();
    assert!(end_base > saddle_styled && saddle_styled > saddle_base);
    let expected = end_base * (saddle_styled / saddle_base);
    let fitted = prepared.reach;
    let slot = &orbital_raster::layout(1)[0];
    let mut painter = placed::artwork_prepared(
        path,
        placed::drawing_document(&source, options.background),
        options,
        Format::Gif,
        60.,
        &work,
        slot.center,
        slot.side,
        prepared,
    );
    let half = slot.side / 2.;
    for ordinal in (0..sequence.len()).step_by(sequence.len() / 4) {
        let (lo, hi) = primitive_ink_bounds(&painter(ordinal, ts).unwrap());
        assert!(lo.x < hi.x && lo.y < hi.y);
        assert!(
            lo.x >= slot.center.x - half
                && hi.x <= slot.center.x + half
                && lo.y >= slot.center.y - half
                && hi.y <= slot.center.y + half,
            "turntable ink exceeds its slot at frame {ordinal}: {lo:?}..{hi:?}"
        );
    }
    assert!(
        (fitted - expected).abs() < 1e-5,
        "turntable fitted {fitted:.4} Å, expected {expected:.4} Å from the wider endpoint"
    );
}

/// A Path box zoomed 2× exports its orbital panel zoomed 2× about the panel's
/// middle, the fitted path and orbital first, as the box frames them.
#[test]
fn a_zoomed_path_box_exports_its_orbital_panel_zoomed() {
    let center = reshiki::document::Point::new(360., 300.);
    let ink = |zoom: f32| {
        let (mut app, _, _) = orbital_diagram::tests::surface_app();
        let _ = app.update(orbital_diagram::select_for_export(
            PathOrbital::Canonical(orbital_diagram::tests::HOMO),
            true,
        ));
        app.xtb_set_box_view(|view| view.zoom = zoom);
        let source = app.orbital_export_source().unwrap();
        let Motion::Orbitals(panels) = &source.motion else {
            panic!("expected orbital panels")
        };
        let path = &panels[0].path;
        let work = Work::default();
        let indices: Vec<_> = (0..path.animation.frames()).collect();
        let prepared = placed::prepare_artwork(path, &indices, &work).unwrap();
        let mut painter = placed::artwork_prepared(
            path,
            placed::drawing_document(&source, Background::White),
            Options {
                orbital: true,
                ..Options::default()
            },
            Format::Gif,
            0.,
            &work,
            center,
            240.,
            prepared,
        );
        primitive_ink_bounds(&painter(0, indices[indices.len() / 2]).unwrap())
    };
    let (lo1, hi1) = ink(1.);
    let (lo2, hi2) = ink(2.);
    // Bounds include strokes, which do not scale with the model: near 2×.
    let ratio = [
        (hi2.x - lo2.x) / (hi1.x - lo1.x),
        (hi2.y - lo2.y) / (hi1.y - lo1.y),
    ];
    assert!(
        ratio.iter().all(|r| (1.8..=2.25).contains(r)),
        "2× doubles the ink: {lo1:?}..{hi1:?} → {lo2:?}..{hi2:?}"
    );
    let middle = |lo: f32, hi: f32| (lo + hi) / 2.;
    for (one, two, c) in [
        (middle(lo1.x, hi1.x), middle(lo2.x, hi2.x), center.x),
        (middle(lo1.y, hi1.y), middle(lo2.y, hi2.y), center.y),
    ] {
        assert!(((two - c) - 2. * (one - c)).abs() < 12., "about the middle");
    }
}

fn dock_panel_ink_width(style: reshiki::models3d::Style) -> usize {
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    let _ = app.update(orbital_diagram::select_for_export(
        PathOrbital::Canonical(orbital_diagram::tests::HOMO),
        true,
    ));
    app.xtb_set_box_view(|view| view.style = style);
    let source = app.orbital_export_source().unwrap();
    let Motion::Orbitals(panels) = &source.motion else {
        panic!("expected orbital panels")
    };
    let path = &panels[0].path;
    assert_eq!(path.animation.style, style);
    let work = Work::default();
    let indices: Vec<_> = (0..path.animation.frames()).collect();
    let prepared = placed::prepare_artwork(path, &indices, &work).unwrap();
    let mut painter = placed::artwork_prepared(
        path,
        placed::drawing_document(&source, Background::White),
        Options {
            orbital: true,
            ..Options::default()
        },
        Format::Gif,
        0.,
        &work,
        reshiki::document::Point::new(360., 300.),
        240.,
        prepared,
    );
    let frame = painter(0, indices[indices.len() / 2]).unwrap();
    // Test the unclipped artwork on both axes before compositing the slot.
    let (lo, hi) = primitive_ink_bounds(&frame);
    assert!(
        lo.x > 240. && hi.x < 480. && lo.y > 180. && hi.y < 420.,
        "{lo:?}..{hi:?}"
    );
    let pixels = crate::app::models3d::thumbnail::raster_animation_frame(
        placed::frame_svg(&frame, Background::Transparent, "").unwrap(),
        720,
        720.,
        true,
    )
    .unwrap();
    let mut left = 720;
    let mut right = 0;
    for (i, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] > 0 {
            left = left.min(i % 720);
            right = right.max(i % 720);
        }
    }
    assert!(left <= right);
    let width = right - left + 1;
    eprintln!("{style:?}: {width} px in a 240-unit slot");
    width
}

fn primitive_ink_bounds(
    artwork: &[reshiki::scene::Primitive],
) -> (reshiki::document::Point, reshiki::document::Point) {
    let (lo, hi) = reshiki::scene::bounds(artwork);
    // scene::bounds includes four physical points of empty export-page margin
    // on every side. At 42 / 14.4 world units per point this is 11.6667 units,
    // already larger than the 9.6-unit margin around a 92%-filled 240-unit
    // model slot. Remove only that page margin, retaining all primitive control
    // points and stroke widths before checking whether the actual ink fits.
    let page_margin = reshiki::style::DEFAULT.world(4.);
    (
        lo.offset(page_margin, page_margin),
        hi.offset(-page_margin, -page_margin),
    )
}

#[test]
fn dense_grids_keep_positive_model_space_and_bound_complete_track_labels() {
    let label = "HOMO−123 · diffuse π orbital (C1–C6) · extremelylongunbrokenorbitalcharactertrack · LASTTOKEN";
    for count in [4, 12, 51, 121] {
        let slots = orbital_raster::layout(count);
        assert_eq!(slots.len(), count);
        for slot in &slots {
            assert!(slot.side > 10., "dense grid lost its molecular panel");
            assert!(slot.label_y > slot.center.y + slot.side / 2.);
            assert!(
                slot.label_y + 2. * slot.leading
                    <= slot.center.y + slot.side / 2. + slot.label_height
            );
            let svg = orbital_raster::label_svg(label, slot, Background::Transparent);
            assert!(svg.matches("<text ").count() <= 3);
            assert!(svg.contains("lengthAdjust=\"spacingAndGlyphs\""));
            let text: String = svg
                .split("</text>")
                .filter_map(|part| part.rsplit_once('>').map(|(_, text)| text))
                .flat_map(str::chars)
                .filter(|character| !character.is_whitespace())
                .collect();
            assert_eq!(
                text,
                label
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect::<String>()
            );
        }
        // Render one complete long label in a real dense slot. Its viewport
        // confines all text ink to the label area, clear of every molecule.
        let slot = slots.last().unwrap();
        let svg = placed::frame_svg(
            &[],
            Background::Transparent,
            &orbital_raster::label_svg(label, slot, Background::Transparent),
        )
        .unwrap();
        let pixels =
            crate::app::models3d::thumbnail::raster_animation_frame(svg, 720, 720., true).unwrap();
        let left = slot.center.x - slot.width / 2.;
        let right = slot.center.x + slot.width / 2.;
        let top = slot.center.y + slot.side / 2.;
        let bottom = top + slot.label_height;
        let mut visible = 0;
        for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] == 0 {
                continue;
            }
            visible += 1;
            let x = (index % 720) as f32;
            let y = (index / 720) as f32;
            assert!(x + 1. >= left && x <= right && y + 1. >= top && y <= bottom);
        }
        assert!(visible > 20, "dense label rendered no visible text");
    }
}

#[test]
fn orbital_readout_is_optional_and_identifies_the_turntable_saddle() {
    let (source, panels) = fixture(1);
    let work = Work::default();
    for (plot, turntable) in [(false, false), (false, true), (true, true)] {
        let options = Options {
            plot,
            turntable,
            ..Options::default()
        };
        let mut draw =
            orbital_raster::renderer(&panels, &source, options, Format::Gif, 0., &work).unwrap();
        let svg = draw(0, panels[0].path.animation.ts).unwrap();
        assert_eq!(svg.contains("TS‡"), plot && turntable);
        assert_eq!(svg.contains("ΔE"), plot);
        if !plot {
            assert!(!svg.contains("Frame ") && !svg.contains("frame "));
        }
    }
}
