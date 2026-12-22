//! Options and a live preview for animating one molecular model.
use super::{Background, Dialog, Format, Options, Stage, choice, choice_if, fps_choice, model};
use crate::app::{Message, workspace::muted_text};
use iced::time::Instant;
use iced::widget::{column, container, image, row, scrollable, text};
use iced::{Alignment, Element, Length, Subscription, Task};
use model::Movement;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Shown at 160 logical px, painted at twice that for high-DPI screens.
const SHOWN: f32 = 160.;
const PAINTED: u16 = 320;
const SECONDS: [(usize, &str, &str); 4] = [
    (2, "model-2s", "2 s"),
    (4, "model-4s", "4 s"),
    (6, "model-6s", "6 s"),
    (10, "model-10s", "10 s"),
];
static NEXT_PREVIEW: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub enum Action {
    Movement(Movement),
    Seconds(usize),
    Looped(bool),
    /// Pause, resume, or replay a finished or failed preview.
    Play,
    Tick(Instant),
    Frame(u64, usize, Result<image::Handle, String>),
}

/// The settings a preview renderer was built for.
type Key = (Movement, usize, bool, usize, Background);

fn key(o: Options) -> Key {
    let m = o.model;
    (m.movement, m.seconds, m.looped, o.fps, o.background)
}

#[derive(Default)]
pub(super) struct Preview {
    key: Option<Key>,
    /// Frames from an older renderer or dialog are ignored.
    generation: u64,
    /// Built on the worker by the first frame, then reused.
    renderer: Arc<Mutex<Option<model::Renderer>>>,
    started: Option<Instant>,
    paused: bool,
    ended: bool,
    /// One frame in flight at a time; a slow machine skips frames instead.
    busy: bool,
    shown: Option<usize>,
    frame: Option<image::Handle>,
    error: Option<String>,
}

fn crystal(dialog: &Dialog) -> bool {
    let source = &dialog.source;
    source
        .doc
        .models
        .get(source.model)
        .is_some_and(|m| m.cell.is_some())
}

fn wrap(action: Action) -> super::Action {
    super::Action::Model(action)
}

pub(super) fn update(dialog: &mut Dialog, action: Action) -> Task<Message> {
    // A paused or final frame may finish while the picker is open. Keep it
    // for Cancel, without starting any new work during the save.
    if !matches!(dialog.stage, Stage::Options) && !matches!(action, Action::Frame(..)) {
        return Task::none();
    }
    let crystal = crystal(dialog);
    let settings = &mut dialog.options.model;
    let preview = &mut dialog.preview;
    match action {
        Action::Movement(m) if !(crystal && m == Movement::Morph) => settings.movement = m,
        Action::Seconds(s) if SECONDS.iter().any(|&(n, ..)| n == s) => settings.seconds = s,
        Action::Looped(looped) => settings.looped = looped,
        Action::Play if !preview.paused && preview.error.is_none() => {
            preview.paused = true;
            return Task::none();
        }
        Action::Play if !preview.ended && preview.error.is_none() => {
            // Resume where it paused.
            let fps = dialog.options.fps as f32;
            let now = Instant::now();
            preview.started = preview
                .shown
                .and_then(|p| now.checked_sub(Duration::from_secs_f32(p as f32 / fps)));
            preview.paused = false;
            return Task::none();
        }
        Action::Play => preview.error = None,
        Action::Tick(now) => return request(dialog, now),
        Action::Frame(generation, position, result) => {
            if generation == preview.generation {
                preview.busy = false;
                match result {
                    Ok(frame) => {
                        preview.frame = Some(frame);
                        preview.shown = Some(position);
                    }
                    Err(error) => preview.error = Some(error),
                }
            }
            return Task::none();
        }
        _ => return Task::none(),
    }
    // A changed setting or a replay plays from the start.
    preview.paused = false;
    preview.ended = false;
    preview.started = None;
    preview.shown = None;
    Task::none()
}

