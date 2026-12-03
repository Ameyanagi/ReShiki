use super::*;
use crate::app::xtb::{
    self,
    ts::{orbital_diagram, path_animation as animation},
};

fn dialog(real: bool) -> App {
    let (mut app, _) = xtb::ts::tests::finished_irc();
    app.appearance.playback_mode = PlaybackMode::Loop;
    app.appearance.playback_speed = crate::app::animation::PlaybackSpeed::Normal;
    if real {
        let result = Arc::make_mut(&mut app.tab.doc.science.results[0].result);
        let run = result
            .run
            .as_mut()
            .unwrap()
            .transition_state
            .as_mut()
            .unwrap();
        let path = orbital_diagram::evidence::claisen();
        let energies = &path.trajectory.energies_hartree;
        run.endpoint_energies_hartree = Some([energies[0], *energies.last().unwrap()]);
        run.irc = Some(path);
    }
    let _ = app.update(Message::Xtb(xtb::Action::Palette(
        xtb::palette::Action::Show,
    )));
    let _ = app.update(animation::send(animation::Action::Place));
    let (_, open, enabled) = app
        .path_animation_menu()
        .unwrap()
        .into_iter()
        .find(|(s, _, _)| *s == "Export animation…")
        .unwrap();
    assert!(enabled);
    let _ = app.update(open);
    assert!(app.gif_export.is_some(), "{}", app.status);
    app
}

#[test]
fn menu_options_and_timing_follow_the_placed_object() {
    let mut app = dialog(false);
    let doc = app.tab.doc.clone();
    let opts = |app: &App| {
        let d = app.gif_export.as_ref().unwrap();
        (d.format, d.options.size, d.source.sequence(d.options))
    };
    let (format, size, path) = opts(&app);
    assert_eq!((format, size), (Background::White.preferred(), 720));
    assert_eq!(path.len(), 3 * FPS);
    assert!(path.contains(&1));
    for bg in [Background::Transparent, Background::Dark, Background::White] {
        let _ = app.gif_export_action(Action::Background(bg));
        assert_eq!(opts(&app).0, bg.preferred());
        let _ = app.gif_export_action(Action::Format(Format::Gif));
        assert_eq!(opts(&app).0, Format::Gif);
        if bg != Background::Transparent {
            let _ = app.gif_export_action(Action::Format(Format::Glb));
            assert_eq!(opts(&app).0, Format::Gif);
        }
    }
    let _ = app.gif_export_action(Action::Turntable(true));
    assert_eq!(opts(&app).2, vec![1; 6 * FPS]);
    let _ = app.gif_export_action(Action::Cancel);
    assert!(app.gif_export.is_none());
    assert_eq!(app.tab.doc, doc);
}

#[test]
fn a_reopened_light_save_exports_its_own_geometries_and_energy() {
    let mut app = dialog(false);
    let (graphic, _) = app.selected_path_animation().unwrap();
    let id = graphic.id;
    let _ = app.gif_export_action(Action::Cancel);
    let file = app.tab.doc.file_json().unwrap();
    app.tab.doc = Document::from_native_file(&file).unwrap();
    let stored = &app.tab.doc.science.results[0].result;
    assert!(
        stored
            .run
            .as_ref()
            .unwrap()
            .transition_state
            .as_ref()
            .unwrap()
            .irc
            .as_ref()
            .unwrap()
            .trajectory
            .positions_angstrom
            .is_empty()
    );
    let source = app.placed_export_source(id).unwrap();
    let Motion::Path(path) = &source.motion else {
        unreachable!()
    };
    assert!(path.has_energy());
    assert!(!path.has_orbital());
    assert_ne!(
        path.geometry(0).unwrap().frame.positions_angstrom,
        path.geometry(1).unwrap().frame.positions_angstrom
    );
    assert!(path.readout(1).unwrap().contains("ΔE"));
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("light.glb");
    assert!(
        render(
            &source,
            Options::default(),
            Format::Glb,
            &[0, 1, 2],
            &Work::default(),
            &output
        )
        .unwrap()
    );
    assert_eq!(&std::fs::read(output).unwrap()[..4], b"glTF");
}

