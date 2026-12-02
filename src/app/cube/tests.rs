use super::*;
use iced::futures::StreamExt;
use iced_runtime::{Action as RuntimeAction, task::into_stream};
use reshiki::scene::Primitive;

fn synthetic(signal: impl Fn(f32, f32, f32) -> f32) -> Vec<u8> {
    let n = 12_i32;
    let mut data = format!(
        "Test field\nSynthetic samples\n1 -2.2 -2.2 -2.2\n-{n} .4 0 0\n-{n} 0 .4 0\n-{n} 0 0 .4\n6 6 0 0 0\n"
    );
    for x in 0..n {
        for y in 0..n {
            for z in 0..n {
                let coordinate = |i| i as f32 * 0.4 - 2.2;
                let v = signal(coordinate(x), coordinate(y), coordinate(z));
                use std::fmt::Write;
                writeln!(data, "{v:.4}").unwrap();
            }
        }
    }
    data.into_bytes()
}

async fn build_pending(app: &mut App, work: Task<Message>) {
    let mut stream = into_stream(work).unwrap();
    while let Some(action) = stream.next().await {
        if let RuntimeAction::Output(Message::Cube(action @ Action::Built(..))) = action {
            let _ = app.update(Message::Cube(action));
            return;
        }
    }
    panic!("the model's mesh worker returned no surface");
}

