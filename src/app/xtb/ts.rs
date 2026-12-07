//! Transition-state searches and reaction-path previews from the reaction arrow.
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use super::Action as XtbAction;
use super::level::{self, Level};
use super::{is, state};
use crate::app::{App, Message};
use iced::Task;
use iced::time::Instant;
use reshiki::document::Document;
use reshiki::qcdata::{
    self, CalcResult, Frame, Task as CalcTask, TransitionStateContext, TransitionStateId,
    TransitionStateRun, XtbMethod,
};
use reshiki::reactions::ts_plan::TsPlan;
use reshiki::reactions::{Reaction, Role};
use reshiki::science::ScienceError;
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::Duration;

pub(super) mod card;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
mod encounter;

/// Whether `atom` is in a 2→2 search's encounter complex, a model a
/// reaction species never runs in.
pub(in crate::app) fn in_encounter_complex(doc: &Document, atom: u64) -> bool {
    doc.models
        .iter()
        .any(|model| model.encounter.is_some() && model.linked_atoms.contains(&atom))
}
pub(super) mod energy;
pub(in crate::app) mod export;
pub(in crate::app) mod irc;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
mod job;
pub(in crate::app) mod orbital_diagram;
pub(in crate::app) mod path_animation;
pub(in crate::app) mod profile;
mod refine;
pub(in crate::app) mod review;
pub(in crate::app) mod scheme;
pub(in crate::app) mod thumbnails;
pub(super) mod view;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(in crate::app) mod walsh;
pub(in crate::app) mod wh;

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(super) use job::Event;

/// After new coordinates from a calculation at `settings` are committed to
/// `atoms`: each encounter complex they moved holds that level's geometry
/// now. Every coordinate commit calls this.
pub(super) fn retag(
    doc: &mut Document,
    atoms: &[Option<u64>],
    settings: &reshiki::qcdata::Settings,
) {
    let reshiki::qcdata::Settings::Xtb(settings) = settings else {
        return;
    };
    let level = Level::of(settings);
    for complex in doc.models.iter_mut().filter_map(|model| {
        let moved = atoms.iter().flatten().any(|&id| model.contains(id));
        model.encounter.as_mut().filter(|_| moved)
    }) {
        complex.method = level.method;
        complex.solvent = level.solvent.map(str::to_owned);
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    Walsh(walsh::Action),
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    Scan(wh::Action),
    Card(card::Action),
    OrbitalDiagram(orbital_diagram::Action),
    Scheme(scheme::Action),
    PlaceEnergyProfile(Option<u64>),
    EditEnergyProfile(u64, profile::Edit),
    Calculate(u64),
    MarkRestingState(bool),
    RefineGxtb(u64, Arc<CalcResult>),
    Review(review::Mode, Option<u64>),
    ReviewMap(u64),
    /// Follow the orbitals on a rigid path, for a search that found no path to follow.
    FollowOrbitals(u64),
    ReviewSheet(review::Action),
    Retry(u64, Retry),
    ShowWhere(u64),
    ReachedEndpoint,
    Image(usize),
    Profile(irc::Profile),
    PlayIrc,
    IrcTick,
    IrcSeek(usize),
    IrcStep(i32),
    IrcMode(crate::app::animation::PlaybackMode),
    IrcSpeed(crate::app::animation::PlaybackSpeed),
    IrcView(irc::viewer::Action),
    ExportIrc,
    Export,
    Tick,
    Animation(path_animation::Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Retry {
    FinerPath,
    RefineHighest,
    Gxtb(TransitionStateId),
}

const SCF_RETRY_WARNING: &str = "SCF retries";
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
const SCF_VERIFICATION_WARNING: &str = "SCF barrier verification";
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
const SCF_ENDPOINT_WARNING: &str = "Barrier unverified because endpoints used SCF retry settings";

#[derive(Clone, Debug)]
pub(crate) struct FailedSearch {
    band: Vec<reshiki_optimize::ts::Minimum>,
    scf_warning: Option<String>,
}

#[derive(Clone)]
pub(super) struct Request {
    pub method: XtbMethod,
    /// The ALPB solvent of every potential in the search; `None` is the gas phase.
    pub solvent: Option<&'static str>,
    pub arrow: u64,
    pub free_energy: bool,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    endpoint_fallback: Option<Vec<energy::Species>>,
    bonds: card::BondChanges,
    pub context: TransitionStateContext,
    pub display_title: Option<String>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    plan: TsPlan,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    drawings: scheme::run::Drawings,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub images: usize,
    /// The encounter complex's moved hydrogens, (donor, hydrogen, acceptor)
    /// frame indices, which the search moves as placed.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    placed_hydrogens: Vec<[usize; 3]>,
    retry: Option<Retry>,
}

impl Request {
    pub(super) fn level(&self) -> Level {
        Level {
            method: self.method,
            solvent: self.solvent,
        }
    }

    /// A 2→2 search, which starts from the reactants' encounter complex.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn encounter(&self) -> bool {
        self.plan.shape == (2, 2)
    }

    /// Whether `model`, launched as `frame`, is an encounter complex for
    /// this search's route and level.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn encounter_fits(
        &self,
        model: &reshiki::models3d::Model3d,
        frame: &reshiki::qcdata::Frame,
    ) -> bool {
        encounter::fits(model, &self.plan, self.level(), self.free_energy, frame)
    }

    pub(super) fn refined_from(&self) -> Option<TransitionStateId> {
        match self.retry {
            Some(Retry::Gxtb(parent)) => Some(parent),
            _ => None,
        }
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    fn endpoint_task(&self) -> super::CalcTask {
        if self.free_energy {
            super::CalcTask::OptFreq
        } else {
            super::CalcTask::Optimize
        }
    }
}

#[cfg_attr(
    not(all(not(target_arch = "wasm32"), feature = "xtb")),
    allow(dead_code)
)]
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Stage {
    #[default]
    Endpoints,
    Idpp,
    Neb,
    Saddle,
    Irc,
    Thermochemistry,
}

