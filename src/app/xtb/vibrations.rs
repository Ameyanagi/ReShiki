//! The Vibrations tab: the mode list, the selected mode animated on the 3D
//! model (with displacement arrows), the IR spectrum, thermochemistry at
//! another temperature and pressure, and "Push along mode and re-optimize".
//!
//! Normal modes are not saved (light results); a reopened result
//! recomputes them with the stored settings when the tab opens.
use super::palette::{Shown, StatusKind};
use super::results::View;
#[cfg(not(target_arch = "wasm32"))]
use super::state::FailureDetails;
use super::{Request, Start, is, state};
use crate::app::animation::PlaybackSpeed;
use crate::app::figure_export::{Kind, Prepared};
use crate::app::shortcuts::undo_key;
use crate::app::{App, Message};
use iced::Task;
use reshiki::document::{Document, Point};
use reshiki::graphics::{Graphic, IrFigure, Journal, YAxis};
use reshiki::qcdata::vibrational::{self, BandShape};
use reshiki::qcdata::{CalcResult, Frame, Settings, Thermo};
use reshiki::science::Stored;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::{Arc, Weak};
use std::time::Duration;

pub(crate) mod figure;
mod mode_list;
mod motion;
mod view;
pub(crate) use view::{FWHM_SLIDER, band_shape};

use mode_list::Sort;

/// Frames in one period; a period lasts one second at speed 1×.
const FRAMES: usize = 24;
const TICK: Duration = Duration::from_millis(40);
/// "Push along mode": the atom that moves most moves this far (Å).
pub(crate) const PUSH_ANGSTROM: f64 = 0.3;
/// Frames written by "Export mode as XYZ movie".
const MOVIE_FRAMES: usize = 20;
/// Arrows are this many times the animation amplitude, so they read at a glance.
pub(in crate::app::xtb) const ARROW_SCALE: f32 = 2.5;
/// Recomputed frequencies further than this from the saved ones (cm⁻¹) are reported.
const DRIFT_CM1: f64 = 0.5;
const MAX_DRIFT_CM1: f64 = 2.;
const GIBBS_TOLERANCE_HARTREE: f64 = 1e-6;
/// Pascal per standard atmosphere.
const PA_PER_ATM: f64 = 101_325.;

#[derive(Clone, Debug)]
pub(crate) enum Action {
    /// Open the shown transition state's significant imaginary mode and play.
    AnimateImaginary,
    Mode(usize),
    Sort(Sort),
    Play(bool),
    /// Show phase `k` of the period, paused.
    Seek(usize),
    Amplitude(f32),
    Speed(PlaybackSpeed),
    Arrows(bool),
    /// Add the shown arrows to the drawing, as one Undo step.
    PlaceArrows,
    /// Open or close Spectrum settings.
    SpectrumSettings,
    Y(YAxis),
    From(String),
    To(String),
    Shape(BandShape),
    Fwhm(f32),
    Scale(String),
    PlaceSpectrum,
    ExportSpectrum(&'static str),
    CopyCaption,
    CaptionCopied(u64, Result<(), String>),
    Thermo,
    Temperature(String),
    Pressure(String),
    Tick,
    ExportXyz,
    Push,
    #[cfg(not(target_arch = "wasm32"))]
    Recomputed(u64, u64, Result<Arc<super::run::Report>, state::Failure>),
}

/// One document's tab settings and animation.
pub(crate) struct State {
    pub mode: usize,
    pub playing: bool,
    sort: Sort,
    opened: Option<(u64, Weak<CalcResult>)>,
    /// Last choices for other attached results, without keeping them alive.
    selections: Vec<Selection>,
    /// Largest atomic excursion of the animation, Å.
    pub amplitude: f32,
    pub speed: PlaybackSpeed,
    pub arrows: bool,
    pub spectrum_settings: bool,
    pub y: YAxis,
    pub from: String,
    pub to: String,
    /// `to` still follows the shown result: 400 cm⁻¹, or lower to reach its
    /// strongest mode. Typing a value keeps it.
    auto_to: bool,
    pub shape: BandShape,
    pub fwhm: f32,
    pub scale: String,
    pub thermo: bool,
    pub temperature: String,
    /// Atmospheres, as typed.
    pub pressure: String,
    spectrum: RefCell<Option<(view::SpectrumKey, Arc<view::SpectrumData>)>>,
    motion: RefCell<Vec<MotionNames>>,
    rows: RefCell<Option<mode_list::Rows>>,
    animation: Option<Animation>,
    /// Normal modes recomputed for results the file kept light.
    modes: Vec<(Weak<CalcResult>, Arc<Vec<f64>>)>,
    recompute: Option<Recompute>,
    recompute_serial: u64,
    /// Why modes could not be recomputed, for the result it was tried on.
    pub(super) problem: Option<(Weak<CalcResult>, String)>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            mode: 0,
            playing: false,
            sort: Sort::default(),
            opened: None,
            selections: Vec::new(),
            amplitude: 0.3,
            speed: PlaybackSpeed::Normal,
            arrows: false,
            spectrum_settings: false,
            y: YAxis::Transmittance,
            from: "4000".into(),
            to: "400".into(),
            auto_to: true,
            shape: BandShape::Lorentzian,
            fwhm: 20.,
            scale: "1.000".into(),
            thermo: false,
            temperature: "298.15".into(),
            pressure: "1".into(),
            spectrum: RefCell::new(None),
            motion: RefCell::new(Vec::new()),
            rows: RefCell::new(None),
            animation: None,
            modes: Vec::new(),
            recompute: None,
            recompute_serial: 0,
            problem: None,
        }
    }
}

struct MotionNames {
    result: Weak<CalcResult>,
    names: Arc<[String]>,
}

struct Selection {
    attachment: u64,
    result: Weak<CalcResult>,
    mode: usize,
    playing: bool,
}

struct Recompute {
    serial: u64,
    epoch: u64,
    result: Weak<CalcResult>,
    #[cfg(not(target_arch = "wasm32"))]
    cancel: reshiki_xtb_worker::client::Cancel,
    _handle: Option<iced::task::Handle>,
}

impl Drop for Recompute {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.cancel.cancel();
    }
}

/// What the frames show; any change builds them again.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    mode: usize,
    amplitude: f32,
    arrows: bool,
    revision: (u64, u64),
}

/// One preview document; each frame swaps in the model (and its arrows), so
/// a large drawing is copied once, not once per frame.
struct Animation {
    attachment: u64,
    result: Weak<CalcResult>,
    key: Key,
    doc: Document,
    /// The animated model in `doc`, and how many graphics `doc` has without arrows.
    model: usize,
    graphics: usize,
    /// The model and arrows at each phase of one period. The shown phase's
    /// are in `doc`; its slot here holds what `doc` had before.
    frames: Vec<(reshiki::models3d::Model3d, Vec<Graphic>)>,
    shown: usize,
    /// Position in the period, 0 to 1.
    phase: f32,
}

impl Animation {
    fn is_for(&self, stored: &Stored) -> bool {
        self.attachment == stored.attachment && is(&self.result, &stored.result)
    }

    /// Put the frame for the current phase into the preview document: the
    /// shown phase goes back to its slot and the next takes its place, moved,
    /// not copied.
    fn show(&mut self) {
        let index = ((self.phase * self.frames.len() as f32) as usize)
            .min(self.frames.len().saturating_sub(1));
        if index == self.shown || index >= self.frames.len() {
            return;
        }
        let Some(slot) = self.doc.models.get_mut(self.model) else {
            return;
        };
        for k in [self.shown, index] {
            if let Some((model, arrows)) = self.frames.get_mut(k) {
                std::mem::swap(slot, model);
                // The arrows trade places too; each list keeps its buffer.
                let old = self.doc.graphics.len() - self.graphics;
                self.doc.graphics.append(arrows);
                arrows.extend(self.doc.graphics.drain(self.graphics..self.graphics + old));
            }
        }
        self.shown = index;
    }