#[tokio::test]
async fn cube_opening_merges_fields_and_exports_the_esp_colours() {
    let (mut app, _) = App::new();
    let open =
        |name: &str, contents| super::super::files::prepare_contents(name.into(), Ok(contents));
    let density = open(
        "sample.scfp.cube",
        synthetic(|x, y, z| 1. - (x * x + y * y + z * z)),
    )
    .await;
    let task = app.update(Message::FilePrepared(density));
    assert!(!app.error, "{}", app.status);
    assert!(app.selected_existing_model().is_some());
    build_pending(&mut app, task).await;
    assert!(
        reshiki::scene::primitives(&app.tab.doc)
            .iter()
            .any(|p| matches!(p, Primitive::Surface { .. }))
    );
    let id = app.tab.id;

    let esp = open("sample.scfp.esp.CUB", synthetic(|x, y, _| 0.06 * (x - y))).await;
    let task = app.update(Message::FilePrepared(esp));
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.id, id);
    assert_eq!(app.tab.doc.models.len(), 1);
    assert_eq!(
        app.tab.doc.models[0].volume.as_ref().unwrap().fields.len(),
        2
    );
    build_pending(&mut app, task).await;

    let task = app.update(Message::Cube(Action::Edit(0, Edit::Map(0, 1))));
    build_pending(&mut app, task).await;
    let doc = &app.tab.doc;
    let key = draw::key(doc, &doc.models[0]).unwrap();
    let primitives = reshiki::scene::primitives(doc);
    let colors: Vec<_> = primitives
        .iter()
        .filter_map(|primitive| {
            if let Primitive::Surface { groups } = primitive {
                Some(groups)
            } else {
                None
            }
        })
        .flatten()
        .flat_map(|group| &group.fills)
        .flat_map(|fill| {
            std::iter::once(fill.color).chain(fill.tones.iter().map(|(_, color)| *color))
        })
        .collect();
    assert!(colors.iter().any(|[r, _, b]| r > b));
    assert!(colors.iter().any(|[r, _, b]| b > r));
    let svg = reshiki::scene::svg(doc);
    assert!(
        svg.contains("stop-color=\"rgb(170,25,38)\""),
        "{:?}",
        svg.get(..300)
    );
    assert!(
        svg.contains("stop-color=\"rgb(29,72,170)\""),
        "{:?}",
        svg.get(..300)
    );
    let limit = draw::esp_limit(doc, &doc.models[0]).unwrap();
    let meshes = draw::registered(key).unwrap();
    assert_eq!(limit, meshes[0].esp.as_ref().unwrap().limit);
    assert!(svg.contains("a.u."));
    let bytes = doc.file_json().unwrap();
    let reopened = Document::from_native_file(&bytes).unwrap();
    assert_eq!(draw::key(&reopened, &reopened.models[0]), Some(key));
    assert_eq!(
        reopened.models[0].volume,
        app.tab.doc.current().models[0].volume
    );
    assert!(
        reopened.models[0]
            .volume
            .as_ref()
            .unwrap()
            .snapshot
            .is_some()
    );
    let _ = app.update(Message::Cube(Action::Edit(0, Edit::Range(0.03))));
    assert_eq!(draw::key(&app.tab.doc, &app.tab.doc.models[0]), Some(key));
    assert!(app.inspector_width() > 0.);
    app.guides.rulers = true;
    let zoom = 2.5;
    let (lo, hi) = models3d::frame_with_panels(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    let width = (hi.x - lo.x) * zoom + 160.;
    let height = (hi.y - lo.y) * zoom;
    for (viewport_height, fits) in [(height * 2.5 + 60., true), (height + 65., false)] {
        app.viewport = iced::Size::new(width, viewport_height);
        let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
        let visible = iced::Rectangle::with_size(paper.size());
        app.tab.camera.zoom = zoom;
        app.tab.fit_to_view = true;
        // Start with the source visible near the bottom of the paper.
        app.tab.camera.center = reshiki::document::Point::new(
            (lo.x + hi.x) / 2.,
            hi.y - (paper.height / 2. - 12.) / zoom,
        );
        let camera = app.tab.camera;
        assert!(visible.contains(camera.screen(lo, paper)));
        assert!(visible.contains(camera.screen(hi, paper)));

        let _ = app.update(Message::Cube(Action::Edit(0, Edit::Panel)));

        let (a, b) = models3d::frame_with_panels(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
        assert!(
            !visible.contains(camera.screen(b, paper)),
            "the panel starts clipped"
        );
        for point in [a, b] {
            assert!(
                visible.contains(app.tab.camera.screen(point, paper)),
                "the model, panel, and caption must be visible, fits={fits}"
            );
        }
        if fits {
            assert_eq!(app.tab.camera.zoom, zoom);
            let _ = app.update(Message::Cube(Action::Edit(0, Edit::RemovePanel(0))));
        } else {
            assert!(app.tab.camera.zoom < zoom);
        }
        assert!(!app.tab.fit_to_view);
    }
    let _ = app.update(Message::Cube(Action::Edit(0, Edit::Hide)));
    assert!(draw::key(&app.tab.doc, &app.tab.doc.models[0]).is_none());
    let panels = models3d::panels(&app.tab.doc, &app.tab.doc.models[0]);
    assert_eq!(panels.len(), 1);
    assert_eq!(draw::key(&app.tab.doc, &panels[0].0), Some(key));
    assert!(
        reshiki::scene::primitives(&app.tab.doc)
            .iter()
            .any(|p| matches!(p, Primitive::Surface { .. }))
    );
    let saved = app.tab.doc.current();
    assert!(
        saved.models[0].volume.as_ref().unwrap().panels[0]
            .snapshot
            .is_some()
    );
}

#[tokio::test]
async fn a_placed_panel_reveals_its_legend_when_the_mesh_arrives() {
    let (mut app, _) = App::new();
    for (name, data) in [
        (
            "density.cube",
            synthetic(|x, y, z| 2. - x * x - y * y - z * z),
        ),
        ("potential.esp.cube", synthetic(|x, y, _| 0.07 * (x + y))),
    ] {
        let opened = super::super::files::prepare_contents(name.into(), Ok(data)).await;
        let task = app.update(Message::FilePrepared(opened));
        build_pending(&mut app, task).await;
    }
    let work = app.update(Message::Cube(Action::Edit(0, Edit::Map(0, 1))));
    assert!(draw::esp_limit(&app.tab.doc, &app.tab.doc.models[0]).is_none());
    let zoom = 2.5;
    let (lo, hi) = models3d::frame_with_panels(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    app.viewport = iced::Size::new(
        ((hi.x - lo.x) * zoom + 150.).max(700.),
        ((hi.y - lo.y) * zoom * 2.5).max(500.),
    );
    let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
    let visible = iced::Rectangle::with_size(paper.size());
    app.tab.camera.zoom = zoom;
    app.tab.fit_to_view = false;
    app.tab.camera.center =
        reshiki::document::Point::new((lo.x + hi.x) / 2., hi.y - (paper.height / 2. - 12.) / zoom);
    let _ = app.update(Message::Cube(Action::Edit(0, Edit::Panel)));
    let before_legend = app.tab.camera;
    let (_, end) = models3d::frame_with_panels(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    assert!(visible.contains(before_legend.screen(end, paper)));

    build_pending(&mut app, work).await;

    assert!(draw::esp_limit(&app.tab.doc, &app.tab.doc.models[0]).is_some());
    let (start, end) = models3d::frame_with_panels(&app.tab.doc, &app.tab.doc.models[0]).unwrap();
    assert!(!visible.contains(before_legend.screen(end, paper)));
    for point in [start, end] {
        assert!(visible.contains(app.tab.camera.screen(point, paper)));
    }
    assert_eq!(app.tab.camera.zoom, zoom);
}

#[tokio::test]
async fn cube_can_attach_to_an_open_molden_model() {
    let (mut app, _) = App::new();
    let molden = super::super::files::prepare_contents(
        "atom.molden".into(),
        Ok(b"[Molden Format]\n[Atoms] Angs\nC 1 6 0 0 0\n".to_vec()),
    )
    .await;
    let _ = app.update(Message::FilePrepared(molden));
    let id = app.tab.id;
    assert_eq!(app.tab.doc.models.len(), 1, "{}", app.status);
    let cube = super::super::files::prepare_contents(
        "atom.cube".into(),
        Ok(synthetic(|x, y, z| 1. - x * x - y * y - z * z)),
    )
    .await;
    let _ = app.update(Message::FilePrepared(cube));
    assert_eq!(app.tab.id, id);
    assert!(app.tab.doc.models[0].volume.is_some());
}