impl Stage {
    fn step_index(self) -> usize {
        match self {
            Self::Endpoints => 0,
            Self::Idpp | Self::Neb => 1,
            Self::Saddle => 2,
            Self::Irc => 3,
            Self::Thermochemistry => 4,
        }
    }
}

const STEP_LABELS: [&str; 5] = [
    "Building both ends",
    "Finding a path",
    "Refining the transition state",
    "Checking where it leads",
    "Frequencies at both ends",
];

#[derive(Debug, PartialEq, Eq)]
enum StepState {
    Done(Option<Duration>),
    Current(Duration),
    Skipped,
    Todo,
}

pub(super) struct Live {
    pub request: Request,
    pub energies: Vec<f64>,
    reused_path: bool,
    pub(super) discovery: Option<String>,
    irc_skipped: bool,
    scf_retry_temperature_k: Option<f64>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    failed_search: Option<FailedSearch>,
    stage: Stage,
    stage_started: Instant,
    finished_steps: [Option<Duration>; STEP_LABELS.len()],
    iteration: Option<usize>,
    step: Option<usize>,
    forward: bool,
}

impl Live {
    // These are the engine's default iteration limits.
    const NEB_LIMIT: usize = 300;
    const SADDLE_LIMIT: usize = 100;

    pub(super) fn new(request: Request) -> Self {
        let reused_path = request.retry == Some(Retry::RefineHighest);
        Self {
            request,
            energies: Vec::new(),
            reused_path,
            discovery: None,
            irc_skipped: false,
            scf_retry_temperature_k: None,
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            failed_search: None,
            stage: if reused_path {
                Stage::Saddle
            } else {
                Stage::Endpoints
            },
            stage_started: Instant::now(),
            finished_steps: [None; STEP_LABELS.len()],
            iteration: None,
            step: None,
            forward: true,
        }
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    fn advance(&mut self, stage: Stage, now: Instant) {
        if self.stage.step_index() != stage.step_index() {
            if let Some(elapsed) = self.finished_steps.get_mut(self.stage.step_index()) {
                *elapsed.get_or_insert(Duration::ZERO) +=
                    now.saturating_duration_since(self.stage_started);
            }
            self.stage_started = now;
            self.step = None;
        }
        self.scf_retry_temperature_k = None;
        self.stage = stage;
    }

    fn steps(&self, now: Instant) -> impl Iterator<Item = (&'static str, StepState)> + '_ {
        let len = 4 + usize::from(self.request.free_energy);
        STEP_LABELS
            .into_iter()
            .zip(self.finished_steps)
            .take(len)
            .enumerate()
            .map(move |(index, (label, elapsed))| {
                let state = if index == self.stage.step_index() {
                    StepState::Current(
                        elapsed.unwrap_or_default()
                            + now.saturating_duration_since(self.stage_started),
                    )
                } else if (index == Stage::Neb.step_index()
                    && self.request.refined_from().is_some())
                    || (index == Stage::Irc.step_index() && self.irc_skipped && elapsed.is_none())
                {
                    StepState::Skipped
                } else if let Some(elapsed) = elapsed {
                    StepState::Done(Some(elapsed))
                } else if index < Stage::Saddle.step_index() && self.reused_path {
                    StepState::Done(None)
                } else {
                    StepState::Todo
                };
                (label, state)
            })
    }

    pub fn line(&self) -> String {
        let label = STEP_LABELS
            .get(self.stage.step_index())
            .copied()
            .unwrap_or_default();
        let line = if let Some(discovery) = &self.discovery {
            format!("{discovery} · {label}")
        } else if self.stage == Stage::Neb
            && let Some(iteration) = self.iteration
        {
            format!("{label} · iteration {iteration}")
        } else if let Some(step) = self.step {
            format!("{label} · step {step}")
        } else {
            label.into()
        };
        match self.scf_retry_temperature_k {
            Some(temperature) => format!("{line} · SCF retried at {temperature} K"),
            None => line,
        }
    }

    fn small_reaction(&self) -> bool {
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        return self.request.plan.atoms <= 30;
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
        false
    }

    pub fn fraction(&self) -> Option<f32> {
        let part =
            |step: Option<usize>, limit: usize| step.unwrap_or(0).min(limit) as f32 / limit as f32;
        Some(match self.stage {
            Stage::Endpoints => return None,
            Stage::Idpp => 0.1,
            Stage::Neb => 0.15 + 0.5 * part(self.iteration, Self::NEB_LIMIT),
            Stage::Saddle => 0.65 + 0.15 * part(self.step, Self::SADDLE_LIMIT),
            Stage::Irc => {
                let branch = if self.forward { 0.8 } else { 0.9 };
                branch
                    + 0.1
                        * part(
                            self.step,
                            reshiki_optimize::ts::TsOptions::default().irc_max_steps,
                        )
            }
            Stage::Thermochemistry => 0.99,
        })
    }
}

/// Worker data for storing the result and previewing the NEB band in this session.
#[derive(Clone, Debug)]
struct Extras {
    discovered_path: Option<Arc<scheme::run::DiscoveredPath>>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    endpoint_energies_hartree: [f64; 2],
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    endpoint_thermo: Option<[Option<reshiki::qcdata::Thermo>; 2]>,
    image_positions: Vec<Vec<[f64; 3]>>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    neb_converged: bool,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    candidate: Option<reshiki_optimize::ts::SaddleCandidate>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    reached_positions_angstrom: Vec<[f64; 3]>,
    saddle_converged: bool,
    num_imaginary: usize,
    diagnostics: Vec<(String, String)>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    irc: Option<reshiki::qcdata::IrcPath>,
    connects: bool,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    forming: Vec<[usize; 2]>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    breaking: Vec<[usize; 2]>,
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    worker_frequencies: Vec<f64>,
    climbing: usize,
    engine_imaginary: Option<f64>,
}

pub(super) struct Session {
    extras: Extras,
    pub(super) arrow: u64,
    freshness: Cell<Option<((u64, u64), bool)>>,
}

impl Session {
    fn stale(&self, doc: &Document, search: &TransitionStateRun, revision: (u64, u64)) -> bool {
        if let Some((at, stale)) = self.freshness.get()
            && at == revision
        {
            return stale;
        }
        let stale = saved_search_stale(doc, search);
        self.freshness.set(Some((revision, stale)));
        stale
    }

    pub(super) fn image(&self, index: usize) -> Option<Vec<[f64; 3]>> {
        self.extras.image_positions.get(index).cloned()
    }

    fn can_refine(&self, result: &CalcResult) -> bool {
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        return self.refinement_candidate(result).is_some();
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
        {
            let _ = result;
            false
        }
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    fn refinement_candidate(
        &self,
        result: &CalcResult,
    ) -> Option<&reshiki_optimize::ts::SaddleCandidate> {
        if matches!(
            &result.status,
            reshiki::qcdata::Status::NotConverged { reason }
                | reshiki::qcdata::Status::Failed { reason }
                if reason.starts_with("engine/worker imaginary frequency counts disagree")
        ) {
            return None;
        }
        let candidate = self.extras.candidate.as_ref()?;
        let energies = path_energies(result);
        let atoms = result.trajectory.as_ref()?.numbers.len();
        let dimensions = atoms.checked_mul(3)?;
        (self.extras.num_imaginary >= 2
            && atoms > 0
            && saved_search(result).is_none_or(|search| search.arrow == Some(self.arrow))
            && (5..=24).contains(&energies.len())
            && self.extras.image_positions.len() == energies.len()
            && self
                .extras
                .image_positions
                .iter()
                .all(|image| image.len() == atoms)
            && candidate.positions.len() == dimensions
            && candidate.hessian.len() == dimensions.checked_mul(dimensions)?)
        .then_some(candidate)
    }
}

#[derive(Default)]
pub(super) struct Sessions(Vec<(Weak<CalcResult>, Rc<Session>)>);

impl Sessions {
    pub(super) fn get(&self, result: &Arc<CalcResult>) -> Option<&Rc<Session>> {
        self.0
            .iter()
            .find(|(weak, _)| is(weak, result))
            .map(|(_, ts)| ts)
    }

    pub(super) fn remember(&mut self, result: &Arc<CalcResult>, session: Rc<Session>) {
        self.0.retain(|(weak, _)| weak.strong_count() > 0);
        self.0.push((Arc::downgrade(result), session));
    }
}

pub(super) fn is_ts(result: &CalcResult) -> bool {
    result.task == CalcTask::TransitionState
}

pub(super) fn saved_search(result: &CalcResult) -> Option<&TransitionStateRun> {
    result.run.as_ref()?.transition_state.as_deref()
}

fn endpoint_chemistry(doc: &Document, reaction: &Reaction, role: Role) -> String {
    let members: HashSet<_> = reaction
        .participants(role)
        .iter()
        .flat_map(|participant| participant.atoms.iter().copied())
        .collect();
    let mut atoms: Vec<_> = doc
        .atoms
        .iter()
        .filter(|atom| members.contains(&atom.id))
        .collect();
    // Insertion reassigns drawing IDs, so break map-number ties in drawing order.
    atoms.sort_by_key(|atom| atom.map_num);
    let ids: Vec<_> = atoms.iter().map(|atom| atom.id).collect();
    format!(
        "{:x}",
        Sha256::digest(reshiki::science::baseline(doc, &ids))
    )
}

pub(super) fn bound_arrow(doc: &Document, arrow: u64, atoms: &[Option<u64>]) -> Option<u64> {
    if !review::reaction_arrow(doc, arrow) {
        return None;
    }
    let reaction = reshiki::reaction_mapping::reaction(doc, arrow).ok()?;
    let mut linked = atoms.iter().flatten().peekable();
    linked.peek()?;
    // One molecule, or a 2→2 search's complex of both reactants.
    let side = |side: &[reshiki::reactions::Participant]| {
        linked.clone().all(|id| {
            side.iter()
                .any(|participant| participant.atoms.contains(id))
        })
    };
    let complex = reaction.reactants.len() == 2 && side(&reaction.reactants);
    (complex
        || reaction
            .reactants
            .iter()
            .chain(&reaction.products)
            .any(|participant| linked.clone().all(|id| participant.atoms.contains(id))))
    .then_some(arrow)
}

pub(super) fn not_verified(result: &CalcResult) -> bool {
    is_ts(result) && saved_search(result).is_none_or(|search| search.context.is_none())
}

fn saved_search_stale(doc: &Document, search: &TransitionStateRun) -> bool {
    let (Some(arrow), Some(context)) = (search.arrow, &search.context) else {
        return true;
    };
    let Ok(reaction) = reshiki::reaction_mapping::reaction(doc, arrow) else {
        return true;
    };
    let Ok(plan) = review::current_plan(doc, arrow) else {
        return true;
    };
    // Fresh means the saved route still fits the drawing: the same bonds
    // change and each atom gives and gets as many H. Which donor fed which
    // acceptor was the run's own choice, pinned or by least motion, and is
    // not solved again here.
    let drawn = card::BondChanges::from_plan(doc, &plan).0;
    drawn.formed != search.mapping.formed
        || drawn.broken != search.mapping.broken
        || !card::same_hydrogen_sites(&drawn, &search.mapping)
        || context.reactant_chemistry != endpoint_chemistry(doc, reaction, Role::Reactant)
        || context.product_chemistry != endpoint_chemistry(doc, reaction, Role::Product)
}

pub(super) fn placement_arrow(doc: &Document, result: &CalcResult) -> Option<u64> {
    let search = saved_search(result)?;
    let arrow = search.arrow?;
    (!saved_search_stale(doc, search)).then_some(arrow)
}

impl App {
    /// What a saved path checks for freshness: both endpoints' chemistry and the
    /// drawn bond changes of this arrow, as a search records them at its start.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(super) fn xtb_path_identity(
        &self,
        arrow: u64,
    ) -> Option<(
        TransitionStateContext,
        reshiki::qcdata::TransitionStateMapping,
    )> {
        let doc = &self.tab.doc;
        let plan = review::current_plan(doc, arrow).ok()?;
        let reaction = reshiki::reaction_mapping::reaction(doc, arrow).ok()?;
        let label = self.xtb_reaction_label(arrow);
        Some((
            TransitionStateContext {
                reactant_chemistry: endpoint_chemistry(doc, reaction, Role::Reactant),
                product_chemistry: endpoint_chemistry(doc, reaction, Role::Product),
                title: label.stored_title(),
                reactant: label.first_reactant().unwrap_or("Reaction").to_owned(),
                endpoint_complex: Some(plan.shape != (1, 1)),
            },
            card::BondChanges::from_plan(doc, &plan).0,
        ))
    }

    pub(super) fn xtb_ts_search_stale(&self, result: &Arc<CalcResult>) -> bool {
        self.xtb_ts_search_stale_in(&self.tab.doc, result)
    }

    fn xtb_ts_search_stale_in(&self, doc: &Document, result: &Arc<CalcResult>) -> bool {
        let Some(search) = saved_search(result) else {
            return true;
        };
        if std::ptr::eq(doc, &self.tab.doc)
            && let Some(session) = self.tab.xtb.ts_sessions.get(result)
        {
            session.stale(doc, search, (self.tab.file_epoch, self.tab.revision))
        } else {
            saved_search_stale(doc, search)
        }
    }

    pub(super) fn xtb_ts_reference(
        &self,
        result: &Arc<CalcResult>,
        arrow: Option<u64>,
    ) -> Option<&'static str> {
        let complex = saved_search(result)
            .and_then(|search| search.context.as_ref()?.endpoint_complex)
            .or_else(|| {
                let arrow = arrow.filter(|_| !self.xtb_ts_search_stale(result))?;
                Some(self.xtb_reaction_label(arrow).has_multiple_species())
            });
        (complex == Some(true)).then_some(view::OPTIMIZED_COMPLEX)
    }

    pub(super) fn xtb_saved_reaction_title(
        &self,
        result: &CalcResult,
        arrow: Option<u64>,
    ) -> String {
        saved_search(result)
            .and_then(|search| search.context.as_ref())
            .map(|context| context.title.clone())
            .or_else(|| arrow.map(|arrow| self.xtb_reaction_label(arrow).stored_title()))
            .unwrap_or_else(|| "Reaction".into())
    }
}

pub(super) fn path_energies(result: &CalcResult) -> &[f64] {
    result
        .trajectory
        .as_ref()
        .filter(|_| is_ts(result))
        .map_or(&[], |path| &path.energies_hartree)
}

fn optimized_reactant_energy(result: &CalcResult) -> Option<f64> {
    saved_search(result)
        .and_then(|search| search.endpoint_energies_hartree.map(|[r, _]| r))
        .or_else(|| path_energies(result).first().copied())
}

/// A saved TS links to its starting molecule. Find current plans that can
/// still start from that molecule, including the roles on the opposite side.
pub(super) fn matching_plans<'a>(
    doc: &'a Document,
    atoms: &'a [Option<u64>],
) -> impl Iterator<Item = (u64, TsPlan)> + 'a {
    let anchor = atoms.iter().flatten().next();
    let count = atoms.iter().flatten().count();
    doc.reactions
        .iter()
        .filter(move |reaction| {
            anchor.is_some_and(|id| {
                reaction
                    .reactants
                    .iter()
                    .chain(&reaction.products)
                    .any(|participant| participant.atoms.contains(id))
            })
        })
        .filter_map(move |reaction| {
            let plan = review::current_plan(doc, reaction.arrow).ok()?;
            (plan.start_atoms.len() == count
                && plan.start_atoms.iter().all(|id| atoms.contains(&Some(*id))))
            .then_some((reaction.arrow, plan))
        })
}