fn request(dialog: &mut Dialog, now: Instant) -> Task<Message> {
    let options = dialog.options;
    let p = &mut dialog.preview;
    if p.busy {
        return Task::none();
    }
    if p.key != Some(key(options)) {
        // Keep the last picture on screen until the new renderer paints.
        *p = Preview {
            key: Some(key(options)),
            generation: NEXT_PREVIEW.fetch_add(1, Relaxed),
            paused: p.paused,
            frame: p.frame.take(),
            ..Preview::default()
        };
    }
    if p.error.is_some() {
        return Task::none();
    }
    let sequence = model::sequence(options);
    let Some(last) = sequence.len().checked_sub(1) else {
        return Task::none();
    };
    let start = *p.started.get_or_insert(now);
    let mut position = if p.paused {
        p.shown.unwrap_or(0)
    } else {
        (now.saturating_duration_since(start).as_secs_f32() * options.fps as f32) as usize
    };
    if options.model.looped {
        position %= sequence.len();
    } else if position >= last {
        position = last;
        p.ended = true;
        p.paused = true;
    }
    let Some(&index) = sequence.get(position) else {
        return Task::none();
    };
    if p.shown == Some(position) {
        return Task::none();
    }
    p.busy = true;
    let generation = p.generation;
    let renderer = Arc::clone(&p.renderer);
    let source = Arc::clone(&dialog.source);
    let paint = Options {
        size: PAINTED,
        ..options
    };
    Task::perform(
        reshiki::task::spawn_blocking(move || -> Result<image::Handle, String> {
            let mut slot = renderer
                .lock()
                .map_err(|_| "The preview renderer stopped.")?;
            let renderer = match slot.take() {
                Some(renderer) => renderer,
                None => model::Renderer::new(&source, paint)?,
            };
            let rgba = slot.insert(renderer).frame(index)?;
            let side = u32::from(PAINTED);
            Ok(image::Handle::from_rgba(side, side, rgba))
        }),
        move |result| {
            let result = result.map_err(|e| e.to_string()).and_then(|frame| frame);
            Message::GifExport(wrap(Action::Frame(generation, position, result)))
        },
    )
}

/// Ticks while playing, or once to repaint a paused preview after a change.
pub(super) fn subscription(dialog: &Dialog) -> Subscription<Message> {
    let p = &dialog.preview;
    let stale = p.key != Some(key(dialog.options));
    if !matches!(dialog.stage, Stage::Options) || !(stale || !p.paused && p.error.is_none()) {
        return Subscription::none();
    }
    iced::time::every(Duration::from_secs_f32(1. / dialog.options.fps as f32))
        .map(|now| Message::GifExport(super::Action::Model(Action::Tick(now))))
}

