use super::*;
use iced::advanced::{Renderer as _, graphics::geometry::Renderer as _, renderer::Headless};
use iced::{Color, Point, Renderer, Size};
use reshiki::{canvas_theme::CanvasTheme, document::Document};

#[tokio::test]
#[ignore = "Mixed retained/live scene parity; requires a headless renderer"]
async fn mixed_scene_retains_vectors_around_live_tiles_in_paint_order() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer = <Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        backend.as_deref(),
    )
    .await
    .expect("Headless renderer");
    let bounds = Rectangle::with_size(Size::new(320., 240.));
    let mut doc = Document::default();
    let id = doc.add_atom("N", World::new(100., 100.));
    let selected = Rc::new(Markers::new(&doc, &[id]));
    let empty = Rc::new(Markers::default());
    let mut model = reshiki::models3d::Model3d::new(
        &doc,
        vec![reshiki::models3d::Placed {
            id,
            xyz: [0., 0., 0.],
        }],
        vec![],
        reshiki::models3d::ForceField::Mmff94s,
    );
    model.display = reshiki::models3d::Display::ThreeD;
    doc.models.push(model);
    let ball = |x| Primitive::Sphere {
        center: World::new(x, 110.),
        radius: 35.,
        focal: World::new(x - 10., 100.),
        stops: vec![(0., [250, 200, 70]), (1., [90, 30, 10])],
        outline: None,
        contact: None,
    };
    let scene: Rc<[Primitive]> = vec![
        Primitive::Line(World::new(20., 110.), World::new(300., 110.), 8.),
        ball(110.),
        Primitive::Line(World::new(20., 95.), World::new(300., 125.), 4.),
        Primitive::Opacity {
            alpha: 0.65,
            primitive: Box::new(ball(205.)),
        },
        Primitive::Line(World::new(20., 130.), World::new(300., 90.), 2.),
    ]
    .into();
    let text = std::cell::RefCell::default();
    for theme in CanvasTheme::ALL {
        for zoom in [0.7, 1., 1.25] {
            let mut retained = SceneGeometryCache::default();
            let mut camera = Camera {
                center: World::new(160., 120.),
                zoom,
            };
            for step in 0..5 {
                if step > 0 {
                    camera.center = camera.center.offset(7., -3.);
                }
                // Change selection after the first pan has created a margin.
                let markers = if step == 2 { &empty } else { &selected };
                // The same scene must keep its vector layers when live raster
                // sampling switches from turning quality back to resting.
                doc.models[0].turning = step < 3;
                models3d::begin(&doc);
                let mut render = |cache: Option<&mut SceneGeometryCache>| {
                    renderer.reset(bounds);
                    let mut frame = layered::Frame::new(&renderer, bounds.size())
                        .with_canvas(theme)
                        .with_text_cache(&text);
                    frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
                    crate::canvas::render::DRAWN_PRIMITIVES.with(|n| n.set(0));
                    if let Some(cache) = cache {
                        cache.draw(
                            &mut frame,
                            (markers.clone(), scene.clone()),
                            (camera, bounds),
                            None,
                            &[],
                            false,
                        );
                    } else {
                        markers.draw_with_nmr(&mut frame, camera, bounds, true, &[]);
                        draw_primitives(&mut frame, &scene, camera, bounds, 0.);
                    }
                    let drawn = crate::canvas::render::DRAWN_PRIMITIVES.with(std::cell::Cell::get);
                    let (layers, shifts) = frame.finish_shifted();
                    for (i, layer) in layers.into_iter().enumerate() {
                        let shift = shifts
                            .iter()
                            .find(|(range, _)| range.contains(&i))
                            .map_or(Vector::ZERO, |(_, shift)| *shift);
                        renderer.with_layer(bounds, |renderer| {
                            renderer
                                .with_translation(shift, |renderer| renderer.draw_geometry(layer))
                        });
                    }
                    (
                        Headless::screenshot(&mut renderer, Size::new(320, 240), 1., Color::WHITE),
                        drawn,
                    )
                };
                let (live, _) = render(None);
                let (cold, rebuilt) = render(Some(&mut retained));
                if matches!(step, 2 | 3) {
                    assert_eq!(rebuilt, 0, "selection after a pan must retain document ink");
                }
                let (warm, drawn) = render(Some(&mut retained));
                if theme == CanvasTheme::Light
                    && zoom == 1.
                    && step == 4
                    && let Some(directory) = std::env::var_os("RESHIKI_RENDER_EVIDENCE")
                {
                    let directory = std::path::PathBuf::from(directory);
                    std::fs::create_dir_all(&directory).unwrap();
                    for (name, pixels) in [("live.png", &live), ("retained.png", &warm)] {
                        image::RgbaImage::from_raw(320, 240, pixels.clone())
                            .unwrap()
                            .save(directory.join(name))
                            .unwrap();
                    }
                }
                let gold = warm
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[0] > p[1].saturating_add(15) && p[1] > p[2].saturating_add(15))
                    .count();
                assert!(
                    gold > 200,
                    "The raster balls must actually appear: {gold} gold pixels"
                );
                assert_eq!(drawn, 0, "No vector primitives are tessellated again");
                assert_eq!(warm, cold, "A warm frame must preserve every layer");
                let error: usize = live
                    .iter()
                    .zip(&warm)
                    .map(|(a, b)| a.abs_diff(*b) as usize)
                    .sum();
                let changed = live
                    .chunks(4)
                    .zip(warm.chunks(4))
                    .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 8))
                    .count();
                assert!(
                    changed < 320 * 240 / 1000 && (error as f64 / live.len() as f64) < 0.1,
                    "Mixed scene/pan parity: theme={theme:?}, zoom={zoom}, step={step}, changed={changed}, error={error}"
                );
            }
        }
    }
    models3d::end();
}