/// The saved starting molecule identifies an arrow only when one current
/// reaction could own its result. A reopened file has no originating session.
pub(super) fn unique_matching_plan(doc: &Document, atoms: &[Option<u64>]) -> Option<(u64, TsPlan)> {
    let mut candidates = matching_plans(doc, atoms);
    let candidate = candidates.next()?;
    candidates.next().is_none().then_some(candidate)
}

/// Keep the starting species in the scheme while showing the path geometry
/// in a separate frame. The preview model keeps its index for playback.
pub(super) fn show_path_model(original: &Document, doc: &mut Document, index: usize, arrow: u64) {
    if let Some(model) = original.models.get(index) {
        doc.models.push(model.clone());
        reshiki::models3d::place_reaction_row(doc, arrow, Some(index));
    }
}

/// Copy a NEB path image's coordinates, retaining the starting topology.
/// Reached endpoints use their own perceived graph instead.
pub(super) fn preview_image(
    doc: &mut Document,
    atoms: &[Option<u64>],
    input: &Frame,
    image: &Frame,
) -> Result<(), ScienceError> {
    preview_model(doc, atoms, input, image).map(|_| ())
}

fn preview_model<'a>(
    doc: &'a mut Document,
    atoms: &[Option<u64>],
    input: &Frame,
    image: &Frame,
) -> Result<&'a mut reshiki::models3d::Model3d, ScienceError> {
    let anchor = atoms.iter().flatten().next().ok_or(ScienceError::NoModel)?;
    let model = doc
        .models
        .iter_mut()
        .find(|model| model.linked_atoms.contains(anchor))
        .ok_or(ScienceError::NoModel)?;
    let count = model.atoms.len() + model.hydrogens.len();
    let positions: Vec<_> = image
        .positions_angstrom
        .iter()
        .map(|xyz| xyz.map(|x| x as f32))
        .collect();
    if image.numbers != input.numbers
        || count != atoms.len()
        || count != image.numbers.len()
        || count != positions.len()
        || model.frame_sources() != atoms
        || !positions.iter().flatten().all(|x| x.is_finite())
    {
        return Err(ScienceError::ModelMismatch);
    }
    if !model.set_frame_positions(&image.positions_angstrom) {
        return Err(ScienceError::ModelMismatch);
    }
    Ok(model)
}