#[test]
fn partial_paths_keep_unknown_end_labels_and_start_from_a_known_reactant() {
    use reshiki::qcdata::IrcEndpoint::{Other, Reactant};
    let app = dialog(false);
    let id = app.selected_path_animation().unwrap().0.id;
    let mut source = app.placed_export_source(id).unwrap();
    let Motion::Path(path) = &mut source.motion else {
        unreachable!()
    };
    path.animation.ends = [Other, Reactant];
    assert_eq!(path.route(), "R → TS‡ → End");
    let sequence = source.sequence(Options::default());
    assert_eq!((sequence.first(), sequence.last()), (Some(&2), Some(&0)));
    assert!(sequence.contains(&1));
}

#[test]
fn dark_and_transparent_gifs_have_distinct_corners_and_visible_geometry() {
    let app = dialog(false);
    let d = app.gif_export.as_ref().unwrap();
    let dir = tempfile::tempdir().unwrap();
    for bg in [Background::Dark, Background::Transparent] {
        let path = dir.path().join("path.gif");
        assert!(
            render(
                &d.source,
                Options {
                    size: 96,
                    background: bg,
                    ..d.options
                },
                Format::Gif,
                &[0, 1, 2],
                &Work::default(),
                &path
            )
            .unwrap()
        );
        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::RGBA);
        let mut gif = opts.read_info(std::fs::File::open(path).unwrap()).unwrap();
        let mut n = 0;
        while let Some(frame) = gif.read_next_frame().unwrap() {
            let corner = &frame.buffer[..4];
            if let Some(rgb) = bg.rgb() {
                assert_eq!(corner[3], 255);
                assert!(
                    corner[..3]
                        .iter()
                        .zip(rgb)
                        .all(|(&a, b)| a.abs_diff(b) <= 4)
                );
            } else {
                assert_eq!(corner[3], 0);
            }
            assert!(
                frame
                    .buffer
                    .chunks_exact(4)
                    .filter(|p| p[3] == 255 && *p != corner)
                    .count()
                    > 50
            );
            assert_eq!(frame.delay, 5);
            n += 1;
        }
        assert_eq!(n, 3);
    }
}

#[test]
#[ignore = "Writes the Claisen export files to RESHIKI_ANIMATION_EXPORT_EVIDENCE"]
fn manual_placed_animation_exports() {
    let directory = PathBuf::from(std::env::var_os("RESHIKI_ANIMATION_EXPORT_EVIDENCE").unwrap());
    std::fs::create_dir_all(&directory).unwrap();
    let app = dialog(true);
    let d = app.gif_export.as_ref().unwrap();
    let examples = [
        (
            "claisen-path",
            Format::Glb,
            Background::Transparent,
            false,
            false,
        ),
        (
            "claisen-turn",
            Format::Glb,
            Background::Transparent,
            true,
            false,
        ),
        (
            "claisen-transparent",
            Format::Gif,
            Background::Transparent,
            false,
            false,
        ),
        ("claisen-dark", Format::Gif, Background::Dark, false, true),
        #[cfg(any(target_os = "macos", windows))]
        ("claisen-path", Format::Mp4, Background::White, false, true),
        #[cfg(any(target_os = "macos", windows))]
        ("claisen-turn", Format::Mp4, Background::Dark, true, false),
    ];
    for (name, format, background, turntable, plot) in examples {
        let options = Options {
            size: 480,
            background,
            turntable,
            plot,
            ..d.options
        };
        let seq = d.source.sequence(options);
        let path = directory.join(format!("{name}.{}", format.extension()));
        let started = std::time::Instant::now();
        assert!(render(&d.source, options, format, &seq, &Work::default(), &path).unwrap());
        eprintln!(
            "{}: {} bytes, {} frames, {:.2} s, encoded in {:.2?}",
            path.display(),
            path.metadata().unwrap().len(),
            seq.len(),
            seq.len() as f32 / FPS as f32,
            started.elapsed()
        );
    }
}

