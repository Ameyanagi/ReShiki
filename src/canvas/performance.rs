//! Opt-in release-mode measurements of the actual canvas Program path.
use super::*;
use iced::advanced::renderer::Headless;
use iced::widget::canvas::Program;
use std::{hint::black_box, time::Instant};

fn sample_moves(count: usize, mut run: impl FnMut(usize)) -> Vec<f64> {
    let mut samples = Vec::new();
    for i in 0..count {
        let start = Instant::now();
        run(i);
        samples.push(start.elapsed().as_secs_f64() * 1_000.);
    }
    samples.sort_by(f64::total_cmp);
    samples
}

fn measure(name: &str, count: usize, mut run: impl FnMut(usize)) {
    for i in 0..3 {
        run(i);
    }
    let samples = sample_moves(count, &mut run);
    println!(
        "PERF,{name},{count},{:.4},{:.4},{:.4}",
        samples[count / 2],
        samples[(count * 95 / 100).min(count - 1)],
        samples.iter().sum::<f64>() / count as f64
    );
    // Opt-in, process-wide requested Rust bytes. Run this test alone with one
    // test thread. Fixture creation, CPU samples and printing precede reset;
    // renderer-internal allocations are included, native/GPU/RSS bytes are not.
    // This extra pass reuses the outlines prepared by the timed pass above.
    if std::env::var("RESHIKI_PERF_ALLOCATIONS").as_deref() == Ok("1") {
        let baseline = crate::allocation_metrics::reset();
        for i in 0..count {
            run(i);
        }
        let snapshot = crate::allocation_metrics::snapshot();
        println!(
            "ALLOC,{name},{count},{},{},{},{}",
            snapshot.allocated_bytes,
            snapshot.allocation_count,
            snapshot.peak_bytes.saturating_sub(baseline),
            snapshot.live_bytes as i128 - baseline as i128,
        );
    }
}

#[tokio::test]
#[ignore = "Canvas grid profiling; requires a headless renderer"]
async fn manual_dense_grid_cache() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    println!("Renderer: {}", renderer.name());
    let doc = Document::default();
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    canvas.grid = true;
    canvas.camera.zoom = 10. / doc.drawing_style.bond_length_world;
    let bounds = Rectangle::with_size(iced::Size::new(3840., 2160.));
    let state = State::default();
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    measure("4k_grid_rebuilt", 30, |_| {
        state.grid.borrow().geometry.clear();
        black_box(canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        ));
    });
    measure("4k_grid_cached", 30, |_| {
        black_box(canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        ));
    });
}

#[tokio::test]
#[ignore = "Release-mode canvas workload profiling; requires a headless renderer"]
async fn manual_loaded_canvas_workloads() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    println!("Renderer: {}", renderer.name());
    let original: Document =
        serde_json::from_str(include_str!("../../assets/examples/shortcut-examples.rsk")).unwrap();
    let iterations = std::env::var("RESHIKI_PERF_ITERATIONS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(20)
        .max(1);
    let bounds = Rectangle::with_size(iced::Size::new(1066., 570.));
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    for copies in [1, 4] {
        let mut doc = original.clone();
        let (lo, hi) = original.bounds();
        for copy in 1..copies {
            reshiki::editing::append(
                &mut doc,
                &original,
                World::new((hi.x - lo.x + 100.) * copy as f32, 0.),
            );
        }
        let ids = doc.all_ids();
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.camera = Camera {
            center: World::new(378., 294.),
            zoom: 0.5,
        };
        let point = Point::new(350., 250.);
        let cursor = mouse::Cursor::Available(point);
        let mut state = State {
            cursor: Some(point),
            ..Default::default()
        };
        measure(
            &format!("gallery_{copies}x_unselected_draw"),
            iterations,
            |_| {
                black_box(canvas.draw(&state, &renderer, &Theme::Light, bounds, cursor));
            },
        );
        canvas.selected = &ids;
        measure(
            &format!("gallery_{copies}x_selected_draw"),
            iterations,
            |_| {
                black_box(canvas.draw(&state, &renderer, &Theme::Light, bounds, cursor));
            },
        );
        measure(
            &format!("gallery_{copies}x_pointer_hit"),
            iterations,
            |_| {
                black_box(canvas.mouse_interaction(&state, bounds, cursor));
            },
        );
        state.gesture = Some(Gesture::Move {
            start: canvas.camera.world(point, bounds),
            ids: ids.clone(),
            clicked: vec![ids[0]],
        });
        measure(&format!("gallery_{copies}x_drag_all"), iterations, |i| {
            state.cursor = Some(point + Vector::new(20. + i as f32, 15.));
            black_box(canvas.draw(&state, &renderer, &Theme::Light, bounds, cursor));
            black_box(canvas.mouse_interaction(&state, bounds, cursor));
        });
        let partial = &ids[..2];
        canvas.selected = partial;
        state.gesture = Some(Gesture::Move {
            start: canvas.camera.world(point, bounds),
            ids: partial.to_vec(),
            clicked: partial.to_vec(),
        });
        measure(
            &format!("gallery_{copies}x_drag_partial"),
            iterations,
            |i| {
                state.cursor = Some(point + Vector::new(20. + i as f32, 15.));
                black_box(canvas.draw(&state, &renderer, &Theme::Light, bounds, cursor));
            },
        );
        canvas.selected = &ids;
        state.gesture = None;
        measure(&format!("gallery_{copies}x_pan"), iterations, |i| {
            canvas.camera.center.x = 378. + i as f32;
            black_box(canvas.draw(&state, &renderer, &Theme::Light, bounds, cursor));
        });
        measure(&format!("gallery_{copies}x_zoom"), iterations, |i| {
            canvas.camera.zoom = 0.45 + (i % 20) as f32 * 0.005;
            black_box(canvas.draw(&state, &renderer, &Theme::Light, bounds, cursor));
        });
        assert_eq!(doc.atoms.len(), original.atoms.len() * copies);
    }
}

/// An unchanged drawing redrawn with the Select tool and nothing selected,
/// in view and with the whole drawing off-screen.
#[tokio::test]
#[ignore = "Release-mode idle redraw profiling; requires a headless renderer"]
async fn manual_idle_redraw_workloads() {
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("Headless renderer");
    println!("Renderer: {}", renderer.name());
    let gallery: Document =
        serde_json::from_str(include_str!("../../assets/examples/shortcut-examples.rsk")).unwrap();
    let bounds = Rectangle::with_size(iced::Size::new(1066., 570.));
    let point = Point::new(350., 250.);
    let cursor = mouse::Cursor::Available(point);
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    for copies in [1, 4, 16] {
        let mut doc = Document::default();
        for copy in 0..copies {
            let offset = World::new((copy % 4) as f32 * 1800., (copy / 4) as f32 * 1800.);
            reshiki::editing::append(&mut doc, &gallery, offset);
        }
        let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        let state = State {
            cursor: Some(point),
            ..Default::default()
        };
        for (place, center) in [
            ("onscreen", World::new(378., 294.)),
            ("offscreen", World::new(-50_000., -50_000.)),
        ] {
            canvas.camera = Camera { center, zoom: 0.5 };
            measure(&format!("gallery_{copies}x_{place}_idle_draw"), 30, |_| {
                black_box(canvas.draw(&state, &renderer, &Theme::Light, bounds, cursor));
            });
        }
    }
}

/// Previews over the gallery at 1×, 4× and 16×: hovering a ring or template,
/// drawing a bond, moving part of a molecule, and panning. "Onscreen" keeps
/// the gallery in view; "offscreen" moves the camera away from all of it.
#[tokio::test]
#[ignore = "Release-mode canvas preview profiling; requires a headless renderer"]
async fn manual_preview_workloads() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    println!("Renderer: {}", renderer.name());
    let original: Document =
        serde_json::from_str(include_str!("../../assets/examples/shortcut-examples.rsk")).unwrap();
    let iterations = std::env::var("RESHIKI_PERF_ITERATIONS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(20)
        .max(1);
    let template = reshiki::templates::LIBRARY
        .iter()
        .find(|t| t.name == "Cyclohexane")
        .unwrap();
    let bounds = Rectangle::with_size(iced::Size::new(1066., 570.));
    let length = original.drawing_style.bond_length_world;
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    for copies in [1, 4, 16] {
        let mut doc = original.clone();
        let (lo, hi) = original.bounds();
        for copy in 1..copies {
            reshiki::editing::append(
                &mut doc,
                &original,
                World::new((hi.x - lo.x + 100.) * copy as f32, 0.),
            );
        }
        // The lowest end carbon of the first copy: bonds start there, and it
        // moves with its neighbor.
        let degree = |id| doc.bonds.iter().filter(|b| b.a == id || b.b == id).count();
        let end = doc
            .atoms
            .iter()
            .filter(|a| a.element == "C" && degree(a.id) == 1)
            .max_by(|a, b| a.position.y.total_cmp(&b.position.y))
            .unwrap();
        let (end, end_position) = (end.id, end.position);
        let neighbor = doc
            .bonds
            .iter()
            .find_map(|b| match (b.a == end, b.b == end) {
                (true, _) => Some(b.b),
                (_, true) => Some(b.a),
                _ => None,
            })
            .unwrap();
        // Empty paper below the gallery, with the gallery in the top half.
        let free = World::new(end_position.x, hi.y + 4. * length);
        let onscreen = Camera {
            center: World::new(end_position.x, hi.y),
            zoom: 0.5,
        };
        let offscreen = Camera {
            center: World::new(-100_000., -100_000.),
            zoom: 0.5,
        };
        for (view, camera) in [("onscreen", onscreen), ("offscreen", offscreen)] {
            let name = |workload: &str| format!("g{copies}x_{view}_{workload}");
            let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
            canvas.camera = camera;
            // Offscreen, the preview stays in view over empty paper.
            let hover = if view == "onscreen" {
                camera.screen(free, bounds)
            } else {
                Point::new(500., 300.)
            };
            let start = camera.screen(end_position, bounds);
            let mut state = State {
                cursor: Some(hover),
                ..Default::default()
            };
            let draw = |canvas: &MoleculeCanvas<'_>, state: &State| {
                let cursor = mouse::Cursor::Available(state.cursor.unwrap());
                black_box(canvas.draw(state, &renderer, &Theme::Light, bounds, cursor));
            };
            measure(&name("idle"), iterations, |_| draw(&canvas, &state));
            canvas.tool = Tool::RingPreset(reshiki::rings::Preset::Benzene);
            measure(&name("ring_preset_hover"), iterations, |i| {
                state.cursor = Some(hover + Vector::new((i % 8) as f32, 0.));
                draw(&canvas, &state);
            });
            state.cursor = Some(hover);
            measure(&name("ring_preset_hover_still"), iterations, |_| {
                draw(&canvas, &state)
            });
            canvas.tool = Tool::Template;
            canvas.template = Some((template, reshiki::templates::Anchor::Auto));
            measure(&name("template_hover"), iterations, |i| {
                state.cursor = Some(hover + Vector::new((i % 8) as f32, 0.));
                draw(&canvas, &state);
            });
            canvas.template = None;
            canvas.tool = Tool::Bond(1);
            state.gesture = Some(Gesture::Draw {
                start: end_position,
                pressed: end_position,
                id: Some(end),
                text: None,
            });
            measure(&name("bond_drag"), iterations, |i| {
                state.cursor = Some(start + Vector::new(30. + (i % 8) as f32, -10.));
                draw(&canvas, &state);
            });
            canvas.tool = Tool::Select;
            let moving = [end, neighbor];
            canvas.selected = &moving;
            state.gesture = Some(Gesture::Move {
                start: end_position,
                ids: moving.to_vec(),
                clicked: moving.to_vec(),
            });
            measure(&name("partial_move"), iterations, |i| {
                state.cursor = Some(start + Vector::new(10. + (i % 8) as f32, 5.));
                draw(&canvas, &state);
            });
        }
        let (lo, hi) = doc.bounds();
        let fit = (bounds.width / (hi.x - lo.x)).min(bounds.height / (hi.y - lo.y)) * 0.9;
        let center = World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
        for (view, zoom) in [("fit", fit), ("half", 0.5)] {
            let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
            canvas.tool = Tool::Select;
            let state = State::default();
            measure(&format!("g{copies}x_{view}_pan"), iterations, |i| {
                canvas.camera = Camera {
                    center: center.offset((i % 16) as f32 / zoom, 0.),
                    zoom,
                };
                black_box(canvas.draw(
                    &state,
                    &renderer,
                    &Theme::Light,
                    bounds,
                    mouse::Cursor::Unavailable,
                ));
            });
        }
        assert_eq!(doc.atoms.len(), original.atoms.len() * copies);
    }
}