/// An endpoint uses the search's covalent graph, including transferred or
/// disconnected hydrogens. Geometry-only atoms let the preview render every
/// perceived pair without forcing each added H to keep a parent bond.
pub(super) fn preview_endpoint_image(
    doc: &mut Document,
    atoms: &[Option<u64>],
    input: &Frame,
    image: &Frame,
) -> Result<(), ScienceError> {
    let model = preview_model(doc, atoms, input, image)?;
    crate::app::animation::set_irc_topology(
        model,
        &image.numbers,
        image.positions_angstrom.iter().flatten().copied(),
    )
    .map_err(|_| ScienceError::ModelMismatch)
}

impl App {
    pub(super) fn xtb_live_ts(&self) -> Option<&Live> {
        self.tab.xtb.run.as_ref()?.ts.as_ref()
    }

    pub(super) fn xtb_ts_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Scheme(action) => self.xtb_scheme_action(action),
            Action::Card(action) => self.xtb_ts_card_action(action),
            Action::OrbitalDiagram(action) => self.xtb_orbital_diagram_action(action),
            Action::PlaceEnergyProfile(arrow) => {
                self.xtb_place_energy_profile(arrow);
                Task::none()
            }
            Action::EditEnergyProfile(id, edit) => {
                self.xtb_edit_energy_profile(id, edit);
                Task::none()
            }
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Action::Walsh(action) => self.xtb_walsh_action(action),
            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
            Action::Scan(action) => self.xtb_scan_action(action),
            Action::Calculate(arrow) => self
                .xtb_calculate_referenced_reaction(arrow)
                .unwrap_or_else(|| self.xtb_calculate_reaction(arrow)),
            Action::MarkRestingState(marked) => {
                if let Some(atoms) =
                    reshiki::models3d::selected_molecule(&self.tab.doc, &self.tab.selected)
                    && reshiki::reactions::resting_state_role(&self.tab.doc, &atoms) != marked
                {
                    let before = self.tab.doc.clone();
                    reshiki::reactions::set_resting_state(&mut self.tab.doc, &atoms, marked);
                    if self.tab.doc != before {
                        self.changed(before);
                    }
                }
                Task::none()
            }
            Action::RefineGxtb(arrow, source) => self.xtb_refine_gxtb(arrow, &source),
            Action::Review(mode, arrow) => self.xtb_review_open(mode, arrow),
            Action::ReviewMap(arrow) => {
                self.xtb_review_show(review::Mode::TransitionState, Some(arrow))
            }
            Action::ReviewSheet(action) => self.xtb_review_action(action),
            // The review opens on the arrow's map; when it is ready the scan starts at
            // once, else the review stays open with its reason.
            Action::FollowOrbitals(arrow) => {
                let open = self.xtb_open_scan_review(arrow);
                let ready = self
                    .tab
                    .xtb
                    .ts_review
                    .as_ref()
                    .is_some_and(|dialog| dialog.scan_ready() == Some(Ok(())));
                if ready {
                    Task::batch([open, self.xtb_review_action(review::Action::Scan)])
                } else {
                    open
                }
            }
            Action::Retry(arrow, retry) => {
                let retry =
                    if retry == Retry::RefineHighest && !self.xtb_ts_refinement_available(arrow) {
                        Retry::FinerPath
                    } else {
                        retry
                    };
                self.xtb_review_retry(arrow, retry)
            }
            Action::ShowWhere(arrow) => {
                let card::ArrowResult::Found(result) = self.xtb_ts_card_result(arrow) else {
                    return Task::none();
                };
                if self.xtb_running()
                    || !view::has_reached_endpoint(result)
                    || self.xtb_ts_result_stale(result)
                {
                    return Task::none();
                }
                let result = Arc::clone(result);
                self.xtb_open_saved_path(&result);
                self.xtb_end_preview();
                self.xtb_preview_reached_endpoint();
                Task::none()
            }
            Action::ReachedEndpoint => {
                self.xtb_preview_reached_endpoint();
                Task::none()
            }
            Action::Image(index) => {
                if self
                    .xtb_shown()
                    .is_some_and(|shown| is_ts(&shown.stored.result))
                {
                    self.xtb_preview_step(index);
                }
                Task::none()
            }
            Action::Profile(profile) => {
                self.xtb_set_profile(profile);
                Task::none()
            }
            Action::PlayIrc => {
                self.xtb_play_irc();
                Task::none()
            }
            Action::IrcTick => {
                self.xtb_irc_tick();
                Task::none()
            }
            Action::IrcSeek(frame) => {
                self.xtb_seek_irc(frame);
                Task::none()
            }
            Action::IrcStep(direction) => {
                self.xtb_step_irc(direction);
                Task::none()
            }
            Action::IrcMode(mode) => {
                self.xtb_irc_mode(mode);
                Task::none()
            }
            Action::IrcSpeed(speed) => {
                self.xtb_irc_speed(speed);
                Task::none()
            }
            Action::IrcView(action) => {
                self.xtb_irc_viewer_action(action);
                Task::none()
            }
            Action::ExportIrc => self.xtb_export_irc(),
            Action::Export => self.xtb_ts_export(),
            Action::Tick => Task::none(),
            Action::Animation(action) => self.path_animation_action(action),
        }
    }

    fn xtb_ts_can_rerun(&self, shown: &super::palette::Shown<'_>) -> bool {
        super::available() && !self.xtb_running() && shown.arrow.is_some()
    }

    pub(in crate::app::xtb) fn xtb_ts_result_stale(&self, result: &Arc<CalcResult>) -> bool {
        self.xtb_ts_result_stale_in(&self.tab.doc, result)
    }

    fn xtb_ts_result_stale_in(&self, doc: &Document, result: &Arc<CalcResult>) -> bool {
        doc.science
            .results
            .iter()
            .find(|stored| Arc::ptr_eq(result, &stored.result))
            .and_then(|stored| doc.science.attachment(stored.attachment))
            .is_none_or(|link| link.freshness(doc) == reshiki::science::Freshness::Stale)
            || self.xtb_ts_search_stale_in(doc, result)
    }

    fn xtb_ts_refinement_available(&self, arrow: u64) -> bool {
        let card::ArrowResult::Found(result) = self.xtb_ts_card_result(arrow) else {
            return false;
        };
        self.xtb_ts_refinement_session(result)
            .is_some_and(|session| {
                view::presentation(result, Some(session)).recovery == view::Recovery::RefineHighest
            })
    }

    pub(in crate::app::xtb) fn xtb_ts_refinement_session(
        &self,
        result: &Arc<CalcResult>,
    ) -> Option<&Session> {
        let session = self
            .tab
            .xtb
            .ts_sessions
            .get(result)
            .filter(|session| session.can_refine(result))?;
        if self.xtb_ts_search_stale(result) {
            return None;
        }
        let doc = &self.tab.doc;
        let stored = doc
            .science
            .results
            .iter()
            .find(|stored| Arc::ptr_eq(&stored.result, result))?;
        let link = doc.science.attachment(stored.attachment)?;
        let input = doc.science.frame(&link.frame)?;
        (link.freshness(doc) == reshiki::science::Freshness::Current
            && super::model_shows(doc, &link.atoms, &input.positions_angstrom))
        .then_some(session.as_ref())
    }

    fn xtb_ts_begin(
        &mut self,
        arrow: u64,
        plan: TsPlan,
        images: usize,
        (charge, unpaired): (i32, u32),
        (free_energy, endpoint_fallback): (bool, Option<Vec<energy::Species>>),
        retry: Option<Retry>,
    ) -> Task<Message> {
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
        let _ = (images, endpoint_fallback);
        if !super::available() || !self.xtb_can_start() {
            return Task::none();
        }
        // g-xTB refinement keeps its source search's solvent. Other retries
        // run at the drawing's level, as the card names it; a saved path is
        // reused only at its own level (`xtb_ts_retry_path`).
        let level = match retry {
            Some(Retry::Gxtb(parent)) => {
                let solvent = self.xtb_ts_source(arrow, parent).and_then(|stored| {
                    match &stored.result.settings {
                        qcdata::Settings::Xtb(settings) => Level::of(settings).solvent,
                        qcdata::Settings::Imported { .. } => None,
                    }
                });
                Level {
                    method: XtbMethod::GXtb,
                    solvent,
                }
            }
            _ => self.xtb_level(),
        };
        if level::Use::Barrier.refusal(level.method).is_some() {
            // Direct runs skip the sheet that greys the method.
            self.status = format!(
                "{}: no transition-state search · choose GFN2-xTB or g-xTB",
                level.method.label()
            );
            self.error = false;
            return Task::none();
        }
        let method = level.method;
        let config = state::Config {
            // The run's electronic state and initial geometry use the
            // ordinary xTB launch. The TS pipeline drives the actual task.
            task: state::Task::Energy,
            method,
            charge,
            unpaired,
            solvent: level.solvent(),
            xtb68: false,
            accuracy: None,
            temperature_k: None,
            max_iterations: None,
            threads: 1,
            tight: false,
            fixed: vec![],
        };
        let mut bonds = card::BondChanges::from_plan(&self.tab.doc, &plan);
        bonds.0.automatic = match retry {
            Some(Retry::Gxtb(parent)) => self
                .xtb_ts_source(arrow, parent)
                .and_then(|stored| saved_search(&stored.result))
                .is_some_and(|source| source.mapping.automatic),
            _ => self
                .tab
                .xtb
                .ts_card
                .automatic_map((self.tab.file_epoch, arrow), &plan),
        };
        let Ok(reaction) = reshiki::reaction_mapping::reaction(&self.tab.doc, arrow) else {
            return Task::none();
        };
        let label = self.xtb_reaction_label(arrow);
        let context = TransitionStateContext {
            reactant_chemistry: endpoint_chemistry(&self.tab.doc, reaction, Role::Reactant),
            product_chemistry: endpoint_chemistry(&self.tab.doc, reaction, Role::Product),
            title: label.stored_title(),
            reactant: label.first_reactant().unwrap_or("Reaction").to_owned(),
            endpoint_complex: Some(plan.shape != (1, 1)),
        };
        self.xtb_begin(super::Request {
            atoms: plan.start_atoms.clone(),
            config,
            spin_typed: true,
            keep_full: false,
            start: None,
            search: None,
            reaction: Some(arrow),
            ts: Some(Request {
                method,
                solvent: level.solvent(),
                arrow,
                free_energy,
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                endpoint_fallback,
                bonds,
                context,
                display_title: Some(label.title()),
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                plan,
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                drawings: scheme::run::Drawings::new(&self.tab.doc),
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                images,
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                placed_hydrogens: Vec::new(),
                retry,
            }),
        })
    }
}