fn wire(y: f32, color: [u8; 3]) -> Primitive {
    Primitive::Wire {
        from: World::new(60., y),
        to: World::new(260., y),
        width: 12.,
        color,
        dash: 0.,
    }
}

fn line(y0: f32, y1: f32) -> Primitive {
    Primitive::Line(World::new(20., y0), World::new(300., y1), 5.)
}

fn raster(c: &SceneGeometryCache) -> &[models3d::PreparedRun] {
    c.entry.as_ref().expect("cached").raster.as_slice()
}

fn draw_scene(
    renderer: &mut Renderer,
    doc: &Document,
    cache: Option<&mut SceneGeometryCache>,
    markers: &Rc<Markers>,
    scene: &Rc<[Primitive]>,
    camera: Camera,
    bounds: Rectangle,
) -> (Vec<u8>, usize) {
    models3d::begin(doc);
    renderer.reset(bounds);
    let mut frame = layered::Frame::new(renderer, bounds.size()).with_canvas(CanvasTheme::Light);
    frame.fill_rectangle(Point::ORIGIN, bounds.size(), Color::WHITE);
    crate::canvas::render::DRAWN_PRIMITIVES.with(|n| n.set(0));
    if let Some(cache) = cache {
        cache.draw(
            &mut frame,
            (markers.clone(), scene.clone()),
            (camera, bounds),
            None,
            &[],
            false,
        );
    } else {
        markers.draw_selection(&mut frame, camera, bounds, &[]);
        draw_primitives(&mut frame, scene, camera, bounds, 0.);
    }
    let drawn = crate::canvas::render::DRAWN_PRIMITIVES.with(std::cell::Cell::get);
    for layer in frame.finish() {
        renderer.with_layer(bounds, |renderer| renderer.draw_geometry(layer));
    }
    models3d::end();
    (
        Headless::screenshot(
            renderer,
            Size::new(bounds.width as u32, bounds.height as u32),
            1.,
            Color::WHITE,
        ),
        drawn,
    )
}

fn assert_parity(actual: &[u8], live: &[u8], label: &str) {
    assert_eq!(actual.len(), live.len(), "{label}: buffer size mismatch");
    let changed = actual
        .as_chunks::<4>()
        .0
        .iter()
        .zip(live.as_chunks::<4>().0)
        .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 2))
        .count();
    assert_eq!(
        changed, 0,
        "{label}: {changed} pixels differ from live redraw"
    );
}