pub(super) fn controls(dialog: &Dialog) -> Element<'_, Message> {
    let o = dialog.options;
    let s = o.model;
    let p = &dialog.preview;
    let transparent = o.background == Background::Transparent;
    let white_paper = !transparent && p.error.is_none() && p.frame.is_some();
    let picture: Element<'_, Message> = match (&p.error, &p.frame) {
        (Some(error), _) => text(error.as_str()).size(12).into(),
        (None, Some(frame)) => image(frame.clone()).width(SHOWN).height(SHOWN).into(),
        (None, None) => text("Rendering…").size(12).style(muted_text).into(),
    };
    let picture = container(picture)
        .center(SHOWN + 8.)
        .style(move |theme: &iced::Theme| {
            let colors = crate::appearance::panel_colors(theme);
            container::Style {
                background: Some(
                    if white_paper {
                        iced::Color::WHITE
                    } else {
                        colors.raised
                    }
                    .into(),
                ),
                border: iced::Border {
                    color: colors.border,
                    width: 1.,
                    radius: 6.into(),
                },
                ..Default::default()
            }
        });
    let (label, name) = if p.error.is_some() || p.ended {
        ("Replay", "Replay the preview")
    } else if p.paused {
        ("Play", "Play the preview")
    } else {
        ("Pause", "Pause the preview")
    };
    let play = reshiki::accessibility::button("model-preview-play", name, text(label).size(12))
        .padding([6, 12])
        .style(crate::appearance::secondary)
        .on_press(Message::GifExport(wrap(Action::Play)));
    let preview = row![
        picture,
        column![
            text("Preview").size(12),
            text("Same renderer as the export, at preview size")
                .size(12)
                .style(muted_text),
            play
        ]
        .spacing(6)
        .width(Length::Fill)
    ]
    .spacing(12)
    .align_y(Alignment::Center);

    let crystal = crystal(dialog);
    let motions: Vec<_> = [
        (Movement::Turntable, "model-turntable", "Turntable"),
        (Movement::Rock, "model-rock", "Rock"),
        (Movement::Morph, "model-morph", "2D → 3D"),
    ]
    .into_iter()
    // A crystal cell has no flat drawing to morph from.
    .filter(|&(m, ..)| !(crystal && m == Movement::Morph))
    .map(|(m, id, label)| (id, label, s.movement == m, wrap(Action::Movement(m))))
    .collect();
    let seconds =
        SECONDS.map(|(n, id, label)| (id, label, s.seconds == n, wrap(Action::Seconds(n))));
    let mut formats = vec![
        (Format::Gif, "model-gif", "GIF"),
        (Format::Apng, "model-apng", "APNG"),
        (Format::PngFrames, "model-pngs", "PNG frames"),
    ];
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    formats.push((Format::Mp4, "model-mp4", "MP4"));
    let formats: Vec<_> = formats
        .into_iter()
        .map(|(f, id, label)| (id, label, dialog.format == f, super::Action::Format(f)))
        .collect();
    let alpha = matches!(
        dialog.format,
        Format::Gif | Format::Apng | Format::PngFrames
    );
    let repeat = match (dialog.format, s.looped) {
        (Format::Gif | Format::Apng, true) => "Repeats forever in browsers and slides",
        (Format::Gif | Format::Apng, false) => "Plays once and stops on the last frame",
        (Format::PngFrames, true) => "Numbered PNGs; the last leads back to the first",
        (Format::PngFrames, false) => "Numbered PNGs, first pose to last",
        (_, true) => "MP4 plays once; seamless if the player repeats it",
        (_, false) => "MP4 plays once",
    };

    let mut options = column![
        choice("Motion", &motions),
        choice("Duration", &seconds),
        choice(
            "Playback",
            &[
                ("model-loop", "Loop", s.looped, wrap(Action::Looped(true))),
                ("model-once", "Once", !s.looped, wrap(Action::Looped(false))),
            ],
        ),
        choice_if("Format", &formats, |action| dialog.offers(action)),
        text(repeat).size(12).style(muted_text),
    ]
    .spacing(10);
    #[cfg(any(windows, target_os = "linux"))]
    if let Some(note) = super::placed::mp4_availability_note(dialog.mp4_available) {
        options = options.push(text(note).size(12).style(muted_text));
    }
    options = options.push(choice_if(
        "Background",
        &[
            (
                "model-white",
                "White",
                !transparent,
                super::Action::Transparent(false),
            ),
            (
                "model-clear",
                "Transparent",
                transparent,
                super::Action::Transparent(true),
            ),
        ],
        |_| alpha,
    ));
    if !alpha {
        options = options.push(text("White only for MP4").size(12).style(muted_text));
    }
    options = options
        .push(choice(
            "Size",
            &[
                (720, "720 px", "model-720"),
                (1080, "1080 px", "model-1080"),
            ]
            .map(|(n, label, id)| (id, label, o.size == n, super::Action::Size(n))),
        ))
        .push(fps_choice(o.fps));

    // The preview stays in view while a short window scrolls the options.
    column![
        preview,
        scrollable(options.padding([0, 4])).height(Length::Fill)
    ]
    .spacing(12)
    .into()
}

#[tokio::test]
async fn a_pending_final_frame_survives_the_picker_and_ignores_older_dialogs() {
    let (mut app, _) = super::model_tests::model_app(reshiki::models3d::Display::ThreeD);
    let _ = app.gif_export_action(super::Action::OpenModel);
    let dialog = app.gif_export.as_mut().unwrap();
    let id = dialog.id;
    dialog.options.model.looped = false;
    let now = Instant::now();
    let _ = request(dialog, now);
    let generation = dialog.preview.generation;
    let frame = || Ok(image::Handle::from_rgba(1, 1, vec![255; 4]));
    let _ = update(dialog, Action::Frame(generation, 0, frame()));
    let _ = request(dialog, now + Duration::from_secs(12));
    let last = model::sequence(dialog.options).len() - 1;
    assert!(dialog.preview.ended && dialog.preview.busy);
    dialog.stage = Stage::Picking;
    let _ = update(dialog, Action::Frame(generation - 1, 1, frame()));
    assert!(dialog.preview.busy);
    assert_eq!(dialog.preview.shown, Some(0));
    let _ = update(dialog, Action::Frame(generation, last, frame()));
    let _ = app.gif_export_action(super::Action::Picked(id, None));
    let dialog = app.gif_export.as_ref().unwrap();
    assert!(matches!(dialog.stage, Stage::Options));
    assert!(!dialog.preview.busy);
    assert_eq!(dialog.preview.shown, Some(last));
}
