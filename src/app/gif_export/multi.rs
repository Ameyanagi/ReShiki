//! Synchronized orbital panels and separate-file animation jobs.
use super::*;
use crate::app::animation::PlaybackSpeed;
use iced::widget::{checkbox, column};

#[derive(Clone, Copy)]
pub(super) struct Settings {
    pub(super) separate: bool,
    spin: bool,
    speed: Option<PlaybackSpeed>,
}

impl Settings {
    pub(super) const DEFAULT: Self = Self {
        separate: false,
        spin: false,
        speed: None,
    };

    pub(super) fn speed(self, source: &Source) -> f32 {
        self.speed
            .map(PlaybackSpeed::factor)
            .unwrap_or(source.speed)
    }
}

pub(super) fn edit(action: &Action, options: &mut Options) -> bool {
    match action {
        Action::Separate(on) => options.multi.separate = *on,
        Action::Spin(on) => options.multi.spin = *on,
        Action::Speed(speed) => options.multi.speed = Some(*speed),
        // The chosen tracks supply the orbital for every panel.
        Action::Orbital(_) => {}
        _ => return false,
    }
    true
}

pub(super) fn controls(panels: &[OrbitalPanel], dialog: &Dialog) -> Element<'static, Message> {
    let options = dialog.options;
    let count = panels.len();
    let noun = if count == 1 { "orbital" } else { "orbitals" };
    let speed = options.multi.speed(&dialog.source);
    let mut rows = column![
        text(format!("{count} {noun}")).size(14),
        choice(
            "Output",
            &[
                (
                    "orbital-combined",
                    "Combined",
                    !options.multi.separate,
                    Action::Separate(false)
                ),
                (
                    "orbital-separate",
                    "Separate",
                    options.multi.separate,
                    Action::Separate(true)
                ),
            ]
        ),
        choice(
            "Speed",
            &[
                (
                    "orbital-half",
                    "½×",
                    speed == 0.5,
                    Action::Speed(PlaybackSpeed::Half)
                ),
                (
                    "orbital-normal",
                    "1×",
                    speed == 1.,
                    Action::Speed(PlaybackSpeed::Normal)
                ),
                (
                    "orbital-double",
                    "2×",
                    speed == 2.,
                    Action::Speed(PlaybackSpeed::Double)
                ),
            ]
        )
    ]
    .spacing(8);
    if !options.turntable {
        rows = rows.push(
            checkbox(options.multi.spin)
                .label("Turn while playing")
                .size(15)
                .text_size(12)
                .on_toggle(|on| Message::GifExport(Action::Spin(on))),
        );
    }
    if options.multi.separate {
        rows = rows.push(
            text("Choose a base filename for the numbered orbital files.")
                .size(12)
                .style(muted_text),
        );
    } else if count > 1 && dialog.format != Format::Glb {
        rows = rows.push(
            text("Panels fit within the selected frame size.")
                .size(12)
                .style(muted_text),
        );
    }
    rows.into()
}

pub(super) fn sequence(panels: &[OrbitalPanel], source: &Source, options: Options) -> Vec<usize> {
    let Some(first) = panels.first() else {
        return Vec::new();
    };
    let speed = options.multi.speed(source);
    if options.turntable {
        return vec![first.path.animation.ts; (6. * FPS as f32 / speed).round() as usize];
    }
    placed::path_sequence(
        &first.path,
        source.mode,
        1.,
        (FPS as f32 / speed).round() as usize,
    )
}

pub(super) fn render(
    panels: &[OrbitalPanel],
    source: &Source,
    options: Options,
    format: Format,
    sequence: &[usize],
    work: &Work,
    path: &Path,
) -> Result<bool, String> {
    if panels.is_empty() || sequence.is_empty() {
        return Err("Select an orbital with saved frames.".into());
    }
    let spin = if options.turntable || (options.multi.spin && source.mode != PlaybackMode::Once) {
        360. * FPS as f32 / sequence.len() as f32
    } else if options.multi.spin {
        3. * options.multi.speed(source) / PATH_FRAME_SECONDS
    } else {
        0.
    };
    if format == Format::Glb {
        orbital_glb::save(panels, &source.doc, sequence, spin, work, path)
    } else {
        orbital_raster::save(panels, source, options, format, sequence, spin, work, path)
    }
}

pub(super) fn separate(
    panels: &[OrbitalPanel],
    source: &Source,
    options: Options,
    format: Format,
    sequence: &[usize],
    work: Arc<Work>,
    destination: PathBuf,
) -> Result<Option<Arc<PreparedExport>>, String> {
    let job = PreparedExport::separate(
        destination,
        panels.iter().map(|p| p.label.as_str()),
        format.extension(),
        work.clone(),
    )?;
    for (i, panel) in panels.iter().enumerate() {
        if i > 0 {
            // Each encoder transitions to SAVING when its staged file is finished.
            // Never reset a cancellation received between two files.
            if work
                .state
                .compare_exchange(SAVING, RENDERING, Relaxed, Relaxed)
                .is_err()
            {
                return Ok(None);
            }
            work.completed.store(0, Relaxed);
            work.previous_frames.store(i * sequence.len(), Relaxed);
        }
        if work.state.load(Relaxed) == CANCELED
            || !render(
                std::slice::from_ref(panel),
                source,
                options,
                format,
                sequence,
                &work,
                &job.staged_at(i),
            )?
        {
            return Ok(None);
        }
    }
    Ok(Some(job.ready()?))
}