#[tokio::test]
async fn adopt_reuses_identical_stationary_raster_runs_and_rejects_changed_runs() {
    let mut renderer =
        <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), Some("tiny-skia"))
            .await
            .expect("tiny-skia headless renderer");
    let bounds = Rectangle::with_size(Size::new(320., 240.));
    let mut doc = Document::default();
    let atom = doc.add_atom("N", World::new(80., 120.));
    let selected = Rc::new(Markers::new(&doc, &[atom]));
    let empty = Rc::new(Markers::new(&doc, &[]));
    let bottom = wire(160., [40, 140, 240]);
    let recolored = wire(160., [220, 40, 160]);
    let base: Rc<[Primitive]> = vec![
        line(120., 120.),
        wire(80., [240, 180, 40]),
        line(90., 150.),
        bottom.clone(),
    ]
    .into();
    let shifted: Rc<[Primitive]> = vec![line(150., 90.), bottom.clone()].into();
    let changed: Rc<[Primitive]> = vec![line(150., 90.), recolored.clone()].into();
    let mixed: Rc<[Primitive]> = vec![recolored, line(150., 90.), bottom].into();
    let cam = Camera {
        center: World::new(160., 120.),
        zoom: 1.,
    };

    let mut draw = |c: Option<&mut SceneGeometryCache>, m: &Rc<Markers>, s: &Rc<[Primitive]>| {
        draw_scene(&mut renderer, &doc, c, m, s, cam, bounds).0
    };

    let mut resting = SceneGeometryCache::default();
    let base_shot = draw(Some(&mut resting), &selected, &base);
    assert_eq!(base_shot, draw(None, &selected, &base));
    let unselected = draw(Some(&mut resting), &empty, &base);
    assert_eq!(
        crate::canvas::render::DRAWN_PRIMITIVES.get(),
        0,
        "clearing a selection must retain both vector bands"
    );
    assert!(unselected != base_shot && unselected == draw(None, &empty, &base));
    let selected_again = draw(Some(&mut resting), &selected, &base);
    assert_eq!(crate::canvas::render::DRAWN_PRIMITIVES.get(), 0);
    assert_eq!(selected_again, base_shot);
    let [rest_top, rest_bottom] = raster(&resting) else {
        panic!("expected two resting raster runs");
    };

    // Vector edit + raster run index shift (1 -> 0) adopts the unchanged run and reuses its plan.
    let mut remainder = SceneGeometryCache::default();
    assert_eq!(remainder.adopt(&shifted, &resting), 1);
    let shifted_shot = draw(Some(&mut remainder), &empty, &shifted);
    assert!(remainder.seed.is_none() && remainder.adopt(&shifted, &resting) == 0);
    assert!(matches!(raster(&remainder), [r] if r.shares_plan_with(rest_bottom)));
    assert_eq!(shifted_shot, draw(None, &empty, &shifted));

    // A changed raster run is rejected; a mixed scene adopts and shares only the stationary run.
    let mut changed_cache = SceneGeometryCache::default();
    assert!(changed_cache.adopt(&changed, &resting) == 0 && changed_cache.seed.is_none());
    let changed_shot = draw(Some(&mut changed_cache), &empty, &changed);
    assert!(matches!(
        raster(&changed_cache),
        [r] if !r.shares_plan_with(rest_top) && !r.shares_plan_with(rest_bottom)
    ));
    assert!(changed_shot != shifted_shot && changed_shot == draw(None, &empty, &changed));

    let mut mixed_cache = SceneGeometryCache::default();
    assert_eq!(mixed_cache.adopt(&mixed, &resting), 1);
    assert!(mixed_cache.seed.is_some());
    let mixed_shot = draw(Some(&mut mixed_cache), &empty, &mixed);
    assert!(matches!(
        raster(&mixed_cache),
        [r0, r1] if !r0.shares_plan_with(rest_top)
            && !r0.shares_plan_with(rest_bottom)
            && r1.shares_plan_with(rest_bottom)
    ));
    assert_eq!(mixed_shot, draw(None, &empty, &mixed));
}

