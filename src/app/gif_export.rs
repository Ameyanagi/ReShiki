//! Desktop export for molecular previews and placed figures.
use super::{
    App, Message,
    animation::{PATH_FRAME_SECONDS, PathSample, PlaybackMode},
    gates::Gate,
    help::{Placement, modal, no_modal},
    models3d::thumbnail::{AnimationPlot, AnimationRenderer},
    profile_animation::{self, FrameRenderer, Timeline},
    workspace::muted_text,
};
use crate::appearance::EnergyUnit;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{column, progress_bar, row, text};
use iced::{Alignment, Element, Length, Subscription, Task};
use reshiki::document::Document;
use reshiki::qcdata::Trajectory;
use std::ops::ControlFlow::{Break, Continue};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

mod encode;
mod frame_cache;
mod model;
pub(super) mod model_panel;
mod multi;
mod orbital_glb;
mod orbital_raster;
mod placed;
mod publication;
mod stills;
use super::xtb::ts::path_animation::export::PathSource;
use placed::Background;
pub use publication::PreparedExport;
use publication::SeparateFiles;
#[cfg(any(target_os = "macos", target_os = "linux", windows))]
mod mp4;

const ACTION_ID: &str = "gif-export-save";
const CANCEL_ID: &str = "gif-export-cancel";
/// Default movie rate; the dialog also offers 15 and 30 fps.
const FPS: usize = 20;
const RATES: [(usize, &str, &str); 3] = [
    (15, "fps-15", "15 fps"),
    (20, "fps-20", "20 fps"),
    (30, "fps-30", "30 fps"),
];
static NEXT_DIALOG: AtomicU64 = AtomicU64::new(0);

pub(super) fn button(id: &'static str, action: Action, enabled: bool) -> Element<'static, Message> {
    super::workspace::accessible_command(
        id,
        "Export the animation as GIF or MP4",
        "Export animation…",
    )
    .on_press_maybe(enabled.then_some(Message::GifExport(action)))
    .into()
}

pub(super) struct Source {
    /// The file name's stem.
    pub(super) name: String,
    /// What the dialog says it exports: "Ethanol · Mode 2 (341 cm⁻¹)".
    pub(super) subject: String,
    pub(super) doc: Document,
    pub(super) model: usize,
    pub(super) motion: Motion,
    pub(super) mode: PlaybackMode,
    pub(super) speed: f32,
    /// Magnification relative to the whole movie's fit, frozen when export opens.
    pub(super) zoom: f32,
}

pub(super) struct OrbitalPanel {
    pub(super) label: String,
    pub(super) path: PathSource,
}

pub(super) enum Motion {
    Orbitals(Vec<OrbitalPanel>),
    Path(Box<PathSource>),
    Model,
    Profile {
        id: u64,
        timeline: Timeline,
        motion: profile_animation::Motion,
        highlight: bool,
    },
    Mode(Vec<Vec<[f32; 3]>>),
    Irc {
        trajectory: Box<Trajectory>,
        samples: Vec<PathSample>,
        ts_index: usize,
        unit: EnergyUnit,
    },
}

impl Source {
    fn path(&self) -> Option<&PathSource> {
        match &self.motion {
            Motion::Path(path) => Some(path),
            Motion::Orbitals(panels) => panels.first().map(|panel| &panel.path),
            _ => None,
        }
    }
    fn sequence(&self, options: Options) -> Vec<usize> {
        match &self.motion {
            Motion::Orbitals(panels) => multi::sequence(panels, self, options),
            Motion::Path(path) => placed::sequence(path, options, self.mode, self.speed),
            Motion::Model => model::sequence(options),
            Motion::Profile { timeline, .. } => {
                timeline.sequence(options.fps, self.mode, self.speed)
            }
            Motion::Irc {
                samples, ts_index, ..
            } => encode::irc_frames_at_rate(
                samples.len(),
                *ts_index,
                self.mode,
                self.speed,
                options.fps,
            ),
            Motion::Mode(frames) => {
                let count = (options.fps as f32 / self.speed).round() as usize;
                // One period wraps directly from the last sample to the first.
                (0..count).map(|i| i * frames.len() / count).collect()
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Options {
    multi: multi::Settings,
    model: model::Settings,
    size: u16,
    fps: usize,
    background: Background,
    turntable: bool,
    orbital: bool,
    plot: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            multi: multi::Settings::DEFAULT,
            model: model::Settings::DEFAULT,
            size: 480,
            fps: FPS,
            background: Background::White,
            turntable: false,
            orbital: false,
            plot: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Gif,
    Apng,
    PngFrames,
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    Mp4,
    Glb,
}

impl Format {
    fn available() -> &'static [Self] {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        return &[Self::Gif, Self::Mp4];
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        &[Self::Gif]
    }

    fn model_available() -> &'static [Self] {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        return &[Self::Gif, Self::Apng, Self::PngFrames, Self::Mp4];
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        &[Self::Gif, Self::Apng, Self::PngFrames]
    }

    fn supports_transparency(self) -> bool {
        matches!(self, Self::Gif | Self::Apng | Self::PngFrames)
    }

    fn title(self) -> &'static str {
        match self {
            Self::Gif => "GIF",
            Self::Apng => "APNG",
            Self::PngFrames => "PNG frames",
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            Self::Mp4 => "MP4",
            Self::Glb => reshiki::model_export::GLB_LABEL,
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Gif => "gif",
            Self::Apng => "apng",
            Self::PngFrames => "png",
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            Self::Mp4 => "mp4",
            Self::Glb => "glb",
        }
    }
}

#[derive(Clone, Debug)]
pub enum Action {
    OpenIrc,
    OpenMode,
    OpenProfile,
    OpenModel,
    OpenPath(u64),
    OpenOrbitals,
    Model(model_panel::Action),
    Separate(bool),
    Spin(bool),
    Speed(super::animation::PlaybackSpeed),
    Background(Background),
    #[cfg(any(
        windows,
        target_os = "linux",
        all(test, feature = "xtb", target_os = "macos")
    ))]
    Mp4Available(u64, bool),
    Turntable(bool),
    Orbital(bool),
    Format(Format),
    Size(u16),
    Fps(usize),
    Transparent(bool),
    Plot(bool),
    Save,
    Picked(u64, Option<PathBuf>),
    Replace,
    Progress,
    CloseTimeout(u64),
    Finished(u64, Result<Option<Arc<PreparedExport>>, String>),
    Cancel,
}

