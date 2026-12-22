use super::*;
use crate::app::profile_animation::tests::animation_app;
use crate::app::results::{Owner, async_result};
use reshiki::document::Point;
use reshiki::models3d::{self, Cell, Display, ForceField, Hydrogen, Model3d, Placed};

pub(super) fn model_app(display: Display) -> (App, Vec<u64>) {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let c1 = doc.add_atom("C", Point::new(100., 55.));
    let c2 = doc.add_atom("C", Point::new(142., 35.));
    let o = doc.add_atom("O", Point::new(184., 55.));
    doc.add_bond(c1, c2, 1, "plain");
    doc.add_bond(c2, o, 1, "plain");
    let mut model = Model3d::new(
        doc,
        vec![
            Placed {
                id: c1,
                xyz: [-1.2, -0.2, 0.1],
            },
            Placed {
                id: c2,
                xyz: [0.1, 0.5, -0.1],
            },
            Placed {
                id: o,
                xyz: [1.2, -0.3, 0.2],
            },
        ],
        vec![Hydrogen {
            parent: o,
            xyz: [1.9, 0.3, 0.1],
        }],
        ForceField::Mmff94s,
    );
    model.display = display;
    model.rotation = models3d::turn([1., 0., 0., 0.], 35., -24., false);
    doc.models.push(model);
    models3d::require_version(doc);
    let atoms = vec![c1, c2, o];
    app.tab.selected = atoms.clone();
    app.tab.saved = app.tab.doc.clone();
    (app, atoms)
}

#[test]
fn open_model_accepts_3d_and_both_and_freezes_the_selected_model() {
    for display in [Display::ThreeD, Display::Both] {
        let (mut app, _) = model_app(display);
        assert!(app.can_export_model_animation());
        let expected_rotation = app.tab.doc.models[0].rotation;
        let _ = app.gif_export_action(Action::OpenModel);
        let dialog = app.gif_export.as_ref().expect("model dialog should open");
        assert!(matches!(dialog.source.motion, Motion::Model));
        assert_eq!(dialog.source.model, 0);
        assert_eq!(dialog.format, Format::Gif);
        assert_eq!(dialog.options.size, 720);
        assert_eq!(dialog.options.fps, FPS);
        assert_eq!(dialog.options.background, Background::White);
        assert_eq!(dialog.options.model.movement, model::Movement::Turntable);
        assert_eq!(dialog.options.model.seconds, 4);
        assert!(dialog.options.model.looped);

        // Mutating or removing the live model does not affect the frozen snapshot.
        app.tab.doc.models[0].rotation = [0., 1., 0., 0.];
        app.tab.doc.models.clear();
        let dialog = app.gif_export.as_ref().unwrap();
        assert_eq!(dialog.source.doc.models.len(), 1);
        assert_eq!(dialog.source.doc.models[0].rotation, expected_rotation);
        let _ = app.gif_export_action(Action::Cancel);
        assert!(app.gif_export.is_none());
    }
}

#[test]
fn open_model_refuses_missing_2d_only_stale_and_busy_models() {
    // Missing model / empty selection.
    let (mut app, atoms) = model_app(Display::ThreeD);
    app.tab.selected.clear();
    assert!(!app.can_export_model_animation());
    let _ = app.gif_export_action(Action::OpenModel);
    assert!(app.gif_export.is_none());
    assert!(app.error);

    app.tab.selected = atoms;
    app.tab.doc.models.clear();
    assert!(!app.can_export_model_animation());
    let _ = app.gif_export_action(Action::OpenModel);
    assert!(app.gif_export.is_none());
    assert!(app.error);

    // 2D-only model.
    let (mut two_d, _) = model_app(Display::TwoD);
    assert!(!two_d.can_export_model_animation());
    let _ = two_d.gif_export_action(Action::OpenModel);
    assert!(two_d.gif_export.is_none());
    assert!(two_d.error);

    // Busy tab.
    let (mut busy, _) = model_app(Display::ThreeD);
    busy.tab.busy = true;
    assert!(!busy.can_export_model_animation());
    let _ = busy.gif_export_action(Action::OpenModel);
    assert!(busy.gif_export.is_none());
    assert!(busy.error);

    // Active figure export.
    let (mut exporting, _) = model_app(Display::ThreeD);
    exporting.figure_exporting = Some(crate::app::figure_export::Origin::Other);
    assert!(!exporting.can_export_model_animation());
    let _ = exporting.gif_export_action(Action::OpenModel);
    assert!(exporting.gif_export.is_none());
    assert!(exporting.error);

    // Stale model after editing the drawing.
    let (mut stale, atoms) = model_app(Display::ThreeD);
    stale.tab.doc.atom_mut(atoms[0]).unwrap().element = "N".into();
    stale.tab.revision = stale.tab.revision.wrapping_add(1);
    assert!(stale.model_stale(0));
    assert!(!stale.can_export_model_animation());
    let _ = stale.gif_export_action(Action::OpenModel);
    assert!(stale.gif_export.is_none());
    assert!(stale.error);
}