#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
pub(in crate::app) mod tests;

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
impl App {
    fn xtb_ts_retry_path(
        &self,
        request: &Request,
        launch: &reshiki::science::Launch,
    ) -> Option<job::SearchPath> {
        match request.retry {
            None => return Some(job::SearchPath::New(request.images)),
            Some(Retry::FinerPath) => return Some(job::SearchPath::Finer(request.images)),
            Some(Retry::Gxtb(parent)) => return self.xtb_gxtb_path(request.arrow, parent),
            Some(Retry::RefineHighest) => {}
        }
        let card::ArrowResult::Found(result) = self.xtb_ts_card_result(request.arrow) else {
            return Some(job::SearchPath::Finer(request.images));
        };
        let energies = path_energies(result);
        let fallback = || job::SearchPath::Finer((energies.len() + 5).clamp(request.images, 24));
        let Some(session) = self.tab.xtb.ts_sessions.get(result) else {
            return Some(fallback());
        };
        let Some(candidate) = session.refinement_candidate(result) else {
            return Some(fallback());
        };
        let images = &session.extras.image_positions;
        if saved_search(result).is_none_or(|search| search.method != request.method)
            || !matches!(&result.settings, qcdata::Settings::Xtb(settings)
                if Level::of(settings).solvent() == request.solvent)
            || result.input_frame != Some(launch.frame.hash())
            || self.xtb_ts_search_stale(result)
            || !(5..=24).contains(&energies.len())
            || images.len() != energies.len()
            || images
                .iter()
                .any(|image| image.len() != launch.frame.numbers.len())
        {
            return Some(fallback());
        }
        Some(job::SearchPath::Saved {
            points: images
                .iter()
                .zip(energies)
                .map(|(image, &energy)| reshiki_optimize::ts::Minimum {
                    positions: job::bohr(image),
                    energy,
                })
                .collect(),
            converged: session.extras.neb_converged,
            candidate: candidate.clone(),
            endpoints_used_retry: session.extras.diagnostics.iter().any(|(name, value)| {
                name == SCF_VERIFICATION_WARNING && value == SCF_ENDPOINT_WARNING
            }),
        })
    }