#[tokio::test]
#[ignore = "Native renderer interaction and screenshot; set RESHIKI_ANIMATION_EXPORT_EVIDENCE"]
async fn manual_placed_export_dialog() {
    let dir = PathBuf::from(std::env::var_os("RESHIKI_ANIMATION_EXPORT_EVIDENCE").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = dialog(true);
    let mut ui = crate::app::drawing_polish_qa::Ui::new(iced::Size::new(1120., 760.), false).await;
    let _ = app.gif_export_action(Action::Cancel);
    let _ = app.update(Message::Xtb(xtb::Action::Palette(
        xtb::palette::Action::Close,
    )));
    let _ = app.update(Message::Inspector(crate::app::InspectorTab::Properties));
    ui.activate(&mut app, "path-animation-export");
    ui.capture(&app, Some(&dir.join("dialog-video.png")));
    ui.activate(&mut app, "path-clear");
    assert_eq!(app.gif_export.as_ref().unwrap().format, Format::Glb);
    assert!(
        !ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| node.id == "gif-720")
    );
    ui.capture(&app, Some(&dir.join("dialog-glb.png")));
    ui.activate(&mut app, "gif");
    assert_eq!(app.gif_export.as_ref().unwrap().format, Format::Gif);
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| node.id == "gif-720")
    );
}

#[test]
fn raster_frames_keep_the_selected_orbital() {
    use reshiki::graphics::PathOrbital;
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    let _ = app.update(animation::send(animation::Action::Place));
    let id = app.selected_path_animation().unwrap().0.id;
    let _ = app.update(animation::send(animation::Action::Edit(
        id,
        animation::Edit::Orbital(Some(PathOrbital::Canonical(orbital_diagram::tests::HOMO))),
    )));
    let source = app.placed_export_source(id).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("orbital.gif");
    let mut pixels = Vec::new();
    for orbital in [false, true] {
        let options = Options {
            size: 160,
            orbital,
            ..Options::default()
        };
        render(&source, options, Format::Gif, &[1], &Work::default(), &path).unwrap();
        let mut decode = gif::DecodeOptions::new();
        decode.set_color_output(gif::ColorOutput::RGBA);
        let mut gif = decode
            .read_info(std::fs::File::open(&path).unwrap())
            .unwrap();
        pixels.push(gif.read_next_frame().unwrap().unwrap().buffer.to_vec());
    }
    let changed = pixels[0]
        .chunks_exact(4)
        .zip(pixels[1].chunks_exact(4))
        .filter(|(a, b)| a != b)
        .count();
    assert!(changed > 50, "orbital changed {changed} pixels");
}

#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "Claisen HOMO video; set RESHIKI_XTB_EXECUTABLE and RESHIKI_ANIMATION_EXPORT_EVIDENCE"]
fn manual_claisen_orbital_video() {
    let dir = PathBuf::from(std::env::var_os("RESHIKI_ANIMATION_EXPORT_EVIDENCE").unwrap());
    let executable = PathBuf::from(std::env::var_os("RESHIKI_XTB_EXECUTABLE").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = dialog(true);
    let _ = app.gif_export_action(Action::Cancel);
    let result = &app.tab.doc.science.results[0].result;
    let path = result
        .run
        .as_ref()
        .unwrap()
        .transition_state
        .as_ref()
        .unwrap()
        .irc
        .as_ref()
        .unwrap();
    let settings = serde_json::from_value(serde_json::json!({"method":"gfn2_xtb"})).unwrap();
    let diagram = reshiki_xtb_jobs::walsh::calculate(
        &executable,
        path,
        &settings,
        &[[0, 5], [2, 3]],
        &reshiki_xtb_worker::client::Cancel::default(),
        |_, _| {},
    )
    .unwrap();
    path.orbitals.publish(Arc::new(diagram));
    let plot = orbital_diagram::Plot::new(path).unwrap();
    let track = plot.track_at(plot.ts, plot.homo(plot.ts).unwrap()).unwrap();
    let id = app.selected_path_animation().unwrap().0.id;
    let _ = app.update(animation::send(animation::Action::Edit(
        id,
        animation::Edit::Orbital(Some(reshiki::graphics::PathOrbital::Canonical(track))),
    )));
    let source = app.placed_export_source(id).unwrap();
    let options = Options {
        size: 480,
        orbital: true,
        ..Options::default()
    };
    let sequence = source.sequence(options);
    let destination = dir.join("claisen-homo.mp4");
    let started = std::time::Instant::now();
    assert!(
        render(
            &source,
            options,
            Format::Mp4,
            &sequence,
            &Work::default(),
            &destination
        )
        .unwrap()
    );
    eprintln!(
        "Claisen HOMO: {} bytes, {} frames, {:.2?} to encode",
        destination.metadata().unwrap().len(),
        sequence.len(),
        started.elapsed()
    );
}