#[test]
fn model_formats_transparency_size_fps_and_delegated_actions_stay_consistent() {
    let (mut app, _) = model_app(Display::ThreeD);
    let _ = app.gif_export_action(Action::OpenModel);
    app.gif_export.as_mut().unwrap().mp4_available = Some(true);

    // Transparent works for GIF, APNG and PNG frames.
    for format in [Format::Gif, Format::Apng, Format::PngFrames] {
        let _ = app.gif_export_action(Action::Format(format));
        assert_eq!(app.gif_export.as_ref().unwrap().format, format);
        let _ = app.gif_export_action(Action::Transparent(true));
        assert_eq!(
            app.gif_export.as_ref().unwrap().options.background,
            Background::Transparent
        );
    }

    // GLB is refused on a 3D model animation dialog.
    let _ = app.gif_export_action(Action::Format(Format::Glb));
    assert_eq!(app.gif_export.as_ref().unwrap().format, Format::PngFrames);

    // MP4 resets background to white and refuses transparency.
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        let _ = app.gif_export_action(Action::Format(Format::Mp4));
        let d = app.gif_export.as_ref().unwrap();
        assert_eq!(d.format, Format::Mp4);
        assert_eq!(d.options.background, Background::White);
        let _ = app.gif_export_action(Action::Transparent(true));
        assert_eq!(
            app.gif_export.as_ref().unwrap().options.background,
            Background::White
        );
        assert!(
            app.gif_export
                .as_ref()
                .unwrap()
                .model_summary()
                .contains("1 cycle")
        );
    }

    // Model size accepts 720 and 1080 and ignores 480; fps accepts 15/20/30.
    let _ = app.gif_export_action(Action::Size(1080));
    assert_eq!(app.gif_export.as_ref().unwrap().options.size, 1080);
    let _ = app.gif_export_action(Action::Size(480));
    assert_eq!(app.gif_export.as_ref().unwrap().options.size, 1080);
    let _ = app.gif_export_action(Action::Fps(30));
    assert_eq!(app.gif_export.as_ref().unwrap().options.fps, 30);
    let _ = app.gif_export_action(Action::Fps(24));
    assert_eq!(app.gif_export.as_ref().unwrap().options.fps, 30);

    // Delegated model panel actions update movement, duration, loop and summary.
    let _ = app.gif_export_action(Action::Model(model_panel::Action::Movement(
        model::Movement::Rock,
    )));
    let _ = app.gif_export_action(Action::Model(model_panel::Action::Seconds(2)));
    let _ = app.gif_export_action(Action::Model(model_panel::Action::Looped(false)));
    let _ = app.gif_export_action(Action::Format(Format::PngFrames));
    let d = app.gif_export.as_ref().unwrap();
    assert_eq!(d.options.model.movement, model::Movement::Rock);
    assert_eq!(d.options.model.seconds, 2);
    assert!(!d.options.model.looped);
    assert_eq!(d.model_summary(), "Rock · 60 PNG files · 2.0 s");

    // Non-model dialogs reject APNG and PNG frames.
    let (mut profile_app, _) = animation_app();
    let _ = profile_app.gif_export_action(Action::OpenProfile);
    let _ = profile_app.gif_export_action(Action::Format(Format::Apng));
    assert_eq!(profile_app.gif_export.as_ref().unwrap().format, Format::Gif);
    let _ = profile_app.gif_export_action(Action::Format(Format::PngFrames));
    assert_eq!(profile_app.gif_export.as_ref().unwrap().format, Format::Gif);

    // Crystals reject 2D -> 3D morph via delegated model panel actions.
    let (mut crystal_app, _) = model_app(Display::ThreeD);
    crystal_app.tab.doc.models[0].cell = Some(Cell {
        vectors: [[4., 0., 0.], [0., 4., 0.], [0., 0., 4.]],
        crossing: vec![],
    });
    let _ = crystal_app.gif_export_action(Action::OpenModel);
    let _ = crystal_app.gif_export_action(Action::Model(model_panel::Action::Movement(
        model::Movement::Morph,
    )));
    assert_eq!(
        crystal_app
            .gif_export
            .as_ref()
            .unwrap()
            .options
            .model
            .movement,
        model::Movement::Turntable
    );
}