/// Read back rendered pixels: cache reuse must not change a drawing, and a
/// rigid drag preview must agree with committing that translation.
#[tokio::test]
#[ignore = "Pixel regression check; requires a headless renderer"]
async fn cached_canvas_matches_fresh_edits_and_committed_drag() {
    use iced::advanced::Renderer as _;
    use iced::advanced::graphics::geometry::Renderer as _;
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let bounds = Rectangle::with_size(iced::Size::new(800., 500.));
    let mut doc: Document =
        serde_json::from_str(include_str!("../../assets/examples/shortcut-examples.rsk")).unwrap();
    let ids = doc.all_ids();
    let render = |renderer: &mut Renderer, doc: &Document, state: &State, camera: Camera| {
        let mut canvas = tests::chain_canvas(doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.selected = &ids;
        canvas.camera = camera;
        renderer.reset(bounds);
        for layer in canvas.draw(
            state,
            renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        ) {
            renderer.draw_geometry(layer);
        }
        Headless::screenshot(renderer, iced::Size::new(800, 500), 1., Color::WHITE)
    };
    let camera = Camera {
        center: World::new(378., 294.),
        zoom: 0.5,
    };
    let state = State::default();
    let original = render(&mut renderer, &doc, &state, camera);
    assert_eq!(original, render(&mut renderer, &doc, &state, camera));
    let before = doc.clone();
    doc.annotations[0].text = "Edited NH2 caption".into();
    doc.annotations[0].format.style.bold = true;
    doc.annotations[0].format.style.color = reshiki::palette::Color::Custom([180, 60, 40]);
    doc.translate(&ids[..2], 30., 10.);
    let mut history = reshiki::document::History::default();
    history.commit(before, &doc);
    for view in [
        camera,
        Camera {
            center: World::new(300., 250.),
            zoom: 0.7,
        },
    ] {
        assert_eq!(
            render(&mut renderer, &doc, &state, view),
            render(&mut renderer, &doc, &State::default(), view)
        );
    }
    assert!(history.undo(&mut doc));
    assert_eq!(original, render(&mut renderer, &doc, &state, camera));
    assert!(history.redo(&mut doc));
    assert_eq!(
        render(&mut renderer, &doc, &state, camera),
        render(&mut renderer, &doc, &State::default(), camera)
    );

    let point = Point::new(300., 200.);
    let delta = World::new(40., 30.);
    let drag = State {
        gesture: Some(Gesture::Move {
            start: camera.world(point, bounds),
            ids: ids.clone(),
            clicked: vec![ids[0]],
        }),
        cursor: Some(point + Vector::new(delta.x * camera.zoom, delta.y * camera.zoom)),
        ..Default::default()
    };
    let preview = render(&mut renderer, &doc, &drag, camera);
    doc.translate(&ids, delta.x, delta.y);
    let committed = render(&mut renderer, &doc, &state, camera);
    // Algebraically equivalent camera/point translations can differ by a few
    // floating-point ulps at antialiased edges; bound both area and mean error.
    let changed = preview
        .as_chunks::<4>()
        .0
        .iter()
        .zip(committed.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
        .count();
    let error: u64 = preview
        .iter()
        .zip(&committed)
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    assert!(
        changed < 800 * 500 / 1000,
        "{changed} significantly different pixels"
    );
    assert!(
        (error as f64 / preview.len() as f64) < 0.1,
        "Mean channel error {error}"
    );
}

/// Compare optimized selection decorations with the pre-cache drawing path,
/// including clipping at viewport edges and the page-fit marker policy.
#[tokio::test]
#[ignore = "Pixel regression check; requires a headless renderer"]
async fn selection_markers_match_unculled_reference() {
    use iced::advanced::Renderer as _;
    use iced::advanced::graphics::geometry::Renderer as _;
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let doc: Document =
        serde_json::from_str(include_str!("../../assets/examples/shortcut-examples.rsk")).unwrap();
    let bounds = Rectangle::with_size(iced::Size::new(800., 500.));
    let all = doc.all_ids();
    for ids in [&all[..], &all[..2]] {
        let markers = markers::Markers::new(&doc, ids);
        let grouped = doc.outer_selected_groups(ids);
        for zoom in [0.08, 0.12, 0.5, 1.25, 2.5] {
            for center in [World::new(378., 294.), World::new(750., 580.)] {
                let camera = Camera { center, zoom };
                let mut render = |reference| {
                    renderer.reset(bounds);
                    let mut frame = layered::Frame::new(&renderer, bounds.size());
                    if reference {
                        draw_reference_atom_markers(&mut frame, &doc, ids, camera, bounds, true);
                        for annotation in doc.annotations.iter().filter(|a| {
                            ids.contains(&a.id)
                                && !doc.groups.iter().any(|group| {
                                    grouped.contains(&group.id) && group.members.contains(&a.id)
                                })
                        }) {
                            let (width, height) = annotation.size();
                            frame.stroke(
                                &Path::rectangle(
                                    camera.screen(annotation.position, bounds),
                                    iced::Size::new(width * zoom, height * zoom),
                                ),
                                Stroke::default().with_color(Color::from_rgb8(20, 130, 112)),
                            );
                        }
                    } else {
                        markers.draw(&mut frame, camera, bounds, true);
                    }
                    for geometry in frame.finish() {
                        renderer.draw_geometry(geometry);
                    }
                    Headless::screenshot(&mut renderer, iced::Size::new(800, 500), 1., Color::WHITE)
                };
                assert_eq!(
                    render(false),
                    render(true),
                    "zoom {zoom}, center {center:?}"
                );
            }
        }
    }
}

fn draw_reference_atom_markers(
    frame: &mut layered::Frame<'_>,
    doc: &Document,
    ids: &[u64],
    camera: Camera,
    bounds: Rectangle,
    selected: bool,
) {
    // At page-fit zoom the selection box is more useful than overlapping atom rings.
    if selected && ids.len() > 1 && camera.zoom < 0.12 {
        return;
    }
    let marker_scale = camera.zoom.clamp(0.15, 1.);
    for bond in doc.bonds.iter().filter(|b| doc.bond_visible(b.a, b.b)) {
        if ids.contains(&bond.a)
            && ids.contains(&bond.b)
            && let Some((a, b)) = doc.atom(bond.a).zip(doc.atom(bond.b))
        {
            frame.stroke(
                &Path::line(
                    camera.screen(a.position, bounds),
                    camera.screen(b.position, bounds),
                ),
                Stroke::default()
                    .with_width(7.0 * marker_scale)
                    .with_color(Color::from_rgba8(19, 135, 116, 0.16)),
            );
        }
    }
    for id in ids {
        if let Some(atom) = doc.atom(*id).filter(|a| doc.atom_visible(a.id)) {
            let circle = Path::circle(camera.screen(atom.position, bounds), 8.0 * marker_scale);
            if selected {
                frame.fill(&circle, Color::from_rgba8(19, 135, 116, 0.12));
            }
            frame.stroke(
                &circle,
                Stroke::default()
                    .with_width((if selected { 1.8 } else { 1.4 }) * marker_scale.sqrt())
                    .with_color(rgb([19, 135, 116])),
            );
        }
    }
}

/// Run against a saved reactor drawing using RESHIKI_PERF_EQUIPMENT_DRAWING.
#[tokio::test]
#[ignore = "Equipment preview timing on a user-supplied drawing and headless renderer"]
async fn manual_equipment_preview_workloads() {
    let path = std::env::var_os("RESHIKI_PERF_EQUIPMENT_DRAWING")
        .expect("Set RESHIKI_PERF_EQUIPMENT_DRAWING to a saved reactor drawing");
    let doc = Document::from_json(&std::fs::read(path).unwrap()).unwrap();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("Headless renderer");
    let iterations = std::env::var("RESHIKI_PERF_ITERATIONS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(20)
        .max(1);
    let bounds = Rectangle::with_size(iced::Size::new(1200., 700.));
    let (lo, hi) = doc.bounds();
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    canvas.camera = Camera {
        center: World::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5),
        zoom: (940. / (hi.x - lo.x)).min(440. / (hi.y - lo.y)),
    };
    let mfc = reshiki::equipment::builtin::find("reshiki/mass-flow-controller").unwrap();
    let hover = Point::new(540., 605.);
    let mut state = State {
        cursor: Some(hover),
        ..Default::default()
    };
    canvas.tool = Tool::Equipment;
    canvas.piece = Some(&mfc);
    println!(
        "Equipment fixture: {} pieces, {} connections; {}",
        doc.graphics
            .iter()
            .filter(|graphic| graphic.piece.is_some())
            .count(),
        doc.seats.len(),
        renderer.name()
    );
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    let draw = |canvas: &MoleculeCanvas<'_>, state: &State| {
        black_box(canvas.draw(
            state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Available(state.cursor.unwrap()),
        ));
    };
    measure("equipment_stationary_placement", iterations, |_| {
        draw(&canvas, &state)
    });
    measure("equipment_moving_placement", iterations, |i| {
        state.cursor = Some(hover + Vector::new((i % 8) as f32 * 3., 0.));
        draw(&canvas, &state);
    });

    let graphic = doc
        .graphics
        .iter()
        .find(|graphic| graphic.piece.is_some())
        .expect("The fixture must contain placed equipment");
    let ids = [graphic.id];
    let start = graphic.origin;
    let from = canvas.camera.screen(start, bounds);
    canvas.piece = None;
    canvas.tool = Tool::Select;
    canvas.selected = &ids;
    state.gesture = Some(Gesture::Move {
        start,
        ids: ids.to_vec(),
        clicked: ids.to_vec(),
    });
    let at = from + Vector::new(16., 10.);
    state.cursor = Some(at);
    measure("equipment_stationary_drag", iterations, |_| {
        draw(&canvas, &state)
    });
    measure("equipment_moving_drag", iterations, |i| {
        state.cursor = Some(at + Vector::new((i % 8) as f32 * 3., 0.));
        draw(&canvas, &state);
    });
}

/// A planar molecule with its 3D model shown beside it: heavy atoms in the xy
/// plane at 1.39 Å spacing, hydrogens on `hydrogens`' parents.
fn planar_model(
    heavy: &[[f32; 3]],
    bonds: &[(usize, usize, u8)],
    hydrogens: &[(usize, [f32; 3])],
) -> Document {
    use reshiki::models3d::{Display, ForceField, Hydrogen, Model3d, Placed};
    let mut doc = Document::default();
    let ids: Vec<u64> = heavy
        .iter()
        .map(|p| doc.add_atom("C", World::new(p[0] * 30., -p[1] * 30.)))
        .collect();
    for &(a, b, order) in bonds {
        doc.add_bond(ids[a], ids[b], order, "plain");
    }
    let atoms = heavy
        .iter()
        .zip(&ids)
        .map(|(xyz, &id)| Placed { id, xyz: *xyz })
        .collect();
    let hydrogens = hydrogens
        .iter()
        .map(|&(parent, xyz)| Hydrogen {
            parent: ids[parent],
            xyz,
        })
        .collect();
    doc.models
        .push(Model3d::new(&doc, atoms, hydrogens, ForceField::Mmff94s));
    reshiki::models3d::require_version(&mut doc);
    assert!(reshiki::models3d::set_display(&mut doc, 0, Display::Both));
    // Tilt the plane 55° so the surface has front and back lobes.
    let half = 55f32.to_radians() / 2.;
    doc.models[0].rotation = [half.cos(), half.sin(), 0., 0.];
    doc
}

/// A linear acene of `rings` fused rings: 4n + 2 carbons, 2n + 4 hydrogens.
fn acene(rings: usize) -> Document {
    let r = 1.39f32;
    let h = r * 3f32.sqrt() / 2.;
    // Two rows of zigzag carbons; ring k spans columns k and k + 1.
    let mut heavy = Vec::new();
    for k in 0..=rings {
        let x = k as f32 * 2. * h;
        heavy.push([x, r, 0.]);
        heavy.push([x, -r, 0.]);
    }
    for k in 0..rings {
        let x = (2 * k + 1) as f32 * h;
        heavy.push([x, r * 1.5 + 0.5 * r, 0.]);
        heavy.push([x, -(r * 1.5 + 0.5 * r), 0.]);
    }
    let cols = rings + 1;
    let mut bonds = Vec::new();
    for k in 0..cols {
        bonds.push((2 * k, 2 * k + 1, 1));
    }
    for k in 0..rings {
        let (top, bottom) = (2 * cols + 2 * k, 2 * cols + 2 * k + 1);
        bonds.push((2 * k, top, 2));
        bonds.push((top, 2 * k + 2, 1));
        bonds.push((2 * k + 1, bottom, 1));
        bonds.push((bottom, 2 * k + 3, 2));
    }
    let mut hydrogens = Vec::new();
    for k in 0..rings {
        let x = (2 * k + 1) as f32 * h;
        hydrogens.push((2 * cols + 2 * k, [x, 2. * r + 1.08, 0.]));
        hydrogens.push((2 * cols + 2 * k + 1, [x, -(2. * r + 1.08), 0.]));
    }
    for (end, x) in [(0, -1.08f32), (2 * rings, 2. * rings as f32 * h + 1.08)] {
        hydrogens.push((end, [x, r + 0.5, 0.]));
        hydrogens.push((end + 1, [x, -(r + 0.5), 0.]));
    }
    planar_model(&heavy, &bonds, &hydrogens)
}

/// Translating and turning a 3D model with an orbital, beside another object
/// so the move is partial. `RESHIKI_PERF_ITERATIONS` sets the frame count.
#[tokio::test]
#[ignore = "Release-mode orbital canvas profiling; requires a headless renderer"]
async fn manual_orbital_drag() {
    use reshiki::models3d::surface::draw::demo_on_this_thread;
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    println!("Renderer: {}", renderer.name());
    let iterations = std::env::var("RESHIKI_PERF_ITERATIONS")
        .ok()
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or(30)
        .max(1);
    let bounds = Rectangle::with_size(iced::Size::new(1500., 950.));
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    for (name, mut doc) in [("benzene", acene(1)), ("heptacene", acene(7))] {
        let atoms: Vec<u64> = doc.atoms.iter().map(|a| a.id).collect();
        let atom_count = atoms.len() + doc.models[0].hydrogens.len();
        let rotation = doc.models[0].rotation;
        // A second object far away keeps the move partial.
        let (lo, hi) = doc.bounds();
        doc.add_atom("N", World::new(hi.x + 600., lo.y));
        let (lo, hi) = doc.bounds();
        let center = World::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.);
        let zoom = (bounds.width / (hi.x - lo.x)).min(bounds.height / (hi.y - lo.y)) * 0.8;
        let start = doc.atoms[0].position;
        for opacity in [100, 50] {
            demo_on_this_thread(Some(&format!("pi,look=shaded,opacity={opacity}"))).unwrap();
            let label = |what: &str| format!("{name}_{atom_count}atoms_opacity{opacity}_{what}");
            // The scene of the moved molecule alone, translated each frame.
            let part = reshiki::editing::preserved_expansion_selection(&doc, &atoms).unwrap();
            measure(&label("scene_build"), iterations, |i| {
                let mut moved = part.clone();
                moved.translate(&atoms, 1. + i as f32, 0.5);
                black_box(reshiki::scene::primitives(&moved));
            });
            let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
            canvas.camera = Camera { center, zoom };
            canvas.tool = Tool::Select;
            canvas.selected = &atoms;
            let origin = canvas.camera.screen(start, bounds);
            let mut state = State {
                cursor: Some(origin),
                gesture: Some(Gesture::Move {
                    start,
                    ids: atoms.clone(),
                    clicked: atoms.clone(),
                }),
                ..Default::default()
            };
            measure(&label("canvas_drag_frame"), iterations, |i| {
                state.cursor = Some(origin + Vector::new(12. + 3. * i as f32, 4.));
                let cursor = mouse::Cursor::Available(state.cursor.unwrap());
                black_box(canvas.draw(&state, &renderer, &Theme::Light, bounds, cursor));
            });

            doc.models[0].turning = true;
            doc.models[0].rotation = rotation;
            measure(&label("turn_scene_build"), iterations, |_| {
                let model = &mut doc.models[0];
                model.rotation = reshiki::models3d::turn(model.rotation, 1., 0.3, false);
                black_box(reshiki::scene::primitives(&doc));
            });

            doc.models[0].rotation = rotation;
            let state = State::default();
            measure(&label("canvas_turn_frame"), iterations, |_| {
                let model = &mut doc.models[0];
                model.rotation = reshiki::models3d::turn(model.rotation, 1., 0.3, false);
                let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
                canvas.camera = Camera { center, zoom };
                canvas.tool = Tool::Select;
                canvas.selected = &atoms;
                black_box(canvas.draw(
                    &state,
                    &renderer,
                    &Theme::Light,
                    bounds,
                    mouse::Cursor::Unavailable,
                ));
            });
            doc.models[0].turning = false;
            doc.models[0].rotation = rotation;
        }
        demo_on_this_thread(None).unwrap();
    }
}

