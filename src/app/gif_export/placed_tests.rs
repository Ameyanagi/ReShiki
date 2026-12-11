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
    let _ = app.update(animation::Action::Place.into());
    let (_, open, enabled) = app
        .path_animation_menu()
        .unwrap()
        .into_iter()
        .find(|(s, _, _)| *s == "Export animation…")
        .unwrap();
    assert!(enabled);
    let _ = app.update(open);
    assert!(app.gif_export.is_some(), "{}", app.status);
    #[cfg(any(windows, target_os = "linux"))]
    {
        // Rendering and option tests do not depend on the host encoder or on
        // whether the background availability task has been polled.
        let id = app.gif_export.as_ref().unwrap().id;
        let _ = app.gif_export_action(Action::Mp4Available(id, true));
        let _ = app.gif_export_action(Action::Background(Background::White));
    }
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
                    .as_chunks::<4>()
                    .0
                    .iter()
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
    // For example, claisen-path.mp4 exports just the reaction-path MP4.
    let filter = std::env::var("RESHIKI_ANIMATION_EXPORT_FILTER").ok();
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
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        ("claisen-path", Format::Mp4, Background::White, false, true),
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        ("claisen-turn", Format::Mp4, Background::Dark, true, false),
    ];
    let mut exported = 0;
    for (name, format, background, turntable, plot) in examples {
        let file_name = format!("{name}.{}", format.extension());
        if filter
            .as_ref()
            .is_some_and(|filter| !file_name.contains(filter.as_str()))
        {
            continue;
        }
        let options = Options {
            size: 480,
            background,
            turntable,
            plot,
            ..d.options
        };
        let seq = d.source.sequence(options);
        let path = directory.join(file_name);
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
        exported += 1;
    }
    assert!(
        exported > 0,
        "No export filenames matched RESHIKI_ANIMATION_EXPORT_FILTER"
    );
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
    let (mut orbital, id) = orbital_app();
    let _ = orbital.gif_export_action(Action::OpenPath(id));
    ui.capture(&orbital, Some(&dir.join("dialog-with-orbital.png")));
    let _ = orbital.gif_export_action(Action::Background(Background::Transparent));
    let _ = orbital.gif_export_action(Action::Format(Format::Gif));
    let _ = orbital.gif_export_action(Action::Orbital(true));
    ui.capture(&orbital, Some(&dir.join("dialog-transparent-orbital.png")));
}

fn orbital_app() -> (App, u64) {
    use reshiki::graphics::PathOrbital;
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    let _ = app.update(animation::Action::Place.into());
    let id = app.selected_path_animation().unwrap().0.id;
    let _ = app.update(
        animation::Action::Edit(
            id,
            animation::Edit::Orbital(Some(PathOrbital::Canonical(orbital_diagram::tests::HOMO))),
        )
        .into(),
    );
    (app, id)
}

#[test]
fn raster_frames_keep_the_selected_orbital() {
    let (app, id) = orbital_app();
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
        .as_chunks::<4>()
        .0
        .iter()
        .zip(pixels[1].as_chunks::<4>().0.iter())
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
        &[[0, 5]],
        &[[2, 3]],
        &reshiki_xtb_worker::client::Cancel::default(),
        |_, _| {},
    )
    .unwrap();
    path.orbitals.publish(Arc::new(diagram));
    let plot = orbital_diagram::Plot::new(path).unwrap();
    let track = plot.track_at(plot.ts, plot.homo(plot.ts).unwrap()).unwrap();
    let id = app.selected_path_animation().unwrap().0.id;
    let _ = app.update(
        animation::Action::Edit(
            id,
            animation::Edit::Orbital(Some(reshiki::graphics::PathOrbital::Canonical(track))),
        )
        .into(),
    );
    let source = app.placed_export_source(id).unwrap();
    let options = Options {
        size: 480,
        orbital: true,
        ..Options::default()
    };
    let sequence = source.sequence(options);
    let destination = dir.join("claisen-homo.mp4");
    let started = std::time::Instant::now();
    let work = Work::default();
    assert!(
        render(
            &source,
            options,
            Format::Mp4,
            &sequence,
            &work,
            &destination
        )
        .unwrap()
    );
    eprintln!(
        "Claisen HOMO: {} bytes, {} frames, {:.2?} to encode, {:.2?} meshing, {:.2?} painting",
        destination.metadata().unwrap().len(),
        sequence.len(),
        started.elapsed(),
        Duration::from_nanos(work.mesh_nanos.load(Relaxed)),
        Duration::from_nanos(work.paint_nanos.load(Relaxed))
    );
}