#[test]
fn model_render_writes_gif_and_apng_with_loop_mode_and_alpha() {
    let (mut app, _) = model_app(Display::Both);
    let _ = app.gif_export_action(Action::OpenModel);
    let source = Arc::clone(&app.gif_export.as_ref().unwrap().source);
    let dir = tempfile::tempdir().unwrap();

    for (looped, expected_plays) in [(true, 0u32), (false, 1u32)] {
        let options = Options {
            model: model::Settings {
                movement: model::Movement::Turntable,
                seconds: 1,
                looped,
            },
            size: 64,
            fps: 4,
            background: Background::Transparent,
            ..Options::default()
        };
        let sequence = source.sequence(options);
        assert_eq!(sequence.len(), 4);

        let gif_path = dir.path().join(format!("model-{looped}.gif"));
        assert!(
            render(
                &source,
                options,
                Format::Gif,
                &sequence,
                &Work::default(),
                &gif_path,
            )
            .unwrap()
        );
        let mut gif_opts = gif::DecodeOptions::new();
        gif_opts.set_color_output(gif::ColorOutput::RGBA);
        let mut decoded = gif_opts
            .read_info(std::fs::File::open(&gif_path).unwrap())
            .unwrap();
        assert_eq!(
            decoded.repeat() == gif::Repeat::Infinite,
            looped,
            "GIF repeat must follow options.model.looped"
        );
        let mut gif_frames = 0;
        while let Some(frame) = decoded.read_next_frame().unwrap() {
            assert!(frame.buffer.as_chunks::<4>().0.iter().any(|p| p[3] == 0));
            gif_frames += 1;
        }
        assert_eq!(gif_frames, 4);

        let apng_path = dir.path().join(format!("model-{looped}.apng"));
        assert!(
            render(
                &source,
                options,
                Format::Apng,
                &sequence,
                &Work::default(),
                &apng_path,
            )
            .unwrap()
        );
        let mut reader = png::Decoder::new(std::fs::File::open(&apng_path).unwrap())
            .read_info()
            .unwrap();
        let control = reader.info().animation_control().unwrap();
        assert_eq!(control.num_frames, 4);
        assert_eq!(control.num_plays, expected_plays);
        let mut buf = vec![0; reader.output_buffer_size()];
        reader.next_frame(&mut buf).unwrap();
        assert!(buf.as_chunks::<4>().0.iter().any(|p| p[3] == 0));
    }
}

#[test]
fn png_frames_preflight_confirms_replacements_and_reports_frame_count() {
    let (mut app, _) = model_app(Display::ThreeD);
    let _ = app.gif_export_action(Action::OpenModel);
    let _ = app.gif_export_action(Action::Format(Format::PngFrames));
    let _ = app.gif_export_action(Action::Transparent(true));
    {
        let dialog = app.gif_export.as_mut().unwrap();
        dialog.options.size = 64;
        dialog.options.fps = 2;
        dialog.options.model.seconds = 1;
    }

    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("ethanol.png");
    let first = dir.path().join("ethanol-0001.png");
    let second = dir.path().join("ethanol-0002.png");
    std::fs::write(&first, b"existing").unwrap();

    // Picking a colliding base enters ConfirmReplace without touching disk.
    let id = app.gif_export.as_ref().unwrap().id;
    app.gif_export.as_mut().unwrap().stage = Stage::Picking;
    let _ = app.gif_export_action(Action::Picked(id, Some(base.clone())));
    assert!(matches!(
        app.gif_export.as_ref().unwrap().stage,
        Stage::ConfirmReplace(ref files) if files.replacements() == 1
    ));
    assert_eq!(std::fs::read(&first).unwrap(), b"existing");

    // Canceling confirmation returns to Options.
    let _ = app.gif_export_action(Action::Cancel);
    assert!(matches!(
        app.gif_export.as_ref().unwrap().stage,
        Stage::Options
    ));

    // Stage PNG frames with stills::sequence and publish via Action::Finished.
    let d = app.gif_export.as_ref().unwrap();
    let files = SeparateFiles::frames(&base, 2).unwrap();
    let sequence = d.source.sequence(d.options);
    let work = Arc::new(Work::default());
    let mut renderer = model::Renderer::new(&d.source, d.options).unwrap();
    let prepared = stills::sequence(files, d.options, &sequence, work.clone(), |_, idx| {
        renderer.frame(idx)
    })
    .unwrap()
    .unwrap();
    app.gif_export.as_mut().unwrap().stage = Stage::Rendering(work, sequence.len());
    let _ = app.gif_export_action(Action::Finished(id, Ok(Some(prepared))));
    assert!(app.gif_export.is_none());
    assert!(!app.error);
    assert!(
        app.status.starts_with("Saved 2 PNG frames in "),
        "unexpected status: {}",
        app.status
    );
    assert!(!base.exists());
    for path in [&first, &second] {
        let mut reader = png::Decoder::new(std::fs::File::open(path).unwrap())
            .read_info()
            .unwrap();
        assert!(reader.info().animation_control().is_none());
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (64, 64));
        assert!(buf.as_chunks::<4>().0.iter().any(|p| p[3] == 0));
    }
}

#[test]
fn results_table_classifies_model_preview_frame_as_app_completion() {
    let open = Message::GifExport(Action::OpenModel);
    let play = Message::GifExport(Action::Model(model_panel::Action::Play));
    let frame = Message::GifExport(Action::Model(model_panel::Action::Frame(
        1,
        0,
        Ok(iced::widget::image::Handle::from_rgba(1, 1, vec![0; 4])),
    )));
    assert_eq!(async_result(&open), None);
    assert_eq!(async_result(&play), None);
    assert_eq!(async_result(&frame), Some(Owner::App));
}