#[tokio::test]
#[ignore = "Orbital drag pixel regression check; requires a headless renderer"]
async fn rigid_partial_orbital_drag_matches_whole_preview_and_reuses_tiles() {
    use reshiki::models3d::surface::draw::demo_on_this_thread;

    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let size = iced::Size::new(800, 500);
    let bounds = Rectangle::with_size(iced::Size::new(size.width as f32, size.height as f32));
    let mut doc = acene(1);
    let ids = doc.all_ids();
    doc.translate(&ids, -76.34, 0.);
    doc.add_atom("N", World::new(doc.bounds().1.x + 250., 0.));
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    canvas.camera = Camera {
        center: World::new(60., 0.),
        zoom: 1.25,
    };
    canvas.selected = &ids;
    canvas.tool = Tool::Select;
    canvas.smart_guides = false;
    // Drag from a different atom so the first atom's rounding can lose part of the delta.
    let origin = canvas.camera.screen(doc.atoms[2].position, bounds);
    let drag = |state: &mut State, dx| {
        state.cursor = Some(origin + Vector::new(dx, 0.));
        state.gesture = Some(Gesture::Move {
            start: canvas.camera.world(origin, bounds),
            ids: ids.clone(),
            clicked: ids.clone(),
        });
    };
    let mut shot = |state: &State, split| drag_pixels(&canvas, state, &mut renderer, bounds, split);
    for opacity in [100, 50] {
        demo_on_this_thread(Some(&format!("pi,look=shaded,opacity={opacity}"))).unwrap();
        let mut state = State::default();
        let mut reference = State::default();
        for (frame, dx) in [12., 24., 48.].into_iter().enumerate() {
            drag(&mut state, dx);
            drag(&mut reference, dx);
            models3d::TILE_RENDERS.set(0);
            render::DRAWN_PRIMITIVES.set(0);
            let retained = shot(&state, true);
            {
                let cache = state.scene.borrow();
                let scene = cache
                    .retained_moved_scene()
                    .expect("fractional drag must retain the moved scene");
                let alpha = opacity as f32 / 100.;
                assert!(
                    scene.iter().any(|p| matches!(
                        p,
                        Primitive::Surface { groups } if groups.iter().any(|group| {
                            group.alpha == alpha
                                && group.fills.iter().any(|fill| !fill.region.is_empty())
                        })
                    )),
                    "expected a painted orbital at {opacity}% opacity"
                );
                assert!(
                    cache.moved_geometry.is_some(),
                    "must draw the shifted fragment"
                );
                assert_eq!(cache.moved_part_builds, 1);
            }
            if frame == 0 {
                assert!(models3d::TILE_RENDERS.get() > 0, "orbital tiles must draw");
            } else {
                assert_eq!(models3d::TILE_RENDERS.get(), 0);
                assert_eq!(render::DRAWN_PRIMITIVES.get(), 0);
            }

            let whole = shot(&reference, false);
            let changed = retained
                .as_chunks::<4>()
                .0
                .iter()
                .zip(whole.as_chunks::<4>().0)
                .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
                .count();
            let error: usize = retained
                .iter()
                .zip(&whole)
                .map(|(a, b)| usize::from(a.abs_diff(*b)))
                .sum();
            assert!(
                changed < 400 && (error as f64 / retained.len() as f64) < 0.1,
                "opacity={opacity}, dx={dx}, changed={changed}, error={error}"
            );
        }
    }
    demo_on_this_thread(None).unwrap();
}