    /// Phase `k`'s model, wherever it is now.
    fn frame(&self, k: usize) -> Option<&reshiki::models3d::Model3d> {
        if k == self.shown {
            self.doc.models.get(self.model)
        } else {
            self.frames.get(k).map(|(model, _)| model)
        }
    }
}

impl State {
    /// The typed scale factor, if it is a sensible one.
    pub(super) fn scale(&self) -> Option<f64> {
        typed(&self.scale).filter(|s| (0.5..=1.5).contains(s))
    }

    pub(super) fn range(&self) -> Option<(f64, f64)> {
        let (from, to) = (typed(&self.from)?, typed(&self.to)?);
        IrFigure::valid_range(from, to).then_some((from, to))
    }

    /// Temperature (K) and pressure (Pa) as typed, if valid.
    pub(super) fn conditions(&self) -> Option<(f64, f64)> {
        let kelvin = typed(&self.temperature).filter(|t| (1.0..=10_000.).contains(t))?;
        let atm = typed(&self.pressure).filter(|p| (1e-6..=10_000.).contains(p))?;
        Some((kelvin, atm * PA_PER_ATM))
    }

    pub(super) fn recomputing(&self, result: &Arc<CalcResult>) -> bool {
        self.recompute
            .as_ref()
            .is_some_and(|r| is(&r.result, result))
    }
}

/// A range end that shows `frequency`, on the clean 50 cm⁻¹ step below it
/// (`below`) or above it.
pub(super) fn range_end(frequency: f64, below: bool) -> String {
    let steps = frequency / 50.;
    let end = if below { steps.floor() } else { steps.ceil() } * 50.;
    format!("{:.0}", end.clamp(0., 10_000.))
}

fn typed(text: &str) -> Option<f64> {
    text.trim()
        .replace('−', "-")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn spectrum_method(result: &CalcResult) -> &str {
    result
        .provenance
        .method
        .as_deref()
        .map(super::results::method_without_optimizer)
        .unwrap_or(match &result.settings {
            Settings::Xtb(settings) => settings.method.label(),
            Settings::Imported { .. } => "xTB",
        })
}

/// The selected mode's vector, if the modes are known.
fn vector<'a>(modes: &'a [f64], frame: &Frame, mode: usize) -> Option<&'a [f64]> {
    let width = frame.numbers.len() * 3;
    modes.get(mode * width..(mode + 1) * width)
}

/// Use the rotor type that reproduces the saved Gibbs correction before
/// changing temperature or pressure.
pub(super) fn thermo_at(
    result: &CalcResult,
    frame: &Frame,
    temperature_k: f64,
    pressure_pa: f64,
) -> Option<Thermo> {
    let vibrations = result.vibrations.as_ref()?;
    let saved = result.thermo.as_ref()?;
    // A non-positive rotor cutoff means harmonic-only entropy, which the
    // local formula does not model: such results keep their saved conditions.
    if saved.symmetry_number == 0
        || saved.rotor_cutoff_cm1 <= 0.
        || vibrations.masses_amu.len() != frame.numbers.len()
    {
        return None;
    }
    let mut input = vibrational::ThermoInput {
        frequencies_cm1: &vibrations.frequencies_cm1,
        masses_amu: &vibrations.masses_amu,
        positions_angstrom: &frame.positions_angstrom,
        linear: None,
        symmetry_number: saved.symmetry_number,
        temperature_k: saved.temperature_k,
        pressure_pa: saved.pressure_pa,
        frequency_scale: saved.frequency_scale,
        rotor_cutoff_cm1: saved.rotor_cutoff_cm1,
        imaginary_cutoff_cm1: saved.imaginary_cutoff_cm1,
    };
    let reproduces = |input: &vibrational::ThermoInput<'_>| {
        let thermo = vibrational::thermochemistry(input);
        // Every saved quantity, not G alone: a wrong rotor type can match G
        // by cancellation at an unusual temperature.
        thermo_is_finite(&thermo)
            && [
                (
                    thermo.gibbs_correction_hartree,
                    saved.gibbs_correction_hartree,
                ),
                (
                    thermo.enthalpy_correction_hartree,
                    saved.enthalpy_correction_hartree,
                ),
                (
                    thermo.zero_point_energy_hartree,
                    saved.zero_point_energy_hartree,
                ),
                (
                    thermo.temperature_k * thermo.entropy_hartree_per_k,
                    saved.temperature_k * saved.entropy_hartree_per_k,
                ),
            ]
            .iter()
            .all(|(ours, theirs)| (ours - theirs).abs() <= GIBBS_TOLERANCE_HARTREE)
    };
    if !reproduces(&input) {
        input.linear = Some(!input.is_linear());
        if !reproduces(&input) {
            return None;
        }
    }
    input.temperature_k = temperature_k;
    input.pressure_pa = pressure_pa;
    let mut thermo = vibrational::thermochemistry(&input);
    thermo.point_group = saved.point_group.clone();
    thermo_is_finite(&thermo).then_some(thermo)
}

fn thermo_is_finite(thermo: &Thermo) -> bool {
    [
        thermo.temperature_k,
        thermo.pressure_pa,
        thermo.zero_point_energy_hartree,
        thermo.enthalpy_correction_hartree,
        thermo.entropy_hartree_per_k,
        thermo.gibbs_correction_hartree,
        thermo.frequency_scale,
        thermo.rotor_cutoff_cm1,
        thermo.imaginary_cutoff_cm1,
    ]
    .into_iter()
    .chain(thermo.heat_capacity_hartree_per_k)
    .all(f64::is_finite)
}

impl App {
    fn xtb_mode(&self, count: usize) -> usize {
        self.tab.xtb.vibrations.mode.min(count.saturating_sub(1))
    }

    fn xtb_model_at_result(&self, shown: &Shown<'_>) -> bool {
        super::model_shows(&self.tab.doc, shown.atoms, &shown.frame.positions_angstrom)
    }

    /// A TS remains attached to its starting model. Its saddle animates in a
    /// preview, so the accepted model may still show that saved input geometry.
    fn xtb_vibration_model_matches(&self, shown: &Shown<'_>) -> bool {
        self.xtb_model_at_result(shown)
            || super::ts::is_ts(&shown.stored.result)
                && super::model_shows(&self.tab.doc, shown.atoms, &shown.input.positions_angstrom)
    }

    /// The normal modes of `result`: stored, or recomputed this session.
    pub(super) fn xtb_modes<'a>(&'a self, result: &'a Arc<CalcResult>) -> Option<&'a [f64]> {
        let vibrations = result.vibrations.as_ref()?;
        if !vibrations.modes.is_empty() {
            return Some(&vibrations.modes);
        }
        self.tab
            .xtb
            .vibrations
            .modes
            .iter()
            .find(|(weak, _)| is(weak, result))
            .map(|(_, modes)| modes.as_slice())
    }