    /// Build a 2→2 search's encounter complex from the reactants' optimized
    /// geometries at its level and start from it. The complex joins the
    /// drawing with the result, in the same Undo step.
    pub(super) fn xtb_ts_encounter(&mut self) -> Task<Message> {
        let built = self
            .xtb_live_ts()
            .ok_or_else(|| "the search stopped".to_owned())
            .and_then(|live| {
                let request = &live.request;
                let reactants = self
                    .tab
                    .xtb
                    .energy_state
                    .reactant_frames(&self.tab.doc, request.arrow, request.level())
                    .ok_or("the reactants have no optimized geometry at this level")?;
                encounter::model(
                    &self.tab.doc,
                    &reactants,
                    &request.plan,
                    request.level(),
                    request.free_energy,
                )
            });
        match built {
            Ok(model) => {
                let model = crate::app::models3d::CalculationModel::new(&self.tab.doc, model, None);
                if let Some(run) = &mut self.tab.xtb.run {
                    run.generated = Some(model);
                }
                self.xtb_launch()
            }
            Err(error) => {
                self.xtb_fail(state::Failure::Other(format!(
                    "Can't build the encounter complex: {error}"
                )));
                Task::none()
            }
        }
    }

    pub(super) fn xtb_ts_start(&mut self, launch: reshiki::science::Launch) -> Task<Message> {
        let Some(live) = self.xtb_live_ts() else {
            return Task::none();
        };
        let Some(path) = self.xtb_ts_retry_path(&live.request, &launch) else {
            self.xtb_fail(state::Failure::Other(
                "The saved transition state or its endpoints are unavailable.".into(),
            ));
            return Task::none();
        };
        let request = live.request.clone();
        self.tab.xtb.walsh.rerun(request.arrow);
        let plan = &request.plan;
        // Hydrogen interactions (order 0) are not covalent bonds.
        let drawn_bonds: Vec<_> = self
            .tab
            .doc
            .bonds
            .iter()
            .filter(|bond| {
                bond.order > 0
                    && plan.start_atoms.contains(&bond.a)
                    && plan.start_atoms.contains(&bond.b)
            })
            .map(|bond| (bond.a, bond.b))
            .collect();
        let Some(run) = self.tab.xtb.run.as_mut() else {
            return Task::none();
        };
        if let Some(live) = &mut run.ts {
            if let job::SearchPath::Saved { points, .. } = &path {
                live.energies = points.iter().map(|point| point.energy).collect();
            } else if live.reused_path {
                // The starting frame changed between review and launch.
                live.reused_path = false;
                live.stage = Stage::Endpoints;
                live.stage_started = Instant::now();
            }
        }
        let cancel = run.cancel.clone();
        run.label = format!("{} · transition state", request.level().label());
        run.launch = Some(launch.clone());
        run.revision = (self.tab.file_epoch, self.tab.revision);
        run.started = iced::time::Instant::now();
        let serial = run.serial;
        let events = iced::futures::StreamExt::flatten(iced::futures::stream::once(async move {
            job::start(launch, request, drawn_bonds, path, cancel)
        }));
        let (task, handle) = Task::run(events, move |event| {
            Message::Xtb(XtbAction::TsEvent(serial, event))
        })
        .abortable();
        run.handle = Some(handle.abort_on_drop());
        self.status = run.status();
        self.error = false;
        task
    }

