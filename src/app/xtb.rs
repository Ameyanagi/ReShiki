//! Predict → Calculations: the Calculation card, one running job per document and its finish.
//!
//! A run takes the molecule's 3D model (made first when missing or
//! out of date), streams optimizer steps from a worker thread and moves a
//! preview of the model, never the document. At the end the result is
//! stored with the molecule and an optimized geometry is applied as one
//! Undo step, unless the stereo check finds a change: then the card asks.
// The browser editor runs ordinary jobs only, when its optional xTB worker is
// installed; everything else here is desktop-only.
#![cfg_attr(target_arch = "wasm32", allow(dead_code, unused_variables))]
use super::{App, Message};
use crate::app::shortcuts::undo_key;
use crate::appearance::EnergyUnit;
use iced::Task;
use reshiki::calculation_model::{
    CalculationModel, model_matches, model_shows,
    stages::{self, Decision, LaunchError},
};
#[cfg(not(target_arch = "wasm32"))]
pub(super) use reshiki::calculation_result::job_for_frame as job;
use reshiki::calculation_result::{self, StoreDecision, StoreInput};
use reshiki::document::Document;
use reshiki::qcdata::{self, CalcResult, Frame};
use reshiki::science::{self, Launch};
use results::RunInfo;
use state::{FailureDetails, Progress, Settings};
use std::rc::Rc;
use std::sync::{Arc, Weak};

mod browser;
pub(super) use browser::offers;
mod conformers;
pub(super) mod esp;
mod history;
pub(super) mod level;
pub(super) mod orbitals;
pub(super) use conformers::superposed;
pub(super) mod palette;
mod results;
pub(super) mod run;
mod selection;
mod source;
pub(super) use source::Source;
pub(super) mod state;
mod tone;
pub(super) mod ts;
pub(crate) mod uv_vis;
pub(crate) mod vibrations;
mod view;

#[cfg(test)]
pub(super) use results::{Evaluation, headline, method_line};
pub(super) use results::{View, size as result_size};
#[cfg(test)]
pub(super) use state::Failure;
pub(crate) use state::Task as CalcTask;
pub(super) use state::formula;
pub(crate) use vibrations::Action as VibrationsAction;

/// The Predict tab's two pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Page {
    #[default]
    Nmr,
    Xtb,
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Page(Page),
    Task(CalcTask),
    Method(qcdata::XtbMethod),
    MlipModel(Option<String>),
    /// Toggle hybrid xTB electronic properties (updates the shared MLIP preference).
    MlipElectronic(bool),
    Charge(String),
    Unpaired(String),
    Solvent(Option<&'static str>),
    /// The drawing's method and solvent, from any Calculate button's Level.
    Level(level::Level),
    HoldFixed(bool),
    Tight(bool),
    Threads(u32),
    Advanced,
    /// Setup over this target's Results (true), or back to them.
    Setup(bool),
    Accuracy(String),
    Temperature(String),
    Iterations(String),
    Xtb68(bool),
    Run,
    /// Start from a menu, the context row or the keyboard.
    Entry(Entry),
    /// A failed run again at the retry electronic temperature.
    Retry,
    /// A failed run again, unchanged.
    RunAgain,
    /// A failed SCF run again with the default iteration limit.
    ResetRetry,
    RetryScf(ScfRetry),
    /// Copy a failed run's details.
    CopyDetails,
    Cancel,
    ApplyAnyway,
    Discard,
    Palette(palette::Action),
    Esp(esp::Action),
    Orbitals(orbitals::Action),
    /// The card's Conformers fields and the Conformers tab.
    Conformers(conformers::Action),
    Ts(ts::Action),
    Vibrations(vibrations::Action),
    UvVis(uv_vis::Action),
    Event(u64, run::Event),
    #[cfg(not(target_arch = "wasm32"))]
    Search(u64, conformers::Event),
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    TsEvent(u64, ts::Event),
}

/// Ways to start a calculation without the card's Run button. Each shows
/// the card, sets what it names and runs with the card's other settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    /// A task from the right-click Calculate (xTB) menu.
    Task(CalcTask),
    /// Optimize the geometry with GFN2-xTB.
    OptimizeGfn2,
    /// Calculate energy with a method that gives molecular orbitals.
    Orbitals,
    /// ⌘R runs the current setup on the selection.
    Rerun,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum ScfRetry {
    Iterations,
    ForceField,
}

const SCF_RETRY_ITERATIONS: u32 = 500;
const PROVIDER_CHANGED: &str = "The page changed its xTB provider";

/// ⌘R, as menus and tooltips show it.
pub(super) fn rerun_keys() -> String {
    super::shortcuts::label(&Message::Xtb(Action::Entry(Entry::Rerun))).unwrap_or_default()
}

/// Choose xTB before showing Predict so opening its settings does not start NMR.
pub(super) fn settings_messages() -> [Message; 2] {
    [
        Message::Xtb(Action::Page(Page::Xtb)),
        Message::Inspector(super::InspectorTab::Predict),
    ]
}

/// Whether this build has the desktop's calculation engines; reactions,
/// searches and recomputed surfaces hide otherwise.
pub(super) fn available() -> bool {
    unavailable().is_none()
}

/// Whether the Calculate card can run a molecule: with the desktop's engines
/// or the browser editor's optional xTB worker.
pub(super) fn can_calculate() -> bool {
    #[cfg(target_arch = "wasm32")]
    return crate::web::xtb_available();
    #[cfg(not(target_arch = "wasm32"))]
    available()
}

/// The window's card settings and page; the last used task stays chosen.
#[derive(Default)]
pub(crate) struct Window {
    pub(super) page: Page,
    pub(super) settings: Settings,
    /// The card's Conformers fields.
    pub(super) conformers: conformers::Settings,
    /// Document, file epoch and molecule for a pending inversion.
    conformer_inversion_target: Option<(u64, u64, Vec<u64>)>,
    /// Where the results palette sits, for every document of the window.
    pub(super) dock: palette::Dock,
    /// The tab whose path orbital surface is being built: one at a time.
    path_build: Option<crate::app::document_tab::TabId>,
}

/// One document's run and the last outcome the card shows.
#[derive(Default)]
pub(crate) struct State {
    pub(super) run: Option<Run>,
    pub(super) outcome: Option<Outcome>,
    /// The target whose Setup shows over its Results, after Edit setup.
    editing_setup: Option<SetupKey>,
    selection_hint: Option<String>,
    serial: u64,
    pub(super) palette: palette::Palette,
    pub(super) esp: Option<esp::Active>,
    pub(super) esp_notes: Vec<(esp::Rebuild, String)>,
    /// The Fixed ESP range field's text, with the shared range it was typed
    /// at: shown only while the document still holds that range.
    pub(super) esp_range_draft: Option<(String, Option<f32>)>,
    conformer_stereo: std::cell::RefCell<conformers::CardStereo>,
    ts_card: ts::card::State,
    scheme: Option<ts::scheme::State>,
    cycle_setup_error: Option<ts::scheme::CycleSetupError>,
    single_path: Option<ts::scheme::State>,
    profile_sources: std::cell::RefCell<ts::profile::SourceCache>,
    ts_sessions: ts::Sessions,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    walsh: ts::walsh::Jobs,
    /// The running forming-bond scan, canceled when dropped.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    scan: Option<ts::wh::Active>,
    orbital_diagram: ts::orbital_diagram::View,
    /// Mirror labels of the last few paths shown in their Symmetry view.
    path_labels: ts::orbital_diagram::symmetry::LabelCache,
    path_surfaces: ts::orbital_diagram::surfaces::Surfaces,
    pub(in crate::app::xtb) ts_review: Option<ts::review::Dialog>,
    ts_endpoint_warning: Option<ts::review::EndpointWarning>,
    energy_state: ts::energy::State,
    pub(super) orbitals: orbitals::Orbitals,
    pub(super) vibrations: vibrations::State,
    pub(super) uv_vis: uv_vis::State,
    /// What this session knows about stored results' runs, by result.
    infos: Vec<(Weak<CalcResult>, Arc<RunInfo>)>,
}

impl State {
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn stop_path_orbitals(&mut self) {
        self.walsh = Default::default();
    }

    /// The run information of a result the document holds.
    fn info(&self, result: &Arc<CalcResult>) -> Option<&RunInfo> {
        self.infos
            .iter()
            .find(|(weak, _)| is(weak, result))
            .map(|(_, info)| info.as_ref())
    }

    fn remember(&mut self, result: &Arc<CalcResult>, info: Arc<RunInfo>) {
        self.infos.retain(|(weak, _)| weak.strong_count() > 0);
        self.infos.push((Arc::downgrade(result), info));
    }
}

/// What Edit setup applies to: the card's molecule and the selected reaction.
pub(super) type SetupKey = (Option<[u64; 3]>, Option<u64>);

/// Whether `weak` is the live allocation `result`: a live weak at the same
/// address is the same allocation.
fn is(weak: &Weak<CalcResult>, result: &Arc<CalcResult>) -> bool {
    weak.strong_count() > 0 && weak.as_ptr() == Arc::as_ptr(result)
}

