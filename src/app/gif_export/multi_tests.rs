use super::*;
use crate::app::xtb::{self, ts::orbital_diagram};
use reshiki::graphics::PathOrbital;

#[test]
fn separate_gifs_use_the_selected_tracks_and_publish_together() {
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    for i in [
        orbital_diagram::tests::HOMO,
        orbital_diagram::tests::HOMO + 1,
    ] {
        let _ = app.update(orbital_diagram::select_for_export(
            PathOrbital::Canonical(i),
            true,
        ));
    }
    let _ = app.gif_export_action(Action::OpenOrbitals);
    let d = app.gif_export.as_ref().expect("opens from dock selections");
    let Motion::Orbitals(panels) = &d.source.motion else {
        panic!("expected orbital panels")
    };
    assert_eq!(panels.len(), 2);
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("comparison.gif");
    let options = Options {
        size: 160,
        ..d.options
    };
    let sequence = [0, 1];
    for cancel in [true, false] {
        let work = Arc::new(Work::default());
        let ready = multi::separate(
            panels,
            &d.source,
            options,
            Format::Gif,
            &sequence,
            work.clone(),
            SeparateFiles::inspect(&base, panels.iter().map(|p| p.label.as_str()), "gif").unwrap(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            work.previous_frames.load(Relaxed) + work.completed.load(Relaxed),
            4
        );
        if cancel {
            work.cancel();
        }
        assert_eq!(ready.publish().unwrap().is_none(), cancel);
        for (i, panel) in panels.iter().enumerate() {
            let path = dir.path().join(format!(
                "comparison-mo-{}_{}",
                i + 1,
                encode::orbital_file_name(&panel.label, "gif")
            ));
            if cancel {
                assert!(!path.exists());
                continue;
            }
            let mut decoder = gif::DecodeOptions::new()
                .read_info(std::fs::File::open(path).unwrap())
                .unwrap();
            assert_eq!((decoder.width(), decoder.height()), (160, 160));
            assert!(decoder.read_next_frame().unwrap().is_some());
            assert!(decoder.read_next_frame().unwrap().is_some());
        }
    }
    assert!(!base.exists());
}

#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[test]
#[ignore = "Release Claisen orbital export timings and decoded-frame inputs"]
fn manual_multi_orbital_exports() {
    let executable = PathBuf::from(std::env::var_os("RESHIKI_XTB_EXECUTABLE").unwrap());
    let dir = PathBuf::from(std::env::var_os("RESHIKI_ANIMATION_EXPORT_EVIDENCE").unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let (mut app, _) = xtb::ts::tests::finished_irc();
    app.appearance.playback_mode = PlaybackMode::Loop;
    app.appearance.playback_speed = crate::app::animation::PlaybackSpeed::Normal;
    let path = orbital_diagram::evidence::claisen();
    let settings = serde_json::from_value(serde_json::json!({"method":"gfn2_xtb"})).unwrap();
    let diagram = reshiki_xtb_jobs::walsh::calculate(
        &executable,
        &path,
        &settings,
        &[[0, 5]],
        &[[2, 3]],
        &reshiki_xtb_worker::client::Cancel::default(),
        |_, _| {},
    )
    .unwrap();
    let sample_count = diagram.frames.len();
    path.orbitals.publish(Arc::new(diagram));
    let plot = orbital_diagram::Plot::new(&path).unwrap();
    let homo = plot.homo(plot.ts).unwrap();
    let tracks =
        [homo, homo - 1, homo + 1, homo - 2].map(|level| plot.track_at(plot.ts, level).unwrap());
    let run = Arc::make_mut(&mut app.tab.doc.science.results[0].result)
        .run
        .as_mut()
        .unwrap()
        .transition_state
        .as_mut()
        .unwrap();
    let energies = &path.trajectory.energies_hartree;
    run.endpoint_energies_hartree = Some([energies[0], *energies.last().unwrap()]);
    run.irc = Some(path);
    let _ = app.update(Message::Xtb(xtb::Action::Palette(
        xtb::palette::Action::Show,
    )));
    let _ = app.update(Message::Xtb(xtb::Action::Palette(
        xtb::palette::Action::View(xtb::View::Path),
    )));
    let export_filter = std::env::var("RESHIKI_ANIMATION_EXPORT_FILTER").ok();
    let mut records = vec![];
    for (i, track) in tracks.into_iter().enumerate() {
        let _ = app.update(orbital_diagram::select_for_export(
            PathOrbital::Canonical(track),
            true,
        ));
        let count = i + 1;
        if count == 3 {
            continue;
        }
        let source = app.orbital_export_source().unwrap();
        let Motion::Orbitals(panels) = &source.motion else {
            unreachable!()
        };
        assert_eq!(panels.len(), count);
        let options = Options {
            size: 480,
            plot: true,
            orbital: true,
            ..Options::default()
        };
        let sequence = source.sequence(options);
        let mut formats = vec![Format::Mp4];
        if count == 2 {
            formats.extend([Format::Gif, Format::Glb]);
        }
        for format in formats {
            let file = format!("claisen-{count}-orbitals.{}", format.extension());
            if export_filter.as_ref().is_some_and(|name| *name != file) {
                continue;
            }
            let destination = dir.join(file);
            let work = Work::default();
            let started = std::time::Instant::now();
            assert!(render(&source, options, format, &sequence, &work, &destination).unwrap());
            let record = serde_json::json!({
                "orbitals":count,"labels":panels.iter().map(|p|&p.label).collect::<Vec<_>>(),"samples":sample_count,
                "format":format.extension(),"width":options.size,"frames":sequence.len(),"seconds":started.elapsed().as_secs_f64(),
                "mesh_seconds":work.mesh_nanos.load(Relaxed) as f64 / 1e9, "paint_seconds":work.paint_nanos.load(Relaxed) as f64 / 1e9,
                "bytes":destination.metadata().unwrap().len()
            });
            eprintln!("{record}");
            records.push(record);
            std::fs::write(
                dir.join("timings.json"),
                serde_json::to_vec_pretty(&records).unwrap(),
            )
            .unwrap();
        }
    }
}

#[test]
fn dock_speed_changes_the_whole_clip_and_retains_the_saddle() {
    use crate::app::animation::PlaybackSpeed;
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    let _ = app.update(orbital_diagram::select_for_export(
        PathOrbital::Canonical(orbital_diagram::tests::HOMO),
        true,
    ));
    let _ = app.gif_export_action(Action::OpenOrbitals);
    for turn in [false, true] {
        let _ = app.gif_export_action(Action::Turntable(turn));
        let mut counts = Vec::new();
        for speed in [
            PlaybackSpeed::Half,
            PlaybackSpeed::Normal,
            PlaybackSpeed::Double,
        ] {
            let _ = app.gif_export_action(Action::Speed(speed));
            let d = app.gif_export.as_ref().unwrap();
            let frames = d.source.sequence(d.options);
            assert!(frames.contains(&d.source.path().unwrap().animation.ts));
            counts.push(frames.len());
        }
        assert_eq!(counts[0], 2 * counts[1]);
        assert_eq!(counts[1], 2 * counts[2]);
    }
}

#[tokio::test]
async fn dock_export_dialog_keeps_the_actions_visible_at_both_window_sizes() {
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    let _ = app.update(Message::Xtb(xtb::Action::Palette(
        xtb::palette::Action::View(xtb::View::Path),
    )));
    let mut dock =
        crate::app::drawing_polish_qa::Ui::new(iced::Size::new(1120., 760.), false).await;
    for i in [
        orbital_diagram::tests::HOMO,
        orbital_diagram::tests::HOMO + 1,
    ] {
        dock.activate(&mut app, &format!("xtb-orbitals-export-canonical-{i}"));
    }
    dock.activate(&mut app, "xtb-orbitals-export-animation");
    assert!(
        matches!(&app.gif_export.as_ref().unwrap().source.motion, Motion::Orbitals(panels) if panels.len()==2)
    );
    let _ = app.gif_export_action(Action::Format(Format::Gif));
    for size in [iced::Size::new(1120., 760.), iced::Size::new(800., 500.)] {
        let mut ui = crate::app::drawing_polish_qa::Ui::new(size, false).await;
        let snapshot = ui.semantics(&app);
        for id in [ACTION_ID, CANCEL_ID, "orbital-combined", "orbital-separate"] {
            let node = snapshot.nodes.iter().find(|n| n.id == id).unwrap();
            assert!(node.enabled && node.visible_bounds.is_some(), "{id}");
        }
        if size.height > 500.
            && let Some(dir) = std::env::var_os("RESHIKI_ANIMATION_EXPORT_EVIDENCE")
        {
            ui.capture(&app, Some(&PathBuf::from(dir).join("orbital-dialog.png")));
        }
    }
}

#[tokio::test]
async fn separate_picker_confirms_all_replacements_before_rendering() {
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    for i in [
        orbital_diagram::tests::HOMO,
        orbital_diagram::tests::HOMO + 1,
    ] {
        let _ = app.update(orbital_diagram::select_for_export(
            PathOrbital::Canonical(i),
            true,
        ));
    }
    let _ = app.gif_export_action(Action::OpenOrbitals);
    let _ = app.gif_export_action(Action::Separate(true));
    let _ = app.gif_export_action(Action::Format(Format::Gif));
    let dir = tempfile::tempdir().unwrap();
    let d = app.gif_export.as_ref().unwrap();
    let Motion::Orbitals(panels) = &d.source.motion else {
        unreachable!()
    };
    let old: Vec<_> = panels
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let path = dir.path().join(format!(
                "comparison-mo-{}_{}",
                i + 1,
                encode::orbital_file_name(&p.label, "gif")
            ));
            std::fs::write(&path, b"old").unwrap();
            path
        })
        .collect();
    let id = d.id;
    let _ = app.gif_export_action(Action::Save);
    let _ = app.gif_export_action(Action::Picked(id, Some(dir.path().join("comparison.gif"))));
    let mut ui = crate::app::drawing_polish_qa::Ui::new(iced::Size::new(1120., 760.), false).await;
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|n| n.id == "orbital-replace" && n.enabled),
        "offer one replacement confirmation"
    );
    for path in &old {
        assert_eq!(std::fs::read(path).unwrap(), b"old");
    }
    let _ = app.gif_export_action(Action::Cancel);
    assert!(matches!(
        app.gif_export.as_ref().unwrap().stage,
        Stage::Options
    ));
    assert!(app.gif_export.as_ref().unwrap().options.multi.separate);
    let _ = app.gif_export_action(Action::Save);
    let _ = app.gif_export_action(Action::Picked(id, Some(dir.path().join("comparison.gif"))));
    app.gif_export.as_mut().unwrap().options.size = 160;
    let replace = app.gif_export_action(Action::Replace);
    assert!(matches!(
        app.gif_export.as_ref().unwrap().stage,
        Stage::Rendering(..)
    ));
    use iced::futures::StreamExt;
    let mut events = iced_runtime::task::into_stream(replace).unwrap();
    while let Some(event) = events.next().await {
        if let iced_runtime::Action::Output(message) = event {
            let _ = app.update(message);
        }
    }
    assert!(app.gif_export.is_none() && !app.error, "{}", app.status);
    for path in old {
        assert!(std::fs::read(path).unwrap().starts_with(b"GIF"));
    }
}