    /// After a 2→2 search on `arrow` is stored: the separated-species
    /// energies at `level` were calculated for it.
    pub(super) fn xtb_link_encounter_search(&mut self, arrow: u64, level: Level) {
        let Some(stored) = self
            .tab
            .doc
            .science
            .results
            .last()
            .filter(|_| review::two_to_two(&self.tab.doc, arrow))
        else {
            return;
        };
        if saved_search(&stored.result).and_then(|search| search.arrow) != Some(arrow) {
            return;
        }
        let result = Arc::clone(&stored.result);
        self.tab.xtb.energy_state.link_search(arrow, level, &result);
        // Saved with the search, so a reopened drawing keeps the separated
        // reference; a placed profile now reads from it. Both join the
        // search's Undo step.
        let mut next = self.tab.doc.clone();
        if let Some(reactants) = self.xtb_separated_reactants(&next, arrow, &result) {
            next.science.record_separated_reactants(&result, reactants);
            self.xtb_follow_results(&next);
        }
        if self.xtb_refresh_reaction_profile(&mut next, arrow, None) {
            self.note_profile_zero_reset();
        }
        if next != self.tab.doc {
            let before = std::mem::replace(&mut self.tab.doc, next);
            self.changed_continuing(before, true);
        }
    }

    /// Before a 2→2 search starts on `atom`'s model: the hydrogens its
    /// encounter complex was placed for, which the search moves.
    pub(super) fn xtb_ts_take_placed_hydrogens(
        &mut self,
        atom: u64,
        frame: &reshiki::qcdata::Frame,
    ) {
        let tab = &mut self.tab;
        let Some(run) = tab.xtb.run.as_mut() else {
            return;
        };
        let Some(live) = run.ts.as_mut() else {
            return;
        };
        let complex = run
            .generated
            .as_ref()
            .map(super::super::models3d::CalculationModel::model)
            .into_iter()
            .chain(tab.doc.models.iter().filter(|model| model.contains(atom)))
            .find(|model| live.request.encounter_fits(model, frame));
        live.request.placed_hydrogens = complex
            .and_then(|model| model.encounter.as_ref())
            .map(|complex| complex.hydrogen_moves.clone())
            .unwrap_or_default();
    }