enum Stage {
    Options,
    Picking,
    ConfirmReplace(SeparateFiles),
    Rendering(Arc<Work>, usize),
}

pub(super) struct Dialog {
    id: u64,
    source: Arc<Source>,
    options: Options,
    format: Format,
    mp4_available: Option<bool>,
    /// A successful retry may restore the default until a format is chosen.
    #[cfg(target_os = "linux")]
    mp4_default: bool,
    stage: Stage,
    preview: model_panel::Preview,
    waiting_for_close: bool,
    error: Option<String>,
}

enum ExportDestination {
    Single(PathBuf),
    Separate(SeparateFiles),
}

impl Dialog {
    fn start(&mut self, destination: ExportDestination) -> Task<Message> {
        let id = self.id;
        let work = Arc::new(Work::default());
        let source = Arc::clone(&self.source);
        let options = self.options;
        let sequence = source.sequence(options);
        let format = self.format;
        let files = match &source.motion {
            Motion::Orbitals(panels) if options.multi.separate => panels.len(),
            _ => 1,
        };
        self.stage = Stage::Rendering(Arc::clone(&work), sequence.len() * files);
        Task::batch([
            iced::widget::operation::focus(CANCEL_ID),
            Task::perform(
                async move {
                    export_thread(move || {
                        let path = match destination {
                            ExportDestination::Single(path) => path,
                            ExportDestination::Separate(files) => match &source.motion {
                                Motion::Orbitals(panels) => {
                                    return multi::separate(
                                        panels, &source, options, format, &sequence, work, files,
                                    );
                                }
                                Motion::Model if format == Format::PngFrames => {
                                    if work.state.load(Relaxed) == CANCELED {
                                        return Ok(None);
                                    }
                                    let mut renderer = model::Renderer::new(&source, options)?;
                                    return stills::sequence(
                                        files,
                                        options,
                                        &sequence,
                                        work,
                                        |_, sample_index| renderer.frame(sample_index),
                                    );
                                }
                                _ => return Err("Select orbital tracks to export.".into()),
                            },
                        };
                        let prepared = PreparedExport::new(path, work.clone())?;
                        if render(
                            &source,
                            options,
                            format,
                            &sequence,
                            &work,
                            &prepared.staged(),
                        )? {
                            Ok(Some(prepared.ready()?))
                        } else {
                            Ok(None)
                        }
                    })
                    .await?
                },
                move |result| Message::GifExport(Action::Finished(id, result)),
            ),
        ])
    }

    fn can_save(&self) -> bool {
        self.offers(&Action::Format(self.format))
    }

    /// MP4 stays visible but disabled until the platform encoder is confirmed.
    fn offers(&self, action: &Action) -> bool {
        match action {
            #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
            Action::Format(Format::Mp4) => self.mp4_available == Some(true),
            Action::Format(Format::Apng | Format::PngFrames) => {
                matches!(self.source.motion, Motion::Model)
            }
            Action::Format(Format::Glb) => self.source.path().is_some(),
            _ => true,
        }
    }

    /// Frame count and playing time at the chosen rate.
    fn timing(&self) -> String {
        let frames = self.source.sequence(self.options).len();
        // The GIF's own rounding of its delays: the time the file plays.
        let seconds = encode::centiseconds(frames, self.options.fps) as f32 / 100.;
        format!("{frames} frames · {seconds:.1} s")
    }