// Aspirin and its IR spectrum, linked and detached frontier-orbital plots, and
// profiles with owned state pictures. The linked profile has a two-step drawn
// scheme. The orbital plots have signed snapshots, so drawing needs no worker.
// A UV-Vis spectrum sits apart, at UV_AT.
pub(crate) fn placed_figures() -> Document {
    let mut doc = Document::from_json(include_bytes!(
        "../../tests/fixtures/canvas-performance/placed-figures.rsk"
    ))
    .unwrap();
    let scene = reshiki::scene::primitives(&doc);
    assert_eq!(
        scene
            .iter()
            .filter(|p| matches!(p, Primitive::Surface { groups }
        if groups.iter().any(|g| g.fills.iter().any(|f| !f.region.is_empty()))))
            .count(),
        4,
        "both frontier pictures in each diagram must paint without a worker"
    );
    let uv = reshiki::graphics::UvFigure {
        name: "aspirin".into(),
        method: "CAM-B3LYP/def2-TZVP".into(),
        bands: (0..10)
            .map(|i| [4. + 0.45 * f64::from(i), 0.02 + 0.03 * f64::from(i % 4)])
            .collect(),
        from_nm: 150.,
        to_nm: 350.,
        ..Default::default()
    };
    crate::app::uv_vis_figure(&doc, &uv, UV_AT).add_to(&mut doc);
    doc
}

const ORBITAL_DIAGRAM: &[u8] =
    include_bytes!("../../tests/fixtures/canvas-performance/placed-orbital-diagram.rsk");
const UV_AT: World = World { x: 1400., y: 800. };

/// The placed figures plus a real GFN2 Claisen orbital correlation diagram below them.
fn placed_orbital_diagram() -> Document {
    placed_below(ORBITAL_DIAGRAM)
}

/// The placed figures plus the symmetry-colored [4+2] forming-bond scan diagram with
/// its verdict, where the Claisen diagram sits in [`placed_orbital_diagram`].
fn placed_scan_diagram() -> Document {
    placed_below(include_bytes!(
        "../../tests/fixtures/canvas-performance/placed-wh-diagram.rsk"
    ))
}

/// The placed figures plus the GFN2 [4+2] IRC diagram in its Symmetry view, where the
/// Claisen diagram sits in [`placed_orbital_diagram`].
fn placed_irc_symmetry_diagram() -> Document {
    placed_below(include_bytes!(
        "../../tests/fixtures/canvas-performance/placed-irc-symmetry-diagram.rsk"
    ))
}

/// The placed figures plus the [2+2] Woodward–Hoffmann correlation diagram, where
/// the Claisen diagram sits in [`placed_orbital_diagram`].
fn placed_irc_correlation_diagram() -> Document {
    placed_below(include_bytes!(
        "../../tests/fixtures/canvas-performance/placed-irc-correlation-diagram.rsk"
    ))
}

fn placed_below(fixture: &[u8]) -> Document {
    let mut doc = placed_figures();
    let figure = Document::from_json(fixture).unwrap();
    let first = doc.next_id();
    // Align the figure's corner with the Claisen diagram's, 200 left and 930 down.
    let (lo, _) = figure.bounds();
    let (at, _) = Document::from_json(ORBITAL_DIAGRAM).unwrap().bounds();
    let (dx, dy) = (at.x - lo.x - 200., at.y - lo.y + 930.);
    for mut g in figure.graphics {
        g.id += first;
        g.origin = g.origin.offset(dx, dy);
        doc.graphics.push(g);
    }
    for mut a in figure.annotations {
        a.id += first;
        a.position = a.position.offset(dx, dy);
        doc.annotations.push(a);
    }
    for mut group in figure.groups {
        group.id += first;
        group.members.iter_mut().for_each(|id| *id += first);
        doc.groups.push(group);
    }
    doc
}

fn placed_cube_figure() -> Document {
    use reshiki::models3d::surface::{
        draw,
        volume::{Esp, Field, FieldData, Kind, Lattice, Panel, Volume},
    };
    use std::sync::Arc;
    let xyz = "3\nWater\nO 0 0 0\nH 0.758 0 0.504\nH -0.758 0 0.504\n";
    let (mut doc, _) = reshiki::crystal::read("xyz", xyz).unwrap();
    let (geometry, _) = reshiki::qcread::read_xyz_geometry(xyz).unwrap();
    let lattice = Lattice {
        origin: [-3.; 3],
        axes: [[0.25, 0., 0.], [0., 0.25, 0.], [0., 0., 0.25]],
        size: [25; 3],
    };
    let field = |label: &str, kind, sample: fn(f64, f64, f64) -> f64| {
        let values = (0..25_usize.pow(3))
            .map(|i| {
                let [x, y, z] = [i % 25, i / 25 % 25, i / (25 * 25)].map(|n| n as f64 * 0.25 - 3.);
                sample(x, y, z) as f32
            })
            .collect();
        Arc::new(
            Field::try_from(FieldData {
                label: label.into(),
                kind,
                lattice,
                values,
            })
            .unwrap(),
        )
    };
    let mut volume = Volume {
        geometry: Arc::new(geometry),
        fields: vec![
            field("Density", Kind::Density, |x, y, z| {
                (1.4 - x * x - y * y - z * z).max(0.)
            }),
            field("Potential", Kind::Potential, |x, y, _| (x - y) * 0.04),
            field("Orbital", Kind::Orbital, |x, y, z| {
                x * (-2. * (x * x + y * y + z * z)).exp()
            }),
        ],
        placed: None,
        snapshot: None,
        panels: vec![],
    };
    let mut mapped = volume.placement(0).unwrap();
    mapped.esp = Some(Esp {
        field: 1,
        limit: None,
    });
    for placement in [
        mapped,
        volume.placement(0).unwrap(),
        volume.placement(2).unwrap(),
    ] {
        volume.placed = Some(placement);
        let build = volume.build().unwrap();
        draw::register(draw::volume_key(&build), build.meshes(3).unwrap());
    }
    volume.panels = [volume.placement(0).unwrap(), volume.placement(2).unwrap()]
        .map(|placement| Panel {
            placement,
            snapshot: None,
        })
        .to_vec();
    volume.placed = Some(mapped);
    doc.models[0].volume = Some(volume);
    reshiki::models3d::set_display(&mut doc, 0, reshiki::models3d::Display::Both);
    let scene = reshiki::scene::primitives(&doc);
    assert_eq!(
        scene
            .iter()
            .filter(|p| matches!(p, Primitive::Surface { .. }))
            .count(),
        3
    );
    assert!(
        scene
            .iter()
            .any(|p| matches!(p, Primitive::Text { text, .. } if text == "0 a.u."))
    );
    doc
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum FigureTarget {
    Mo,
    Profile,
    LinkedMo,
    LinkedProfile,
    Ir,
    Uv,
    Model,
    Cube,
    Repeat,
    Pan,
    /// Only in [`placed_orbital_diagram`].
    Orbital,
    /// Only in [`placed_scan_diagram`].
    ScanOrbital,
    /// Only in [`placed_irc_symmetry_diagram`].
    IrcSymmetry,
    /// Only in [`placed_irc_correlation_diagram`].
    IrcCorrelation,
}

impl FigureTarget {
    const FIGURES: [Self; 7] = [
        Self::Mo,
        Self::Profile,
        Self::Ir,
        Self::Uv,
        Self::Model,
        Self::LinkedMo,
        Self::LinkedProfile,
    ];

    fn linked(self) -> bool {
        matches!(self, Self::LinkedMo | Self::LinkedProfile)
    }

    fn is_plot(self, graphic: &reshiki::graphics::Graphic) -> bool {
        match self {
            Self::Mo | Self::Repeat | Self::LinkedMo => graphic
                .mo
                .as_ref()
                .is_some_and(|mo| mo.linked == self.linked()),
            Self::Profile | Self::LinkedProfile => graphic
                .energy_profile
                .as_ref()
                .is_some_and(|profile| profile.linked == self.linked()),
            _ => false,
        }
    }

    fn start(self, doc: &Document) -> World {
        match self {
            Self::Mo | Self::Repeat | Self::Profile | Self::LinkedMo | Self::LinkedProfile => {
                let g = doc.graphics.iter().find(|g| self.is_plot(g)).unwrap();
                g.origin.offset(
                    (g.axis_x.x + g.axis_y.x) * 0.5,
                    (g.axis_x.y + g.axis_y.y) * 0.5,
                )
            }
            Self::Ir => {
                let a = doc
                    .annotations
                    .iter()
                    .find(|a| doc.groups[0].members.contains(&a.id))
                    .unwrap();
                let corners = a.corners();
                corners[0].lerp(corners[2], 0.5)
            }
            Self::Uv => {
                let title = doc
                    .annotations
                    .iter()
                    .find(|a| a.text == "Wavelength (nm)")
                    .unwrap();
                let corners = title.corners();
                corners[0].lerp(corners[2], 0.5)
            }
            Self::Model | Self::Cube => {
                reshiki::models3d::frame_origin(doc, &doc.models[0]).unwrap()
            }
            Self::Orbital | Self::ScanOrbital | Self::IrcSymmetry | Self::IrcCorrelation => {
                let g = doc
                    .graphics
                    .iter()
                    .find(|g| g.orbital_path.is_some())
                    .unwrap();
                let reshiki::graphics::PathCommand::Move(p) = g.path[0] else {
                    unreachable!()
                };
                p.offset(g.origin.x + 40., g.origin.y)
            }
            Self::Pan => World::new(490., 190.),
        }
    }

    fn press(self, canvas: &MoleculeCanvas<'_>, state: &mut State, bounds: Rectangle) -> Point {
        let at = canvas.camera.screen(self.start(canvas.doc), bounds);
        figure_event(
            canvas,
            state,
            bounds,
            mouse::Event::CursorMoved { position: at },
            at,
        );
        let button = if self == Self::Pan {
            mouse::Button::Middle
        } else {
            mouse::Button::Left
        };
        figure_event(
            canvas,
            state,
            bounds,
            mouse::Event::ButtonPressed(button),
            at,
        );
        match (&state.gesture, self) {
            (Some(Gesture::Pan { .. }), Self::Pan)
            | (Some(Gesture::MoveModelView { .. }), Self::Model | Self::Cube) => {}
            (Some(Gesture::Move { ids, .. }), Self::Ir) => {
                assert_eq!(ids.len(), canvas.doc.groups[0].members.len());
                assert!(ids.iter().all(|i| canvas.doc.groups[0].members.contains(i)));
            }
            (
                Some(Gesture::Move { ids, .. }),
                Self::Uv
                | Self::Orbital
                | Self::ScanOrbital
                | Self::IrcSymmetry
                | Self::IrcCorrelation,
            ) => {
                let group = canvas.doc.groups.last().unwrap();
                assert_eq!(ids.len(), group.members.len());
                assert!(ids.iter().all(|i| group.members.contains(i)));
            }
            (
                Some(Gesture::Move { ids, .. }),
                Self::Mo | Self::Repeat | Self::Profile | Self::LinkedMo | Self::LinkedProfile,
            ) => {
                assert_eq!(ids.len(), 1);
                let graphic = canvas
                    .doc
                    .graphics
                    .iter()
                    .find(|g| ids.contains(&g.id))
                    .unwrap();
                assert!(self.is_plot(graphic));
            }
            _ => panic!("press missed {self:?}"),
        }
        at
    }
}

fn figure_canvas(doc: &Document, target: FigureTarget) -> (MoleculeCanvas<'_>, Rectangle) {
    let mut canvas = tests::chain_canvas(doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.camera = Camera {
        center: if target == FigureTarget::Cube {
            target.start(doc)
        } else if target.linked() {
            World::new(-250., -310.)
        } else if target == FigureTarget::Uv {
            UV_AT.offset(300., 200.)
        } else if matches!(
            target,
            FigureTarget::Orbital
                | FigureTarget::ScanOrbital
                | FigureTarget::IrcSymmetry
                | FigureTarget::IrcCorrelation
        ) {
            World::new(190., 1000.)
        } else {
            World::new(490., 245.)
        },
        zoom: 1.,
    };
    canvas.smart_guides = false;
    (canvas, Rectangle::with_size(iced::Size::new(1480., 980.)))
}

fn figure_event(
    canvas: &MoleculeCanvas<'_>,
    state: &mut State,
    bounds: Rectangle,
    event: mouse::Event,
    at: Point,
) -> Option<Edit> {
    canvas
        .update(
            state,
            &iced::Event::Mouse(event),
            bounds,
            mouse::Cursor::Available(at),
        )
        .and_then(|action| action.into_inner().0)
}

fn take_figure_work() -> [usize; 6] {
    [
        reshiki::scene::SCENE_BUILDS.replace(0),
        reshiki::graphics::mo_diagram::LAYOUTS.replace(0),
        models3d::TILE_RENDERS.replace(0),
        render::VECTOR_BUILDS.replace(0),
        reshiki::models3d::CUBE_LEGEND_BUILDS.replace(0),
        reshiki::models3d::surface::volume::MATCHES.replace(0),
    ]
}

pub(crate) fn linked_mo_release(doc: &Document, renderer: &Renderer) -> Edit {
    let (canvas, bounds) = figure_canvas(doc, FigureTarget::LinkedMo);
    let mut state = State::default();
    drop(canvas.draw(
        &state,
        renderer,
        &Theme::Light,
        bounds,
        mouse::Cursor::Unavailable,
    ));
    let start = FigureTarget::LinkedMo.press(&canvas, &mut state, bounds);
    let mut at = start;
    for dx in [12., 15., 24., 36.] {
        at = start + Vector::new(dx, 8.);
        figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::CursorMoved { position: at },
            at,
        );
        drop(canvas.draw(
            &state,
            renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Available(at),
        ));
        let work = take_figure_work();
        if dx >= 24. {
            assert_eq!(work, [0; 6], "warm MO drag rebuilt canvas ink");
        }
    }
    let edit = figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        at,
    )
    .expect("Linked MO drag must release a move");
    assert!(state.gesture.is_none());
    edit
}