    /// Stored or recomputed mode vectors stay with their result for the session.
    fn xtb_motion_names(&self, shown: &Shown<'_>) -> Option<Arc<[String]>> {
        let result = &shown.stored.result;
        let modes = self.xtb_modes(result)?;
        let mut cache = self.tab.xtb.vibrations.motion.borrow_mut();
        if let Some(entry) = cache.iter().find(|entry| is(&entry.result, result)) {
            return Some(Arc::clone(&entry.names));
        }
        let names: Arc<[String]> = motion::describe(shown.frame, &result.bond_orders, modes).into();
        cache.retain(|entry| entry.result.strong_count() > 0);
        cache.push(MotionNames {
            result: Arc::downgrade(result),
            names: Arc::clone(&names),
        });
        Some(names)
    }

    /// The document showing the current animation frame, while it belongs
    /// to this document state.
    pub(super) fn xtb_vibration_preview(&self) -> Option<&Document> {
        Some(&self.xtb_current_animation()?.doc)
    }

    fn xtb_current_animation(&self) -> Option<&Animation> {
        self.tab
            .xtb
            .vibrations
            .animation
            .as_ref()
            .filter(|animation| {
                animation.key.revision == (self.tab.file_epoch, self.tab.revision)
                    && self
                        .xtb_vibration_entry()
                        .is_some_and(|stored| animation.is_for(stored))
            })
    }

    /// The shown result's selected mode can move the 3D model: Play, Export's
    /// "Export animation…" and the export itself all ask this.
    pub(in crate::app::xtb) fn xtb_vibrations_animatable(&self, shown: &Shown<'_>) -> bool {
        self.tab.xtb.run.is_none()
            && self.xtb_step_preview().is_none()
            && !shown.stale
            && self.xtb_modes(&shown.stored.result).is_some()
            && self.xtb_vibration_model_matches(shown)
    }

    /// The selected mode's frames, made for the export, so it opens from any
    /// tab: the Vibrations tab need not be in view.
    #[cfg(not(target_arch = "wasm32"))]
    pub(in crate::app) fn xtb_vibration_gif_source(
        &self,
    ) -> Option<crate::app::gif_export::Source> {
        use crate::app::gif_export::{Motion, Source};
        let shown = self
            .xtb_shown()
            .filter(|shown| self.xtb_vibrations_animatable(shown))?;
        let result = &shown.stored.result;
        let count = result.vibrations.as_ref()?.frequencies_cm1.len();
        let settings = &self.tab.xtb.vibrations;
        let key = Key {
            mode: self.xtb_mode(count),
            amplitude: settings.amplitude,
            arrows: settings.arrows,
            revision: (self.tab.file_epoch, self.tab.revision),
        };
        let animation = self.xtb_mode_frames(&shown, key, 0., None)?;
        let atoms: Vec<_> = shown.atoms.iter().flatten().copied().collect();
        let name = reshiki::molecule_names::label(&self.tab.doc, &atoms)
            .map(|label| label.text.clone())
            .or_else(|| self.xtb_existing_molecule_name(&atoms).map(str::to_owned))
            .or_else(|| {
                self.export_stem()
                    .filter(|_| self.tab.doc.models.len() == 1)
            })
            .filter(|name| !name.trim().is_empty() && name.len() <= 64)
            .unwrap_or_else(|| state::formula(&shown.frame.numbers));
        let frames = (0..animation.frames.len())
            .filter_map(|k| animation.frame(k))
            .map(|model| {
                model
                    .atoms
                    .iter()
                    .map(|atom| atom.xyz)
                    .chain(model.hydrogens.iter().map(|atom| atom.xyz))
                    .collect()
            })
            .collect();
        let frequency = *result.vibrations.as_ref()?.frequencies_cm1.get(key.mode)?;
        let frequency = if frequency < 0. {
            format!("{:.0}i cm⁻¹", -frequency)
        } else {
            format!("{frequency:.0} cm⁻¹")
        };
        let mut doc = animation.doc;
        let view = self.xtb_vibration_export_view(shown.stored.row);
        if let Some(view) = view {
            view.apply_to(doc.models.get_mut(animation.model)?);
        }
        Some(Source {
            zoom: view.map_or(1., |v| v.zoom),
            subject: format!("{name} · Mode {} ({frequency})", key.mode + 1),
            name: format!("{name}-mode-{}", animation.key.mode + 1),
            doc,
            model: animation.model,
            motion: Motion::Mode(frames),
            mode: crate::app::animation::PlaybackMode::Loop,
            speed: self.tab.xtb.vibrations.speed.factor(),
        })
    }

    pub(in crate::app) fn xtb_vibration_entry(&self) -> Option<&Stored> {
        if !self.xtb_vibrations_visible() || self.tab.xtb.run.is_some() {
            return None;
        }
        let (_, stored) = self.xtb_shown_entry()?;
        stored.result.vibrations.is_some().then_some(stored)
    }

    /// Ticks while a mode animates or a reaction search displays elapsed time.
    pub(in crate::app) fn xtb_subscription(&self) -> iced::Subscription<Message> {
        // The browser's worker sends no ticks: the elapsed time goes on here.
        #[cfg(target_arch = "wasm32")]
        if let Some(run) = &self.tab.xtb.run
            && run.launch.is_some()
        {
            return iced::time::every(Duration::from_millis(250))
                .with(run.serial)
                .map(|(serial, _)| {
                    Message::Xtb(super::Action::Event(serial, super::run::Event::Tick))
                });
        }
        if self.xtb_vibrations_ticking() {
            iced::time::every(TICK).map(|_| Message::Xtb(super::Action::Vibrations(Action::Tick)))
        } else if self.xtb_irc_playing() {
            let seconds =
                crate::app::animation::PATH_FRAME_SECONDS / self.appearance.playback_speed.factor();
            iced::time::every(Duration::from_secs_f32(seconds))
                .map(|_| Message::Xtb(super::Action::Ts(super::ts::Action::IrcTick)))
        } else if self.xtb_live_ts().is_some() {
            iced::time::every(std::time::Duration::from_millis(100))
                .map(|_| Message::Xtb(super::Action::Ts(super::ts::Action::Tick)))
        } else {
            iced::Subscription::none()
        }
    }

    /// A playing mode ticks while it moves on the canvas.
    pub(in crate::app) fn xtb_vibrations_ticking(&self) -> bool {
        self.tab.xtb.vibrations.playing && self.xtb_vibration_preview().is_some()
    }

    pub(in crate::app) fn xtb_vibrations_visible(&self) -> bool {
        let palette = &self.tab.xtb.palette;
        self.tabs.temporary_depth == 0
            && palette.view == View::Vibrations
            && self.xtb_palette_body_visible()
            // Edit setup takes the inspector's Results' place.
            && !(self.xtb.dock.inspector && self.xtb_editing_setup())
            && self.xtb_failed().is_none()
    }