/// The IR and UV–Vis data are immutable. A plot can recognize its source
/// across redraws without keeping a closed result alive.
struct SpectrumSource<T>(Weak<T>);

impl<T> PartialEq for SpectrumSource<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

/// What a run calculates and how: from the card, or a result's Recalculate.
#[derive(Clone)]
pub(crate) struct Request {
    atoms: Vec<u64>,
    config: state::Config,
    /// The spin is fixed: typed (including 0), saved or reviewed. Only a
    /// blank Unpaired field in Calculate is inferred from the 3D model.
    spin_typed: bool,
    /// "Keep full results in this file" for the new result.
    keep_full: bool,
    /// Start here (Å, frame order) instead of the model: "Push along mode".
    /// Only a converged optimization from here replaces the model geometry.
    start: Option<Start>,
    /// The search, for a Conformers task.
    search: Option<conformers::Config>,
    ts: Option<ts::Request>,
    reaction: Option<u64>,
}

/// A displaced input and the accepted geometry from which it was pushed.
#[derive(Clone)]
struct Start {
    positions: Vec<[f64; 3]>,
    from: Vec<[f64; 3]>,
}

pub(crate) struct Run {
    serial: u64,
    /// The [`browser::provider`] the user started this run with; no other
    /// may receive its molecule.
    provider: u64,
    atoms: Vec<u64>,
    config: state::Config,
    spin_typed: bool,
    keep_full: bool,
    start: Option<Start>,
    /// A conformer search's settings and progress.
    search: Option<conformers::Live>,
    ts: Option<ts::Live>,
    /// Absent while the 3D model is made first.
    launch: Option<Launch>,
    /// The 3D model generation this run asked for, once it asked.
    model: Option<super::models3d::Key>,
    /// Progress from refinement while the calculation waits for that model.
    model_stage: Option<String>,
    /// Starting-model cautions and refinement details retained by the card.
    model_notes: Vec<String>,
    generated: Option<CalculationModel>,
    reaction: Option<u64>,
    started: iced::time::Instant,
    progress: Progress,
    /// The document state the run started from; edits stop the preview.
    revision: (u64, u64),
    preview: Option<Box<Document>>,
    /// Short engine name for status/progress lines ("xTB" or active ML model name).
    engine_label: String,
    label: String,
    #[cfg(not(target_arch = "wasm32"))]
    cancel: reshiki_xtb_worker::client::Cancel,
    handle: Option<iced::task::Handle>,
}

impl Drop for Run {
    /// Dropping a run (Cancel, a closed tab) stops its worker at once.
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        self.cancel.cancel();
    }
}

/// What the card shows after a run.
pub(crate) enum Outcome {
    Done {
        atoms: Vec<u64>,
        line: String,
        notes: Vec<String>,
    },
    Failed(Box<Failed>),
    /// Nothing applied yet: the stereo check found changes, or an edit was open.
    Review(Box<Review>),
}

/// A failed run and what Retry and Run again need.
pub(crate) struct Failed {
    pub failure: state::Failure,
    /// The molecule that failed, including errors before a run started.
    pub atoms: Vec<u64>,
    /// The run's request; `None` when no run had started.
    pub request: Option<Box<Request>>,
    /// The frame's atomic numbers, once the 3D model existed.
    pub numbers: Vec<u8>,
    pub seconds: f64,
    ts_search: Option<ts::FailedSearch>,
    /// The document state when the run failed; Retry and Run again need
    /// it unchanged, so they calculate what failed.
    pub revision: (u64, u64),
}

impl Failed {
    fn ts(&self) -> Option<&ts::Request> {
        self.request.as_ref()?.ts.as_ref()
    }

    fn method(&self) -> qcdata::XtbMethod {
        self.request
            .as_ref()
            .map_or(qcdata::XtbMethod::Gfn2Xtb, |r| r.config.method)
    }

    fn scf_iteration_limit(&self) -> Option<u32> {
        let request = self
            .request
            .as_ref()
            .filter(|request| request.ts.is_none())?;
        request.config.max_iterations.filter(|&n| {
            matches!(self.failure.reason(), state::Failure::Scf(_))
                && n < state::DEFAULT_SCF_ITERATIONS
        })
    }

    fn supports_scf_retry(&self, retry: ScfRetry) -> bool {
        matches!(self.failure.reason(), state::Failure::Scf(_))
            && self.request.as_ref().is_some_and(|request| {
                let config = &request.config;
                request.ts.is_none()
                    && state::electronic(config.method)
                    && match retry {
                        ScfRetry::Iterations => {
                            config
                                .max_iterations
                                .unwrap_or(state::DEFAULT_SCF_ITERATIONS)
                                < SCF_RETRY_ITERATIONS
                        }
                        ScfRetry::ForceField => config.unpaired == 0,
                    }
            })
    }

    /// The error card's sentence and its second line.
    fn explain(&self, retry: bool) -> (String, String) {
        if let state::Failure::Other(message) = self.failure.reason()
            && message.contains(" not started")
        {
            return (message.clone(), String::new());
        }
        let (title, detail) = self.failure.explain(self.method(), &self.numbers);
        if retry && let Some(n) = self.scf_iteration_limit() {
            return (
                format!(
                    "The electronic structure (SCF) did not converge within {n} iteration{}, the Max SCF iterations you set.",
                    if n == 1 { "" } else { "s" }
                ),
                detail,
            );
        }
        (title, detail)
    }

    /// Copy details: versions, what ran and why it stopped; no structure.
    pub(crate) fn details(&self) -> String {
        let mut parts = vec![format!("ReShiki {}", env!("CARGO_PKG_VERSION"))];
        #[cfg(not(target_arch = "wasm32"))]
        parts.push(format!("axtb {}", reshiki_xtb_worker::AXTB_REV));
        if let Some(request) = &self.request {
            let config = &request.config;
            let default = |value: Option<String>| value.unwrap_or_else(|| "default".into());
            parts.push(format!(
                "{} · {:?} · charge {} · unpaired electrons {} · solvent {} · conventions {} · \
                 accuracy {} · electronic temperature {} · max SCF iterations {} · {} threads · {}",
                config.method.label(),
                config.task,
                config.charge,
                config.unpaired,
                config.solvent.unwrap_or("none"),
                if config.xtb68 { "xtb 6.8" } else { "axtb" },
                default(config.accuracy.map(|x| x.to_string())),
                default(config.temperature_k.map(|k| format!("{k} K"))),
                default(config.max_iterations.map(|n| n.to_string())),
                config.threads,
                if config.tight { "tight" } else { "normal" },
            ));
            if !config.fixed.is_empty() {
                parts.push(format!("{} atoms held fixed", config.fixed.len()));
            }
        }
        if !self.numbers.is_empty() {
            parts.push(format!(
                "{}, {} atoms",
                state::formula(&self.numbers),
                self.numbers.len()
            ));
        }
        let reason = match self.failure.reason() {
            state::Failure::Scf(message)
            | state::Failure::Crashed {
                summary: message, ..
            }
            | state::Failure::Other(message) => message.clone(),
            _ => self.explain(false).0,
        };
        parts.push(format!("{reason} (after {:.1} s)", self.seconds));
        parts.join(" · ")
    }
}

pub(crate) struct Review {
    pending: Pending,
    reasons: Vec<String>,
    ts: Option<Rc<ts::Session>>,
}

/// A finished calculation, not yet stored.
struct Pending {
    /// Started away from the model ("Push along mode").
    pushed: bool,
    /// The accepted model geometry before a push, in frame order.
    accepted: Option<Vec<[f64; 3]>>,
    launch: Launch,
    frames: Vec<Frame>,
    result: CalcResult,
    line: String,
    notes: Vec<String>,
    info: RunInfo,
    attempt: Option<Attempt>,
    generated: Option<CalculationModel>,
    energy_serial: Option<u64>,
    /// The source file for a staged model or reaction calculation.
    source_epoch: Option<u64>,
}

struct Attempt {
    request: Box<Request>,
    seconds: f64,
    revision: (u64, u64),
}

/// A run's progress, which never closes menus or moves focus.
pub(super) fn is_progress(message: &Message) -> bool {
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    if matches!(
        message,
        Message::Xtb(
            Action::TsEvent(..)
                | Action::Ts(ts::Action::Walsh(
                    ts::walsh::Action::Progress(..) | ts::walsh::Action::Done(..)
                ))
                | Action::Ts(ts::Action::Scan(
                    ts::wh::Action::Progress(..) | ts::wh::Action::Done(..)
                ))
                | Action::Ts(ts::Action::Scheme(ts::scheme::Action::Event(_)))
        ) | Message::Models3d(super::models3d::Action::Refined(..))
    ) {
        return true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    return matches!(
        message,
        Message::Xtb(
            Action::Event(..)
                | Action::Search(..)
                | Action::Vibrations(vibrations::Action::Tick)
                | Action::Ts(ts::Action::Tick)
                | Action::Ts(ts::Action::OrbitalDiagram(
                    ts::orbital_diagram::Action::Settle
                        | ts::orbital_diagram::Action::Surface(..)
                        | ts::orbital_diagram::Action::Pictures(..)
                ))
                | Action::UvVis(uv_vis::Action::Surface(..) | uv_vis::Action::Drawn(..))
        )
    );
    #[cfg(target_arch = "wasm32")]
    matches!(message, Message::Xtb(Action::Event(..)))
}

/// Lite leaves the calculation code out. Its tests still feed runs stand-in results.
const CAN_RUN: bool = !crate::branding::LITE || cfg!(test);

/// Why this build lacks the desktop's calculation engines, if it does.
pub(super) fn unavailable() -> Option<&'static str> {
    #[cfg(target_arch = "wasm32")]
    return Some(if can_calculate() {
        "Reaction, conformer and ML potential calculations run in the desktop app."
    } else {
        "xTB and ML potential calculations run in the desktop app."
    });
    #[cfg(not(target_arch = "wasm32"))]
    (!(reshiki_xtb_worker::INCLUDED || reshiki_xtb_worker::MLIP_INCLUDED)).then_some(
        if crate::branding::LITE {
            "Use full ReShiki to run xTB and MLIP. You can still view saved results."
        } else {
            "This build does not include a calculation engine."
        },
    )
}