/// Count blue orbital pixels in the same four world regions on the canvas and
/// in the PNG export. These regions come from the intact Light fixture.
pub(crate) fn mo_thumbnail_pixels(
    doc: &Document,
    renderer: &mut Renderer,
    thumbnails: &[(World, World)],
) -> [Vec<usize>; 2] {
    let size = iced::Size::new(2280_u32, 1540_u32);
    let bounds = Rectangle::with_size(iced::Size::new(size.width as f32, size.height as f32));
    let (mut canvas, _) = figure_canvas(doc, FigureTarget::LinkedMo);
    canvas.camera.center = World::new(75., -65.);
    let state = State {
        cursor: Some(Point::ORIGIN),
        ..State::default()
    };
    let rgba = drag_pixels(&canvas, &state, renderer, bounds, true);
    let canvas_pixels = image::RgbaImage::from_raw(size.width, size.height, rgba).unwrap();
    let export = reshiki::export::figure_with_budget(
        doc,
        "png",
        u64::from(size.width) * u64::from(size.height),
    )
    .unwrap();
    let pixels = image::load_from_memory_with_format(&export.bytes, image::ImageFormat::Png)
        .unwrap()
        .into_rgba8();
    let (lo, hi) = reshiki::scene::bounds(&reshiki::scene::primitives(doc));
    let export_scale =
        (pixels.width() as f32 / (hi.x - lo.x)).min(pixels.height() as f32 / (hi.y - lo.y));
    let export_point =
        |p: World| Point::new((p.x - lo.x) * export_scale, (p.y - lo.y) * export_scale);
    let blue = |image: &image::RgbaImage, lo: Point, hi: Point| {
        (lo.y.floor() as u32..(hi.y.ceil() as u32).min(image.height()))
            .flat_map(|y| {
                (lo.x.floor() as u32..(hi.x.ceil() as u32).min(image.width())).map(move |x| (x, y))
            })
            .filter(|&(x, y)| {
                let [r, g, b, _] = image.get_pixel(x, y).0;
                i16::from(b) - i16::from(r) > 35 && i16::from(b) - i16::from(g) > 12
            })
            .count()
    };
    [
        thumbnails
            .iter()
            .map(|&(lo, hi)| {
                blue(
                    &canvas_pixels,
                    canvas.camera.screen(lo, bounds),
                    canvas.camera.screen(hi, bounds),
                )
            })
            .collect(),
        thumbnails
            .iter()
            .map(|&(lo, hi)| blue(&pixels, export_point(lo), export_point(hi)))
            .collect(),
    ]
}

/// CPU time through pointer update and canvas geometry preparation. Readback and
/// presentation are separate from this measurement, as in manual_orbital_drag.
#[tokio::test]
#[ignore = "Placed figure drag timing on a headless renderer"]
async fn manual_placed_figure_drag() {
    use FigureTarget::*;
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("Headless renderer");
    let doc = placed_figures();
    let orbital = placed_orbital_diagram();
    let scan = placed_scan_diagram();
    let irc = placed_irc_symmetry_diagram();
    let wh = placed_irc_correlation_diagram();
    let cube = placed_cube_figure();
    println!("Renderer: {}; zoom 1, 1480x980", renderer.name());
    println!(
        "PERF,workload,warm_moves,first_ms,median_ms,p95_ms,max_ms,scene_builds,mo_layouts,tile_renders,vector_primitives_built,legend_builds,cube_geometry_matches"
    );
    for target in FigureTarget::FIGURES.into_iter().chain([
        Repeat,
        Pan,
        Orbital,
        ScanOrbital,
        IrcSymmetry,
        IrcCorrelation,
        Cube,
    ]) {
        let drawing = match target {
            Orbital => &orbital,
            ScanOrbital => &scan,
            IrcSymmetry => &irc,
            IrcCorrelation => &wh,
            Cube => &cube,
            _ => &doc,
        };
        let (mut canvas, bounds) = figure_canvas(drawing, target);
        let mut state = State::default();
        // The user can already see the drawing when they press. This prepares
        // the static paper and its tiles, but no gesture-scoped plan.
        black_box(canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        ));
        let origin = target.press(&canvas, &mut state, bounds);
        let mut at = origin;
        let mut move_and_draw = |step: f32| {
            at = origin + Vector::new(12. + step, 8.);
            if let Some(Edit::Pan(x, y)) = figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::CursorMoved { position: at },
                at,
            ) {
                canvas.camera.center = canvas.camera.center.offset(-x, -y);
            }
            black_box(canvas.draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Available(at),
            ));
        };
        // The first move includes building the gesture plan. Keep it separate
        // from the 60 warm frames and their work counters.
        let started = Instant::now();
        move_and_draw(0.);
        let first_ms = started.elapsed().as_secs_f64() * 1_000.;
        move_and_draw(if target == Repeat { 0. } else { 1. });
        take_figure_work();
        let samples = sample_moves(60, |i| {
            move_and_draw(if target == Repeat { 0. } else { 2. + i as f32 })
        });
        let work = take_figure_work();
        println!(
            "PERF,{target:?},60,{first_ms:.4},{:.4},{:.4},{:.4},{},{},{},{},{},{}",
            (samples[29] + samples[30]) * 0.5,
            samples[56],
            samples[59],
            work[0],
            work[1],
            work[2],
            work[3],
            work[4],
            work[5]
        );
        assert_eq!(work, [0; 6], "warm {target:?} rebuilt canvas ink");
        let button = if target == Pan {
            mouse::Button::Middle
        } else {
            mouse::Button::Left
        };
        let edit = figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::ButtonReleased(button),
            at,
        );
        assert!(matches!(
            (target, edit),
            (Model | Cube, Some(Edit::MoveModelView(..)))
                | (
                    Mo | Ir
                        | Uv
                        | Profile
                        | Repeat
                        | LinkedMo
                        | LinkedProfile
                        | Orbital
                        | ScanOrbital
                        | IrcSymmetry
                        | IrcCorrelation,
                    Some(Edit::Move(..))
                )
                | (Pan, _)
        ));
        assert!(state.gesture.is_none());
        assert!(!state.scene.borrow().retains_figure());
    }
}

pub(crate) fn placed_figure_releases(doc: &Document) -> Vec<Edit> {
    FigureTarget::FIGURES
        .map(|target| {
            let (canvas, bounds) = figure_canvas(doc, target);
            let mut state = State::default();
            let start = target.press(&canvas, &mut state, bounds);
            state.modifiers = iced::keyboard::Modifiers::SHIFT;
            let at = start + Vector::new(24., 8.);
            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::CursorMoved { position: at },
                at,
            );
            figure_event(
                &canvas,
                &mut state,
                bounds,
                mouse::Event::ButtonReleased(mouse::Button::Left),
                at,
            )
            .expect("Shift-drag releases a constrained move")
        })
        .into()
}

fn drag_pixels(
    canvas: &MoleculeCanvas<'_>,
    state: &State,
    renderer: &mut Renderer,
    bounds: Rectangle,
    split: bool,
) -> Vec<u8> {
    use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _};
    paper::SPLIT.set(split);
    renderer.reset(bounds);
    let layers = canvas.draw(
        state,
        renderer,
        &Theme::Light,
        bounds,
        mouse::Cursor::Available(state.cursor.unwrap()),
    );
    let shifts = state.shifts();
    for (i, layer) in layers.into_iter().enumerate() {
        let shift = shifts
            .iter()
            .find(|(range, _)| range.contains(&i))
            .map_or(Vector::ZERO, |(_, shift)| *shift);
        renderer.with_layer(bounds, |renderer| {
            renderer.with_translation(shift, |renderer| renderer.draw_geometry(layer));
        });
    }
    paper::SPLIT.set(true);
    Headless::screenshot(
        renderer,
        iced::Size::new(bounds.width as u32, bounds.height as u32),
        1.,
        Color::WHITE,
    )
}