    fn xtb_vibrations_live(&self) -> Option<Shown<'_>> {
        if !self.xtb_vibrations_visible()
            || self.tab.xtb.run.is_some()
            || self.xtb_step_preview().is_some()
        {
            return None;
        }
        self.xtb_shown().filter(|shown| {
            shown.stored.result.vibrations.is_some()
                && !shown.stale
                && self.xtb_vibration_model_matches(shown)
        })
    }

    pub(in crate::app) fn xtb_vibrations_leave(&mut self) {
        let settings = &mut self.tab.xtb.vibrations;
        settings.animation = None;
        settings.recompute = None;
    }

    /// The phase the playing vibration is at, as an index into its phases.
    pub(super) fn xtb_vibration_phase(&self) -> usize {
        self.xtb_current_animation().map_or(0, |a| {
            ((a.phase * a.frames.len() as f32) as usize).min(a.frames.len().saturating_sub(1))
        })
    }

    /// The inspector box's phases of the shown mode, when they must be made
    /// again: for another result row, mode or amplitude (`None` keeps them).
    /// Bonds stay the equilibrium's, so none blink in and out as atoms move.
    fn xtb_vibration_box_for(
        &self,
        shown: &Shown<'_>,
    ) -> Option<Option<super::ts::irc::viewer::Vibration>> {
        // Only the inspector draws a second model. The bottom dock uses the canvas.
        let previous = self.tab.xtb.palette.irc_viewer.vibration();
        if !self.xtb.dock.inspector {
            return previous.map(|_| None);
        }
        let result = &shown.stored.result;
        let count = result
            .vibrations
            .as_ref()
            .map_or(0, |v| v.frequencies_cm1.len());
        let made_for = (
            shown.stored.attachment,
            self.xtb_mode(count),
            self.tab.xtb.vibrations.amplitude,
        );
        if previous.is_some_and(|v| v.made_for == made_for && is(&v.result, result)) {
            return None;
        }
        Some((|| {
            let vector: Arc<[f64]> = self
                .xtb_modes(result)
                .and_then(|modes| vector(modes, shown.frame, made_for.1))?
                .into();
            let equilibrium = super::ts::path_animation::geometry(Frame::clone(shown.frame))?;
            let positions: Arc<[Vec<[f64; 3]>]> = vibrational::mode_frames(
                &shown.frame.positions_angstrom,
                &vector,
                f64::from(made_for.2),
                FRAMES,
            )
            .into();
            let geometries = positions
                .iter()
                .map(|positions| {
                    let mut phase = equilibrium.clone();
                    phase.frame.positions_angstrom.clone_from(positions);
                    phase
                })
                .collect();
            let model = shown.atoms.iter().flatten().next().and_then(|atom| {
                self.tab
                    .doc
                    .models
                    .iter()
                    .find(|m| m.linked_atoms.contains(atom))
            });
            super::ts::irc::viewer::Vibration::new(
                result,
                made_for,
                shown.stored.row,
                geometries,
                positions,
                vector,
                |key| self.tab.xtb.palette.irc_viewer.opening(key),
                model,
            )
        })())
    }

    /// The inspector's box as the Vibrations tab shows it: the playing phase of
    /// the selected mode, with its arrows when they are on.
    pub(super) fn xtb_vibration_box_viewer(&self) -> Option<super::ts::irc::viewer::Viewer> {
        let settings = &self.tab.xtb.vibrations;
        let vibrations = self.xtb_vibration_entry()?.result.vibrations.as_ref()?;
        let mode = self.xtb_mode(vibrations.frequencies_cm1.len());
        let frequency = *vibrations.frequencies_cm1.get(mode)?;
        self.xtb_vibration_viewer(
            self.xtb_vibration_phase(),
            format!("Mode {} · {}", mode + 1, view::wavenumber(frequency)),
            settings.arrows.then_some(settings.amplitude),
            settings.playing,
        )
    }

    /// Build the animation frames for what the tab now shows, or drop them.
    pub(super) fn xtb_vibrations_sync(&mut self) {
        let revision = (self.tab.file_epoch, self.tab.revision);
        let settings = &self.tab.xtb.vibrations;
        let Some(shown) = self.xtb_vibrations_live() else {
            self.tab.xtb.palette.irc_viewer.set_vibration(None);
            self.xtb_vibrations_leave();
            return;
        };
        let rebuilt = self.xtb_vibration_box_for(&shown);
        let result = &shown.stored.result;
        let count = result
            .vibrations
            .as_ref()
            .map_or(0, |v| v.frequencies_cm1.len());
        let key = Key {
            mode: self.xtb_mode(count),
            amplitude: settings.amplitude,
            arrows: settings.arrows,
            revision,
        };
        let previous = settings
            .animation
            .as_ref()
            .filter(|a| a.is_for(shown.stored));
        if previous.is_some_and(|a| a.key == key) {
            if let Some(rebuilt) = rebuilt {
                self.tab.xtb.palette.irc_viewer.set_vibration(rebuilt);
            }
            return;
        }
        let phase = previous.map_or(0., |a| a.phase);
        let inspector = match &rebuilt {
            Some(next) => next.as_ref(),
            None => self.tab.xtb.palette.irc_viewer.vibration(),
        };
        let mut animation = self.xtb_mode_frames(&shown, key, phase, inspector);
        if let Some(animation) = &mut animation {
            animation.show();
        }
        if let Some(rebuilt) = rebuilt {
            self.tab.xtb.palette.irc_viewer.set_vibration(rebuilt);
        }
        self.tab.xtb.vibrations.animation = animation;
    }

    /// One period of `mode` on the model, with arrows if asked. The model
    /// keeps its drawn size as atoms move (its frame follows its reach).
    fn xtb_mode_frames(
        &self,
        shown: &Shown<'_>,
        key: Key,
        phase: f32,
        inspector: Option<&super::ts::irc::viewer::Vibration>,
    ) -> Option<Animation> {
        let atom = *shown.atoms.iter().flatten().next()?;
        let mode = vector(self.xtb_modes(&shown.stored.result)?, shown.frame, key.mode)?;
        let equilibrium = &shown.frame.positions_angstrom;
        // Both projections show the same period. Export and the bottom dock
        // can also build the canvas without a visible inspector.
        let generated;
        let positions = if let Some(inspector) = inspector {
            inspector.positions.as_ref()
        } else {
            generated =
                vibrational::mode_frames(equilibrium, mode, f64::from(key.amplitude), FRAMES);
            &generated
        };
        let mut doc = super::preview(&self.tab.doc, atom, equilibrium)?;
        let index = doc
            .models
            .iter()
            .position(|m| m.linked_atoms.contains(&atom))?;
        let mut rest = doc.models.get(index)?.clone();
        let (size, reach) = (rest.size, rest.reach(&doc).max(1e-3));
        let mut models = Vec::with_capacity(positions.len());
        for positions in positions {
            let mut model = rest.clone();
            if !model.set_frame_positions(positions) {
                return None;
            }
            model.size = size * model.reach(&doc) / reach;
            models.push(model);
        }

        let row = if let Some(arrow) = shown.arrow {
            // Reserve the widest phase, keeping a single drawing scale as
            // the animated geometry expands and contracts.
            let envelope = models
                .iter()
                .map(|model| model.size)
                .fold(rest.size, f32::max);
            doc.models.get_mut(index)?.size = envelope;
            super::ts::show_path_model(&self.tab.doc, &mut doc, index, arrow);
            rest = doc.models.get(index)?.clone();
            let (lo, _) = reshiki::models3d::frame(&doc, &rest)?;
            Some((lo.y, rest.size / envelope))
        } else {
            None
        };

        let mut frames = Vec::with_capacity(positions.len());
        for (mut model, positions) in models.into_iter().zip(positions) {
            if let Some((top, scale)) = row {
                model.display = rest.display;
                model.offset = rest.offset;
                model.size *= scale;
                let (lo, _) = reshiki::models3d::frame(&doc, &model)?;
                model.offset.y += top - lo.y;
            }
            let arrows = if key.arrows {
                arrows(
                    &doc,
                    &model,
                    positions,
                    mode,
                    key.amplitude,
                    ArrowFit::Drawing,
                )?
            } else {
                vec![]
            };
            frames.push((model, arrows));
        }
        Some(Animation {
            attachment: shown.stored.attachment,
            result: Arc::downgrade(&shown.stored.result),
            key,
            graphics: doc.graphics.len(),
            doc,
            model: index,
            frames,
            // Nothing shown yet: `show` puts in the frame for `phase`.
            shown: usize::MAX,
            phase,
        })
    }

    pub(in crate::app) fn xtb_vibrations_action(&mut self, action: Action) -> Task<Message> {
        let reveal = matches!(action, Action::Mode(_) | Action::Sort(_));
        let settings = &mut self.tab.xtb.vibrations;
        match action {
            Action::AnimateImaginary => {
                let Some(result) = self.xtb_shown().map(|shown| shown.stored.result.clone()) else {
                    return Task::none();
                };
                return self.xtb_ts_animate(result);
            }
            Action::Mode(mode) => settings.mode = mode,
            Action::Sort(sort) => settings.sort = sort,
            Action::Play(on) => settings.playing = on,
            Action::Seek(k) => {
                settings.playing = false;
                if let Some(animation) = &mut settings.animation {
                    animation.phase = k as f32 / animation.frames.len().max(1) as f32;
                    animation.show();
                }
            }
            Action::SpectrumSettings => settings.spectrum_settings = !settings.spectrum_settings,
            Action::Amplitude(value) => settings.amplitude = value,
            Action::Speed(value) => settings.speed = value,
            Action::Arrows(on) => settings.arrows = on,
            Action::PlaceArrows => {
                self.xtb_place_arrows();
                self.xtb_vibrations_sync();
                return Task::none();
            }
            Action::Shape(shape) => settings.shape = shape,
            Action::Y(y) => settings.y = y,
            Action::From(value) => settings.from = value,
            Action::To(value) => {
                settings.to = value;
                settings.auto_to = false;
            }
            Action::Fwhm(value) => settings.fwhm = value,
            Action::Scale(value) => settings.scale = value,
            Action::PlaceSpectrum => {
                self.xtb_place_spectrum();
                self.xtb_vibrations_sync();
                return Task::none();
            }
            Action::ExportSpectrum(format) => {
                return self
                    .xtb_prepare_spectrum(format)
                    .map(|result| match result {
                        Ok(export) => Message::ExportReady(export),
                        Err(error) => Message::Xtb(super::Action::Palette(
                            super::palette::Action::IrExported(Err(error)),
                        )),
                    });
            }
            Action::CopyCaption => {
                #[cfg(not(target_arch = "wasm32"))]
                let write = reshiki::clipboard::write_text;
                #[cfg(target_arch = "wasm32")]
                let write = crate::web::write_text;
                return self.xtb_copy_caption_with(write);
            }
            Action::CaptionCopied(epoch, result) => {
                self.copy_as_busy = false;
                if self.tab.file_epoch == epoch && self.tab.xtb.palette.open {
                    let error = result.is_err();
                    let text = result.map_or_else(
                        |error| format!("Could not copy the IR caption\n{error}"),
                        |()| "Copied the IR caption".into(),
                    );
                    self.xtb_set_palette_status(StatusKind::Palette, text, error);
                }
                return Task::none();
            }
            Action::Thermo => settings.thermo = !settings.thermo,
            Action::Temperature(value) => settings.temperature = value,
            Action::Pressure(value) => settings.pressure = value,
            Action::Tick => {
                if self.xtb_vibrations_ticking()
                    && let Some(animation) = &mut self.tab.xtb.vibrations.animation
                {
                    let step = self.tab.xtb.vibrations.speed.factor() * TICK.as_secs_f32();
                    animation.phase = (animation.phase + step).fract();
                    animation.show();
                }
                return Task::none();
            }
            Action::ExportXyz => return self.xtb_export_movie(),
            Action::Push => return self.xtb_push(),
            #[cfg(not(target_arch = "wasm32"))]
            Action::Recomputed(epoch, serial, outcome) => {
                // Its status (a frequency drift) stays in front of the mode line.
                self.xtb_recomputed(epoch, serial, outcome);
                self.xtb_vibrations_sync();
                if self.xtb_mode_status_is_current() {
                    self.xtb_vibrations_status();
                }
                return Task::none();
            }
        }
        self.xtb_vibrations_sync();
        self.xtb_vibrations_status();
        if reveal {
            self.xtb_reveal_mode()
        } else {
            Task::none()
        }
    }

    /// "Mode 49 · 1788 cm⁻¹ · C=O stretch · paused" for the selected mode.
    fn xtb_vibrations_status(&mut self) {
        if self.xtb_vibration_entry().is_none() {
            return;
        }
        let Some(shown) = self.xtb_shown() else {
            return;
        };
        let Some(vibrations) = &shown.stored.result.vibrations else {
            return;
        };
        let mode = self.xtb_mode(vibrations.frequencies_cm1.len());
        let Some(frequency) = vibrations.frequencies_cm1.get(mode) else {
            return;
        };
        let settings = &self.tab.xtb.vibrations;
        let state = if settings.playing && settings.animation.is_some() {
            "animating"
        } else {
            "paused"
        };
        let mut text = format!("Mode {} · {}", mode + 1, view::wavenumber(*frequency));
        if let Some(names) = self.xtb_motion_names(&shown)
            && let Some(name) = names.get(mode).filter(|name| !name.is_empty())
        {
            text.push_str(" · ");
            text.push_str(name);
        }
        text.push_str(" · ");
        text.push_str(state);
        self.xtb_set_palette_status(StatusKind::Mode, text, false);
    }

    fn xtb_vibrations_select_on_open(&mut self) {
        let Some(stored) = self.xtb_vibration_entry() else {
            return;
        };
        let (attachment, result) = (stored.attachment, stored.result.clone());
        if self
            .tab
            .xtb
            .vibrations
            .opened
            .as_ref()
            .is_some_and(|(id, weak)| *id == attachment && is(weak, &result))
        {
            return;
        }
        let settings = &mut self.tab.xtb.vibrations;
        settings
            .selections
            .retain(|entry| entry.result.strong_count() > 0);
        let strongest = result.vibrations.as_ref().and_then(|vibrations| {
            mode_list::order(vibrations, Sort::Intensity)
                .first()
                .and_then(|&mode| Some((mode, *vibrations.frequencies_cm1.get(mode)?)))
        });
        // The default range reaches down to the strongest mode, so its marker
        // shows when it plays first.
        if settings.auto_to {
            let scaled = strongest.map(|(_, frequency)| frequency * settings.scale().unwrap_or(1.));
            settings.to = match scaled.filter(|f| (0. ..400.).contains(f)) {
                Some(frequency) => range_end(frequency, true),
                None => "400".into(),
            };
        }
        let (mode, playing) = if let Some(index) = settings
            .selections
            .iter()
            .position(|entry| entry.attachment == attachment && is(&entry.result, &result))
        {
            let selected = settings.selections.swap_remove(index);
            (selected.mode, selected.playing)
        } else {
            let Some((mode, _)) = strongest else {
                return;
            };
            (mode, false)
        };
        if let Some((attachment, result)) = settings
            .opened
            .replace((attachment, Arc::downgrade(&result)))
            && result.strong_count() > 0
        {
            settings.selections.push(Selection {
                attachment,
                result,
                mode: settings.mode,
                playing: settings.playing,
            });
        }
        settings.mode = mode;
        settings.playing = playing;
    }

    /// Start a specific mode after restoring the displayed result's selection.
    pub(super) fn xtb_vibrations_play_mode(&mut self, mode: usize) {
        self.xtb_vibrations_select_on_open();
        self.tab.xtb.vibrations.mode = mode;
        self.tab.xtb.vibrations.playing = true;
        self.xtb_vibrations_sync();
        self.xtb_vibrations_status();
    }

    fn xtb_reveal_mode(&self) -> Task<Message> {
        if let Some(stored) = self.xtb_vibration_entry()
            && let Some(vibrations) = &stored.result.vibrations
            && !vibrations.frequencies_cm1.is_empty()
        {
            return mode_list::reveal(self.xtb_mode(vibrations.frequencies_cm1.len()));
        }
        Task::none()
    }

    /// Explicitly choosing the tab retries a previous mode-recovery problem.
    /// The app's visibility transition handles selection, status and reveal.
    pub(super) fn xtb_vibrations_opened(&mut self, was_visible: bool) -> Task<Message> {
        let Some(result) = self
            .xtb_vibration_entry()
            .map(|stored| stored.result.clone())
        else {
            return Task::none();
        };
        let retry = self
            .tab
            .xtb
            .vibrations
            .problem
            .take_if(|(weak, _)| is(weak, &result))
            .is_some();
        if retry && was_visible {
            self.xtb_vibrations_resume(true)
        } else {
            Task::none()
        }
    }

    pub(in crate::app) fn xtb_vibrations_resume(&mut self, first_visible: bool) -> Task<Message> {
        if self.xtb_vibration_entry().is_none() {
            self.xtb_vibrations_leave();
            self.xtb_clear_palette_status(Some(StatusKind::Mode));
            return Task::none();
        }
        self.xtb_vibrations_select_on_open();
        self.xtb_vibrations_sync();
        let task = self.xtb_recompute_modes();
        if first_visible {
            self.xtb_vibrations_status();
            Task::batch([task, self.xtb_reveal_mode()])
        } else {
            task
        }
    }

    /// Recompute the shown result's normal modes with its stored settings,
    /// unless they are known, being recomputed, or cannot be.
    fn xtb_recompute_modes(&mut self) -> Task<Message> {
        #[cfg(target_arch = "wasm32")]
        return Task::none();
        #[cfg(not(target_arch = "wasm32"))]
        {
            let Some(shown) = self.xtb_vibrations_live() else {
                return Task::none();
            };
            let result = shown.stored.result.clone();
            let vibrations = &self.tab.xtb.vibrations;
            if self.xtb_modes(&result).is_some()
                || vibrations.recomputing(&result)
                || vibrations
                    .problem
                    .as_ref()
                    .is_some_and(|(w, _)| is(w, &result))
                || super::unavailable().is_some()
                || !matches!(result.settings, Settings::Xtb(_))
            {
                return Task::none();
            }
            let Some(mut config) = super::results::config_for(
                &result,
                shown.frame,
                shown.atoms,
                self.xtb.settings.threads(),
                Some(state::Task::Frequencies),
            ) else {
                return Task::none();
            };
            config.fixed.clear();
            let mut job = super::job(&config, shown.frame, vec![]);
            if config.method == reshiki::qcdata::XtbMethod::Mlip {
                let model_id = match &result.settings {
                    Settings::Xtb(s) => s.mlip.as_ref().map(|m| m.model_id.as_str()),
                    _ => None,
                };
                job.mlip = self.appearance.mlip.to_worker_open(
                    model_id,
                    reshiki::calculation_result::MlipElectronicOverride::Disabled,
                );
                if job.mlip.is_none() {
                    self.status =
                        "Install an ML model in Settings to recompute frequencies.".into();
                    self.error = true;
                    return Task::none();
                }
            }
            let epoch = self.tab.file_epoch;
            let settings = &mut self.tab.xtb.vibrations;
            settings.recompute_serial = settings.recompute_serial.wrapping_add(1);
            let serial = settings.recompute_serial;
            let cancel = reshiki_xtb_worker::client::Cancel::default();
            // The worker starts when the task first runs, never in a test that drops it.
            let worker = cancel.clone();
            let events =
                iced::futures::StreamExt::flatten(iced::futures::stream::once(async move {
                    super::run::start(job, worker)
                }));
            let (task, handle) = Task::run(events, move |event| match event {
                super::run::Event::Done(outcome) => Some(Message::Xtb(super::Action::Vibrations(
                    Action::Recomputed(epoch, serial, outcome),
                ))),
                _ => None,
            })
            .abortable();
            settings.recompute = Some(Recompute {
                serial,
                epoch,
                result: Arc::downgrade(&result),
                cancel,
                _handle: Some(handle.abort_on_drop()),
            });
            task.then(|message| message.map_or_else(Task::none, Task::done))
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn xtb_recomputed(
        &mut self,
        epoch: u64,
        serial: u64,
        outcome: Result<Arc<super::run::Report>, state::Failure>,
    ) {
        let Some(recompute) = self
            .tab
            .xtb
            .vibrations
            .recompute
            .take_if(|r| r.epoch == epoch && r.serial == serial)
        else {
            return;
        };
        if recompute.epoch != self.tab.file_epoch {
            return;
        }
        let Some(shown) = self
            .xtb_vibrations_live()
            .filter(|shown| is(&recompute.result, &shown.stored.result))
        else {
            return;
        };
        let atoms = shown.frame.numbers.len();
        let result = shown.stored.result.clone();
        let vibrations = &mut self.tab.xtb.vibrations;
        let saved = result
            .vibrations
            .as_ref()
            .map_or(&[][..], |v| &v.frequencies_cm1);
        let report = match outcome {
            Ok(report) => report,
            Err(failure) => {
                let (reason, _) = failure.explain(reshiki::qcdata::XtbMethod::Gfn2Xtb, &[]);
                vibrations.problem = Some((
                    Arc::downgrade(&result),
                    format!("The normal modes could not be recomputed: {reason}"),
                ));
                return;
            }
        };
        let fresh = report
            .computed
            .vibrations
            .as_ref()
            .map_or(&[][..], |v| &v.frequencies_cm1);
        let modes = &report.computed.normal_modes;
        let drift = fresh
            .iter()
            .zip(saved)
            .map(|(a, b)| (a - b).abs())
            .fold(0., f64::max);
        if fresh.len() != saved.len()
            || drift > MAX_DRIFT_CM1
            || fresh
                .iter()
                .zip(saved)
                .any(|(a, b)| a.partial_cmp(&0.) != b.partial_cmp(&0.))
        {
            vibrations.problem = Some((
                Arc::downgrade(&result),
                format!(
                    "The recomputed frequencies differ from the saved ones (up to {drift:.1} cm⁻¹); the modes are not shown."
                ),
            ));
            return;
        }
        if modes.len() != saved.len() * atoms * 3 {
            vibrations.problem = Some((
                Arc::downgrade(&result),
                "The recomputed modes do not match the saved frequencies.".into(),
            ));
            return;
        }
        vibrations.modes.retain(|(weak, _)| weak.strong_count() > 0);
        vibrations
            .modes
            .push((Arc::downgrade(&result), Arc::new(modes.clone())));
        if drift > DRIFT_CM1 {
            self.xtb_set_palette_status(
                StatusKind::Palette,
                format!("Recomputed modes differ by up to {drift:.1} cm⁻¹"),
                false,
            );
        }
    }

    /// "Show arrows" → "Add arrows to drawing": the arrows of the selected
    /// mode at the model's own geometry, as one Undo step.
    fn xtb_place_arrows(&mut self) {
        let Some(shown) = self.xtb_vibrations_live() else {
            return;
        };
        // Adding arrows must not apply a TS saddle to the accepted model.
        if !self.xtb_model_at_result(&shown) {
            return;
        }
        let Some(vibrations) = &shown.stored.result.vibrations else {
            return;
        };
        let mode = self.xtb_mode(vibrations.frequencies_cm1.len());
        let amplitude = self.tab.xtb.vibrations.amplitude;
        let Some(mode) = self
            .xtb_modes(&shown.stored.result)
            .and_then(|modes| vector(modes, shown.frame, mode))
        else {
            return;
        };
        let Some(atom) = shown.atoms.iter().flatten().next().copied() else {
            return;
        };
        let positions = &shown.frame.positions_angstrom;
        let Some(mut doc) = super::preview(&self.tab.doc, atom, positions) else {
            return;
        };
        let Some(model) = doc.models.iter().find(|m| m.linked_atoms.contains(&atom)) else {
            return;
        };
        let Some(arrows) = arrows(&doc, model, positions, mode, amplitude, ArrowFit::Drawing)
        else {
            return;
        };
        let count = arrows.len();
        doc.graphics.extend(arrows);
        let before = std::mem::replace(&mut self.tab.doc, doc);
        self.changed(before);
        if !self.error {
            self.xtb_set_palette_status(
                StatusKind::Palette,
                format!("Added {count} displacement arrows · {} undoes", undo_key()),
                false,
            );
            // The drawing has them now at equilibrium: stop there, so the
            // preview neither draws them twice nor moves atoms out from under them.
            let settings = &mut self.tab.xtb.vibrations;
            settings.arrows = false;
            settings.playing = false;
            if let Some(animation) = &mut settings.animation {
                animation.phase = 0.;
                animation.show();
            }
        }
    }

    pub(in crate::app::xtb) fn xtb_ir_figure(&self) -> Option<(Shown<'_>, IrFigure)> {
        let shown = self.xtb_shown()?;
        let result = &shown.stored.result;
        let settings = &self.tab.xtb.vibrations;
        let (from, to) = settings.range()?;
        let scale = settings.scale()?;
        if !view::SpectrumData::cached(result, settings).can_plot() {
            return None;
        }
        let vibrations = result.vibrations.as_ref()?;
        let bands = vibrations
            .frequencies_cm1
            .iter()
            .zip(&vibrations.ir_intensities_km_mol)
            .filter(|&(&frequency, _)| frequency >= 0.)
            .map(|(&frequency, &intensity)| [frequency, intensity.max(0.)])
            .collect();
        let mut figure = IrFigure::with_defaults(
            self.export_stem().unwrap_or_else(|| {
                let name = self.document_name();
                std::path::Path::new(&name)
                    .file_stem()
                    .map_or(name.clone(), |stem| stem.to_string_lossy().into_owned())
            }),
            spectrum_method(result).into(),
            bands,
            Journal::for_style(&self.tab.doc.drawing_style),
        );
        (figure.y, figure.from, figure.to) = (settings.y, from, to);
        (figure.shape, figure.fwhm, figure.scale) =
            (settings.shape, f64::from(settings.fwhm), scale);
        Some((shown, figure))
    }

    fn xtb_copy_caption_with<Write, Pending>(&mut self, write: Write) -> Task<Message>
    where
        Write: FnOnce(String) -> Pending + iced_runtime::futures::MaybeSend + 'static,
        Pending: std::future::Future<Output = Result<(), String>>
            + iced_runtime::futures::MaybeSend
            + 'static,
    {
        let Some((_, figure)) = self.xtb_ir_figure() else {
            return Task::none();
        };
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        let epoch = self.tab.file_epoch;
        self.copy_as_busy = true;
        self.xtb_set_palette_status(StatusKind::Palette, "Copying the IR caption…", false);
        Task::perform(write(figure.caption()), move |result| {
            Message::Xtb(super::Action::Vibrations(Action::CaptionCopied(
                epoch, result,
            )))
        })
    }

    fn xtb_place_spectrum(&mut self) {
        let Some((shown, mut spectrum)) = self.xtb_ir_figure() else {
            return;
        };
        if spectrum.bands.len() > IrFigure::MAX_BANDS {
            spectrum.bands.sort_by(|a, b| b[1].total_cmp(&a[1]));
            spectrum.bands.truncate(IrFigure::MAX_BANDS);
        }
        let doc = &self.tab.doc;
        let mut component_atoms = HashSet::new();
        for &atom in shown.atoms.iter().flatten() {
            if !component_atoms.contains(&atom) {
                component_atoms.extend(reshiki::molecule_names::component(doc, atom));
            }
        }
        let atoms: Vec<_> = component_atoms.iter().copied().collect();
        // Selection bounds include the committed model frame when it is
        // shown: the figure goes beside the drawn model, not a moving phase.
        let Some((lo, hi)) = reshiki::scene::selection_bounds(doc, &atoms) else {
            return;
        };
        let at = Point::new(hi.x + doc.drawing_style.bond_length_world, lo.y);
        let figure = figure::spectrum(doc, &spectrum, at);
        let before = doc.clone();
        let members = figure.group.members.clone();
        figure.add_to(&mut self.tab.doc);
        self.changed(before);
        if !self.error {
            self.tab.history.set_last_operation("Place IR spectrum");
            self.select_placed_figure(members);
            self.tool = crate::canvas::Tool::Select;
            self.xtb_set_palette_status(
                StatusKind::Palette,
                format!("Placed the IR spectrum · {} undoes", undo_key()),
                false,
            );
        }
    }

    fn xtb_prepare_spectrum(&self, format: &'static str) -> Task<Result<Prepared, String>> {
        let Some((_, spectrum)) = self.xtb_ir_figure() else {
            return Task::none();
        };
        let source = &self.tab.doc;
        let mut doc = Document {
            drawing_style: source.drawing_style.clone(),
            canvas_theme: source.canvas_theme,
            color_theme: source.color_theme,
            custom_theme: source.custom_theme.clone(),
            ..Document::default()
        };
        let figure = figure::spectrum(&doc, &spectrum, Point::default());
        figure.add_to(&mut doc);
        let engine = self.engine.clone();
        let stem = Some(format!("{} IR spectrum", spectrum.name));
        let appearance = &self.appearance;
        let render_format = if format == "svg" && !appearance.export_svg_live_text {
            "svg-office"
        } else {
            format
        };
        let editable = appearance.export_editable_drawing;
        let dpi = appearance.export_dpi.get();
        let background = appearance
            .export_background
            .paper(appearance.custom_background);
        Task::perform(
            async move {
                #[cfg(target_arch = "wasm32")]
                crate::web::after_paint().await;
                #[cfg(target_arch = "wasm32")]
                use reshiki::browser_render::publication;
                #[cfg(not(target_arch = "wasm32"))]
                use reshiki::export::publication;
                let exported = publication(
                    &engine,
                    doc,
                    render_format,
                    false,
                    editable,
                    background,
                    dpi,
                    reshiki::export::FILE_PIXELS,
                )
                .await?;
                Ok(Prepared::new(
                    exported.bytes,
                    format,
                    stem,
                    exported.details,
                    Kind::Ir,
                ))
            },
            std::convert::identity,
        )
    }

    /// Export mode as XYZ movie: one period, [`MOVIE_FRAMES`] frames.
    fn xtb_export_movie(&mut self) -> Task<Message> {
        let Some(shown) = self.xtb_shown() else {
            return Task::none();
        };
        let Some(vibrations) = &shown.stored.result.vibrations else {
            return Task::none();
        };
        let mode = self.xtb_mode(vibrations.frequencies_cm1.len());
        let amplitude = f64::from(self.tab.xtb.vibrations.amplitude);
        let Some(vector) = self
            .xtb_modes(&shown.stored.result)
            .and_then(|modes| vector(modes, shown.frame, mode))
        else {
            self.xtb_set_palette_status(
                StatusKind::Palette,
                "The normal modes are not available yet",
                true,
            );
            return Task::none();
        };
        let frequency = vibrations
            .frequencies_cm1
            .get(mode)
            .copied()
            .unwrap_or_default();
        let frames = vibrational::mode_frames(
            &shown.frame.positions_angstrom,
            vector,
            amplitude,
            MOVIE_FRAMES,
        );
        let formula = state::formula(&shown.frame.numbers);
        let movie = vibrational::xyz_movie(
            &shown.frame.numbers,
            &frames,
            &format!("{formula} mode {} {frequency:.2} cm-1", mode + 1),
        );
        let stem = std::path::Path::new(&self.document_name())
            .file_stem()
            .map(|stem| format!("{} mode {}", stem.to_string_lossy(), mode + 1));
        self.export_ready(
            crate::app::figure_export::Prepared::new(
                movie.into_bytes(),
                "xyz",
                stem,
                vec![],
                crate::app::figure_export::Kind::Xtb,
            ),
            cfg!(target_arch = "wasm32"),
        )
    }

    /// Push along the selected imaginary mode (the first one if a real mode
    /// is selected) and run Opt + freq from there. The result replaces the
    /// accepted structure only if the optimization converges.
    fn xtb_push(&mut self) -> Task<Message> {
        if !self.xtb_can_start() {
            return Task::none();
        }
        let Some(shown) = self.xtb_shown().filter(|s| !s.stale) else {
            return Task::none();
        };
        if !self.xtb_model_at_result(&shown) {
            self.xtb_set_palette_status(
                StatusKind::Palette,
                "The 3D model moved after this calculation",
                true,
            );
            return Task::none();
        }
        let result = shown.stored.result.clone();
        let Some(vibrations) = result.vibrations.as_ref() else {
            return Task::none();
        };
        let selected = self.xtb_mode(vibrations.frequencies_cm1.len());
        let mode = if vibrations
            .frequencies_cm1
            .get(selected)
            .is_some_and(|f| *f < 0.)
        {
            selected
        } else if vibrations.imaginary_count() > 0 {
            0
        } else {
            return Task::none();
        };
        let Some(vector) = self
            .xtb_modes(&result)
            .and_then(|modes| vector(modes, shown.frame, mode))
        else {
            self.xtb_set_palette_status(
                StatusKind::Palette,
                "Computing normal modes first; push again after",
                false,
            );
            return self.xtb_recompute_modes();
        };
        let Some(mut config) = super::results::config_for(
            &result,
            shown.frame,
            shown.atoms,
            self.xtb.settings.threads(),
            Some(state::Task::OptFreq),
        ) else {
            self.xtb_set_palette_status(
                StatusKind::Palette,
                "The Calculate card cannot repeat this calculation",
                true,
            );
            return Task::none();
        };
        config.fixed.clear();
        let from = shown.frame.positions_angstrom.clone();
        let positions = vibrational::displaced(&from, vector, PUSH_ANGSTROM);
        let Some(first) = shown
            .atoms
            .iter()
            .flatten()
            .copied()
            .find(|id| self.tab.doc.atom(*id).is_some())
        else {
            return Task::none();
        };
        let request = Request {
            atoms: reshiki::molecule_names::component(&self.tab.doc, first),
            config,
            spin_typed: true,
            keep_full: shown.stored.keep_full,
            start: Some(Start { positions, from }),
            search: None,
            ts: None,
            reaction: None,
        };
        self.xtb_begin(request)
    }
}

/// Where displacement arrows are drawn.
#[derive(Clone, Copy)]
pub(in crate::app::xtb) enum ArrowFit {
    /// On the drawing: full heads, and arrows too short for one left out.
    Drawing,
    /// In the inspector's box: every atom that moves at least a tenth as far as
    /// the farthest gets an arrow at least this long (box pixels), with a
    /// head scaled to its shaft. Never saved.
    Box(f32),
}

/// Displacement arrows for each atom that moves visibly in `mode`, drawn
/// from the model's atoms in frame order, at the given positions.
pub(in crate::app::xtb) fn arrows(
    doc: &Document,
    model: &reshiki::models3d::Model3d,
    positions: &[[f64; 3]],
    mode: &[f64],
    amplitude: f32,
    fit: ArrowFit,
) -> Option<Vec<Graphic>> {
    use reshiki::graphics::{PathCommand, PathHeads};
    let (directions, _) = mode.as_chunks::<3>();
    let sizes: Vec<f64> = directions
        .iter()
        .map(|d| d.iter().map(|x| x * x).sum::<f64>().sqrt())
        .collect();
    let largest = sizes.iter().copied().fold(0., f64::max);
    if largest <= 0. {
        return Some(vec![]);
    }
    let length = f64::from(amplitude * ARROW_SCALE) / largest;
    let tips: Vec<[f32; 3]> = positions
        .iter()
        .zip(directions)
        .flat_map(|(p, &[dx, dy, dz])| {
            let [x, y, z] = *p;
            [
                p.map(|x| x as f32),
                [x + dx * length, y + dy * length, z + dz * length].map(|x| x as f32),
            ]
        })
        .collect();
    let points = reshiki::models3d::project(doc, model, &tips)?;
    let style = reshiki::graphics::GraphicStyle {
        stroke: reshiki::palette::Color::Palette(
            reshiki::palette::Hue::Teal,
            reshiki::palette::Row::Strong,
        ),
        width_pt: 1.2,
        ..Default::default()
    };
    let full = PathHeads {
        head: reshiki::arrows::Head::Full,
        head_length_pt: 5.,
        head_width_pt: 2.,
        ..Default::default()
    };
    let point = doc.drawing_style.world(1.).max(f32::EPSILON);
    let mut id = doc.next_id();
    Some(
        points
            .as_chunks::<2>()
            .0
            .iter()
            .zip(&sizes)
            .filter_map(|(&[start, end], &size)| {
                let shaft = start.distance(end);
                let (end, heads) = match fit {
                    // Shorter than a fifth of a bond, an arrow would be all head.
                    ArrowFit::Drawing => (shaft >= doc.drawing_style.bond_length_world * 0.2)
                        .then_some((end, full))?,
                    ArrowFit::Box(shortest) => {
                        // Pointing at the viewer, or barely moving: no arrow.
                        if size < largest * 0.1 || shaft < 1e-3 {
                            return None;
                        }
                        let stretch = (shortest / shaft).max(1.);
                        let end = Point::new(
                            start.x + (end.x - start.x) * stretch,
                            start.y + (end.y - start.y) * stretch,
                        );
                        // A head at most 45% of its shaft, so a short arrow
                        // is still a line; within the arrowhead's limits.
                        let head = (0.45 * shaft * stretch / point).clamp(0.5, 5.);
                        let heads = PathHeads {
                            head_length_pt: head,
                            head_width_pt: (head * 0.4).max(0.25),
                            ..full
                        };
                        (end, heads)
                    }
                };
                // A plain pen path: no reaction-arrow meaning, drawn in front
                // of the model it annotates.
                let mut arrow = Graphic::pen_curve(id, start, end, style.clone());
                arrow.path = vec![PathCommand::Move(start), PathCommand::Line(end)];
                arrow.node_types.clear();
                arrow.heads = Some(heads);
                arrow.layer = 1;
                id += 1;
                Some(arrow)
            })
            .collect(),
    )
}

#[cfg(test)]
pub(in crate::app) mod tests;