    fn model_summary(&self) -> String {
        let s = self.options.model;
        let movement = match s.movement {
            model::Movement::Turntable => "Turntable",
            model::Movement::Rock => "Rock",
            model::Movement::Morph => "2D → 3D",
        };
        if self.format == Format::PngFrames {
            let frames = self.source.sequence(self.options).len();
            let seconds = encode::centiseconds(frames, self.options.fps) as f32 / 100.;
            return format!("{movement} · {frames} PNG files · {seconds:.1} s");
        }
        let mode = match (self.format, s.looped) {
            (Format::Gif | Format::Apng, true) => "Loop",
            (_, true) => "1 cycle",
            (_, false) => "Once",
        };
        format!("{movement} · {mode} · {}", self.timing())
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        if let Stage::Rendering(work, _) = &self.stage {
            work.cancel();
        }
    }
}

const RENDERING: u8 = 0;
const CANCELED: u8 = 1;
const SAVING: u8 = 2;
const CLOSE_WAIT: Duration = Duration::from_secs(3);

#[derive(Debug, Default)]
struct Work {
    state: AtomicU8,
    completed: AtomicUsize,
    previous_frames: AtomicUsize,
    #[cfg(test)]
    mesh_nanos: AtomicU64,
    #[cfg(test)]
    paint_nanos: AtomicU64,
}

impl Work {
    fn cancel(&self) -> bool {
        self.state.swap(CANCELED, Relaxed) != CANCELED
    }
}

/// Native encoders and destination I/O can block indefinitely. Dropping the
/// async receiver at exit must never join a hardware or filesystem call.
async fn export_thread<T: Send + 'static>(
    run: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("reshiki-animation-export".into())
        .spawn(move || {
            let _ = send.send(run());
        })
        .map_err(|e| format!("Could not start the animation export worker. {e}"))?;
    receive
        .await
        .map_err(|_| "The animation export worker stopped.".into())
}

pub(super) fn modal_key(key: &Key, modifiers: Modifiers) -> Option<Message> {
    super::widgets::standard_modal_key(
        key,
        modifiers,
        Message::GifExport(Action::Cancel),
        Some(Message::GifExport(Action::Save)),
    )
}

impl App {
    pub(super) fn cancel_export_for_close(&mut self) -> Option<Task<Message>> {
        if let Some(Dialog {
            id,
            stage: Stage::Rendering(work, _),
            waiting_for_close,
            ..
        }) = &mut self.gif_export
        {
            work.cancel();
            if std::mem::replace(waiting_for_close, true) {
                return Some(Task::none());
            }
            let id = *id;
            return Some(Task::perform(
                async { tokio::time::sleep(CLOSE_WAIT).await },
                move |()| Message::GifExport(Action::CloseTimeout(id)),
            ));
        }
        self.gif_export = None;
        None
    }

    pub(super) fn gif_export_gate(&mut self, message: Message) -> Gate {
        if self.gif_export.is_some() {
            match message {
                Message::GifExport(action) => return Break(self.gif_export_action(action)),
                Message::Escape => return Break(self.gif_export_action(Action::Cancel)),
                _ if !super::updates::background(&message)
                    && !self.answers_save_dialog(&message) =>
                {
                    return Break(Task::none());
                }
                _ => {}
            }
        }
        Continue(message)
    }

    pub(super) fn can_export_model_animation(&self) -> bool {
        self.model_export_target().is_ok()
    }