#[tokio::test]
#[ignore = "Sampled placed figure pixels require a headless renderer"]
async fn placed_figure_drag_matches_whole_preview() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("Headless renderer");
    let doc = placed_figures();
    let orbital = placed_orbital_diagram();
    let mut stale = doc.clone();
    stale
        .graphics
        .iter_mut()
        .filter_map(|graphic| graphic.energy_profile.as_deref_mut())
        .find(|profile| profile.linked)
        .unwrap()
        .resting_source_key = Some("0".repeat(64));
    for (doc, target) in FigureTarget::FIGURES
        .map(|target| (&doc, target))
        .into_iter()
        .chain([
            (&stale, FigureTarget::LinkedProfile),
            (&orbital, FigureTarget::Orbital),
        ])
    {
        let (mut canvas, bounds) = figure_canvas(doc, target);
        canvas.smart_guides = target == FigureTarget::Mo;
        if canvas.smart_guides {
            // Keep the original plot-to-profile snap in view. The second MO
            // plot, to the left, supplies a different vertical alignment.
            canvas.camera.center.x = 610.;
        }
        let mut state = State::default();
        let mut reference = State::default();
        let from = target.press(&canvas, &mut state, bounds);
        target.press(&canvas, &mut reference, bounds);
        #[cfg(not(target_arch = "wasm32"))]
        let mut first_batches = None;
        for dx in [12., 24., 68.] {
            let offset = if target.linked() && dx == 24. {
                Vector::new(dx + 0.5, 8.5)
            } else {
                Vector::new(dx, 8.)
            };
            let at = from + offset;
            for state in [&mut state, &mut reference] {
                figure_event(
                    &canvas,
                    state,
                    bounds,
                    mouse::Event::CursorMoved { position: at },
                    at,
                );
            }
            if canvas.smart_guides && dx == 68. {
                let Some(Gesture::Move { ids, .. }) = &state.gesture else {
                    panic!("expected a plot move");
                };
                let (snapped, guides) = canvas.move_delta(&state, ids, World::new(dx, 8.), bounds);
                assert!(
                    !guides.is_empty() && snapped.x == 70.,
                    "plot should snap to the profile edge"
                );
            }
            let retained = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
            assert!(state.scene.borrow().retains_figure(), "{target:?}");
            #[cfg(not(target_arch = "wasm32"))]
            if renderer.name() == "wgpu" {
                let cache = state.scene.borrow();
                let batches = cache
                    .moved_geometry
                    .as_ref()
                    .expect("retained figure")
                    .gpu_batches();
                assert!(
                    !batches.is_empty(),
                    "expected GPU vectors or selection handles for {target:?}"
                );
                assert_eq!(
                    first_batches.get_or_insert_with(|| batches.clone()),
                    &batches
                );
            }
            let whole = drag_pixels(&canvas, &reference, &mut renderer, bounds, false);
            let changed = retained
                .as_chunks::<4>()
                .0
                .iter()
                .zip(whole.as_chunks::<4>().0)
                .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
                .count();
            let error: usize = retained
                .iter()
                .zip(&whole)
                .map(|(a, b)| usize::from(a.abs_diff(*b)))
                .sum();
            assert!(
                changed < 400 && (error as f64 / retained.len() as f64) < 0.1,
                "{target:?} at {dx}: {changed} changed pixels, total error {error}"
            );
            if target == FigureTarget::LinkedProfile && dx == 68. {
                // Install playback at the same cursor after the retained draw. These
                // source highlights and replacement picture belong to the live overlay.
                let g = doc.graphics.iter().find(|g| target.is_plot(g)).unwrap();
                let atom = doc
                    .atom(doc.reactions[0].reactants[0].atoms[0])
                    .unwrap()
                    .position;
                let ink = [Primitive::Polygon(vec![
                    atom,
                    atom.offset(10., 0.),
                    atom.offset(0., 10.),
                ])];
                let (mut playback, _) = figure_canvas(doc, target);
                playback.graphics.profile_animation = Some(ProfileAnimation {
                    hidden_picture: Some((g.id, 0)),
                    ink: &ink,
                });
                take_figure_work();
                let fallback = drag_pixels(&playback, &state, &mut renderer, bounds, true);
                assert!(
                    take_figure_work()[0] > 0,
                    "playback should use the complete preview"
                );
                let full = drag_pixels(&playback, &reference, &mut renderer, bounds, false);
                assert!(
                    fallback == full,
                    "scheme playback fallback should match the full preview"
                );
            }
        }
        use iced::keyboard::{Event as KeyEvent, Location, Modifiers, key};
        let escape = key::Key::Named(key::Named::Escape);
        let event = iced::Event::Keyboard(KeyEvent::KeyPressed {
            key: escape.clone(),
            modified_key: escape,
            physical_key: key::Physical::Code(key::Code::Escape),
            location: Location::Standard,
            modifiers: Modifiers::empty(),
            text: None,
            repeat: false,
        });
        let cursor = mouse::Cursor::Available(state.cursor.unwrap());
        let action = canvas.update(&mut state, &event, bounds, cursor);
        assert!(!matches!(
            action.and_then(|action| action.into_inner().0),
            Some(Edit::Move(..) | Edit::MoveModelView(..))
        ));
        assert!(state.gesture.is_none() && !state.scene.borrow().retains_figure());
    }
}

pub(super) mod drag_audit;
pub(super) use drag_audit::DRAG_ROUTES;

// Visual review fixture: a selected arrow and shape surround an unselected
// arrow, so the outer transform frame alone cannot identify the selection.
fn outline_review_drawing() -> (Document, [u64; 2]) {
    use reshiki::arrows::{ArrowStyle, Preset};
    use reshiki::document::Arrow;
    use reshiki::graphics::{BracketSides, Graphic, GraphicKind, GraphicStyle};
    let mut doc = Document::default();
    for (id, y) in [(1, -55.), (2, 0.)] {
        doc.arrows.push(Arrow::new(
            id,
            World::new(-130., y),
            World::new(100., y),
            Preset::Forward,
            ArrowStyle::default(),
        ));
    }
    doc.graphics.push(Graphic::dragged(
        3,
        GraphicKind::Ellipse,
        World::new(45., 43.),
        World::new(125., 87.),
        GraphicStyle::default(),
        BracketSides::Both,
        false,
    ));
    (doc, [1, 3])
}

#[tokio::test]
#[ignore = "Selection outline visual review and drag timing on a headless renderer"]
async fn manual_object_outline_review() {
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let (doc, ids) = outline_review_drawing();
    let bounds = Rectangle::with_size(iced::Size::new(420., 300.));
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.selected = &ids;
    canvas.camera = Camera {
        center: World::default(),
        zoom: 1.,
    };
    let point = Point::new(190., 95.);
    let mut state = State {
        cursor: Some(point),
        ..Default::default()
    };
    let image = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
    if let Some(path) = std::env::var_os("RESHIKI_OUTLINE_REVIEW_PNG") {
        image::save_buffer(path, &image, 420, 300, image::ColorType::Rgba8).unwrap();
    }
    if let Some(directory) = std::env::var_os("RESHIKI_SINGLE_OUTLINE_PNG_DIR") {
        let directory = std::path::PathBuf::from(directory);
        for (file, id) in [("single-arrow.png", ids[0]), ("single-ellipse.png", ids[1])] {
            let selected = [id];
            let mut single = tests::chain_canvas(&doc, ChainMode::Straight);
            single.tool = Tool::Select;
            single.selected = &selected;
            single.camera = canvas.camera;
            let state = State {
                cursor: Some(Point::new(15., 15.)),
                ..Default::default()
            };
            let pixels = drag_pixels(&single, &state, &mut renderer, bounds, true);
            image::save_buffer(
                directory.join(file),
                &pixels,
                420,
                300,
                image::ColorType::Rgba8,
            )
            .unwrap();
        }
    }
    let green_at = |x: usize, y: usize| {
        (y - 3..=y + 3).any(|y| {
            (x - 3..=x + 3).any(|x| {
                let offset = (y * 420 + x) * 4;
                let [r, g, b] = image[offset..offset + 3] else {
                    unreachable!()
                };
                g.saturating_sub(r) > 14 && b.saturating_sub(r) > 8
            })
        })
    };
    for arrow in &doc.arrows {
        let (lo, _) = arrow.bounds();
        let top = (canvas.camera.screen(lo, bounds).y - 3.).round() as usize;
        assert_eq!(green_at(160, top), ids.contains(&arrow.id));
    }
    let (lo, hi) = doc.graphics[0].bounds();
    let left = (canvas.camera.screen(lo, bounds).x - 3.).round() as usize;
    let top = (canvas.camera.screen(lo, bounds).y - 3.).round() as usize;
    let middle = canvas.camera.screen(lo.lerp(hi, 0.5), bounds);
    assert!(green_at(left, middle.y.round() as usize));
    assert!(green_at(middle.x.round() as usize, top));
    state.gesture = Some(Gesture::Move {
        start: canvas.camera.world(point, bounds),
        ids: ids.to_vec(),
        clicked: vec![ids[0]],
    });
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    let cached = state.object_outlines.borrow().gpu_batches();
    measure("arrow_shape_partial_drag", 100, |i| {
        let at = point + Vector::new(16. + i as f32, 8.);
        state.cursor = Some(at);
        black_box(canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Available(at),
        ));
    });
    assert_eq!(
        state.object_outlines.borrow().gpu_batches(),
        cached,
        "the moving outlines must reuse their tessellated geometry"
    );
}

