//! Transition-state searches and reaction-path previews from the reaction arrow.
use super::is;
use super::level::Level;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use super::{Action as XtbAction, level, state};
use crate::app::{App, Message};
use iced::Task;
use iced::time::Instant;
use reshiki::document::Document;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::qcdata;
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::qcdata::Task as CalcTask;
use reshiki::qcdata::{
    CalcResult, Frame, TransitionStateContext, TransitionStateId, TransitionStateRun, XtbMethod,
};
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::reactions::Role;
use reshiki::reactions::ts_plan::TsPlan;
use reshiki::science::ScienceError;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::ts_search::{self, ReportMetadata, launch as search_launch};
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::xtb_data::arrow;
pub(super) use reshiki::xtb_data::arrow::bound_arrow;
#[cfg(test)]
use reshiki::xtb_data::arrow::endpoint_chemistry;
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::xtb_data::arrow::placement_arrow;
use reshiki::xtb_data::arrow::saved_search_stale;
use reshiki::xtb_data::ts::{Extras, SCF_RETRY_WARNING, optimized_reactant_energy};
pub(crate) use reshiki::xtb_data::ts::{FailedSearch, Retry, Stage};
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::xtb_data::ts::{SCF_ENDPOINT_WARNING, SCF_VERIFICATION_WARNING};
pub(super) use reshiki::xtb_data::ts::{is_ts, path_energies, saved_search};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::time::Duration;

