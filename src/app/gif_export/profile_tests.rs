use super::*;
use crate::app::profile_animation::tests::{animation_app, claisen};

fn source() -> Source {
    let (doc, id) = claisen();
    let profile = doc.graphics[0].energy_profile.as_deref().unwrap();
    let motion = profile_animation::Motion::Steps;
    let timeline = profile_animation::Timeline::new(profile, &[], motion);
    Source {
        name: "Claisen rearrangement".into(),
        subject: "Claisen rearrangement · energy profile".into(),
        doc,
        model: 0,
        motion: Motion::Profile {
            id,
            timeline,
            motion,
            highlight: true,
        },
        mode: PlaybackMode::Loop,
        speed: 1.,
        zoom: 1.,
    }
}

fn highlights_scheme(source: &Source) -> bool {
    let Motion::Profile { highlight, .. } = &source.motion else {
        panic!("Expected a profile export")
    };
    *highlight
}

#[test]
fn profile_export_snapshots_only_the_current_sessions_scheme_highlight_setting() {
    let (mut app, _) = animation_app();
    assert!(highlights_scheme(&app.profile_export_source().unwrap()));
    for highlight in [false, true] {
        let _ = app.profile_animation_action(profile_animation::Action::Highlight(highlight));
        let _ = app.gif_export_action(Action::OpenProfile);
        let source = Arc::clone(&app.gif_export.as_ref().unwrap().source);
        assert_eq!(highlights_scheme(&source), highlight);
        let _ = app.profile_animation_action(profile_animation::Action::Highlight(!highlight));
        assert_eq!(highlights_scheme(&source), highlight);
        let _ = app.gif_export_action(Action::Cancel);
    }
    // The preceding action left highlighting off in a session for an older revision.
    app.tab.revision = app.tab.revision.wrapping_add(1);
    assert!(highlights_scheme(&app.profile_export_source().unwrap()));
}

#[test]
fn profile_gif_frames_honor_the_playback_scheme_highlight_setting() {
    let (mut app, _) = animation_app();
    let directory = tempfile::tempdir().unwrap();
    let mut exports = Vec::new();
    for highlight in [false, true] {
        let _ = app.profile_animation_action(profile_animation::Action::Highlight(highlight));
        let _ = app.gif_export_action(Action::OpenProfile);
        let source = Arc::clone(&app.gif_export.as_ref().unwrap().source);
        let path = directory.path().join(format!("highlight-{highlight}.gif"));
        assert!(
            render(
                &source,
                Options::default(),
                Format::Gif,
                &[0, 1, 2],
                &Work::default(),
                &path,
            )
            .unwrap()
        );
        let bytes = std::fs::read(path).unwrap();
        let mut decode = gif::DecodeOptions::new();
        decode.set_color_output(gif::ColorOutput::RGBA);
        let mut gif = decode.read_info(bytes.as_slice()).unwrap();
        let mut frames = Vec::new();
        while let Some(frame) = gif.read_next_frame().unwrap() {
            frames.push(frame.buffer.to_vec());
        }
        assert_eq!(frames.len(), 3);
        exports.push(frames);
        let _ = app.gif_export_action(Action::Cancel);
    }
    for (state, (plain, highlighted)) in exports[0].iter().zip(&exports[1]).enumerate() {
        assert_ne!(
            plain, highlighted,
            "State {state} ignored the scheme setting"
        );
    }
}

#[test]
fn profile_export_sequence_and_format_follow_the_current_settings() {
    let mut source = source();
    assert_eq!(
        source.sequence(Options::default()),
        [vec![0; 16], vec![1; 16], vec![2; 16]].concat()
    );
    source.mode = PlaybackMode::BackAndForth;
    assert_eq!(
        source.sequence(Options::default()),
        [vec![0; 16], vec![1; 16], vec![2; 16], vec![1; 16]].concat()
    );
    source.speed = 2.;
    assert_eq!(source.sequence(Options::default()).len(), 32);
    assert_eq!(Format::available(), [Format::Gif, Format::Mp4]);
}

#[test]
fn every_dialog_offers_mp4_and_a_frame_rate_that_keeps_the_duration() {
    let (mut app, _) = animation_app();
    let _ = app.gif_export_action(Action::OpenProfile);
    // A confirmed encoder, as on macOS or after the Windows and Linux probe.
    app.gif_export.as_mut().unwrap().mp4_available = Some(true);
    let _ = app.gif_export_action(Action::Format(Format::Mp4));
    let dialog = app.gif_export.as_ref().unwrap();
    assert_eq!(dialog.format, Format::Mp4);
    assert_eq!(dialog.options.fps, FPS);
    let seconds = |dialog: &Dialog| {
        dialog.source.sequence(dialog.options).len() as f32 / dialog.options.fps as f32
    };
    let before = seconds(dialog);
    let _ = app.gif_export_action(Action::Fps(30));
    let _ = app.gif_export_action(Action::Fps(12));
    let dialog = app.gif_export.as_ref().unwrap();
    assert_eq!(dialog.options.fps, 30);
    assert!((seconds(dialog) - before).abs() < 0.1);
    assert!(dialog.timing().ends_with(&format!("{before:.1} s")));
}

#[test]
fn profile_gif_encodes_every_state_at_twenty_frames_per_second() {
    let mut source = source();
    source.speed = 2.;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("claisen.gif");
    let options = Options {
        background: Background::Transparent,
        ..Options::default()
    };
    assert!(
        render(
            &source,
            options,
            Format::Gif,
            &source.sequence(Options::default()),
            &Work::default(),
            &path
        )
        .unwrap()
    );
    let bytes = std::fs::read(path).unwrap();
    let mut decode = gif::DecodeOptions::new();
    decode.set_color_output(gif::ColorOutput::RGBA);
    let mut gif = decode.read_info(bytes.as_slice()).unwrap();
    assert_eq!((gif.width(), gif.height()), (480, 480));
    let mut previous = None;
    let (mut frames, mut unique) = (0, 0);
    while let Some(frame) = gif.read_next_frame().unwrap() {
        assert_eq!(frame.delay, 5);
        assert!(
            frame
                .buffer
                .as_chunks::<4>()
                .0
                .iter()
                .any(|rgba| rgba[3] == 0)
        );
        if previous.as_deref() != Some(frame.buffer.as_ref()) {
            unique += 1;
            previous = Some(frame.buffer.to_vec());
        }
        frames += 1;
    }
    assert_eq!((frames, unique), (24, 3));
}