#[tokio::test]
#[ignore = "Grouped selection visual review requires a headless renderer"]
async fn manual_grouped_outline_review() {
    let directory = std::path::PathBuf::from(
        std::env::var_os("RESHIKI_GROUPED_OUTLINE_PNG_DIR").expect("capture directory"),
    );
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let doc = placed_figures();
    let bounds = Rectangle::with_size(iced::Size::new(760., 450.));
    for (file, target) in [
        ("grouped-ir-selection.png", FigureTarget::Ir),
        ("grouped-uv-vis-selection.png", FigureTarget::Uv),
        ("energy-profile-selection.png", FigureTarget::Profile),
    ] {
        let graphic = doc
            .graphics
            .iter()
            .find(|g| match target {
                FigureTarget::Ir => g.ir.is_some(),
                FigureTarget::Uv => g.uv.is_some(),
                _ => target.is_plot(g),
            })
            .unwrap();
        let ids = doc.expand_groups(&[graphic.id]);
        let drawing = reshiki::editing::selection(&doc, &ids);
        let (lo, hi) = reshiki::scene::selection_bounds(&drawing, &ids).unwrap();
        let mut canvas = tests::chain_canvas(&drawing, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.selected = &ids;
        canvas.camera = Camera {
            center: lo.lerp(hi, 0.5),
            zoom: ((bounds.width - 60.) / (hi.x - lo.x))
                .min((bounds.height - 116.) / (hi.y - lo.y)),
        };
        let state = State {
            cursor: Some(Point::new(15., 15.)),
            ..Default::default()
        };
        let pixels = drag_pixels(&canvas, &state, &mut renderer, bounds, true);
        image::save_buffer(
            directory.join(file),
            &pixels,
            760,
            450,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}

#[tokio::test]
#[ignore = "Write the saved C60 view through the headless canvas and figure exporters"]
async fn manual_c60_rim_evidence() {
    use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _};

    let output = std::path::PathBuf::from(
        std::env::var_os("RESHIKI_C60_EVIDENCE_DIR").expect("C60 evidence directory"),
    );
    std::fs::create_dir_all(&output).unwrap();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        Some("wgpu"),
    )
    .await
    .expect("Headless renderer");
    let doc = Document::from_json(include_bytes!(
        "../../tests/fixtures/projected-double-bonds/c60-crossings.rsk"
    ))
    .unwrap();
    let mut rotated = doc.clone();
    let ids = rotated.all_ids();
    reshiki::projection::tilt(&mut rotated, &ids, 29., true);
    reshiki::projection::tilt(&mut rotated, &ids, -17., false);
    let mut views = vec![("saved", doc), ("rotated", rotated)];
    if let Some(input) = std::env::var_os("RESHIKI_C60_EVIDENCE_WINDOWS_VIEWS") {
        let input = std::path::PathBuf::from(input);
        for name in ["windows-saved", "windows-turn-1", "windows-turn-2"] {
            let bytes = std::fs::read(input.join(format!("{name}.rsk"))).unwrap();
            views.push((name, Document::from_json(&bytes).unwrap()));
        }
    }
    for (name, view) in views {
        let output = output.join(name);
        std::fs::create_dir_all(&output).unwrap();
        let mut canvas = tests::chain_canvas(&view, ChainMode::Straight);
        let (lo, hi) = view.bounds();
        let size = iced::Size::new(1166, 1251);
        let bounds = Rectangle::with_size(iced::Size::new(size.width as f32, size.height as f32));
        canvas.camera = Camera {
            center: lo.lerp(hi, 0.5),
            zoom: ((bounds.width - 120.) / (hi.x - lo.x))
                .min((bounds.height - 120.) / (hi.y - lo.y)),
        };
        renderer.reset(bounds);
        for layer in canvas.draw(
            &State::default(),
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        ) {
            renderer.draw_geometry(layer);
        }
        let pixels = Headless::screenshot(&mut renderer, size, 1., Color::WHITE);
        image::save_buffer(
            output.join("canvas.png"),
            &pixels,
            size.width,
            size.height,
            image::ColorType::Rgba8,
        )
        .unwrap();
        for format in ["png", "svg"] {
            let figure = reshiki::export::figure(&view, format).unwrap();
            std::fs::write(output.join(format!("export.{format}")), figure.bytes).unwrap();
        }
    }
}

#[tokio::test]
#[ignore = "Projected C60 drag timing on a headless renderer"]
async fn manual_c60_drag() {
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .expect("Headless renderer");
    let doc = Document::from_json(include_bytes!(
        "../../tests/fixtures/projected-double-bonds/c60-crossings.rsk"
    ))
    .unwrap();
    let ids = doc.all_ids();
    let mut canvas = tests::chain_canvas(&doc, ChainMode::Straight);
    let (lo, hi) = doc.bounds();
    canvas.camera = Camera {
        center: lo.lerp(hi, 0.5),
        zoom: 1.,
    };
    let bounds = Rectangle::with_size(iced::Size::new(800., 600.));
    let point = Point::new(400., 300.);
    let start = canvas.camera.world(point, bounds);
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    for (name, selection, tilt) in [
        ("c60_drag_all", &ids[..], false),
        ("c60_drag_partial", &ids[..2], false),
        ("c60_live_tilt", &ids[..], true),
    ] {
        canvas.tool = if tilt { Tool::Tilt } else { Tool::Select };
        canvas.selected = selection;
        let mut state = State {
            cursor: Some(point),
            gesture: Some(if tilt {
                Gesture::Tilt(tilt::TiltDrag {
                    ids: selection.to_vec(),
                    start: point,
                })
            } else {
                Gesture::Move {
                    start,
                    ids: selection.to_vec(),
                    clicked: vec![selection[0]],
                }
            }),
            ..Default::default()
        };
        measure(name, 100, |i| {
            let at = point + Vector::new(16. + i as f32, 8.);
            state.cursor = Some(at);
            black_box(canvas.draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Available(at),
            ));
        });
    }
}

/// A Claisen-sized path (C5H8O-like, 14 atoms) as 41 frames: a puckered
/// six-ring pulled apart at C1–C6 on one side and O3–C4 on the other.
pub(crate) fn path_animation_frames() -> Vec<reshiki::graphics::EnergyProfileGeometry> {
    use reshiki::qcdata::Frame;
    let ts: Vec<[f64; 3]> = (0..6)
        .map(|i| {
            let a = f64::from(i) * std::f64::consts::PI / 3.;
            [
                1.55 * a.cos(),
                if i % 2 == 1 { 0.32 } else { -0.32 },
                1.55 * a.sin(),
            ]
        })
        .collect();
    let pull = |g: &mut Vec<[f64; 3]>, i: usize, j: usize, d: f64| {
        let u: Vec<f64> = (0..3).map(|k| g[i][k] - g[j][k]).collect();
        let n = u.iter().map(|v| v * v).sum::<f64>().sqrt();
        for k in 0..3 {
            g[i][k] += u[k] / n * d;
            g[j][k] -= u[k] / n * d;
        }
    };
    let (mut reactant, mut product) = (ts.clone(), ts.clone());
    pull(&mut reactant, 0, 5, 0.72);
    pull(&mut product, 2, 3, 0.72);
    let numbers: Vec<u8> = [6, 6, 8, 6, 6, 6].into_iter().chain([1; 8]).collect();
    (0..41)
        .map(|f| {
            let s = f as f64 / 40.;
            let (from, to, t) = if s < 0.5 {
                (&reactant, &ts, s / 0.5)
            } else {
                (&ts, &product, (s - 0.5) / 0.5)
            };
            let t = t * t * (3. - 2. * t);
            let mut heavy: Vec<[f64; 3]> = from
                .iter()
                .zip(to)
                .map(|(a, b)| std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t))
                .collect();
            // Two hydrogens on C1, C4 and C6, one on C5: 1.09 Å outward.
            let mut hydrogens = vec![];
            for (atom, count) in [(0usize, 2), (3, 2), (5, 2), (4, 1), (1, 1)] {
                let p = heavy[atom];
                let r = (p[0] * p[0] + p[2] * p[2]).sqrt();
                for h in 0..count {
                    let lift = if count == 2 {
                        0.6 - 1.2 * f64::from(h)
                    } else {
                        0.
                    };
                    hydrogens.push([p[0] + p[0] / r * 0.95, p[1] + lift, p[2] + p[2] / r * 0.95]);
                }
            }
            heavy.extend(hydrogens);
            let mut bonds = vec![];
            for a in 0..heavy.len() {
                for b in a + 1..heavy.len() {
                    let d: f64 = (0..3)
                        .map(|k| (heavy[a][k] - heavy[b][k]).powi(2))
                        .sum::<f64>()
                        .sqrt();
                    let cutoff = if numbers[a] == 1 || numbers[b] == 1 {
                        1.2
                    } else {
                        1.75
                    };
                    if d <= cutoff && !(numbers[a] == 1 && numbers[b] == 1) {
                        bonds.push([a, b]);
                    }
                }
            }
            reshiki::graphics::EnergyProfileGeometry {
                frame: Frame {
                    numbers: numbers.clone(),
                    positions_angstrom: heavy,
                    isotopes: vec![],
                    masses_amu: vec![],
                    charge: 0,
                    multiplicity: 1,
                    drawing_atoms: vec![],
                },
                bonds,
                forming: vec![],
                breaking: vec![],
            }
        })
        .collect()
}

/// `doc` with a path animation of [`path_animation_frames`] at `center`.
pub(crate) fn with_path_animation(doc: &Document, center: World) -> (Document, u64) {
    use reshiki::graphics::{Graphic, OrbitalPathLink, PathAnimation, StillFrame};
    let frames = path_animation_frames();
    let reach = frames
        .iter()
        .filter_map(|g| reshiki::graphics::path_animation::frame_reach(g, Default::default()))
        .fold(0., f32::max);
    let path = reshiki::graphics::path_animation::PathFrames {
        numbers: frames[0].frame.numbers.clone(),
        charge: 0,
        multiplicity: 1,
        positions: frames
            .iter()
            .flat_map(|g| g.frame.positions_angstrom.iter().flatten())
            .map(|&v| v as f32)
            .collect(),
        samples: vec![],
    };
    let mut doc = doc.clone();
    let id = doc.next_id();
    let bond = doc.drawing_style.bond_length_world;
    doc.graphics.push(Graphic::path_animation(
        id,
        center,
        9. * bond,
        7. * bond,
        PathAnimation {
            link: OrbitalPathLink {
                result: "perf".into(),
                attachment: 1,
            },
            source: path.fingerprint(),
            still_geometry: reshiki::graphics::EnergyProfileGeometry {
                frame: path.frame(20).unwrap(),
                ..frames[20].clone()
            },
            path,
            ts: 20,
            ends: [
                reshiki::qcdata::IrcEndpoint::Reactant,
                reshiki::qcdata::IrcEndpoint::Product,
            ],
            reach,
            still: StillFrame::Ts,
            rotation: [0.96, 0.28, 0., 0.],
            style: Default::default(),
            orbital: None,
            surface: None,
            card: true,
            turn: false,
            still_only: false,
            repaired: false,
        },
    ));
    (doc, id)
}