    fn model_export_target(&self) -> Result<(Vec<u64>, usize), &'static str> {
        #[cfg(feature = "xtb")]
        let seeded = self.tab.seeded_model_job.is_some();
        #[cfg(not(feature = "xtb"))]
        let seeded = false;
        if !self.can_open_model_in_studio() || seeded || self.figure_exporting.is_some() {
            return Err("Wait for the current operation to finish.");
        }
        let (atoms, Some(index)) = self
            .selected_model()
            .ok_or("Select a 3D model to export.")?
        else {
            return Err("Select a 3D model to export.");
        };
        let model = self
            .tab
            .doc
            .models
            .get(index)
            .ok_or("Select a 3D model to export.")?;
        if model.display == reshiki::models3d::Display::TwoD {
            return Err("Show the molecule in 3D before exporting an animation.");
        }
        if self.model_stale(index) {
            return Err("Update the 3D model before exporting an animation.");
        }
        Ok((atoms, index))
    }

    fn model_export_source(&self) -> Result<Source, &'static str> {
        let (atoms, index) = self.model_export_target()?;
        let model = self
            .tab
            .doc
            .models
            .get(index)
            .ok_or("Select a 3D model to export.")?;
        let label = reshiki::molecule_names::label(&self.tab.doc, &atoms)
            .map(|label| label.text.trim().to_owned())
            .or_else(|| {
                self.export_stem()
                    .filter(|_| self.tab.doc.models.len() == 1)
            })
            .filter(|name| !name.is_empty() && name.len() <= 64);
        let style = super::models3d::name(model.style);
        let subject = match &label {
            Some(name) => format!("{name} · {style}"),
            None => format!("3D model · {style}"),
        };
        Ok(Source {
            name: label.unwrap_or_else(|| "3d-model".into()),
            subject,
            doc: self.tab.doc.clone(),
            model: index,
            motion: Motion::Model,
            mode: PlaybackMode::Loop,
            speed: 1.,
            zoom: 1.,
        })
    }

    pub(super) fn gif_export_subscription(&self) -> Subscription<Message> {
        let Some(dialog) = &self.gif_export else {
            return Subscription::none();
        };
        match (&dialog.stage, &dialog.source.motion) {
            (Stage::Rendering(..), _) => iced::time::every(Duration::from_millis(100))
                .map(|_| Message::GifExport(Action::Progress)),
            (Stage::Options, Motion::Model) => model_panel::subscription(dialog),
            _ => Subscription::none(),
        }
    }

    pub(super) fn gif_export_action(&mut self, action: Action) -> Task<Message> {
        if matches!(
            action,
            Action::OpenIrc
                | Action::OpenMode
                | Action::OpenProfile
                | Action::OpenModel
                | Action::OpenPath(_)
                | Action::OpenOrbitals
        ) {
            if self.gif_export.is_some() {
                return Task::none();
            }
            let missing = "Export needs saved frames and a matching 3D model.";
            let source = match action {
                Action::OpenIrc => self.xtb_irc_gif_source().ok_or(missing),
                Action::OpenMode => self.xtb_vibration_gif_source().ok_or(missing),
                Action::OpenProfile => self
                    .profile_export_source()
                    .ok_or("Select an energy profile to export."),
                Action::OpenPath(id) => self.placed_export_source(id),
                Action::OpenOrbitals => self.orbital_export_source(),
                Action::OpenModel => self.model_export_source(),
                _ => return Task::none(),
            };
            let source = match source {
                Ok(source) => source,
                Err(reason) => {
                    self.status = reason.into();
                    self.error = true;
                    return Task::none();
                }
            };
            self.context_menu = None;
            #[cfg(windows)]
            let mp4_available = None;
            #[cfg(target_os = "linux")]
            let mp4_available = mp4::cached_available();
            #[cfg(not(any(windows, target_os = "linux")))]
            let mp4_available = Some(cfg!(target_os = "macos"));
            let (options, format) = match &source.motion {
                Motion::Path(_) | Motion::Orbitals(_) => (
                    Options {
                        size: 720,
                        orbital: matches!(source.motion, Motion::Orbitals(_)),
                        plot: matches!(source.motion, Motion::Orbitals(_))
                            && source.path().is_some_and(PathSource::has_energy),
                        ..Options::default()
                    },
                    if mp4_available == Some(false) {
                        Format::Gif
                    } else {
                        Background::White.preferred()
                    },
                ),
                Motion::Model => (
                    Options {
                        size: 720,
                        ..Options::default()
                    },
                    Format::Gif,
                ),
                _ => (Options::default(), Format::Gif),
            };
            let id = NEXT_DIALOG.fetch_add(1, Relaxed);
            #[cfg(windows)]
            let probe = mp4_available.is_none();
            #[cfg(target_os = "linux")]
            let probe = mp4_available != Some(true);
            #[cfg(target_os = "linux")]
            let mp4_default = source.path().is_some();
            self.gif_export = Some(Dialog {
                id,
                source: Arc::new(source),
                options,
                format,
                mp4_available,
                #[cfg(target_os = "linux")]
                mp4_default,
                stage: Stage::Options,
                preview: model_panel::Preview::default(),
                waiting_for_close: false,
                error: None,
            });
            let focus = iced::widget::operation::focus(ACTION_ID);
            #[cfg(any(windows, target_os = "linux"))]
            if probe {
                let available = Task::perform(
                    async { export_thread(mp4::available).await.unwrap_or(false) },
                    move |ready| Message::GifExport(Action::Mp4Available(id, ready)),
                );
                return Task::batch([focus, available]);
            }
            return focus;
        }
        let Some(dialog) = &mut self.gif_export else {
            return Task::none();
        };
        if let Action::Model(action) = action {
            return if matches!(dialog.source.motion, Motion::Model) {
                model_panel::update(dialog, action)
            } else {
                Task::none()
            };
        }
        if matches!(dialog.source.motion, Motion::Orbitals(_))
            && matches!(dialog.stage, Stage::Options)
            && multi::edit(&action, &mut dialog.options)
        {
            return Task::none();
        }
        #[cfg(target_os = "linux")]
        if matches!(dialog.stage, Stage::Options) && dialog.source.path().is_some() {
            match &action {
                Action::Format(Format::Gif) => dialog.mp4_default = false,
                Action::Format(Format::Glb)
                    if dialog.options.background == Background::Transparent =>
                {
                    dialog.mp4_default = false;
                }
                // A background change chooses its preferred format again.
                Action::Background(background) => {
                    dialog.mp4_default = *background != Background::Transparent;
                }
                _ => {}
            }
        }
        if let (Stage::Options, Some(path)) = (&dialog.stage, dialog.source.path())
            && placed::edit(
                &action,
                &mut dialog.options,
                &mut dialog.format,
                path,
                dialog.mp4_available,
            )
        {
            return Task::none();
        }
        match action {
            #[cfg(any(
                windows,
                target_os = "linux",
                all(test, feature = "xtb", target_os = "macos")
            ))]
            Action::Mp4Available(id, ready) if id == dialog.id => {
                dialog.mp4_available = Some(ready);
                #[cfg(target_os = "linux")]
                if ready
                    && dialog.mp4_default
                    && matches!(dialog.stage, Stage::Options)
                    && dialog.format == Format::Gif
                    && dialog.options.background != Background::Transparent
                {
                    dialog.format = Format::Mp4;
                }
                if !ready && dialog.format == Format::Mp4 {
                    dialog.format = Format::Gif;
                }
            }
            Action::Cancel if matches!(dialog.stage, Stage::ConfirmReplace(_)) => {
                dialog.stage = Stage::Options;
                return iced::widget::operation::focus(ACTION_ID);
            }
            Action::Cancel => {
                if let Stage::Rendering(work, _) = &dialog.stage {
                    work.cancel();
                    return Task::none();
                }
                self.gif_export = None;
                return super::focus_drawing();
            }
            Action::Size(size) if matches!(dialog.stage, Stage::Options) => {
                let allowed: &[u16] = if matches!(dialog.source.motion, Motion::Model) {
                    &[720, 1080]
                } else {
                    &[480, 720, 1080]
                };
                if allowed.contains(&size) {
                    dialog.options.size = size;
                }
            }
            Action::Fps(fps) if matches!(dialog.stage, Stage::Options) => {
                if RATES.iter().any(|&(rate, ..)| rate == fps) {
                    dialog.options.fps = fps;
                }
            }
            Action::Format(format) if matches!(dialog.stage, Stage::Options) => {
                let allowed = if matches!(dialog.source.motion, Motion::Model) {
                    Format::model_available()
                } else {
                    Format::available()
                };
                if allowed.contains(&format) && dialog.offers(&Action::Format(format)) {
                    dialog.format = format;
                    if !format.supports_transparency() {
                        dialog.options.background = Background::White;
                    }
                }
            }
            Action::Transparent(value)
                if matches!(dialog.stage, Stage::Options)
                    && dialog.format.supports_transparency() =>
            {
                dialog.options.background = if value {
                    Background::Transparent
                } else {
                    Background::White
                };
            }
            Action::Plot(value) if matches!(dialog.stage, Stage::Options) => {
                dialog.options.plot = value && matches!(dialog.source.motion, Motion::Irc { .. });
            }
            Action::Save if matches!(dialog.stage, Stage::Options) && dialog.can_save() => {
                dialog.error = None;
                dialog.stage = Stage::Picking;
                let id = dialog.id;
                let format = dialog.format;
                let name = encode::file_name(&dialog.source.name, format.extension());
                return Task::perform(
                    async move {
                        super::files::save_path("Export animation", &name, format.extension()).await
                    },
                    move |path| Message::GifExport(Action::Picked(id, path)),
                );
            }
            Action::Picked(id, path)
                if id == dialog.id && matches!(dialog.stage, Stage::Picking) =>
            {
                let Some(path) = path else {
                    dialog.stage = Stage::Options;
                    return iced::widget::operation::focus(ACTION_ID);
                };
                if let Motion::Orbitals(panels) = &dialog.source.motion
                    && dialog.options.multi.separate
                {
                    match SeparateFiles::inspect(
                        &path,
                        panels.iter().map(|p| p.label.as_str()),
                        dialog.format.extension(),
                    ) {
                        Ok(files) if files.replacements() > 0 => {
                            dialog.stage = Stage::ConfirmReplace(files);
                            return iced::widget::operation::focus(CANCEL_ID);
                        }
                        Ok(files) => return dialog.start(ExportDestination::Separate(files)),
                        Err(reason) => {
                            dialog.stage = Stage::Options;
                            dialog.error = Some(reason);
                            return iced::widget::operation::focus(ACTION_ID);
                        }
                    }
                }
                if matches!(dialog.source.motion, Motion::Model)
                    && dialog.format == Format::PngFrames
                {
                    let count = dialog.source.sequence(dialog.options).len();
                    match SeparateFiles::frames(&path, count) {
                        Ok(files) if files.replacements() > 0 => {
                            dialog.stage = Stage::ConfirmReplace(files);
                            return iced::widget::operation::focus(CANCEL_ID);
                        }
                        Ok(files) => return dialog.start(ExportDestination::Separate(files)),
                        Err(reason) => {
                            dialog.stage = Stage::Options;
                            dialog.error = Some(reason);
                            return iced::widget::operation::focus(ACTION_ID);
                        }
                    }
                }
                return dialog.start(ExportDestination::Single(path));
            }
            Action::Replace if matches!(dialog.stage, Stage::ConfirmReplace(_)) => {
                if let Stage::ConfirmReplace(files) =
                    std::mem::replace(&mut dialog.stage, Stage::Options)
                {
                    return dialog.start(ExportDestination::Separate(files));
                }
            }
            Action::CloseTimeout(id) if id == dialog.id && dialog.waiting_for_close => {
                self.gif_export = None;
                if self.exit.closing() {
                    return self.start_autosave();
                }
            }
            Action::Finished(id, result) if id == dialog.id => {
                let Stage::Rendering(work, _) = &dialog.stage else {
                    return Task::none();
                };
                if work.state.load(Relaxed) == CANCELED || self.exit.closing() {
                    work.cancel();
                    self.gif_export = None;
                    drop(result);
                    return if self.exit.closing() {
                        self.start_autosave()
                    } else {
                        super::focus_drawing()
                    };
                }
                let multi_files = match &dialog.source.motion {
                    Motion::Orbitals(panels) if dialog.options.multi.separate => {
                        Some((panels.len(), "orbital files"))
                    }
                    Motion::Model if dialog.format == Format::PngFrames => {
                        Some((dialog.source.sequence(dialog.options).len(), "PNG frames"))
                    }
                    _ => None,
                };
                let result = result.and_then(|ready| match ready {
                    Some(file) => file.publish(),
                    None => Ok(None),
                });
                match result {
                    Ok(Some(path)) => {
                        self.status =
                            if let Some((count, noun)) = multi_files.filter(|&(n, _)| n > 1) {
                                let folder = path.parent().unwrap_or(Path::new("."));
                                format!("Saved {count} {noun} in {}", folder.display())
                            } else {
                                format!("Saved {}", path.display())
                            };
                        self.error = false;
                    }
                    Err(error) => {
                        dialog.stage = Stage::Options;
                        dialog.error = Some(error.clone());
                        self.status = format!("Could not export the animation. {error}");
                        self.error = true;
                        return iced::widget::operation::focus(ACTION_ID);
                    }
                    Ok(None) => {}
                }
                self.gif_export = None;
                return super::focus_drawing();
            }
            _ => {}
        }
        Task::none()
    }

    pub(super) fn with_gif_export<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(dialog) = &self.gif_export else {
            return no_modal(base);
        };
        let cancel = Message::GifExport(Action::Cancel);
        let format = dialog.format.title();
        let placed = dialog.source.path().is_some();
        let multi = matches!(dialog.source.motion, Motion::Orbitals(_));
        let model = matches!(dialog.source.motion, Motion::Model);
        let configuring_panels = multi && matches!(dialog.stage, Stage::Options);
        let configuring_model = model && matches!(dialog.stage, Stage::Options);
        let mut content = column![
            column![
                text("Export animation").size(16),
                text(dialog.source.subject.clone())
                    .size(12)
                    .style(muted_text),
            ]
            .spacing(2)
        ]
        .spacing(12);
        let cancel_available = match (&dialog.stage, &dialog.source.motion) {
            (Stage::Options, Motion::Orbitals(panels)) => {
                if let Some(panel) = panels.first() {
                    let settings = column![
                        multi::controls(panels, dialog),
                        placed::controls(&panel.path, dialog)
                    ]
                    .spacing(10)
                    .padding([0, 4]);
                    content = content.push(iced::widget::scrollable(settings).height(Length::Fill));
                }
                true
            }
            (Stage::Options, Motion::Path(path)) => {
                content = content.push(placed::controls(path, dialog));
                true
            }
            (Stage::Options, Motion::Model) => {
                content = content
                    .push(model_panel::controls(dialog))
                    .push(text(dialog.model_summary()).size(12).style(muted_text));
                true
            }
            (Stage::Options, _) => {
                let options = dialog.options;
                if matches!(dialog.source.motion, Motion::Irc { .. }) {
                    content = content.push(choice(
                        "Content",
                        &[
                            (
                                "gif-model",
                                "3D model only",
                                !options.plot,
                                Action::Plot(false),
                            ),
                            (
                                "gif-plot",
                                "Model + energy plot",
                                options.plot,
                                Action::Plot(true),
                            ),
                        ],
                    ));
                }
                let formats = Format::available();
                if formats.len() > 1 {
                    let choices: Vec<_> = formats
                        .iter()
                        .map(|&item| {
                            (
                                item.extension(),
                                item.title(),
                                dialog.format == item,
                                Action::Format(item),
                            )
                        })
                        .collect();
                    content = content.push(choice_if("Format", &choices, |action| {
                        dialog.offers(action)
                    }));
                }
                #[cfg(any(windows, target_os = "linux"))]
                if let Some(note) = placed::mp4_availability_note(dialog.mp4_available) {
                    content = content.push(text(note).size(12).style(muted_text));
                }
                content = content.push(size_choice(options.size));
                // MP4 has no alpha: its Background stays in place, white.
                let gif = dialog.format == Format::Gif;
                let transparent = gif && options.background == Background::Transparent;
                content = content.push(choice_if(
                    "Background",
                    &[
                        (
                            "gif-white",
                            "White",
                            !transparent,
                            Action::Transparent(false),
                        ),
                        (
                            "gif-transparent",
                            "Transparent",
                            transparent,
                            Action::Transparent(true),
                        ),
                    ],
                    |_| gif,
                ));
                if !gif {
                    content = content.push(text("White only for MP4").size(12).style(muted_text));
                }
                content = content.push(fps_choice(options.fps));
                // An MP4 carries no loop: it plays its one cycle.
                let mode = match dialog.source.mode {
                    PlaybackMode::Loop if !gif => "1 cycle".to_owned(),
                    mode => mode.to_string(),
                };
                let summary = match &dialog.source.motion {
                    Motion::Profile { motion, .. } => {
                        format!("{motion} · {mode} · {}", dialog.timing())
                    }
                    _ => format!("{mode} · {}", dialog.timing()),
                };
                content = content.push(text(summary).size(12).style(muted_text));
                true
            }
            (Stage::ConfirmReplace(files), _) => {
                let count = files.replacements();
                let noun = if count == 1 { "file" } else { "files" };
                content = content.push(text(format!("Replace {count} {noun}?")).size(14));
                true
            }
            (Stage::Picking, _) => {
                content =
                    content.push(text(format!("Choose where to save the {format}.")).size(12));
                false
            }
            (Stage::Rendering(work, total), _) => {
                let done = work.previous_frames.load(Relaxed) + work.completed.load(Relaxed);
                let state = work.state.load(Relaxed);
                content = content
                    .push(
                        text(if state == CANCELED {
                            "Canceling export…".to_owned()
                        } else if state == SAVING {
                            format!("Saving {format}…")
                        } else {
                            format!("Rendering frames · {done} / {total}")
                        })
                        .size(12),
                    )
                    .push(progress_bar(0. ..=(*total).max(1) as f32, done as f32).girth(4));
                state != CANCELED
            }
        };
        if let Some(reason) = &dialog.error {
            content = content.push(text(reason.clone()).size(12));
        }
        let cancel_button =
            reshiki::accessibility::button(CANCEL_ID, "Cancel", text("Cancel").size(12))
                .padding([6, 12])
                .style(crate::appearance::secondary)
                .on_press_maybe(cancel_available.then(|| cancel.clone()));
        let save = matches!(dialog.stage, Stage::Options).then(|| {
            reshiki::accessibility::button(ACTION_ID, "Export…", text("Export…").size(12))
                .padding([6, 12])
                .style(crate::appearance::primary)
                .on_press_maybe(
                    dialog
                        .can_save()
                        .then_some(Message::GifExport(Action::Save)),
                )
        });
        let replace = matches!(dialog.stage, Stage::ConfirmReplace(_)).then(|| {
            reshiki::accessibility::button(
                "orbital-replace",
                "Replace files",
                text("Replace").size(12),
            )
            .padding([6, 12])
            .style(crate::appearance::primary)
            .on_press(Message::GifExport(Action::Replace))
        });
        content = content.push(super::widgets::dialog_actions(
            [],
            cancel_button,
            save.or(replace),
        ));
        modal(
            base,
            content.into(),
            if placed || model { 460. } else { 420. },
            if configuring_panels || configuring_model {
                590.
            } else if placed {
                470.
            } else {
                400.
            },
            if configuring_panels || configuring_model {
                Placement::Center
            } else {
                Placement::Fit
            },
            cancel,
        )
    }
}