#[test]
fn confirmed_close_cancels_export_and_waits_for_worker() {
    let mut app = dialog(false);
    let work = Arc::new(Work::default());
    let dialog = app.gif_export.as_mut().unwrap();
    let job = dialog.id;
    dialog.stage = Stage::Rendering(work.clone(), 12);
    app.tab.recovery = None;
    let window = iced::window::Id::unique();
    let _ = app.close_after_recovery(window);
    assert_eq!(work.state.load(Relaxed), CANCELED);
    assert!(app.exit.closing());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("movie.gif");
    std::fs::write(&path, b"original").unwrap();
    assert!(!encode::commit(&path, b"new", &work).unwrap());
    let _ = app.update(Message::GifExport(Action::Finished(job, Ok(None))));
    assert!(app.exit.committed());
    assert_eq!(std::fs::read(path).unwrap(), b"original");
}

#[test]
fn turning_back_and_forth_wraps_like_a_full_turntable() {
    let app = dialog(false);
    let id = app.selected_path_animation().unwrap().0.id;
    let mut source = app.placed_export_source(id).unwrap();
    source.mode = PlaybackMode::BackAndForth;
    let Motion::Path(path) = &mut source.motion else {
        unreachable!()
    };
    path.animation.turn = true;
    // Hold the geometry fixed to compare only the camera movement.
    let keys = vec![path.animation.ts; 6 * FPS];
    let dir = tempfile::tempdir().unwrap();
    let mut movies = Vec::new();
    for turntable in [false, true] {
        let options = Options {
            size: 32,
            turntable,
            ..Options::default()
        };
        let path = dir.path().join("turn.gif");
        render(
            &source,
            options,
            Format::Gif,
            &keys,
            &Work::default(),
            &path,
        )
        .unwrap();
        movies.push(std::fs::read(path).unwrap());
    }
    assert!(
        movies[0] == movies[1],
        "The path camera failed to complete the loop"
    );
}