/// Before/after for a placed path animation: idle redraws of the drawing
/// without and with the object, playback ticks (the app's frame ink plus the
/// canvas draw) and a turn drag. Ticks and drags must not rebuild the scene.
#[tokio::test]
#[ignore = "Path animation playback and turn timing on a headless renderer"]
async fn manual_path_animation_playback() {
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("Headless renderer");
    println!("Renderer: {}; zoom 1, 1480x980", renderer.name());
    println!("PERF,workload,iterations,median_ms,p95_ms,mean_ms");
    let before = placed_figures();
    let center = World::new(700., 1500.);
    let (after, id) = with_path_animation(&before, center);
    let bounds = Rectangle::with_size(iced::Size::new(1480., 980.));
    let camera = Camera { center, zoom: 1. };
    for (name, doc) in [("before", &before), ("after", &after)] {
        let mut canvas = tests::chain_canvas(doc, ChainMode::Straight);
        canvas.tool = Tool::Select;
        canvas.camera = camera;
        let state = State::default();
        measure(&format!("idle_redraw_{name}"), 60, |_| {
            black_box(canvas.draw(
                &state,
                &renderer,
                &Theme::Light,
                bounds,
                mouse::Cursor::Unavailable,
            ));
        });
    }
    let g = after.graphics.iter().find(|g| g.id == id).unwrap();
    let animation = g.path_animation.as_deref().unwrap();
    let frames = path_animation_frames();
    // The app's share of one tick: the frame's ink.
    measure("frame_ink", 82, |i| {
        black_box(reshiki::graphics::path_animation::frame_primitives(
            g,
            animation,
            &frames[i % frames.len()],
            animation.rotation,
            None,
            true,
            &after,
        ));
    });
    let inks: Vec<_> = frames
        .iter()
        .map(|frame| {
            reshiki::graphics::path_animation::frame_primitives(
                g,
                animation,
                frame,
                animation.rotation,
                None,
                true,
                &after,
            )
        })
        .collect();
    let mut canvas = tests::chain_canvas(&after, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.camera = camera;
    let state = State::default();
    black_box(canvas.draw(
        &state,
        &renderer,
        &Theme::Light,
        bounds,
        mouse::Cursor::Unavailable,
    ));
    // One loop warms the tiles; the measured loop repeats it as playback does.
    let mut tick = |i: usize| {
        let frame = i % frames.len();
        canvas.graphics.path_animation = Some(PathAnimationView {
            id,
            ink: &inks[frame],
            geometry: &frames[frame],
            surface: None,
            frame,
            playing: true,
        });
        black_box(canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Unavailable,
        ));
    };
    for i in 0..frames.len() {
        tick(i);
    }
    take_figure_work();
    measure("playback_tick_draw", 82, &mut tick);
    let work = take_figure_work();
    println!(
        "WORK,playback,scene_builds={},tile_renders={}",
        work[0], work[2]
    );
    assert_eq!(work[0], 0, "playback rebuilt the scene");
    // A turn drag on the object, as the pointer moves.
    let mut canvas = tests::chain_canvas(&after, ChainMode::Straight);
    canvas.tool = Tool::Select;
    canvas.camera = camera;
    let mut state = State::default();
    black_box(canvas.draw(
        &state,
        &renderer,
        &Theme::Light,
        bounds,
        mouse::Cursor::Unavailable,
    ));
    let press = canvas.camera.screen(center, bounds);
    figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::CursorMoved { position: press },
        press,
    );
    figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonPressed(mouse::Button::Left),
        press,
    );
    assert!(matches!(state.gesture, Some(Gesture::TurnPath(_))));
    // The first move builds the scene without the still frame, once per drawing.
    let at = press + Vector::new(3., 1.);
    figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::CursorMoved { position: at },
        at,
    );
    black_box(canvas.draw(
        &state,
        &renderer,
        &Theme::Light,
        bounds,
        mouse::Cursor::Available(at),
    ));
    take_figure_work();
    let mut at = press;
    measure("turn_drag_move", 60, |i| {
        at = press + Vector::new(4. + i as f32, 2.);
        figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::CursorMoved { position: at },
            at,
        );
        black_box(canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Available(at),
        ));
    });
    let work = take_figure_work();
    println!(
        "WORK,turn,scene_builds={},tile_renders={}",
        work[0], work[2]
    );
    assert_eq!(work[0], 0, "turning rebuilt the scene");
    let edit = figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        at,
    );
    assert!(matches!(edit, Some(Edit::PathAnimation(PathEdit::View(turned, _))) if turned == id));
    // Moving the object by its edge, as any placed figure.
    let mut state = State::default();
    let (lo, hi) = g.frame_box();
    let edge = canvas
        .camera
        .screen(World::new(lo.x + 1., (lo.y + hi.y) / 2.), bounds);
    figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::CursorMoved { position: edge },
        edge,
    );
    figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonPressed(mouse::Button::Left),
        edge,
    );
    assert!(
        matches!(state.gesture, Some(Gesture::Move { .. })),
        "{:?}",
        state.gesture
    );
    let mut at = edge;
    for step in [12., 13.] {
        at = edge + Vector::new(step, 8.);
        figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::CursorMoved { position: at },
            at,
        );
        black_box(canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Available(at),
        ));
    }
    take_figure_work();
    measure("move_drag", 60, |i| {
        at = edge + Vector::new(14. + i as f32, 8.);
        figure_event(
            &canvas,
            &mut state,
            bounds,
            mouse::Event::CursorMoved { position: at },
            at,
        );
        black_box(canvas.draw(
            &state,
            &renderer,
            &Theme::Light,
            bounds,
            mouse::Cursor::Available(at),
        ));
    });
    let work = take_figure_work();
    println!(
        "WORK,move,scene_builds={},tile_renders={}",
        work[0], work[2]
    );
    let edit = figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        at,
    );
    assert!(matches!(edit, Some(Edit::Move(..))), "{edit:?}");
}

/// Dragging the placed orbital correlation diagram in the busy drawing, with
/// the whole drawing in view (diagrams, profiles and spectra), while a 41-frame path plays in the
/// canvas's temporary box (Play in: Canvas), showing the next frame on every
/// move: the worst case, as playback changes frame at most once a tick. The
/// first loop is cold: each move also draws that frame's ink and image, as
/// the app does the first time a frame shows. Later loops are warm: the app
/// picks a kept image. Asserts the dragged ids and the final move, warm p95
/// under 8 ms and cold p95 under one 16 ms frame. Run with --release.
#[tokio::test]
#[ignore = "Release timing of a drag while a path plays on the canvas"]
async fn manual_play_preview_drag() {
    let renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        std::env::var("RESHIKI_PERF_RENDERER").ok().as_deref(),
    )
    .await
    .expect("Headless renderer");
    let doc = placed_orbital_diagram();
    let (mut canvas, bounds) = figure_canvas(&doc, FigureTarget::Orbital);
    // The whole drawing in view: profiles, spectra and orbital diagrams.
    let (doc_lo, doc_hi) = doc.bounds();
    canvas.camera = Camera {
        center: doc_lo.lerp(doc_hi, 0.5),
        zoom: 0.95
            * (bounds.width / (doc_hi.x - doc_lo.x)).min(bounds.height / (doc_hi.y - doc_lo.y)),
    };
    println!(
        "zoom {:.2}, drawing {doc_lo:?}–{doc_hi:?}",
        canvas.camera.zoom
    );
    let group = doc.groups.last().unwrap().members.clone();
    // The temporary box, 6 × 4.5 bonds, at the paper's top right.
    let bond = doc.drawing_style.bond_length_world;
    let corner = canvas.camera.world(Point::new(bounds.width, 0.), bounds);
    let lo = World::new(corner.x - 20. - 6. * bond, corner.y + 20.);
    let hi = lo.offset(6. * bond, 4.5 * bond);
    let (scratch, id) = with_path_animation(&doc, lo);
    let mut boxed = scratch
        .graphics
        .iter()
        .find(|g| g.id == id)
        .unwrap()
        .clone();
    boxed.origin = lo;
    boxed.axis_x = World::new(hi.x - lo.x, 0.);
    boxed.axis_y = World::new(0., hi.y - lo.y);
    let animation = boxed.path_animation.clone().unwrap();
    let frames = path_animation_frames();
    // One raster pixel per point, as the app picks for 41 frames this size.
    let scale = canvas.camera.zoom;
    let mut images: Vec<Option<&'static iced::widget::image::Handle>> = vec![None; frames.len()];
    // Each frame's ink and image, as the app makes them when it first shows.
    let mut draw_frame = |k: usize| -> &'static iced::widget::image::Handle {
        images[k].get_or_insert_with(|| {
            let ink = reshiki::graphics::path_animation::frame_primitives(
                &boxed,
                &animation,
                &frames[k],
                animation.rotation,
                None,
                true,
                &doc,
            );
            let (image, _) = raster(&ink, lo, hi, scale, doc.canvas_theme).unwrap();
            // Test-only: the canvas borrows each image for its lifetime.
            Box::leak(Box::new(image))
        })
    };
    let mut state = State::default();
    black_box(canvas.draw(
        &state,
        &renderer,
        &Theme::Light,
        bounds,
        mouse::Cursor::Unavailable,
    ));
    let origin = FigureTarget::Orbital.press(&canvas, &mut state, bounds);
    let mut at = origin;
    let mut moved = 0.;
    // Each run drags on from where the last stopped; `frame` picks the box's
    // frame for a move, or None for no box. Returns each move's time.
    let mut run =
        |count: usize,
         frame: &mut dyn FnMut(usize) -> Option<&'static iced::widget::image::Handle>| {
            (0..count)
                .map(|i| {
                    moved += 1.;
                    at = origin + Vector::new(12. + moved, 8.);
                    let started = Instant::now();
                    canvas.graphics.play_preview =
                        frame(i).map(|image| PlayPreview { lo, hi, image });
                    figure_event(
                        &canvas,
                        &mut state,
                        bounds,
                        mouse::Event::CursorMoved { position: at },
                        at,
                    );
                    black_box(canvas.draw(
                        &state,
                        &renderer,
                        &Theme::Light,
                        bounds,
                        mouse::Cursor::Available(at),
                    ));
                    started.elapsed().as_secs_f64() * 1_000.
                })
                .collect::<Vec<f64>>()
        };
    let report = |name: &str, mut times: Vec<f64>| {
        times.sort_by(f64::total_cmp);
        let (median, p95) = (times[times.len() / 2], times[times.len() * 95 / 100]);
        println!(
            "PLAY_PREVIEW_DRAG,run={name},moves={},median_ms={median:.2},p95_ms={p95:.2},worst_ms={:.2}",
            times.len(),
            times[times.len() - 1]
        );
        p95
    };
    let count = frames.len();
    run(10, &mut |_| None);
    report("no-box", run(count, &mut |_| None));
    let cold = report("cold-first-loop", run(count, &mut |i| Some(draw_frame(i))));
    let warm = report(
        "warm-later-loops",
        run(2 * count, &mut |i| Some(draw_frame(i % count))),
    );
    let edit = figure_event(
        &canvas,
        &mut state,
        bounds,
        mouse::Event::ButtonReleased(mouse::Button::Left),
        at,
    );
    let Some(Edit::Move(ids, dx, dy)) = edit else {
        panic!("{edit:?}");
    };
    assert_eq!(ids.len(), group.len());
    assert!(ids.iter().all(|i| group.contains(i)), "the diagram moved");
    let zoom = canvas.camera.zoom;
    assert!(((at.x - origin.x) / zoom - dx).abs() < 1e-3, "{dx}");
    assert!(((at.y - origin.y) / zoom - dy).abs() < 1e-3, "{dy}");
    assert!(warm < 8., "warm p95 {warm:.2} ms");
    assert!(cold < 16., "cold p95 {cold:.2} ms");
}