pub(super) mod card;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
use reshiki::ts_search::encounter;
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
/// now. Every coordinate commit calls this. Coordinates no stored result
/// made (`None`), such as a complex's placement, have no known level: the
/// complex forgets its route, so no search reuses it, but its reactants
/// still get models of their own.
pub(super) fn retag(
    doc: &mut Document,
    atoms: &[Option<u64>],
    settings: Option<&reshiki::qcdata::Settings>,
) {
    let level = match settings {
        Some(reshiki::qcdata::Settings::Xtb(settings)) => Some(Level::of(settings)),
        Some(_) => return,
        None => None,
    };
    for model in doc.models.iter_mut().filter(|model| {
        model.encounter.is_some() && atoms.iter().flatten().any(|&id| model.contains(id))
    }) {
        match (level, model.encounter.as_mut()) {
            (Some(level), Some(complex)) => {
                complex.method = level.method;
                complex.solvent = level.solvent.map(str::to_owned);
            }
            (None, Some(complex)) => {
                complex.form.clear();
                complex.break_.clear();
                complex.hydrogen_moves.clear();
            }
            (_, None) => {}
        }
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
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub mlip: Option<reshiki_xtb_worker::protocol::MlipOpen>,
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
    fn report_metadata(&self) -> ReportMetadata<'_> {
        ReportMetadata {
            method: self.method,
            arrow: self.arrow,
            refined_from: self.refined_from(),
            free_energy: self.free_energy,
            mapping: &self.bonds.0,
            context: &self.context,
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

pub(super) struct Session {
    discovered_path: Option<Arc<scheme::run::DiscoveredPath>>,
    extras: Extras,
    pub(super) arrow: u64,
    freshness: Cell<Option<((u64, u64), bool)>>,
}

impl Session {
    pub(super) fn discovered_segments(&self) -> &[reshiki::xtb_data::ts::DiscoveredSegment] {
        self.discovered_path
            .as_deref()
            .map_or(&[], |path| &path.segments)
    }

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
            && (5..=qcdata::MAX_TS_IMAGES).contains(&energies.len())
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

pub(super) fn not_verified(result: &CalcResult) -> bool {
    is_ts(result) && saved_search(result).is_none_or(|search| search.context.is_none())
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
        let step = reshiki::reactions::Previews::new(doc).resolve(arrow).ok()?;
        if step.transition_state.is_none() {
            reshiki::reaction_mapping::reaction(doc, arrow).ok()?;
        }
        let reaction = step.reaction;
        let plan = review::current_plan(doc, reaction.arrow).ok()?;
        let label = self.xtb_reaction_label(reaction.arrow);
        Some((
            arrow::context(
                doc,
                &reaction,
                &plan,
                label.stored_title(),
                label.first_reactant(),
            ),
            arrow::mapping(doc, &plan),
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

/// A saved TS links to its starting molecule. Find current plans that can
/// still start from that molecule, including the roles on the opposite side.
pub(super) fn matching_plans<'a>(
    doc: &'a Document,
    atoms: &'a [Option<u64>],
) -> impl Iterator<Item = (u64, TsPlan)> + 'a {
    let anchor = atoms.iter().flatten().next();
    let count = atoms.iter().flatten().count();
    let previews =
        review::has_transition_state_bracket(doc).then(|| reshiki::reactions::Previews::new(doc));
    let recorded = doc
        .reactions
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
        .map(|reaction| (reaction.arrow, true));
    // A bracketed step can be mapped without saving either half's roles.
    // Ordinary inferred arrows still need explicitly accepted roles.
    let drawn = if previews.is_some() {
        doc.arrows.as_slice()
    } else {
        &[]
    };
    let mut seen = Vec::new();
    recorded
        .chain(drawn.iter().map(|arrow| (arrow.id, false)))
        .filter_map(move |(id, recorded)| {
            let arrow = match previews.as_ref().and_then(|p| p.resolve(id).ok()) {
                Some(step) if step.transition_state.is_some() => step.reaction.arrow,
                _ if recorded => id,
                _ => return None,
            };
            if seen.contains(&arrow) {
                return None;
            }
            let plan = review::current_plan(doc, arrow).ok()?;
            (plan.start_atoms.len() == count
                && plan.start_atoms.iter().all(|id| atoms.contains(&Some(*id))))
            .then(|| {
                seen.push(arrow);
                (arrow, plan)
            })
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

/// The drawing with one model of every launch atom in launch order, for this
/// preview only: the drawing's own, else one at the input geometry, in place
/// of any other model of those atoms. A flat drawing, or a scan of two
/// products, previews in 3D without changing the drawing.
pub(super) fn with_launch_model(
    doc: &Document,
    atoms: &[Option<u64>],
    input: &Frame,
) -> Option<Document> {
    use reshiki::models3d::{ForceField, Hydrogen, Model3d, Placed};
    let mut doc = doc.clone();
    let model = match doc.models.iter().position(|m| m.frame_sources() == atoms) {
        Some(index) => doc.models.remove(index),
        None => {
            let first = *atoms.iter().flatten().next()?;
            let drawn = atoms.iter().flatten().count();
            let (mut placed, mut hydrogens, mut order) = (vec![], vec![], vec![]);
            for (atom, xyz) in atoms.iter().zip(&input.positions_angstrom) {
                let xyz = xyz.map(|x| x as f32);
                match *atom {
                    Some(id) => {
                        order.push(placed.len());
                        placed.push(Placed { id, xyz });
                    }
                    // A hydrogen the drawing leaves implicit. Its bonds come
                    // from the frame below; the parent only holds its place.
                    None => {
                        order.push(drawn + hydrogens.len());
                        hydrogens.push(Hydrogen { parent: first, xyz });
                    }
                }
            }
            let mut model = Model3d::new(&doc, placed, hydrogens, ForceField::default());
            model.frame_atom_order = order;
            // The playback's own form: every atom in launch order, bonds
            // perceived from the frame, no file-only atom order left.
            crate::app::animation::set_irc_topology(
                &mut model,
                &input.numbers,
                input.positions_angstrom.iter().flatten().copied(),
            )
            .ok()?;
            model
        }
    };
    doc.models
        .retain(|old| !reshiki::calculation_model::models_overlap(&model, old));
    doc.models.push(model);
    Some(doc)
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
            Action::Calculate(arrow) => {
                let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
                self.xtb_calculate_referenced_reaction(arrow)
                    .unwrap_or_else(|| self.xtb_calculate_reaction(arrow))
            }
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

    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    fn xtb_ts_begin(
        &mut self,
        arrow: u64,
        plan: TsPlan,
        images: usize,
        (charge, unpaired): (i32, u32),
        (free_energy, endpoint_fallback): (bool, Option<Vec<energy::Species>>),
        (retry, accepted): (Option<Retry>, Option<Level>),
    ) -> Task<Message> {
        if !super::available() || !self.xtb_can_start() {
            return Task::none();
        }
        let arrow = self.xtb_canonical_arrow(&self.tab.doc, arrow);
        // g-xTB refinement keeps its source search's solvent. A 2→2 search
        // runs at the level its species were accepted at, even if the
        // drawing's level changed while they ran. Other runs use the
        // drawing's level, as the card names it; a saved path is reused only
        // at its own level (`xtb_ts_retry_path`).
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
            _ => accepted.unwrap_or_else(|| self.xtb_level()),
        };
        if level::Use::Barrier.refusal(level.method).is_some() {
            // Direct runs skip the sheet that greys the method.
            self.status = format!(
                "{}: no TS search · choose GFN2-xTB, g-xTB or ML",
                level.method.label()
            );
            self.error = false;
            return Task::none();
        }
        let automatic = match retry {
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
        let Ok(frozen) = search_launch::prepare(
            &self.tab.doc,
            arrow,
            plan,
            search_launch::Options {
                level,
                images,
                free_energy,
                endpoint_fallback,
                automatic,
                charge,
                unpaired,
            },
            |atoms| self.xtb_existing_molecule_name(atoms).map(str::to_owned),
        ) else {
            return Task::none();
        };
        let search = frozen.search;
        let config = state::Config {
            // The run's electronic state and initial geometry use the
            // ordinary xTB launch. The TS pipeline drives the actual task.
            task: state::Task::Energy,
            method: search.level.method,
            charge: frozen.charge,
            unpaired: frozen.unpaired,
            solvent: search.level.solvent,
            xtb68: false,
            accuracy: None,
            temperature_k: None,
            max_iterations: None,
            threads: 1,
            tight: false,
            fixed: vec![],
            mlip_model: None,
            mlip_electronic: reshiki::calculation_result::MlipElectronicOverride::FollowPreference,
        };
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let mlip = (search.level.method == XtbMethod::Mlip)
            .then(|| {
                self.appearance.mlip.to_worker_open(
                    None,
                    reshiki::calculation_result::MlipElectronicOverride::FollowPreference,
                )
            })
            .flatten();
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        if search.level.method == XtbMethod::Mlip && mlip.is_none() {
            self.status = "Install an ML model in Settings → Calculations first.".into();
            self.error = true;
            return Task::none();
        }
        self.xtb_begin(super::Request {
            atoms: search.plan.start_atoms.clone(),
            config,
            spin_typed: true,
            keep_full: false,
            start: None,
            search: None,
            reaction: Some(frozen.arrow),
            ts: Some(Request {
                method: search.level.method,
                solvent: search.level.solvent,
                arrow: frozen.arrow,
                free_energy: search.free_energy,
                endpoint_fallback: frozen.endpoint_fallback,
                bonds: card::BondChanges(frozen.mapping),
                context: frozen.context,
                display_title: Some(frozen.display_title),
                plan: search.plan,
                drawings: search.drawings,
                images: search.images,
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                mlip,
                placed_hydrogens: search.placed_hydrogens,
                retry,
            }),
        })
    }

    #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
    fn xtb_ts_begin(
        &mut self,
        _arrow: u64,
        _plan: TsPlan,
        _images: usize,
        _electronic_state: (i32, u32),
        _options: (bool, Option<Vec<energy::Species>>),
        _run: (Option<Retry>, Option<Level>),
    ) -> Task<Message> {
        Task::none()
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
        let fallback =
            || job::SearchPath::Finer(qcdata::finer_ts_images(energies.len()).max(request.images));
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
            || !(5..=qcdata::MAX_TS_IMAGES).contains(&energies.len())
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
                let model =
                    reshiki::calculation_model::CalculationModel::new(&self.tab.doc, model, None);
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
        // Read the current drawing once the starting model is ready.
        let drawn_bonds = search_launch::drawn_bonds(&self.tab.doc, &request.plan);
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
        if let Some(batch) = self.xtb_separated_batch(&next, arrow, &result) {
            if let Err(reason) = batch.record_separated(&mut next.science, &result) {
                self.status =
                    format!("Could not save the reaction energy with the drawing. {reason}");
                self.error = true;
            }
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
        let models = run
            .generated
            .as_ref()
            .map(reshiki::calculation_model::CalculationModel::model)
            .into_iter()
            .chain(tab.doc.models.iter().filter(|model| model.contains(atom)));
        live.request.placed_hydrogens =
            encounter::placed_hydrogens(models, frame, |model, frame| {
                live.request.encounter_fits(model, frame)
            });
    }

    pub(super) fn xtb_ts_event(&mut self, serial: u64, event: Event) -> Task<Message> {
        let Some(run) = self.tab.xtb.run.as_mut().filter(|run| run.serial == serial) else {
            return Task::none();
        };
        let Some(live) = run.ts.as_mut() else {
            return Task::none();
        };
        match event {
            Event::Progress(progress) => match progress {
                job::Progress::Stage(stage) => live.advance(stage, Instant::now()),
                job::Progress::Discovery(label) => live.discovery = Some(label),
                job::Progress::ScfRetry(temperature) => {
                    live.scf_retry_temperature_k = Some(temperature)
                }
                job::Progress::FailedSearch(search) => live.failed_search = Some(search),
                job::Progress::IrcSkipped => live.irc_skipped = true,
                job::Progress::Neb {
                    iteration,
                    energies,
                } => {
                    live.iteration = Some(iteration);
                    live.energies = energies;
                }
                job::Progress::Saddle { step } => live.step = Some(step),
                job::Progress::Irc { forward, step } => {
                    live.forward = forward;
                    live.step = Some(step);
                }
            },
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
                let ts_search::FinishedReport {
                    result,
                    frames,
                    extras,
                    info,
                    discovered,
                } = ts_search::finish_report(
                    Arc::unwrap_or_clone(report),
                    request.report_metadata(),
                    run.keep_full,
                );
                let session = Rc::new(Session {
                    discovered_path: discovered.map(Arc::new),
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
                if let Some(discovered) = &session.discovered_path {
                    paths.extend(discovered.segments.iter().map(|s| s.ts.clone()));
                }
                let has_discovered_path = session.discovered_path.is_some();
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
                            Some(energy::BarrierRefusal::SearchFailed(reason)),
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
                let reason = energy::BarrierRefusal::SearchFailed(failure.to_string());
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