#[tokio::test]
async fn adopt_reuses_unchanged_interior_vector_band_in_same_view() {
    let backend = std::env::var("RESHIKI_PERF_RENDERER").ok();
    let mut renderer =
        <Renderer as Headless>::new(iced::Font::DEFAULT, iced::Pixels(16.), backend.as_deref())
            .await
            .expect("Headless renderer");
    #[cfg(not(target_arch = "wasm32"))]
    let is_wgpu = renderer.name() == "wgpu";
    let bounds = Rectangle::with_size(Size::new(320., 240.));
    let other_bounds = Rectangle::with_size(Size::new(300., 240.));
    let cam = Camera {
        center: World::new(160., 120.),
        zoom: 1.,
    };
    let mut doc = Document::default();
    let atom = doc.add_atom("N", World::new(80., 50.));
    let selected = Rc::new(Markers::new(&doc, &[atom]));
    let empty = Rc::new(Markers::new(&doc, &[]));
    let top = wire(80., [240, 180, 40]);
    let bottom = wire(160., [40, 140, 240]);
    let interior = line(120., 120.);
    let base: Rc<[Primitive]> = vec![
        line(60., 60.),
        top.clone(),
        interior.clone(),
        bottom.clone(),
    ]
    .into();
    let stationary: Rc<[Primitive]> = vec![top.clone(), interior, bottom.clone()].into();
    let changed_interior: Rc<[Primitive]> = vec![top, line(120., 145.), bottom].into();
    let mut draw =
        |c: Option<&mut SceneGeometryCache>, m: &Rc<Markers>, s: &Rc<[Primitive]>, b: Rectangle| {
            draw_scene(&mut renderer, &doc, c, m, s, cam, b)
        };

    let mut resting = SceneGeometryCache::default();
    assert_eq!(draw(Some(&mut resting), &selected, &base, bounds).1, 2);
    let [rest_top, rest_bottom] = raster(&resting) else {
        panic!("expected two resting raster runs");
    };
    #[cfg(not(target_arch = "wasm32"))]
    let resting_interior = is_wgpu.then(|| {
        let batches = resting.gpu_batches();
        assert!(
            batches.len() >= 2,
            "expected leading and interior GPU batches"
        );
        *batches.last().expect("interior GPU batch")
    });

    // Unchanged interior vector band between two matching model runs reuses its cached GPU batch
    // on first draw without leaking the resting view's selection markers.
    let mut reused = SceneGeometryCache::default();
    assert_eq!(reused.adopt(&stationary, &resting), 2);
    let (reused_shot, reused_drawn) = draw(Some(&mut reused), &empty, &stationary, bounds);
    assert_eq!(
        reused_drawn, 0,
        "interior vector band must not re-tessellate"
    );
    assert_eq!(reused.adopt(&stationary, &resting), 0);
    assert!(matches!(
        raster(&reused),
        [r0, r1] if r0.shares_plan_with(rest_top) && r1.shares_plan_with(rest_bottom)
    ));
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(interior_batch) = resting_interior {
        assert_eq!(reused.gpu_batches(), vec![interior_batch]);
    }
    assert_parity(
        &reused_shot,
        &draw(None, &empty, &stationary, bounds).0,
        "adopted interior band",
    );
    assert_ne!(
        reused_shot,
        draw(None, &selected, &stationary, bounds).0,
        "resting selection must not leak"
    );

    // Changed interior primitives must rebuild the vector band rather than reuse it.
    let mut changed = SceneGeometryCache::default();
    assert_eq!(changed.adopt(&changed_interior, &resting), 2);
    let (changed_shot, changed_drawn) = draw(Some(&mut changed), &empty, &changed_interior, bounds);
    assert_eq!(changed_drawn, 1);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(interior_batch) = resting_interior {
        let batches = changed.gpu_batches();
        assert!(batches.len() == 1 && !batches.contains(&interior_batch));
    }
    assert_ne!(changed_shot, reused_shot);
    assert_parity(
        &changed_shot,
        &draw(None, &empty, &changed_interior, bounds).0,
        "changed interior band",
    );

    // A mismatched viewport must also rebuild the interior vector band.
    let mut mismatched = SceneGeometryCache::default();
    assert_eq!(mismatched.adopt(&stationary, &resting), 2);
    let (mismatched_shot, mismatched_drawn) =
        draw(Some(&mut mismatched), &empty, &stationary, other_bounds);
    assert_eq!(mismatched_drawn, 1);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(interior_batch) = resting_interior {
        let batches = mismatched.gpu_batches();
        assert!(batches.len() == 1 && !batches.contains(&interior_batch));
    }
    assert_parity(
        &mismatched_shot,
        &draw(None, &empty, &stationary, other_bounds).0,
        "mismatched viewport",
    );
}