    pub(super) fn xtb_ts_event(&mut self, serial: u64, event: Event) -> Task<Message> {
        let Some(run) = self.tab.xtb.run.as_mut().filter(|run| run.serial == serial) else {
            return Task::none();
        };
        let Some(live) = run.ts.as_mut() else {
            return Task::none();
        };
        match event {
            Event::Stage(stage) => live.advance(stage, Instant::now()),
            Event::Discovery(label) => live.discovery = Some(label),
            Event::ScfRetry(temperature) => live.scf_retry_temperature_k = Some(temperature),
            Event::FailedSearch(search) => live.failed_search = Some(search),
            Event::IrcSkipped => live.irc_skipped = true,
            Event::Neb {
                iteration,
                energies,
            } => {
                live.iteration = Some(iteration);
                live.energies = energies;
            }
            Event::Saddle { step } => live.step = Some(step),
            Event::Irc { forward, step } => {
                live.forward = forward;
                live.step = Some(step);
            }
            Event::Done(Ok(report)) => {
                let current = run.revision == (self.tab.file_epoch, self.tab.revision)
                    && !run.cancel.is_cancelled();
                let request = live.request.clone();
                let level = request.level();
                let endpoint_task = request.endpoint_task();
                let attempt = run.attempt();
                let Some(launch) = run.launch.take() else {
                    return Task::none();
                };
                let path = scheme::run::DiscoveredPath::from_search(&report, &request);
                let job::Report {
                    mut result,
                    frames,
                    mut extras,
                    info,
                    ..
                } = Arc::unwrap_or_clone(report);
                result.keep_full = run.keep_full;
                if let Some(summary) = &mut result.run {
                    let mut diagnostics = extras.diagnostics.clone();
                    if !extras.worker_frequencies.is_empty() {
                        diagnostics.push((
                            "Worker frequencies (cm⁻¹)".into(),
                            extras
                                .worker_frequencies
                                .iter()
                                .map(|value| format!("{value:.1}"))
                                .collect::<Vec<_>>()
                                .join(", "),
                        ));
                    }
                    summary.transition_state = Some(Box::new(TransitionStateRun {
                        independent_endpoints: None,
                        separated_reactants_hartree: None,
                        method: request.method,
                        refined_from: request.refined_from(),
                        arrow: Some(request.arrow),
                        free_energy: request.free_energy,
                        endpoint_energies_hartree: Some(extras.endpoint_energies_hartree),
                        endpoint_thermo: extras.endpoint_thermo.clone(),
                        reached_positions_angstrom: extras.reached_positions_angstrom.clone(),
                        saddle_converged: extras.saddle_converged,
                        imaginary: extras.num_imaginary,
                        imaginary_cm1: extras.engine_imaginary,
                        climbing_image: extras.climbing,
                        irc: extras.irc.take(),
                        forming_bonds: std::mem::take(&mut extras.forming),
                        breaking_bonds: std::mem::take(&mut extras.breaking),
                        mapping: request.bonds.0,
                        diagnostics,
                        context: Some(request.context),
                    }));
                }
                extras.discovered_path = path.map(Arc::new);
                let session = Rc::new(Session {
                    extras,
                    arrow: request.arrow,
                    freshness: Cell::new(None),
                });
                let presentation = view::presentation(&result, Some(&session));
                let line = presentation.status_line(self.appearance.energy_unit);
                let fallback = request.endpoint_fallback.zip(presentation.reason);
                let pending = super::Pending {
                    pushed: false,
                    accepted: None,
                    launch,
                    frames,
                    result,
                    line,
                    notes: std::mem::take(&mut run.model_notes),
                    info,
                    attempt: Some(attempt),
                    generated: run.generated.take(),
                    energy_serial: None,
                    source_epoch: Some(run.revision.0),
                };
                let mut paths = Vec::new();
                if irc::saved(&pending.result).is_some() {
                    paths.push(Arc::new(pending.result.clone()));
                }
                if let Some(discovered) = &session.extras.discovered_path {
                    paths.extend(discovered.segments.iter().map(|s| s.ts.clone()));
                }
                let has_discovered_path = session.extras.discovered_path.is_some();
                self.tab.xtb.run = None;
                self.xtb_store_with_session(pending, false, Some(session));
                // A result held for review links when it is applied.
                if !matches!(self.tab.xtb.outcome, Some(super::Outcome::Review(_))) {
                    self.xtb_link_encounter_search(request.arrow, level);
                }
                let orbitals = self.xtb_queue_orbitals(paths, Some(request.arrow));
                // The path may start from a reactive conformer. When the search
                // could not verify a barrier, calculate the requested endpoint
                // energy separately and keep the candidate for inspection.
                if current
                    && !has_discovered_path
                    && !self.error
                    && let Some((species, reason)) = fallback
                {
                    let search = self
                        .tab
                        .doc
                        .science
                        .results
                        .last()
                        .filter(|stored| {
                            saved_search(&stored.result)
                                .is_some_and(|search| search.arrow == Some(request.arrow))
                        })
                        .map(|stored| Arc::clone(&stored.result));
                    return Task::batch([
                        orbitals,
                        self.xtb_reaction_energy_begin_at_level(
                            request.arrow,
                            species,
                            endpoint_task,
                            Some(reason),
                            level,
                            (search, None),
                        ),
                    ]);
                }
                return orbitals;
            }
            Event::Done(Err(failure)) => {
                let current = run.revision == (self.tab.file_epoch, self.tab.revision);
                let request = &live.request;
                let fallback = request
                    .endpoint_fallback
                    .as_ref()
                    .filter(|_| current && !run.cancel.is_cancelled())
                    .cloned()
                    .map(|species| {
                        (
                            request.arrow,
                            species,
                            request.endpoint_task(),
                            request.level(),
                        )
                    });
                let reason = format!("Barrier search failed: {failure}");
                let search = live.failed_search.take();
                self.xtb_fail(failure);
                if let Some(super::Outcome::Failed(failed)) = &mut self.tab.xtb.outcome {
                    failed.ts_search = search;
                }
                if let Some((arrow, species, task, level)) = fallback {
                    return self.xtb_reaction_energy_begin_at_level(
                        arrow,
                        species,
                        task,
                        Some(reason),
                        level,
                        (None, None),
                    );
                }
                return Task::none();
            }
        }
        self.status = run.status();
        self.error = false;
        Task::none()
    }
}