fn choice(
    label: &'static str,
    choices: &[(&'static str, &'static str, bool, Action)],
) -> Element<'static, Message> {
    choice_if(label, choices, |_| true)
}

fn size_choice(size: u16) -> Element<'static, Message> {
    choice(
        "Size",
        &[
            (480, "480 px", "gif-480"),
            (720, "720 px", "gif-720"),
            (1080, "1080 px", "gif-1080"),
        ]
        .map(|(n, label, id)| (id, label, n == size, Action::Size(n))),
    )
}

fn fps_choice(fps: usize) -> Element<'static, Message> {
    choice(
        "Frame rate",
        &RATES.map(|(n, id, label)| (id, label, n == fps, Action::Fps(n))),
    )
}

/// Encode rendered square frames as the chosen raster movie.
fn encode_animation(
    path: &Path,
    options: Options,
    format: Format,
    mode: PlaybackMode,
    sequence: &[usize],
    work: &Work,
    render: impl FnMut(usize, usize) -> Result<Vec<u8>, String>,
) -> Result<bool, String> {
    match format {
        Format::Gif => encode::save(path, options, mode, sequence, work, render),
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        Format::Mp4 => mp4::save(path, options, sequence, work, render),
        Format::Apng | Format::PngFrames => {
            Err("Select a 3D model animation for PNG export.".into())
        }
        Format::Glb => Err("Select a reaction-path animation for 3D export.".into()),
    }
}