impl App {
    /// Setup and Results each open at their top, whatever moved between them:
    /// a finished run, Edit setup or Back to results.
    pub(super) fn xtb_action(&mut self, action: Action) -> Task<Message> {
        let results = self.xtb_results_mode();
        let task = self.xtb_update(action);
        if results != self.xtb_results_mode()
            && self.inspector_open
            && self.inspector_tab == super::InspectorTab::Predict
            && self.xtb.page == Page::Xtb
        {
            return Task::batch([
                task,
                iced::widget::operation::snap_to(
                    "inspector-content",
                    iced::widget::operation::RelativeOffset::START,
                ),
            ]);
        }
        task
    }

    fn xtb_update(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Run => return self.xtb_run(),
            Action::Entry(entry) => return self.xtb_entry(entry),
            Action::Retry | Action::RunAgain | Action::ResetRetry | Action::RetryScf(_) => {
                let Some(Outcome::Failed(failed)) = &self.tab.xtb.outcome else {
                    return Task::none();
                };
                let Some(request) = failed.request.as_deref() else {
                    return Task::none();
                };
                if !self.xtb_can_retry(failed) {
                    self.status = "The drawing changed: run it from the Calculate card".into();
                    self.error = false;
                    return Task::none();
                }
                let mut request = request.clone();
                if matches!(action, Action::Retry) {
                    if request.ts.is_some() {
                        return Task::none();
                    }
                    let Some(hotter) = request.config.hotter() else {
                        return Task::none();
                    };
                    request.config = hotter;
                }
                let reset = matches!(action, Action::ResetRetry);
                if reset && failed.scf_iteration_limit().is_none() {
                    return Task::none();
                }
                if let Action::RetryScf(retry) = action
                    && !failed.supports_scf_retry(retry)
                {
                    return Task::none();
                }
                if !self.xtb_can_start() {
                    return Task::none();
                }
                if reset {
                    self.xtb.settings.iterations.clear();
                    request.config.max_iterations = None;
                }
                match action {
                    Action::RetryScf(ScfRetry::Iterations) => {
                        request.config.max_iterations = Some(SCF_RETRY_ITERATIONS);
                    }
                    Action::RetryScf(ScfRetry::ForceField) => {
                        request.config.method = qcdata::XtbMethod::GfnFf;
                        request.config.solvent = None;
                        request.config.accuracy = None;
                        request.config.temperature_k = None;
                        request.config.max_iterations = None;
                    }
                    _ => {}
                }
                return self.xtb_begin(request);
            }
            Action::CopyDetails => {
                if let Some(Outcome::Failed(failed)) = &self.tab.xtb.outcome {
                    let details = failed.details();
                    self.status = "Copied the calculation details".into();
                    self.error = false;
                    return iced::clipboard::write(details);
                }
            }
            Action::Cancel => return self.xtb_cancel(),
            Action::ApplyAnyway => {
                self.xtb_apply_anyway();
                return self.xtb_reaction_energy_continue();
            }
            Action::Discard => {
                if let Some(Outcome::Review(_)) = self.tab.xtb.outcome.take() {
                    self.status = "Optimized geometry discarded".into();
                    self.error = false;
                }
                self.tab
                    .xtb
                    .energy_state
                    .stop("Reaction energy canceled: optimized geometry discarded");
            }
            Action::Event(serial, event) => return self.xtb_event(serial, event),
            Action::Page(page) => self.xtb.page = page,
            Action::Setup(editing) => {
                self.tab.xtb.editing_setup = editing.then(|| self.xtb_setup_key());
                // Setup plays no vibration, so it shows no "animating" status.
                self.xtb_vibrations_sync();
                if !self.xtb_vibrations_visible() {
                    self.xtb_clear_palette_status(Some(palette::StatusKind::Mode));
                }
                if !editing && !self.xtb_results_mode() && self.xtb_can_show() {
                    return self.xtb_action(Action::Palette(palette::Action::Show));
                }
            }
            Action::Palette(action) => {
                let opened = matches!(action, palette::Action::View(results::View::Vibrations));
                let was_visible = self.xtb_vibrations_visible();
                let task = self.xtb_palette(action);
                if opened {
                    return Task::batch([task, self.xtb_vibrations_opened(was_visible)]);
                }
                if was_visible == self.xtb_vibrations_visible() {
                    self.xtb_vibrations_sync();
                }
                return task;
            }
            Action::Esp(action) => return self.xtb_esp_action(action),
            Action::Vibrations(action) => return self.xtb_vibrations_action(action),
            Action::UvVis(action) => return self.xtb_uv_action(action),
            Action::Conformers(action) => return self.xtb_conformers(action),
            Action::Ts(action) => return self.xtb_ts_action(action),
            #[cfg(not(target_arch = "wasm32"))]
            Action::Search(serial, event) => self.xtb_search_event(serial, event),
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Action::TsEvent(serial, event) => return self.xtb_ts_event(serial, event),
            Action::Orbitals(action) => return self.xtb_orbitals(action),
            Action::Method(method) => self.xtb_set_level(level::Level {
                method,
                ..self.xtb_level()
            }),
            Action::Solvent(solvent) => self.xtb_set_level(level::Level {
                solvent,
                ..self.xtb_level()
            }),
            Action::Level(level) => self.xtb_set_level(level),
            Action::MlipElectronic(enabled) => {
                self.appearance.mlip.electronic_properties = enabled;
                self.save_preference(
                    super::settings_page::Section::Calculations,
                    "ML electronic properties",
                );
            }
            setting => {
                let target = self.xtb_key();
                let settings = &mut self.xtb.settings;
                match setting {
                    Action::Task(task) => settings.task = task,
                    Action::Charge(value) => {
                        settings.retarget(target);
                        settings.charge = value;
                    }
                    Action::Unpaired(value) => {
                        settings.retarget(target);
                        settings.unpaired = value;
                    }
                    Action::HoldFixed(hold) => settings.hold_fixed = hold,
                    Action::Tight(tight) => settings.tight = tight,
                    Action::Threads(threads) => settings.threads = threads,
                    Action::Advanced => settings.advanced = !settings.advanced,
                    Action::MlipModel(model) => settings.mlip_model = model,
                    Action::Accuracy(value) => settings.accuracy = value,
                    Action::Temperature(value) => settings.temperature = value,
                    Action::Iterations(value) => settings.iterations = value,
                    Action::Xtb68(on) => settings.xtb68 = on,
                    _ => {}
                }
            }
        }
        Task::none()
    }

    /// Who typed charge and unpaired electrons belong to: this document's target.
    pub(super) fn xtb_key(&self) -> Option<[u64; 3]> {
        let atom = *self.xtb_target()?.first()?;
        Some([self.tab.id.0, self.tab.file_epoch, atom])
    }

    /// The molecule the card calculates: the selected one, or the only one.
    pub(super) fn xtb_target(&self) -> Option<Vec<u64>> {
        let doc = &self.tab.doc;
        if let Some(atoms) = reshiki::models3d::selected_molecule(doc, &self.tab.selected) {
            return Some(atoms);
        }
        let first = doc.atoms.first()?.id;
        let atoms = reshiki::molecule_names::component(doc, first);
        (self.tab.selected.is_empty() && atoms.len() == doc.atoms.len()).then_some(atoms)
    }

    fn xtb_inverts_for(&self, atoms: &[u64]) -> bool {
        self.xtb
            .conformer_inversion_target
            .as_ref()
            .is_some_and(|(tab, epoch, target)| {
                (*tab, *epoch) == (self.tab.id.0, self.tab.file_epoch) && target.as_slice() == atoms
            })
    }

    pub(super) fn xtb_sync_conformer_inversion(&mut self) {
        if self.xtb.conformer_inversion_target.is_some()
            && !self
                .xtb_target()
                .is_some_and(|atoms| self.xtb_inverts_for(&atoms))
        {
            self.xtb.conformer_inversion_target = None;
            self.xtb.conformers.invert_undefined_stereo = false;
        }
    }

    /// The last outcome, if it describes the card's molecule.
    fn xtb_outcome(&self) -> Option<&Outcome> {
        let outcome = self.tab.xtb.outcome.as_ref()?;
        if self.xtb_selected_reaction().is_some()
            || matches!(outcome, Outcome::Failed(failed) if failed.ts().is_some())
        {
            return None;
        }
        let Some(target) = self.xtb_target() else {
            return (!matches!(outcome, Outcome::Failed(_)) || self.xtb_failed().is_some())
                .then_some(outcome);
        };
        let intersects = |atoms: &[u64]| atoms.iter().any(|id| target.contains(id));
        let belongs = match outcome {
            Outcome::Done { atoms, .. } => intersects(atoms),
            Outcome::Failed(failed) => intersects(&failed.atoms),
            Outcome::Review(review) => review
                .pending
                .launch
                .atoms
                .iter()
                .flatten()
                .any(|atom| target.contains(atom)),
        };
        belongs.then_some(outcome)
    }

    /// The molecule failure that belongs with the result on display.
    fn xtb_failed(&self) -> Option<&Failed> {
        let Outcome::Failed(failed) = self.tab.xtb.outcome.as_ref()? else {
            return None;
        };
        if failed.ts().is_some() || self.xtb_selected_reaction().is_some() {
            return None;
        }
        // The targeted molecule decides; with none, any shown result must
        // be this molecule's own.
        let belongs = match (self.xtb_target(), self.xtb_shown_entry()) {
            (Some(target), _) => target.iter().any(|atom| failed.atoms.contains(atom)),
            (None, Some((_, stored))) => {
                !ts::is_ts(&stored.result)
                    && self
                        .tab
                        .doc
                        .science
                        .attachment(stored.attachment)?
                        .atoms
                        .iter()
                        .flatten()
                        .any(|atom| failed.atoms.contains(atom))
            }
            (None, None) => true,
        };
        belongs.then_some(failed)
    }

    /// The current 3D model of the molecule of `atom`, by index.
    fn xtb_model(&self, atom: u64) -> Option<usize> {
        let index = self
            .tab
            .doc
            .models
            .iter()
            .position(|m| m.linked_atoms.contains(&atom))?;
        (!self.model_stale(index)).then_some(index)
    }

    /// The model preview while a run is current, else a previewed step,
    /// else the playing vibration, an orbital preview, or row feedback.
    /// Animate IRC plays in the Path tab's own box and never changes the
    /// drawing.
    pub(super) fn xtb_preview(&self) -> Option<&Document> {
        let Some(run) = self.tab.xtb.run.as_ref() else {
            return self
                .xtb_step_preview()
                .or_else(|| self.xtb_vibration_preview())
                .or_else(|| self.xtb_orbital_preview())
                .or_else(|| self.xtb_uv_preview())
                .or_else(|| self.xtb_bond_hover_preview());
        };
        (run.revision == (self.tab.file_epoch, self.tab.revision))
            .then_some(run.preview.as_deref())
            .flatten()
    }

    /// The canvas outline and badge around the molecule being calculated.
    pub(super) fn xtb_outline(&self) -> Option<crate::canvas::ModelGeneration<'_>> {
        let run = self
            .tab
            .xtb
            .run
            .as_ref()
            .filter(|run| run.launch.is_some())?;
        let label = if run.config.method == qcdata::XtbMethod::Mlip {
            "Calculating ML potential"
        } else {
            "Calculating xTB"
        };
        Some(crate::canvas::ModelGeneration {
            atoms: &run.atoms,
            started: run.started,
            label,
        })
    }

    pub(super) fn xtb_running(&self) -> bool {
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if self.xtb_scan_running() {
            return true;
        }
        self.tab.xtb.run.is_some() || self.xtb_scheme_running()
    }

    /// Keep pending decisions and saved results accessible even in the
    /// drawing workspace or a build without calculation engines. Checking
    /// the selected target here would walk the molecule on every redraw.
    pub(super) fn xtb_has_work_or_results(&self) -> bool {
        !self.tab.doc.science.results.is_empty()
            || self.xtb_running()
            || self.tab.xtb.energy_state.in_progress()
            || self.tab.xtb.ts_review.is_some()
            || matches!(
                self.tab.xtb.outcome,
                Some(Outcome::Review(_) | Outcome::Failed(_))
            )
    }

    /// Whether a run can start now; if not, the status says why.
    fn xtb_can_start(&mut self) -> bool {
        // A build without the engine shows no Run button; its worker would
        // answer "not included" anyway.
        if self.xtb_running() {
            return false;
        }
        if self.tab.xtb.energy_state.in_progress() {
            self.status = "Finish or cancel the reaction energy calculation first".into();
            self.error = false;
            return false;
        }
        if !self.xtb_drawing_idle() {
            self.status = "Finish the current operation, then run xTB".into();
            self.error = false;
            return false;
        }
        true
    }

    pub(super) fn xtb_drawing_idle(&self) -> bool {
        !self.tab.busy
            && self.tab.optimization.is_none()
            && self.tab.model_job.is_none()
            && !self.tab.drawing_edit_active()
    }

    /// Whether Retry and Run again can repeat `failed` as it ran.
    pub(super) fn xtb_can_retry(&self, failed: &Failed) -> bool {
        browser::ready()
            && failed.request.is_some()
            && self.tab.xtb.run.is_none()
            && failed.revision == (self.tab.file_epoch, self.tab.revision)
    }

    fn xtb_entry(&mut self, entry: Entry) -> Task<Message> {
        if matches!(entry, Entry::Rerun)
            && let Some(arrow) = self.xtb_selected_reaction()
        {
            // The browser's worker runs molecules, not reactions.
            if can_calculate()
                && let Some(reason) = unavailable()
            {
                self.status = reason.into();
                self.error = false;
                return Task::none();
            }
            return self.xtb_ts_action(ts::Action::Calculate(arrow));
        }
        if !can_calculate() || !self.xtb_can_start() {
            return Task::none();
        }
        if self.xtb_target().is_none() {
            self.xtb_show_selection_hint();
            return Task::none();
        }
        match entry {
            Entry::Task(task) => self.xtb.settings.task = task,
            Entry::OptimizeGfn2 => {
                self.xtb.settings.task = CalcTask::Optimize;
                self.xtb_set_level(level::Level {
                    method: qcdata::XtbMethod::Gfn2Xtb,
                    ..self.xtb_level()
                });
            }
            Entry::Orbitals => {
                self.xtb.settings.task = CalcTask::Energy;
                let method = self.xtb_level().method;
                #[cfg(not(target_arch = "wasm32"))]
                let mlip_hybrid = method == qcdata::XtbMethod::Mlip
                    && reshiki_xtb_worker::INCLUDED
                    && self.appearance.mlip.electronic_properties
                    && self
                        .appearance
                        .mlip
                        .active_model(self.xtb.settings.mlip_model.as_deref())
                        .is_some();
                #[cfg(target_arch = "wasm32")]
                let mlip_hybrid = false;
                if !method.capabilities().orbitals && !mlip_hybrid {
                    self.xtb_set_level(level::Level {
                        method: qcdata::XtbMethod::Gfn2Xtb,
                        ..self.xtb_level()
                    });
                    self.status = "Switched to GFN2-xTB for orbitals".into();
                }
            }
            Entry::Rerun => {}
        }
        self.xtb.page = Page::Xtb;
        let _ = self.show_inspector_tab(super::InspectorTab::Predict);
        self.xtb_run()
    }

    fn xtb_run(&mut self) -> Task<Message> {
        if !self.xtb_can_start() {
            return Task::none();
        }
        self.xtb_sync_conformer_inversion();
        let Some((atoms, first)) = self
            .xtb_target()
            .and_then(|atoms| Some((atoms.clone(), *atoms.first()?)))
        else {
            self.xtb_show_selection_hint();
            return Task::none();
        };
        let settings = &conformers::effective(&self.xtb_card_settings(), &self.xtb.conformers);
        let (drawn, typed, spin_note) = self.xtb_card_charge(Some(first));
        let selected: std::collections::HashSet<u64> = self.tab.selected.iter().copied().collect();
        let fixed = if settings.hold_fixed && settings.task == CalcTask::Optimize {
            atoms
                .iter()
                .copied()
                .filter(|id| selected.contains(id))
                .collect()
        } else {
            vec![]
        };
        let config = match settings.config(drawn, typed, fixed) {
            Ok(config) => config,
            Err(reason) => {
                self.xtb_fail(state::Failure::Other(reason.into()));
                return Task::none();
            }
        };
        // ETKDG embeds one molecule. Metadynamics starts from the entire
        // 3D model, even when the drawing has separate ligands.
        if config.task == CalcTask::Conformers
            && self.xtb.conformers.sampler == conformers::Sampler::Etkdg
            && {
                let molecule = reshiki::molecule_names::component(&self.tab.doc, first);
                atoms.iter().any(|id| !molecule.contains(id))
            }
        {
            self.xtb_fail(state::Failure::Other(
                "Conformers needs a model of one molecule".into(),
            ));
            return Task::none();
        }
        let search = match config.task {
            CalcTask::Conformers => match self.xtb.conformers.config() {
                Ok(search) => Some(search),
                Err(reason) => {
                    self.xtb_fail(state::Failure::Other(reason));
                    return Task::none();
                }
            },
            _ => None,
        };
        let request = Request {
            atoms,
            config,
            spin_typed: typed && !settings.unpaired.trim().is_empty(),
            keep_full: false,
            start: None,
            search,
            ts: None,
            reaction: None,
        };
        let task = self.xtb_begin(request);
        if let Some(run) = &mut self.tab.xtb.run {
            run.model_notes.extend(spin_note);
        }
        task
    }

    /// Start `request`; its run replaces the card's last outcome.
    fn xtb_begin(&mut self, request: Request) -> Task<Message> {
        self.xtb_begin_from(request, None)
    }

    fn xtb_begin_from(&mut self, mut request: Request, launch: Option<Launch>) -> Task<Message> {
        if !CAN_RUN {
            self.xtb_fail(state::Failure::Other(
                unavailable().unwrap_or_default().into(),
            ));
            return Task::none();
        }
        self.tab.xtb.editing_setup = None;
        // A saved result may ask for more threads than this build has.
        request.config.threads = state::build_threads(request.config.threads);
        let outcome = self.tab.xtb.outcome.take();
        match (request.reaction.filter(|_| request.ts.is_none()), outcome) {
            (Some(arrow), Some(Outcome::Failed(failed)))
                if failed.ts().is_some_and(|ts| ts.arrow == arrow) =>
            {
                self.tab.xtb.ts_card.fallback_failure = Some(failed);
            }
            (None, _) => self.tab.xtb.ts_card.fallback_failure = None,
            _ => {}
        }
        if !browser::ready()
            && let Some(reason) = unavailable()
        {
            self.xtb_fail(state::Failure::Other(reason.into()));
            return Task::none();
        }
        if let Some(reason) = browser::refusal(request.config.task, request.config.method) {
            self.xtb_fail(state::Failure::Other(reason.into()));
            return Task::none();
        }
        let limit = browser::limit(request.config.task);
        if request.atoms.len() > limit {
            self.xtb_fail(state::Failure::TooMany {
                count: request.atoms.len(),
                limit,
            });
            return Task::none();
        }
        if request.search.is_some() {
            self.xtb.conformer_inversion_target = None;
            self.xtb.conformers.invert_undefined_stereo = false;
        }
        if request.ts.is_none() {
            self.xtb_end_preview();
        }
        let engine_label = if request.config.method == qcdata::XtbMethod::Mlip {
            self.appearance
                .mlip
                .active_model(request.config.mlip_model.as_deref())
                .map_or_else(|| "ML potential".into(), |m| m.name.clone())
        } else {
            "xTB".into()
        };
        self.tab.xtb.serial = self.tab.xtb.serial.wrapping_add(1);
        self.tab.xtb.run = Some(Run {
            serial: self.tab.xtb.serial,
            provider: browser::provider(),
            atoms: request.atoms,
            search: request.search.map(|config| conformers::Live {
                method: request.config.method,
                config,
                phase: Default::default(),
                stopping: false,
            }),
            ts: request.ts.map(ts::Live::new),
            config: request.config,
            spin_typed: request.spin_typed,
            keep_full: request.keep_full,
            start: request.start,
            launch: None,
            model: None,
            model_stage: None,
            model_notes: Vec::new(),
            generated: None,
            reaction: request.reaction,
            started: iced::time::Instant::now(),
            progress: Progress::default(),
            revision: (self.tab.file_epoch, self.tab.revision),
            preview: None,
            engine_label,
            label: String::new(),
            #[cfg(not(target_arch = "wasm32"))]
            cancel: Default::default(),
            handle: None,
        });
        self.xtb_ts_palette_started();
        self.xtb_vibrations_sync();
        match launch {
            Some(launch) => self.xtb_start(launch),
            None => self.xtb_launch(),
        }
    }

    /// Start the worker, or make the 3D model first.
    fn xtb_launch(&mut self) -> Task<Message> {
        if !CAN_RUN {
            return Task::none();
        }
        let Some(run) = &self.tab.xtb.run else {
            return Task::none();
        };
        let Some(&atom) = run.atoms.first() else {
            return Task::none();
        };
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(live) = &run.ts
            && let Some(parent) = live.request.refined_from()
        {
            let arrow = live.request.arrow;
            return match self.xtb_gxtb_launch(arrow, parent) {
                Some(launch) => {
                    self.xtb_gxtb_take_placed_hydrogens(arrow, parent, &launch.frame);
                    self.xtb_start(launch)
                }
                None => {
                    self.xtb_fail(state::Failure::Other(
                        "The saved GFN2-xTB calculation changed. Calculate the barrier again."
                            .into(),
                    ));
                    Task::none()
                }
            };
        }
        // A 2→2 search starts from both reactants in one model: their
        // encounter complex.
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let request = run
            .ts
            .as_ref()
            .map(|live| &live.request)
            .filter(|request| request.encounter());
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let encounter = request.is_some();
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
        let encounter = false;
        let doc = &self.tab.doc;
        // A species never runs in a 2→2 search's encounter complex, which
        // stays in the drawing until the search's result: it gets a model of
        // its own.
        let decision = if run.reaction.is_some()
            && !encounter
            && run.generated.is_none()
            && reshiki::calculation_model::in_encounter_complex(doc, atom)
        {
            if run.model.is_some() {
                Err(LaunchError::Science(science::ScienceError::Fragments))
            } else {
                stages::species_in_complex(doc, &run.atoms)
            }
        } else {
            // A run the user starts and a 2→2 search take the whole model,
            // which may hold a complex.
            stages::decide(
                doc,
                &run.atoms,
                run.config.charge,
                run.config.unpaired,
                encounter
                    || (run.reaction.is_none()
                        && run.search.as_ref().is_none_or(|live| {
                            live.config.sampler == conformers::Sampler::Metadynamics
                        })),
                run.generated.as_ref(),
                run.model.is_some(),
            )
        };
        // A complex already in the drawing for the same route and level is
        // reused; otherwise one is built.
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if let Some(request) = request
            && run.generated.is_none()
            && !matches!(&decision, Ok(Decision::Ready(launch))
            if reshiki::ts_search::encounter::reuses_complex(doc, &run.atoms, launch, |model, frame| {
                request.encounter_fits(model, frame)
            }))
        {
            return self.xtb_ts_encounter();
        }
        match decision {
            Ok(Decision::Ready(launch)) => {
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                if encounter {
                    self.xtb_ts_take_placed_hydrogens(atom, &launch.frame);
                }
                self.xtb_start(launch)
            }
            Ok(Decision::Cluster(model)) => {
                if let Some(run) = &mut self.tab.xtb.run {
                    run.generated = Some(*model);
                }
                self.xtb_launch()
            }
            Ok(Decision::Generate(generation)) => {
                let serial = self.tab.model_serial;
                let task = self.generate_model(
                    run.atoms.clone(),
                    reshiki::models3d::Display::Both,
                    generation,
                    run.reaction,
                );
                // Only a generation this call started: a refused start, such
                // as a shape the force field gets wrong, leaves another
                // molecule's job in place.
                let Some(key) = self
                    .tab
                    .model_job
                    .as_ref()
                    .filter(|_| self.tab.model_serial != serial)
                    .map(|job| job.key)
                else {
                    let engine = self
                        .tab
                        .xtb
                        .run
                        .as_ref()
                        .map_or("xTB", |r| r.engine_label.as_str())
                        .to_owned();
                    self.xtb_fail(state::Failure::Other(format!(
                        "{engine} not started · {}",
                        self.status
                    )));
                    return Task::none();
                };
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                let preserve_model_status = self
                    .tab
                    .model_job
                    .as_ref()
                    .is_some_and(|job| job.is_rough());
                #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
                let preserve_model_status = false;
                if let Some(run) = &mut self.tab.xtb.run {
                    run.model = Some(key);
                    run.started = iced::time::Instant::now();
                    if !preserve_model_status {
                        self.status = run.status();
                    }
                }
                self.error = false;
                task
            }
            Ok(Decision::Unavailable(_)) => {
                let engine = self
                    .tab
                    .xtb
                    .run
                    .as_ref()
                    .map_or("xTB", |r| r.engine_label.as_str())
                    .to_owned();
                self.xtb_fail(state::Failure::Other(format!(
                    "{engine} not started · {}",
                    self.status
                )));
                Task::none()
            }
            Err(LaunchError::Science(
                error @ (science::ScienceError::NoModel | science::ScienceError::StaleModel),
            )) => {
                let engine = run.engine_label.clone();
                let message = self.model_failure_message(&run.atoms).map_or_else(
                    || format!("{engine} not started: {error}"),
                    |message| format!("{engine} not started · {message}"),
                );
                self.xtb_fail(state::Failure::Other(message));
                Task::none()
            }
            Err(error) => {
                self.xtb_fail(state::Failure::Other(error.to_string()));
                Task::none()
            }
        }
    }

    pub(super) fn xtb_stage_model(&mut self, key: super::models3d::Key, model: CalculationModel) {
        if let Some(run) = &mut self.tab.xtb.run
            && run.model == Some(key)
        {
            run.generated = Some(model);
        }
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn xtb_model_stage(&mut self, key: super::models3d::Key, line: String) {
        if let Some(run) = &mut self.tab.xtb.run
            && run.launch.is_none()
            && run.model == Some(key)
        {
            run.model_stage = Some(line);
        }
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn xtb_model_spin(&mut self, key: super::models3d::Key, numbers: &[u8]) {
        if let Some(run) = &mut self.tab.xtb.run
            && run.launch.is_none()
            && run.model == Some(key)
            && !run.spin_typed
            && let Some(&first) = run.atoms.first()
        {
            let (_, multiplicity) = science::drawn_state(&self.tab.doc, first);
            let unpaired = reshiki::calculation_model::refine::unpaired_electrons(
                numbers,
                run.config.charge,
                multiplicity - 1,
            );
            if run.config.unpaired == unpaired {
                return;
            }
            run.config.unpaired = unpaired;
            run.model_notes
                .push(reshiki::calculation_model::refine::spin_note(unpaired));
        }
    }

    /// Why the model `key` must not be applied: the run that asked for it
    /// lost its provider. A model the user asked for is unaffected.
    pub(super) fn xtb_model_refused(&self, key: super::models3d::Key) -> Option<&'static str> {
        let run = self.tab.xtb.run.as_ref()?;
        (run.launch.is_none() && run.model == Some(key) && run.provider != browser::provider())
            .then_some(PROVIDER_CHANGED)
    }

    /// The model generation `key` ended, in any way (done, failed, dropped,
    /// canceled or replaced): a run waiting for it starts or stops.
    pub(super) fn xtb_model_finished(
        &mut self,
        key: super::models3d::Key,
        stopped: Option<&str>,
    ) -> Task<Message> {
        let waiting = self
            .tab
            .xtb
            .run
            .as_ref()
            .is_some_and(|run| run.launch.is_none() && run.model == Some(key));
        if !waiting {
            return Task::none();
        }
        if let Some(reason) = stopped {
            let engine = self
                .tab
                .xtb
                .run
                .as_ref()
                .map_or("xTB", |r| r.engine_label.as_str())
                .to_owned();
            self.xtb_fail(state::Failure::Other(format!(
                "{engine} not started · {reason}"
            )));
            Task::none()
        } else {
            self.xtb_launch()
        }
    }

    fn xtb_start(&mut self, mut launch: Launch) -> Task<Message> {
        if !CAN_RUN {
            return Task::none();
        }
        let (epoch, revision) = (self.tab.file_epoch, self.tab.revision);
        let Some(run) = &mut self.tab.xtb.run else {
            return Task::none();
        };
        if run.provider != browser::provider() {
            self.xtb_fail(state::Failure::Other(format!(
                "xTB not started · {PROVIDER_CHANGED}"
            )));
            return Task::none();
        }
        // A transition-state run may start from a saved path, not this model.
        if run.ts.is_none() {
            let mut built =
                stages::build_notes(&self.tab.doc, &launch, run.generated.as_ref()).to_vec();
            built.retain(|note| !run.model_notes.contains(note));
            built.dedup();
            run.model_notes.splice(0..0, built);
        }
        // Shortcuts can bypass Setup, and building a model can change the electron parity.
        if run.ts.is_none()
            && run.config.method == qcdata::XtbMethod::Mlip
            && let Some(model) = self
                .appearance
                .mlip
                .active_model(run.config.mlip_model.as_deref())
            && let Some(reason) = model.state_error(
                (run.config.charge, run.config.unpaired),
                run.config.mlip_model.is_some(),
            )
        {
            self.xtb_fail(state::Failure::Other(reason));
            return Task::none();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if run.search.is_some() {
            return self.xtb_search_start(launch);
        }
        let config = &run.config;
        let count = launch.frame.numbers.len();
        let limit = browser::limit(config.task);
        if count > limit {
            self.xtb_fail(state::Failure::TooMany { count, limit });
            return Task::none();
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if run.ts.is_some() {
            return self.xtb_ts_start(launch);
        }
        if let Some(start) = &run.start {
            if start.positions.len() != count
                || start.from.len() != count
                || !model_shows(&self.tab.doc, &launch.atoms, &start.from)
            {
                self.xtb_fail(state::Failure::Other(
                    "The 3D model moved after this calculation".into(),
                ));
                return Task::none();
            }
            launch.frame = Arc::new(Frame {
                positions_angstrom: start.positions.clone(),
                ..(*launch.frame).clone()
            });
        }
        #[cfg(not(target_arch = "wasm32"))]
        let mlip = (config.method == qcdata::XtbMethod::Mlip)
            .then(|| {
                self.appearance
                    .mlip
                    .to_worker_open(config.mlip_model.as_deref(), config.mlip_electronic)
            })
            .flatten();
        #[cfg(not(target_arch = "wasm32"))]
        if config.method == qcdata::XtbMethod::Mlip && mlip.is_none() {
            self.xtb_fail(state::Failure::Other(
                "No ML potential installed. Download or select a model in Settings → Calculations."
                    .into(),
            ));
            return Task::none();
        }
        let job = calculation_result::job(config, &mut launch);
        #[cfg(not(target_arch = "wasm32"))]
        let job = run::Job { mlip, ..job };
        #[cfg(not(target_arch = "wasm32"))]
        let method_tag = job
            .mlip
            .as_ref()
            .map(|m| m.model_name.as_str())
            .unwrap_or("xTB");
        #[cfg(target_arch = "wasm32")]
        let method_tag = "xTB";
        run.engine_label = method_tag.to_owned();
        run.label = format!("{method_tag} · {}", state::formula(&launch.frame.numbers));
        run.launch = Some(launch);
        run.revision = (epoch, revision);
        run.started = iced::time::Instant::now();
        let serial = run.serial;
        // The thread starts when the task first runs, never in a test that
        // drops the task.
        #[cfg(not(target_arch = "wasm32"))]
        let task = {
            let cancel = run.cancel.clone();
            let events =
                iced::futures::StreamExt::flatten(iced::futures::stream::once(async move {
                    run::start(job, cancel)
                }));
            Task::run(events, move |event| {
                Message::Xtb(Action::Event(serial, event))
            })
        };
        // Dropping the run aborts this task, whose future stops the browser's
        // worker as it drops.
        #[cfg(target_arch = "wasm32")]
        let task = Task::perform(crate::web::calculate_xtb(job), move |result| {
            Message::Xtb(Action::Event(
                serial,
                run::Event::Done(result.map(Arc::new)),
            ))
        });
        let (task, handle) = task.abortable();
        run.handle = Some(handle.abort_on_drop());
        self.status = run.status();
        self.error = false;
        task
    }

    fn xtb_event(&mut self, serial: u64, event: run::Event) -> Task<Message> {
        let current = (self.tab.file_epoch, self.tab.revision);
        let reaction_energy = self.tab.xtb.energy_state.running(serial);
        let Some(run) = self.tab.xtb.run.as_mut().filter(|run| run.serial == serial) else {
            return Task::none();
        };
        match event {
            run::Event::Tick | run::Event::Hessian => {
                run.progress.hessian |= matches!(event, run::Event::Hessian);
                self.status = run.status();
                self.error = false;
            }
            run::Event::Steps {
                first,
                energies,
                positions,
            } => {
                run.progress.push(first, &energies);
                let previous = run.preview.take();
                run.preview = (run.revision == current)
                    .then(|| {
                        let atom = *run.launch.as_ref()?.atoms.iter().flatten().next()?;
                        let mut doc = previous.unwrap_or_else(|| {
                            let mut doc = Box::new(self.tab.doc.clone());
                            if let Some(model) = &run.generated {
                                model.apply(&mut doc);
                            }
                            doc
                        });
                        preview_geometry(&mut doc, atom, &positions)?;
                        Some(doc)
                    })
                    .flatten();
                self.status = run.status();
                self.error = false;
            }
            // An answer queued before the page replaced its provider.
            run::Event::Done(_) if run.provider != browser::provider() => {
                self.xtb_fail(state::Failure::Other(format!(
                    "Result not applied · {PROVIDER_CHANGED}"
                )));
            }
            run::Event::Done(result) => match result.and_then(|report| pending(run, &report)) {
                Ok(pending) => {
                    self.tab.xtb.run = None;
                    #[cfg(not(target_arch = "wasm32"))]
                    if reaction_energy && pending.launch.atoms.iter().all(Option::is_none) {
                        return self.xtb_complete_added_hydrogen(pending);
                    }
                    self.xtb_store(pending, false);
                    if reaction_energy {
                        return self.xtb_reaction_energy_continue();
                    }
                }
                Err(failure) => self.xtb_fail(failure),
            },
        }
        if reaction_energy && let Some(progress) = self.tab.xtb.energy_state.progress() {
            self.status = format!("{progress} · {}", self.status);
        }
        Task::none()
    }

    /// End the run in flight, if any, with `failure`. The card and the
    /// results palette show it, keeping the request for Retry and Run again.
    fn xtb_fail(&mut self, failure: state::Failure) {
        self.tab
            .xtb
            .energy_state
            .stop("Reaction energy stopped: a species calculation failed");
        let run = self.tab.xtb.run.take();
        let atoms = run.as_ref().map_or_else(
            || self.xtb_target().unwrap_or_default(),
            |run| run.atoms.clone(),
        );
        let numbers = run
            .as_ref()
            .and_then(|run| run.launch.as_ref())
            .map(|launch| launch.frame.numbers.clone())
            .unwrap_or_default();
        let attempt = run
            .as_ref()
            .filter(|run| !run.atoms.is_empty())
            .map(Run::attempt);
        self.xtb_record_failure(failure, attempt, atoms, numbers);
    }

    fn xtb_record_failure(
        &mut self,
        failure: state::Failure,
        attempt: Option<Attempt>,
        atoms: Vec<u64>,
        numbers: Vec<u8>,
    ) {
        self.tab.xtb.editing_setup = None;
        let mut failed = Failed {
            failure,
            atoms,
            request: None,
            numbers,
            seconds: 0.,
            ts_search: None,
            revision: (self.tab.file_epoch, self.tab.revision),
        };
        if let Some(attempt) = attempt {
            failed.request = Some(attempt.request);
            failed.seconds = attempt.seconds;
            // An edit during the run retires Retry.
            failed.revision = attempt.revision;
        }
        let method = if let Some(request) = failed.ts() {
            request.method.label()
        } else if failed.method() == qcdata::XtbMethod::Mlip {
            "ML potential"
        } else {
            "xTB"
        };
        self.status = format!(
            "{method} calculation failed: {}",
            failed.explain(self.xtb_can_retry(&failed)).0
        );
        self.error = true;
        if failed
            .ts()
            .is_none_or(|ts| self.xtb_selected_reaction() == Some(ts.arrow))
        {
            self.tab.xtb.palette.open = true;
            self.tab.xtb.palette.previous = false;
            if self.tab.xtb.palette.view == View::Reaction {
                self.tab.xtb.palette.view = if failed.ts().is_some() {
                    View::Path
                } else {
                    View::Summary
                };
            }
            // The card's actions must show, so a collapsed dock opens.
            self.tab.xtb.palette.collapsed = false;
            self.xtb_reveal_results_dock();
        }
        self.tab.xtb.outcome = Some(Outcome::Failed(Box::new(failed)));
    }

    /// Cancel stops the worker (or the model generation) and applies nothing.
    pub(super) fn xtb_cancel(&mut self) -> Task<Message> {
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if self.xtb_scan_running() {
            return self.xtb_scan_action(ts::wh::Action::Cancel);
        }
        if self.xtb_scheme_running() {
            return self.xtb_scheme_action(ts::scheme::Action::Cancel);
        }
        if self.xtb_search_stop() {
            return Task::none();
        }
        let reaction_energy = self.tab.xtb.energy_state.stop("Reaction energy canceled");
        #[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
        if let Some(run) = self
            .tab
            .xtb
            .run
            .as_ref()
            .filter(|r| r.ts.as_ref().is_some_and(|ts| ts.discovery.is_some()))
        {
            run.cancel.cancel();
            self.status = "Stopping path search · keeping verified steps".into();
            return Task::none();
        }
        let Some(run) = self.tab.xtb.run.take() else {
            if reaction_energy {
                self.status = "Reaction energy canceled".into();
                self.error = false;
            }
            return Task::none();
        };
        if run.launch.is_none() {
            self.tab.model_job.take_if(|job| Some(job.key) == run.model);
        }
        self.status = if reaction_energy {
            "Reaction energy canceled"
        } else {
            "Calculation canceled"
        }
        .into();
        self.error = false;
        if run.ts.is_some() {
            return super::focus_drawing();
        }
        Task::none()
    }

    fn xtb_apply_anyway(&mut self) {
        if self.tab.drawing_edit_active() {
            self.status = "Finish the current edit, then apply".into();
            self.error = false;
            return;
        }
        if let Some(Outcome::Review(review)) = self.tab.xtb.outcome.take() {
            // A 2→2 search links its separated species as on the normal path.
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            let search = review
                .ts
                .as_ref()
                .zip(match &review.pending.result.settings {
                    qcdata::Settings::Xtb(settings) => Some(level::Level::of(settings)),
                    _ => None,
                })
                .map(|(session, level)| (session.arrow, level));
            self.xtb_store_with_session(review.pending, true, review.ts);
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            if let Some((arrow, level)) = search {
                self.xtb_link_encounter_search(arrow, level);
            }
        }
    }

    /// Store the result with its molecule and apply an optimized geometry,
    /// as one Undo step. Unless `forced`, a stereo change or an open edit
    /// stops at the review card instead.
    fn xtb_store(&mut self, pending: Pending, forced: bool) {
        self.xtb_store_with_session(pending, forced, None);
    }

    fn xtb_store_with_session(
        &mut self,
        pending: Pending,
        forced: bool,
        ts: Option<Rc<ts::Session>>,
    ) {
        let reaction_arrow = ts.as_ref().map(|session| session.arrow);
        // A completed search stays in the card when the dock was closed or
        // used to inspect another result during the run.
        let show_result =
            reaction_arrow.is_none_or(|arrow| self.xtb_palette_follows_live_ts(arrow));
        let same_file = pending.source_epoch == Some(self.tab.file_epoch);
        let energy_arrow = pending
            .energy_serial
            .filter(|_| same_file)
            .and_then(|serial| {
                self.tab
                    .xtb
                    .energy_state
                    .placement_arrow(&self.tab.doc, serial)
            });
        // Only a reaction energy run's species replace a 2→2 search's
        // encounter complex. A reactant of a re-run, or one run again on its
        // own, keeps its geometry with its result, until a search's own
        // result replaces the complex.
        let withheld = !pending
            .energy_serial
            .is_some_and(|serial| self.tab.xtb.energy_state.energy_only(serial))
            && pending
                .generated
                .as_ref()
                .is_some_and(|model| model.replaces_encounter());
        let mut prepared = match calculation_result::prepare_store(
            &self.tab.doc,
            StoreInput {
                launch: &pending.launch,
                frames: &pending.frames,
                result: &pending.result,
                generated: pending.generated.as_ref(),
                accepted: pending.accepted.as_deref(),
                pushed: pending.pushed,
                same_source: same_file,
                segments: ts
                    .as_deref()
                    .map_or(&[][..], ts::Session::discovered_segments),
                energy_arrow,
                withheld,
            },
        ) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.xtb_store_failed(pending, error.to_string());
                return;
            }
        };
        let details = prepared.details();
        let mut notes = pending.notes.clone();
        notes.extend(
            details
                .segment_errors
                .iter()
                .map(|reason| format!("Could not save a path step: {reason}")),
        );
        let reasons = match prepared.decision(&pending.launch, &pending.frames, forced) {
            StoreDecision::Proceed => Some(Vec::new()),
            StoreDecision::ProceedForced => None,
            StoreDecision::ProceedWithNote(note) => {
                notes.push(note.into());
                None
            }
            StoreDecision::PauseForStereoReview(Ok(changes)) => Some(
                changes
                    .iter()
                    .map(|change| {
                        state::describe(change, |id| self.xtb_atom_name(&pending.launch.atoms, id))
                    })
                    .collect(),
            ),
            StoreDecision::PauseForStereoReview(Err(error)) => {
                Some(vec![format!("The stereo check could not run: {error}.")])
            }
        };
        if let Some(mut reasons) = reasons {
            if self.tab.drawing_edit_active() {
                reasons.push("An edit was open when the calculation finished.".into());
            }
            if let Some(first) = reasons.first() {
                self.xtb_set_molecule_feedback(
                    format!("{} · nothing applied", first.trim_end_matches('.')),
                    &pending.launch.atoms,
                );
                self.tab.xtb.outcome = Some(Outcome::Review(Box::new(Review {
                    pending,
                    reasons,
                    ts,
                })));
                return;
            }
        }
        if details.unconverged_push {
            notes.push(
                "The re-optimization did not converge: the accepted structure is unchanged.".into(),
            );
        }
        if let Some(error) = &details.geometry_error {
            notes.push(format!("The geometry was not applied: {error}."));
        }
        let (doc, details) = prepared.for_figure_refresh();
        if details.geometry_applied {
            ts::retag(doc, &pending.launch.atoms, Some(&pending.result.settings));
        }
        if let Some(orbitals) = &details.orbitals {
            orbitals.relink(doc, &pending.launch.atoms, &details.result_key);
        }
        let reaction = details.reaction_arrow;
        let mut reset_profile_zero = same_file
            && reaction_arrow.or(reaction).is_some_and(|arrow| {
                self.xtb_refresh_reaction_profile(doc, arrow, pending.energy_serial)
            });
        let single_path = ts.as_deref().and_then(|session| {
            let stored = details.stored(doc)?;
            self.xtb_single_path_state(doc, &stored.result, session)
        });
        let before = &self.tab.doc;
        if let Some(path) = &single_path
            && reaction.is_some_and(|arrow| {
                ts::bound_arrow(before, arrow, &pending.launch.atoms).is_some()
            })
        {
            reset_profile_zero |=
                path.refresh_linked_profiles(before, doc, self.appearance.energy_unit);
        }
        let changed = *doc != *before;
        let committed = calculation_result::commit_store(prepared);
        if changed {
            self.tab.erase_stroke = false;
        }
        self.prepare_document_change(changed);
        let committed = match committed {
            Ok(committed) => committed,
            Err(rejection) => {
                self.reject_edit(rejection);
                self.xtb_store_failed(pending, self.status.clone());
                return;
            }
        };
        self.tab.doc = committed.document;
        self.commit_changed(committed.edit, false);
        if self.error {
            self.xtb_store_failed(pending, self.status.clone());
            return;
        }
        let applied = committed.details.geometry_applied;
        if let Some(result) = committed
            .details
            .stored(&self.tab.doc)
            .map(|s| s.result.clone())
        {
            self.tab.xtb.remember(&result, Arc::new(pending.info));
            if let Some(ts) = ts {
                self.tab.xtb.ts_sessions.remember(&result, ts);
                if let Some(path) = single_path {
                    self.tab.xtb.single_path = Some(path);
                }
                if show_result && self.tabs.temporary_depth == 0 {
                    self.tab.xtb.palette.collapsed = false;
                }
            }
            if show_result {
                self.xtb_show_result(&result);
            }
            // After a push the question was the imaginary mode: show its answer.
            if pending.pushed && applied {
                self.tab.xtb.palette.view = results::View::Vibrations;
            }
        }
        let status_prefix = match &pending.result.settings {
            qcdata::Settings::Xtb(s) if s.method == qcdata::XtbMethod::Mlip => s
                .mlip
                .as_ref()
                .map(|m| m.model_name.as_str())
                .unwrap_or("ML potential"),
            _ => "xTB",
        };
        if applied {
            let energy = pending.line.split(" · ").next().unwrap_or_default();
            self.xtb_set_molecule_status(
                format!(
                    "Applied {status_prefix} geometry · {energy} · {} undoes",
                    undo_key()
                ),
                &pending.launch.atoms,
            );
        } else if let Some(arrow) = reaction_arrow {
            let status = pending.line.clone();
            self.tab.xtb.ts_card.status =
                Some((arrow, ts::card::Status::TransitionState, status.clone()));
            self.status = status;
        } else {
            self.xtb_set_molecule_status(
                format!("{status_prefix} · {}", pending.line),
                &pending.launch.atoms,
            );
        }
        if reset_profile_zero {
            self.note_profile_zero_reset();
        }
        self.tab.xtb.outcome = Some(Outcome::Done {
            atoms: pending.launch.atoms.into_iter().flatten().collect(),
            line: pending.line,
            notes,
        });
    }

    fn xtb_store_failed(&mut self, mut pending: Pending, reason: String) {
        let failure = state::Failure::Other(reason);
        if let Some(attempt) = pending.attempt.take() {
            let atoms = pending.launch.atoms.into_iter().flatten().collect();
            self.xtb_record_failure(
                failure,
                Some(attempt),
                atoms,
                pending.launch.frame.numbers.clone(),
            );
        } else {
            self.xtb_fail(failure);
        }
    }

    /// "C3" for the third frame atom, and the drawing's CIP code there.
    fn xtb_atom_name(&self, atoms: &[Option<u64>], id: u64) -> (String, Option<String>) {
        state::stereo_atom_name(&self.tab.doc, atoms, id)
    }
}