#[test]
fn transparent_gif_renders_a_translucent_orbital_as_opaque() {
    let (mut app, id) = orbital_app();
    let dir = tempfile::tempdir().unwrap();
    let mut rendered = Vec::new();
    for (opacity, orbital) in [(40, true), (100, true), (40, false)] {
        let animation = app
            .tab
            .doc
            .graphics
            .iter_mut()
            .find(|g| g.id == id)
            .unwrap()
            .path_animation
            .as_deref_mut()
            .unwrap();
        animation.surface.as_mut().unwrap().look.opacity = opacity;
        let source = app.placed_export_source(id).unwrap();
        let options = Options {
            size: 160,
            orbital,
            background: Background::Transparent,
            ..Options::default()
        };
        let path = dir.path().join("orbital.gif");
        render(&source, options, Format::Gif, &[1], &Work::default(), &path).unwrap();
        rendered.push(std::fs::read(path).unwrap());
    }
    assert!(
        rendered[0] == rendered[1],
        "A translucent orbital lost lobe coverage"
    );
    assert!(
        rendered[0] != rendered[2],
        "No orbital ink survived in the transparent GIF"
    );
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[test]
fn missing_h264_keeps_gif_and_glb_available() {
    let mut app = dialog(false);
    let id = app.gif_export.as_ref().unwrap().id;
    let _ = app.gif_export_action(Action::Mp4Available(id, false));
    assert_eq!(app.gif_export.as_ref().unwrap().format, Format::Gif);
    let _ = app.gif_export_action(Action::Background(Background::Dark));
    let _ = app.gif_export_action(Action::Format(Format::Mp4));
    let d = app.gif_export.as_ref().unwrap();
    assert_eq!(d.format, Format::Gif);
    assert!(d.can_save());
    let _ = app.gif_export_action(Action::Background(Background::Transparent));
    let d = app.gif_export.as_ref().unwrap();
    assert_eq!(d.format, Format::Glb);
    assert!(d.can_save());
    let _ = app.gif_export_action(Action::Format(Format::Gif));
    assert_eq!(app.gif_export.as_ref().unwrap().format, Format::Gif);
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[test]
fn an_unresolved_or_stale_mp4_probe_cannot_start_an_export() {
    let mut app = dialog(false);
    let d = app.gif_export.as_mut().unwrap();
    let id = d.id;
    d.mp4_available = None;
    d.format = Format::Mp4;
    assert!(!d.can_save());
    let _ = app.gif_export_action(Action::Save);
    assert!(matches!(
        app.gif_export.as_ref().unwrap().stage,
        Stage::Options
    ));
    let _ = app.gif_export_action(Action::Mp4Available(id.wrapping_add(1), true));
    let d = app.gif_export.as_ref().unwrap();
    assert_eq!(d.mp4_available, None);
    assert!(!d.can_save());
    let _ = app.gif_export_action(Action::Format(Format::Gif));
    let _ = app.gif_export_action(Action::Format(Format::Mp4));
    assert_eq!(app.gif_export.as_ref().unwrap().format, Format::Gif);
    let _ = app.gif_export_action(Action::Mp4Available(id, true));
    let _ = app.gif_export_action(Action::Format(Format::Mp4));
    let d = app.gif_export.as_ref().unwrap();
    assert_eq!(d.format, Format::Mp4);
    assert!(d.can_save());
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn missing_ffmpeg_keeps_the_mp4_choice_visible_and_disabled() {
    let mut app = dialog(false);
    let id = app.gif_export.as_ref().unwrap().id;
    let _ = app.gif_export_action(Action::Mp4Available(id, false));
    assert_eq!(
        placed::mp4_availability_note(Some(false)),
        Some("Install ffmpeg to export MP4")
    );
    assert!(placed::mp4_availability_note(Some(true)).is_none());
    assert!(placed::mp4_availability_note(None).is_some());
    let mut ui = crate::app::drawing_polish_qa::Ui::new(iced::Size::new(1120., 760.), false).await;
    let snapshot = ui.semantics(&app);
    let mp4 = snapshot.nodes.iter().find(|node| node.id == "mp4").unwrap();
    assert_eq!(mp4.name, "MP4");
    assert!(!mp4.enabled);
    assert!(mp4.visible_bounds.is_some());
    for id in ["gif", ACTION_ID] {
        assert!(
            snapshot
                .nodes
                .iter()
                .any(|node| node.id == id && node.enabled)
        );
    }
    assert_eq!(Format::available(true), [Format::Gif]);
    assert_eq!(Format::available(false), [Format::Gif]);
}

#[cfg(target_os = "linux")]
#[test]
fn a_recovered_mp4_probe_restores_only_the_untouched_default() {
    for action in [
        None,
        Some(Action::Format(Format::Gif)),
        Some(Action::Background(Background::Transparent)),
        Some(Action::Save),
    ] {
        let mut app = dialog(false);
        let id = app.gif_export.as_ref().unwrap().id;
        let _ = app.gif_export_action(Action::Mp4Available(id, false));
        let d = app.gif_export.as_ref().unwrap();
        assert_eq!(d.mp4_available, Some(false));
        assert_eq!(d.format, Format::Gif);
        assert!(d.can_save());
        assert_eq!(
            placed::mp4_availability_note(d.mp4_available),
            Some("Install ffmpeg to export MP4")
        );
        if let Some(action) = action.clone() {
            let _ = app.gif_export_action(action);
        }
        let expected = match action {
            None => Format::Mp4,
            Some(Action::Background(Background::Transparent)) => Format::Glb,
            _ => Format::Gif,
        };
        let _ = app.gif_export_action(Action::Mp4Available(id, true));
        let d = app.gif_export.as_ref().unwrap();
        assert_eq!(d.mp4_available, Some(true));
        assert_eq!(d.format, expected);
        assert!(d.can_save());
        assert!(placed::mp4_availability_note(d.mp4_available).is_none());
    }
}

#[test]
fn confirmed_close_discards_a_completed_movie_awaiting_publication() {
    let mut app = dialog(false);
    app.tab.recovery = None;
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("movie.mp4");
    std::fs::write(&destination, b"previous").unwrap();
    let work = Arc::new(Work::default());
    let movie = Arc::new(PreparedExport::new(destination.clone(), work.clone()).unwrap());
    std::fs::write(movie.staged(), b"finished video").unwrap();
    work.state.store(SAVING, Relaxed);
    let dialog = app.gif_export.as_mut().unwrap();
    let job = dialog.id;
    dialog.stage = Stage::Rendering(work, 120);
    let _ = app.close_after_recovery(iced::window::Id::unique());
    let _ = app.update(Message::GifExport(Action::Finished(job, Ok(Some(movie)))));
    assert!(app.exit.committed());
    assert_eq!(std::fs::read(&destination).unwrap(), b"previous");
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while std::fs::read_dir(directory.path()).unwrap().count() != 1 {
        assert!(
            std::time::Instant::now() < deadline,
            "staging cleanup did not finish"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dismissing_the_unsaved_drawing_prompt_keeps_export_running() {
    let mut app = dialog(false);
    let work = Arc::new(Work::default());
    app.gif_export.as_mut().unwrap().stage = Stage::Rendering(work.clone(), 120);
    let _ = app.update(Message::Close(iced::window::Id::unique()));
    assert!(app.pending.is_some());
    let _ = app.update(Message::Cancel);
    assert!(app.pending.is_none());
    assert_eq!(work.state.load(Relaxed), RENDERING);
    assert!(app.gif_export.is_some());
}

#[test]
fn returning_to_an_orbital_sample_reuses_its_mesh() {
    let (app, id) = orbital_app();
    let source = app.placed_export_source(id).unwrap();
    let Motion::Path(path) = &source.motion else {
        unreachable!()
    };
    let mut meshes = std::collections::HashMap::new();
    let (_, first) = path.orbital(0, &mut meshes).unwrap();
    let (_, last) = path
        .orbital(path.animation.frames() - 1, &mut meshes)
        .unwrap();
    let (_, returned) = path.orbital(0, &mut meshes).unwrap();
    assert!(!Arc::ptr_eq(&first, &last));
    assert!(Arc::ptr_eq(&first, &returned));
    assert_eq!(meshes.len(), 2);
}

#[test]
fn worker_completion_publishes_the_file_and_removes_its_staging_directory() {
    let mut app = dialog(false);
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join("movie.gif");
    std::fs::write(&target, b"previous").unwrap();
    let work = Arc::new(Work::default());
    let staged = Arc::new(PreparedExport::new(target.clone(), work.clone()).unwrap());
    std::fs::write(staged.staged(), b"rendered").unwrap();
    let dialog = app.gif_export.as_mut().unwrap();
    let id = dialog.id;
    dialog.stage = Stage::Rendering(work, 1);
    let _ = app.update(Message::GifExport(Action::Finished(id, Ok(Some(staged)))));
    assert!(app.gif_export.is_none());
    assert_eq!(std::fs::read(target).unwrap(), b"rendered");
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
fn an_available_orbital_is_opt_in_for_raster_exports() {
    let (mut app, id) = orbital_app();
    let _ = app.gif_export_action(Action::OpenPath(id));
    let dialog = app.gif_export.as_ref().unwrap();
    let Motion::Path(path) = &dialog.source.motion else {
        unreachable!()
    };
    assert!(path.has_orbital());
    assert!(!dialog.options.orbital);
    let _ = app.gif_export_action(Action::Orbital(true));
    assert!(app.gif_export.as_ref().unwrap().options.orbital);
}

#[tokio::test]
async fn confirmed_close_times_out_a_blocked_encoder_without_publishing_its_late_file() {
    use iced::futures::StreamExt;

    let mut app = dialog(false);
    app.tab.recovery = None;
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("animation.mp4");
    std::fs::write(&path, b"previous movie").unwrap();
    let work = Arc::new(Work::default());
    let file = PreparedExport::new(path.clone(), work.clone()).unwrap();
    std::fs::write(file.staged(), b"late movie").unwrap();
    let (unblock, blocked) = std::sync::mpsc::channel();
    let (started, running) = tokio::sync::oneshot::channel();
    let late = tokio::spawn(export_thread(move || {
        let _ = started.send(());
        blocked.recv().expect("stub encoder was released");
        file.ready().unwrap()
    }));
    running.await.unwrap();

    let d = app.gif_export.as_mut().unwrap();
    let id = d.id;
    d.stage = Stage::Rendering(work, 120);
    let closing = app.close_after_recovery(iced::window::Id::unique());
    assert!(!app.exit.committed());
    let mut actions = iced_runtime::task::into_stream(closing).expect("a bounded cleanup wait");
    tokio::time::timeout(Duration::from_secs(4), async {
        while let Some(action) = actions.next().await {
            if let iced_runtime::Action::Output(message) = action {
                let _ = app.update(message);
            }
        }
    })
    .await
    .expect("the blocked encoder held the window open");
    assert!(app.exit.committed());
    assert!(!late.is_finished());
    assert_eq!(std::fs::read(&path).unwrap(), b"previous movie");

    unblock.send(()).unwrap();
    let file = late.await.unwrap().unwrap();
    assert_eq!(file.publish().unwrap(), None);
    let _ = app.update(Message::GifExport(Action::Finished(id, Ok(Some(file)))));
    assert_eq!(std::fs::read(path).unwrap(), b"previous movie");
}

#[test]
fn runtime_shutdown_detaches_a_blocked_native_export_thread() {
    let (unblock, blocked) = std::sync::mpsc::channel::<()>();
    let (exited, shutdown) = std::sync::mpsc::channel();
    let runtime_thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let (started, running) = tokio::sync::oneshot::channel();
            tokio::spawn(export_thread(move || {
                let _ = started.send(());
                let _ = blocked.recv();
            }));
            running.await.unwrap();
        });
        drop(runtime);
        let _ = exited.send(());
    });
    let result = shutdown.recv_timeout(Duration::from_secs(3));
    drop(unblock);
    runtime_thread.join().unwrap();
    result.expect("runtime shutdown joined the blocked encoder");
}

#[test]
fn table_cell_exports_the_saved_path_while_keeping_its_still() {
    use reshiki::{
        document::Point,
        graphics::{
            Graphic, GraphicKind,
            table::{Cell, Table},
        },
    };

    let mut app = dialog(false);
    let _ = app.gif_export_action(Action::Cancel);
    let (graphic, animation) = app.selected_path_animation().unwrap();
    let (id, still) = (graphic.id, animation.still_geometry.clone());
    let (lo, hi) = graphic.frame_box();
    let center = Point::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5);
    let mut table = Graphic::dragged(
        app.tab.doc.next_id(),
        GraphicKind::Table,
        Point::new(lo.x - 10., lo.y - 10.),
        Point::new((center.x + hi.x) * 0.5, hi.y + 10.),
        Default::default(),
        Default::default(),
        false,
    );
    table.table = Some(Box::new(Table {
        cells: vec![Cell {
            id: 0,
            lo: Point::new(0., 0.),
            hi: Point::new(1., 1.),
            members: vec![id],
            borders: vec![],
        }],
    }));
    app.tab.doc.graphics.insert(0, table);
    let hit = crate::canvas::hit_object(&app.tab.doc, center, 1.).expect("cell member");
    assert_eq!(hit, id);
    assert_ne!(
        crate::canvas::hit_object(&app.tab.doc, Point::new(hi.x - 1., center.y), 1.),
        Some(id)
    );
    app.tab.selected = vec![hit];
    let (_, open, enabled) = app
        .path_animation_menu()
        .unwrap()
        .into_iter()
        .find(|(label, _, _)| *label == "Export animation…")
        .unwrap();
    assert!(enabled);
    let _ = app.update(open);
    let dialog = app.gif_export.as_ref().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("cell.glb");
    assert!(
        render(
            &dialog.source,
            dialog.options,
            Format::Glb,
            &[0, 1, 2],
            &Work::default(),
            &file
        )
        .unwrap()
    );
    let bytes = std::fs::read(file).unwrap();
    let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let glb: serde_json::Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
    assert!(
        !glb["animations"][0]["channels"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        app.selected_path_animation().unwrap().1.still_geometry,
        still
    );
    assert!(app.path_animation.is_none());
}

#[tokio::test]
async fn reopened_stills_explain_why_animation_export_is_disabled() {
    use reshiki::graphics::path_animation::PathFrames;

    let mut app = dialog(false);
    let (graphic, animation) = app.selected_path_animation().unwrap();
    let (id, still) = (graphic.id, animation.still_geometry.frame.clone());
    let _ = app.gif_export_action(Action::Cancel);
    let _ = app.update(Message::Xtb(xtb::Action::Palette(
        xtb::palette::Action::Close,
    )));
    let _ = app.update(Message::Inspector(crate::app::InspectorTab::Properties));
    let intact = app.tab.doc.file_json().unwrap();
    let mut ui = crate::app::drawing_polish_qa::Ui::new(iced::Size::new(1120., 760.), false).await;
    for oversized in [false, true] {
        let mut json: serde_json::Value = serde_json::from_slice(&intact).unwrap();
        let saved = &mut json["graphics"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|g| g["id"] == id)
            .unwrap()["path_animation"];
        if oversized {
            saved["path"]["positions"] =
                "A".repeat((PathFrames::MAX_VALUES + 4) * 4 / 3 * 4).into();
        } else {
            saved["source"] = "0".repeat(32).into();
        }
        app.tab.doc = Document::from_native_file(&serde_json::to_vec(&json).unwrap()).unwrap();
        let (_, a) = app.selected_path_animation().unwrap();
        assert!(a.still_only && a.repaired);
        assert_eq!(a.frames(), 0);
        assert_eq!(a.still_geometry.frame, still);
        let nodes = ui.semantics(&app);
        let export = nodes
            .nodes
            .iter()
            .find(|n| n.id == "path-animation-export")
            .unwrap();
        assert!(!export.enabled);
        assert_eq!(
            export.name,
            format!("Export the path animation. {}", animation::NOT_LINKED)
        );
        let (_, open, enabled) = app
            .path_animation_menu()
            .unwrap()
            .into_iter()
            .find(|(label, _, _)| *label == "Export animation…")
            .unwrap();
        assert!(!enabled);
        let _ = app.update(open);
        assert!(app.gif_export.is_none());
        assert_eq!(app.status, animation::NOT_LINKED);
    }
}

#[test]
fn a_legacy_animation_without_a_fingerprint_can_still_open_the_export_dialog() {
    let mut app = dialog(false);
    let id = app.selected_path_animation().unwrap().0.id;
    let _ = app.gif_export_action(Action::Cancel);
    let mut file: serde_json::Value =
        serde_json::from_slice(&app.tab.doc.file_json().unwrap()).unwrap();
    let graphic = file["graphics"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|g| g["id"] == id)
        .unwrap();
    graphic["path_animation"]
        .as_object_mut()
        .unwrap()
        .remove("source");
    app.tab.doc = Document::from_native_file(&serde_json::to_vec(&file).unwrap()).unwrap();
    let (_, open, enabled) = app
        .path_animation_menu()
        .unwrap()
        .into_iter()
        .find(|(label, _, _)| *label == "Export animation…")
        .unwrap();
    assert!(enabled);
    let _ = app.update(open);
    let dialog = app.gif_export.as_ref().unwrap();
    assert!(dialog.source.sequence(dialog.options).contains(&1));
}

#[cfg(target_os = "linux")]
async fn finish_linux_mp4_probe(app: &mut App, task: Task<Message>) -> Option<bool> {
    use iced::futures::StreamExt;

    tokio::time::timeout(Duration::from_secs(30), async {
        let mut result = None;
        if let Some(mut stream) = iced_runtime::task::into_stream(task) {
            while let Some(event) = stream.next().await {
                if let iced_runtime::Action::Output(Message::GifExport(Action::Mp4Available(
                    id,
                    ready,
                ))) = event
                {
                    result = Some(ready);
                    let _ = app.gif_export_action(Action::Mp4Available(id, ready));
                }
            }
        }
        result
    })
    .await
    .expect("The MP4 availability probe did not finish")
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn linux_dialog_reprobes_misses_and_reuses_the_installed_encoder() {
    let mut app = dialog(false);
    let path = app.selected_path_animation().unwrap().0.id;
    let _ = app.gif_export_action(Action::Cancel);
    for _ in 0..3 {
        let open = app.gif_export_action(Action::OpenPath(path));
        let initial = app.gif_export.as_ref().unwrap().mp4_available;
        if initial == Some(false) {
            let d = app.gif_export.as_ref().unwrap();
            assert_eq!(d.format, Format::Gif);
            assert!(d.can_save());
            assert_eq!(
                placed::mp4_availability_note(d.mp4_available),
                Some("Install ffmpeg to export MP4")
            );
        }
        let probed = finish_linux_mp4_probe(&mut app, open).await;
        let d = app.gif_export.as_ref().unwrap();
        let available = d.mp4_available.unwrap();
        assert_eq!(probed, (initial != Some(true)).then_some(available));
        assert_eq!(d.format, if available { Format::Mp4 } else { Format::Gif });
        if available {
            assert_eq!(reshiki_linux::mp4::cached_available(), Some(true));
        }
        let _ = app.gif_export_action(Action::Cancel);
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "Run alone with a private PATH directory; set RESHIKI_FFMPEG_INSTALL_TEST_DIR and RESHIKI_FFMPEG_TEST_BINARY"]
async fn manual_linux_dialog_recovers_after_installing_ffmpeg() {
    let directory = PathBuf::from(std::env::var_os("RESHIKI_FFMPEG_INSTALL_TEST_DIR").unwrap());
    std::fs::create_dir_all(&directory).unwrap();
    let directory = directory.canonicalize().unwrap();
    let binary = PathBuf::from(std::env::var_os("RESHIKI_FFMPEG_TEST_BINARY").unwrap())
        .canonicalize()
        .unwrap();
    assert!(binary.is_file());
    assert!(
        std::env::split_paths(&std::env::var_os("PATH").unwrap()).any(|entry| entry
            .canonicalize()
            .ok()
            .as_ref()
            == Some(&directory)),
        "Start the test process with its private directory on PATH"
    );
    let executable = directory.join("ffmpeg");
    assert!(!executable.exists() && !executable.is_symlink());
    assert_eq!(
        reshiki_linux::mp4::cached_available(),
        None,
        "Run this ignored test alone in a fresh process"
    );
    let mut app = dialog(false);
    let path = app.selected_path_animation().unwrap().0.id;
    let _ = app.gif_export_action(Action::Cancel);
    for attempt in 0..2 {
        let open = app.gif_export_action(Action::OpenPath(path));
        assert_eq!(
            app.gif_export.as_ref().unwrap().mp4_available,
            if attempt == 0 { None } else { Some(false) }
        );
        assert_eq!(
            finish_linux_mp4_probe(&mut app, open).await,
            Some(false),
            "The private PATH must initially contain no usable FFmpeg"
        );
        let d = app.gif_export.as_ref().unwrap();
        assert_eq!(d.format, Format::Gif);
        assert!(d.can_save());
        assert_eq!(
            placed::mp4_availability_note(d.mp4_available),
            Some("Install ffmpeg to export MP4")
        );
        let _ = app.gif_export_action(Action::Cancel);
    }

    struct Installed(PathBuf);
    impl Drop for Installed {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    std::os::unix::fs::symlink(binary, &executable).unwrap();
    let _installed = Installed(executable);
    let open = app.gif_export_action(Action::OpenPath(path));
    let d = app.gif_export.as_ref().unwrap();
    assert_eq!(d.mp4_available, Some(false));
    assert_eq!(d.format, Format::Gif);
    assert!(d.can_save());
    assert_eq!(
        placed::mp4_availability_note(d.mp4_available),
        Some("Install ffmpeg to export MP4")
    );
    assert_eq!(finish_linux_mp4_probe(&mut app, open).await, Some(true));
    let d = app.gif_export.as_ref().unwrap();
    assert_eq!(d.format, Format::Mp4);
    assert!(d.can_save());
    assert_eq!(reshiki_linux::mp4::cached_available(), Some(true));
    let _ = app.gif_export_action(Action::Cancel);
    let open = app.gif_export_action(Action::OpenPath(path));
    assert_eq!(app.gif_export.as_ref().unwrap().format, Format::Mp4);
    assert_eq!(finish_linux_mp4_probe(&mut app, open).await, None);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn selected_orbitals_use_the_same_linux_mp4_probe_and_encoder() {
    use reshiki::graphics::PathOrbital;
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    for track in [
        orbital_diagram::tests::HOMO,
        orbital_diagram::tests::HOMO + 1,
    ] {
        let _ = app.update(orbital_diagram::select_for_export(
            PathOrbital::Canonical(track),
            true,
        ));
    }
    let open = app.gif_export_action(Action::OpenOrbitals);
    let initial = app.gif_export.as_ref().unwrap().mp4_available;
    let probed = finish_linux_mp4_probe(&mut app, open).await;
    let d = app.gif_export.as_ref().unwrap();
    let available = d.mp4_available.unwrap();
    assert_eq!(probed, (initial != Some(true)).then_some(available));
    assert!(d.can_save());
    if available {
        assert_eq!(d.format, Format::Mp4);
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("two-orbitals.mp4");
        assert!(
            render(
                &d.source,
                Options {
                    size: 160,
                    ..d.options
                },
                d.format,
                &[0, 1],
                &Work::default(),
                &destination
            )
            .unwrap()
        );
        let bytes = std::fs::read(destination).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp");
    } else {
        assert_eq!(d.format, Format::Gif);
        assert_eq!(
            placed::mp4_availability_note(d.mp4_available),
            Some("Install ffmpeg to export MP4")
        );
    }
}