fn choice_if(
    label: &'static str,
    choices: &[(&'static str, &'static str, bool, Action)],
    enabled: impl Fn(&Action) -> bool,
) -> Element<'static, Message> {
    let segments = choices.iter().map(|(id, title, active, action)| {
        super::widgets::Segment::new(
            *id,
            *title,
            *active,
            enabled(action).then(|| Message::GifExport(action.clone())),
        )
    });
    row![
        text(label).size(12).width(90),
        super::widgets::segmented(segments, super::widgets::Fit::Compact)
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .into()
}

fn render(
    source: &Source,
    options: Options,
    format: Format,
    sequence: &[usize],
    work: &Work,
    path: &Path,
) -> Result<bool, String> {
    if work.state.load(Relaxed) == CANCELED {
        return Ok(false);
    }
    let model_renderer = || {
        AnimationRenderer::new(
            &source.doc,
            source.model,
            u32::from(options.size),
            options.background == Background::Transparent,
        )
    };
    match &source.motion {
        Motion::Orbitals(panels) => {
            multi::render(panels, source, options, format, sequence, work, path)
        }
        Motion::Path(path_source) => {
            placed::render(path_source, source, options, format, sequence, work, path)
        }
        Motion::Model => {
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            let options = if format == Format::Mp4 {
                Options {
                    background: Background::White,
                    ..options
                }
            } else {
                options
            };
            let mut renderer = model::Renderer::new(source, options)?;
            let paint = |_, sample_index| renderer.frame(sample_index);
            let mode = if options.model.looped {
                PlaybackMode::Loop
            } else {
                PlaybackMode::Once
            };
            match format {
                Format::Apng => stills::apng(path, options, sequence, work, paint),
                Format::Gif => encode::save(path, options, mode, sequence, work, paint),
                #[cfg(any(target_os = "macos", target_os = "linux", windows))]
                Format::Mp4 => mp4::save(path, options, sequence, work, paint),
                Format::PngFrames => {
                    Err("PNG frames must be saved as separate numbered files.".into())
                }
                Format::Glb => Err("Select a reaction-path animation for 3D export.".into()),
            }
        }
        Motion::Profile {
            id,
            timeline,
            highlight,
            ..
        } => {
            let mut renderer = FrameRenderer::new(
                &source.doc,
                *id,
                options.size,
                options.background == Background::Transparent,
            )?;
            let render = |_, index| {
                let frame = timeline
                    .frame(index)
                    .ok_or("Missing energy profile frame")?;
                let geometry = timeline.geometry(frame);
                renderer.render(frame.state, frame.sample(), geometry.as_ref(), *highlight)
            };
            encode_animation(path, options, format, source.mode, sequence, work, render)
        }
        Motion::Mode(frames) => {
            let mut renderer = model_renderer()?;
            renderer.fit(frames, source.zoom)?;
            encode_animation(
                path,
                options,
                format,
                source.mode,
                sequence,
                work,
                |_, index| {
                    let positions = frames.get(index).ok_or("Missing normal-mode frame")?;
                    renderer.render(positions, None)
                },
            )
        }
        Motion::Irc {
            trajectory,
            samples,
            unit,
            ..
        } => {
            let width = trajectory.numbers.len() * 3;
            if width == 0 || trajectory.positions_angstrom.len() != width * samples.len() {
                return Err("The IRC geometries are incomplete.".into());
            }
            let geometries: Vec<_> = trajectory.positions_angstrom.chunks_exact(width).collect();
            let frames: Vec<Vec<[f32; 3]>> = geometries
                .iter()
                .map(|xyz| {
                    xyz.as_chunks::<3>()
                        .0
                        .iter()
                        .map(|p| p.map(|x| x as f32))
                        .collect()
                })
                .collect();
            let mut renderer = model_renderer()?;
            let first = geometries.first().ok_or("The animation has no frames")?;
            renderer.set_irc_topology(&trajectory.numbers, first)?;
            renderer.fit(&frames, source.zoom)?;
            let points: Vec<_> = samples
                .iter()
                .map(|sample| [sample.s, unit.convert_kcal(sample.energy_kcal)])
                .collect();
            let y_label = format!("ΔE ({})", unit.label());
            encode_animation(
                path,
                options,
                format,
                source.mode,
                sequence,
                work,
                |frame, index| {
                    let geometry = geometries.get(index).ok_or("Missing IRC geometry")?;
                    let positions = frames.get(index).ok_or("Missing IRC frame")?;
                    renderer.set_irc_topology(&trajectory.numbers, geometry)?;
                    let sample = samples.get(index).ok_or("Missing IRC energy")?;
                    let readout = sample.readout(*unit, frame, sequence.len());
                    let plot = if options.plot {
                        Some(AnimationPlot {
                            points: &points,
                            marker: *points.get(index).ok_or("Missing IRC point")?,
                            x_label: "s (amu½·bohr)",
                            y_label: &y_label,
                            readout: &readout,
                            direction: sample.direction(),
                        })
                    } else {
                        None
                    };
                    renderer.render(positions, plot.as_ref())
                },
            )
        }
    }
}

#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod profile_tests;

#[cfg(all(test, feature = "xtb"))]
mod placed_tests;

#[cfg(all(test, feature = "xtb"))]
mod multi_tests;
#[cfg(all(test, feature = "xtb"))]
mod orbital_raster_tests;