impl Run {
    fn attempt(&self) -> Attempt {
        Attempt {
            request: Box::new(Request {
                atoms: self.atoms.clone(),
                config: self.config.clone(),
                spin_typed: self.spin_typed,
                keep_full: self.keep_full,
                start: self.start.clone(),
                search: self.search.as_ref().map(|live| live.config.clone()),
                ts: self.ts.as_ref().map(|live| live.request.clone()),
                reaction: self.reaction,
            }),
            seconds: self.seconds(),
            revision: self.revision,
        }
    }

    fn seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn status(&self) -> String {
        if self.launch.is_none()
            && let Some(line) = &self.model_stage
        {
            return format!("{} · {line}", self.engine_label);
        }
        if let Some(live) = &self.ts {
            return format!("{} · {}", live.request.method.label(), live.line());
        }
        if self.launch.is_none() {
            return format!(
                "{} · making the 3D model first (MMFF94s)",
                self.engine_label
            );
        }
        if let Some(live) = &self.search {
            return format!("{} · {}", self.label, live.line(self.seconds()));
        }
        format!(
            "{} · {}",
            self.label,
            self.progress
                .line_for(self.config.task, &self.engine_label, self.seconds())
        )
    }
}

/// The document with the model of `atom`'s molecule at `positions` (Å,
/// frame order), shown beside the drawing if it was 2D only.
pub(super) fn preview(doc: &Document, atom: u64, positions: &[[f64; 3]]) -> Option<Document> {
    let mut doc = doc.clone();
    preview_geometry(&mut doc, atom, positions)?;
    Some(doc)
}