#[test]
fn a_failed_worker_keeps_the_options_and_error_visible() {
    let (mut app, _, _) = orbital_diagram::tests::surface_app();
    let _ = app.update(orbital_diagram::select_for_export(
        PathOrbital::Canonical(orbital_diagram::tests::HOMO),
        true,
    ));
    let _ = app.gif_export_action(Action::OpenOrbitals);
    let _ = app.gif_export_action(Action::Separate(true));
    let _ = app.gif_export_action(Action::Format(Format::Gif));
    let id = app.gif_export.as_ref().unwrap().id;
    app.gif_export.as_mut().unwrap().stage = Stage::Rendering(Arc::default(), 2);
    let _ = app.gif_export_action(Action::Finished(id, Err("No free space".into())));
    let d = app.gif_export.as_ref().expect("retry the same export");
    assert!(
        matches!(d.stage, Stage::Options) && d.options.multi.separate && d.format == Format::Gif
    );
    assert!(app.status.contains("No free space"));
}

#[test]
fn preview_zoom_survives_movie_and_orbital_fitting() {
    use xtb::ts::{Action as Ts, irc::viewer::Action as Camera};

    let dir = tempfile::tempdir().unwrap();
    let ink = |source: Source, name: &str| {
        let path = dir.path().join(format!("{name}.gif"));
        let options = Options {
            background: Background::Transparent,
            ..Options::default()
        };
        assert!(render(&source, options, Format::Gif, &[1], &Work::default(), &path).unwrap());
        if let Some(out) = std::env::var_os("RESHIKI_ANIMATION_EXPORT_EVIDENCE") {
            std::fs::copy(&path, PathBuf::from(out).join(format!("{name}.gif"))).unwrap();
        }
        let mut decode = gif::DecodeOptions::new();
        decode.set_color_output(gif::ColorOutput::RGBA);
        let mut gif = decode
            .read_info(std::fs::File::open(path).unwrap())
            .unwrap();
        let frame = gif.read_next_frame().unwrap().unwrap();
        // Exclude the label below the orbital panel.
        frame
            .buffer
            .as_chunks::<4>()
            .0
            .iter()
            .take(480 * 375)
            .filter(|p| p[3] != 0)
            .count()
    };
    let (mut path, _, _) = orbital_diagram::tests::surface_app();
    let _ = path.update(orbital_diagram::select_for_export(
        PathOrbital::Canonical(orbital_diagram::tests::HOMO),
        true,
    ));
    let mut mode = xtb::vibrations::tests::opened();
    let sources = |path: &App, mode: &App| {
        [
            ("irc", path.xtb_irc_gif_source().unwrap()),
            ("orbital", path.orbital_export_source().unwrap()),
            ("mode", mode.xtb_vibration_gif_source().unwrap()),
        ]
    };
    let original = sources(&path, &mode);
    for app in [&mut path, &mut mode] {
        let zoom = Ts::IrcView(Camera::Zoom(0.5));
        let _ = app.update(Message::Xtb(xtb::Action::Ts(zoom)));
    }
    for ((name, full), (_, half)) in original.into_iter().zip(sources(&path, &mode)) {
        let normal = ink(full, name);
        let small = ink(half, &format!("{name}-half"));
        assert!(
            small > 0 && normal > 2 * small,
            "{name}: {normal} vs {small}"
        );
    }
}