fn preview_geometry(doc: &mut Document, atom: u64, positions: &[[f64; 3]]) -> Option<()> {
    let index = doc
        .models
        .iter()
        .position(|m| m.linked_atoms.contains(&atom))?;
    let model = doc.models.get_mut(index)?;
    if !model.set_frame_positions(positions) {
        return None;
    }
    // A model shown as 2D only appears beside the drawing while it moves.
    if model.display == reshiki::models3d::Display::TwoD {
        reshiki::models3d::set_display(doc, index, reshiki::models3d::Display::Both);
    }
    Some(())
}

/// The time now, as results store it (UTC, to the second).
fn finished_now() -> Option<String> {
    // Chrono has no clock in this browser build.
    #[cfg(target_arch = "wasm32")]
    let now = chrono::DateTime::from_timestamp_millis(js_sys::Date::now() as i64)?;
    #[cfg(not(target_arch = "wasm32"))]
    let now = chrono::Utc::now();
    Some(now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

/// The result to store from a finished run.
fn pending(run: &mut Run, report: &run::Report) -> Result<Pending, state::Failure> {
    let launch = run
        .launch
        .clone()
        .ok_or_else(|| state::Failure::Other("the run finished before it started".into()))?;
    let converted = calculation_result::from_report(&run.config, &launch, report, || {
        calculation_result::ReportMetadata {
            seconds: run.seconds(),
            finished: finished_now(),
            keep_full: run.keep_full,
        }
    })
    .map_err(|error| state::Failure::Other(error.to_string()))?;
    let calculation_result::ConvertedReport { result, frames } = converted;
    let optimized = run.config.task.optimizes();
    let computed = &report.computed;
    let mut notes = run.model_notes.clone();
    if optimized && report.positions.len() * report.energies.len() > qcdata::MAX_TRAJECTORY_ATOMS {
        notes.push("The full optimization path exceeds the trajectory storage limit. Kept step energies and the final geometry.".into());
    }
    if let Some(warning) = computed.orbitals.as_ref().and_then(|orbitals| {
        reshiki::xtb_data::valence_spin_warning(
            run.config.method,
            &launch.frame.numbers,
            &orbitals.core_electrons,
            computed.settings.uhf,
        )
    }) {
        // It states the spin xTB used; the all-electron one would contradict it.
        #[cfg(feature = "xtb")]
        {
            let all_electron = reshiki::calculation_model::refine::spin_note(run.config.unpaired);
            notes.retain(|note| *note != all_electron);
        }
        notes.push(warning);
    }
    if computed.near_degenerate {
        notes.push(state::NEAR_DEGENERATE.into());
    }
    let info = RunInfo {
        gap_ev: computed.homo_lumo_gap_ev,
        near_degenerate: computed.near_degenerate,
        evaluations: report.evaluations.clone(),
        numerics: computed.numerics.clone(),
    };
    let line = state::summary(
        report.energy,
        computed.homo_lumo_gap_ev,
        optimized.then_some((report.converged, report.steps)),
        result.vibrations.as_ref(),
    );
    let source_epoch =
        (run.reaction.is_some() || run.generated.is_some()).then_some(run.revision.0);
    Ok(Pending {
        pushed: run.start.is_some(),
        accepted: run.start.as_ref().map(|start| start.from.clone()),
        info,
        launch,
        frames,
        result,
        line,
        notes,
        attempt: None,
        generated: run.generated.take(),
        energy_serial: run.reaction.map(|_| run.serial),
        source_epoch,
    })
}

#[cfg(all(not(target_arch = "wasm32"), any(test, feature = "xtb")))]
pub(super) use run::Event as RunEvent;
#[cfg(test)]
pub(super) use run::{Report as RunReport, example_computed, example_engine};

#[cfg(test)]
impl App {
    /// The job the run in flight sends its worker, once its input is ready.
    pub(super) fn xtb_job(&self) -> Option<run::Job> {
        let run = self.tab.xtb.run.as_ref()?;
        Some(job(&run.config, &run.launch.as_ref()?.frame, vec![]))
    }

    /// Answer the run in flight as its worker would.
    pub(super) fn xtb_answer(&mut self, event: run::Event) {
        let serial = self.tab.xtb.run.as_ref().expect("a run in flight").serial;
        let _ = self.update(Message::Xtb(Action::Event(serial, event)));
    }
}

#[cfg(test)]
mod tests;
