//! Prepare a reaction review sheet and validate its atom map, plan and species.
use super::hydrogen::{HydrogenPin, PinProblem, sides, solve_hydrogens};
use super::{
    NO_CHANGE_NOTE, SHAPE_NOTE, Species, check_joined, hydrogen_note, path_images, species,
    ts_state, with_roles,
};
use super::{ReviewedArrow, Search};
use crate::document::{Document, MapOrigin};
use crate::reaction_mapping::Proposal;
use crate::reactions::{
    Reaction,
    ts_plan::{self, Ambiguity, MapReview, TsPlan, TsPlanError},
};
use std::{borrow::Cow, sync::Arc};

#[doc(hidden)]
pub const MAP_CHANGED_NOTE: &str = "The atom map changed, so an H pin was removed.";
const PIN_UNFIT_NOTE: &str = "An H pin no longer fits, so it was removed.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum Mode {
    TransitionState,
    Energy,
}

/// A heavy-atom pin can leave Run waiting on the mapper or the chemist.
#[derive(Clone, Copy, PartialEq, Eq)]
#[doc(hidden)]
pub enum PinEdit {
    Ready,
    Finding,
    ConfirmImported,
}

#[derive(Clone)]
#[doc(hidden)]
pub enum Mapping {
    Drawing,
    Finding,
    Proposed(Arc<Proposal>),
    Failed(String),
}

impl Mapping {
    /// The desktop schedules the worker as an iced task. A headless caller can run it inline.
    #[doc(hidden)]
    pub fn missing_map<T>(&self, worker: impl FnOnce() -> T) -> Option<T> {
        matches!(self, Self::Finding).then(worker)
    }

    #[doc(hidden)]
    pub fn candidate<'a>(&self, source: Cow<'a, Document>) -> Result<Cow<'a, Document>, String> {
        match self.proposal() {
            Some(proposal) => proposal.apply(&source, true).map(Cow::Owned),
            None => Ok(source),
        }
    }

    #[doc(hidden)]
    pub fn proposal(&self) -> Option<&Arc<Proposal>> {
        match self {
            Self::Proposed(proposal) => Some(proposal),
            _ => None,
        }
    }
}

/// Why a reaction run calculates no barrier.
#[derive(Clone, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum BarrierRefusal {
    /// A review note that names the barrier itself, such as [`super::CATALYST_NOTE`].
    Note(&'static str),
    /// Why the reaction cannot have a barrier search.
    Unavailable(String),
    /// Why the search that ran found no reliable transition state.
    SearchFailed(String),
}

impl BarrierRefusal {
    /// The reason without the sentence around it.
    pub fn reason(&self) -> &str {
        match self {
            Self::Note(note) => note,
            Self::Unavailable(reason) | Self::SearchFailed(reason) => reason,
        }
    }
}

impl std::fmt::Display for BarrierRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Note(note) => f.write_str(note),
            Self::Unavailable(reason) => write!(f, "Barrier not available: {reason}"),
            Self::SearchFailed(reason) => write!(f, "Barrier search failed: {reason}"),
        }
    }
}

#[doc(hidden)]
pub fn barrier_refusal(plan: &Result<TsPlan, TsPlanError>) -> Option<BarrierRefusal> {
    let error = plan.as_ref().err()?;
    match error {
        TsPlanError::NotReaction
        | TsPlanError::Unmapped { .. }
        | TsPlanError::UnmappedHydrogen
        | TsPlanError::UnmappedIsotopeHydrogen => None,
        _ => Some(BarrierRefusal::Unavailable(error.to_string())),
    }
}

/// Why two clicked atoms cannot be pinned together, shown at the pair.
/// `taken`: either atom is already in a pin pair or carries a user map number.
#[doc(hidden)]
pub fn pair_refusal(doc: &Document, a: u64, b: u64, taken: bool) -> Option<String> {
    let (x, y) = (doc.atom(a)?, doc.atom(b)?);
    let name = |atom: &crate::document::Atom| match atom.isotope {
        0 => atom.element.clone(),
        mass => format!("{mass}{}", atom.element),
    };
    if x.element != y.element {
        Some(format!("{} → {}: different elements", x.element, y.element))
    } else if x.isotope != y.isotope {
        Some(format!("{} → {}: different isotopes", name(x), name(y)))
    } else if taken {
        Some("Already pinned. Click its chip to unpin.".into())
    } else {
        None
    }
}

#[doc(hidden)]
pub fn detached<'a>(
    doc: &'a Document,
    arrow: u64,
    released: &[u32],
) -> Result<Cow<'a, Document>, String> {
    let (mut source, arrow) = super::role_source(doc, arrow)?;
    if !released.is_empty() {
        let [left, right] = sides(&source, arrow);
        let edited = source.to_mut();
        for id in left.iter().chain(&right) {
            if let Some(atom) = edited.atom_mut(*id)
                && atom.map_origin == MapOrigin::User
                && released.contains(&atom.map_num)
            {
                atom.map_origin = MapOrigin::Automatic;
            }
        }
    }
    Ok(source)
}

// When the plan supplies the changes, the sheet can render it directly.
type DrawingChanges = Option<Result<MapReview, TsPlanError>>;

#[doc(hidden)]
pub struct Sheet {
    pub shape: (usize, usize),
    pub mode: Mode,
    pub energy_fallback: bool,
    pub barrier_note: Option<&'static str>,
    pub inputs: Vec<species::Input>,
    pub mapping: Mapping,
    pub plan: Result<TsPlan, TsPlanError>,
    pub hydrogen_choice: Option<Ambiguity>,
}

/// A search's plan, path images, and start charge and multiplicity.
type SearchStart<'a> = (&'a TsPlan, usize, (i32, u32));

impl Sheet {
    /// Open the sheet as Calculate does: `reaction` comes from
    /// [`crate::reactions::preview`] on the drawing, which also reads arrow-label
    /// conditions, and `source` from [`super::with_roles`] on the same drawing.
    #[doc(hidden)]
    pub fn open(
        source: &Document,
        reaction: &Reaction,
        mut mode: Mode,
        energy_fallback: bool,
        explicit: bool,
        hydrogens: &mut Vec<HydrogenPin>,
    ) -> Result<(Self, DrawingChanges), String> {
        let arrow = reaction.arrow;
        if !reaction.ready() {
            return Err("Assign reactants and products first".into());
        }
        let (inputs, shape) = species::inputs(source, reaction)?;
        let mut plan = species::review_plan(source, arrow, &inputs);
        let barrier_note = species::barrier_note(source, &inputs, &plan);
        // A map with no bond changes keeps the barrier sheet, where a pin can set the reaction.
        if energy_fallback
            && plan != Err(TsPlanError::NoChange)
            && (barrier_note.is_some() || barrier_refusal(&plan).is_some())
        {
            mode = Mode::Energy;
        }
        if !explicit
            && mode == Mode::TransitionState
            && let Some(note) = barrier_note
            && species::validate(&inputs).is_ok()
        {
            return Err(note.into());
        }
        if !explicit
            && mode == Mode::TransitionState
            && let Err(
                error @ (TsPlanError::Shape { .. }
                | TsPlanError::TooLarge { .. }
                | TsPlanError::TooManyHydrogens { .. }
                | TsPlanError::Unsupported(_)),
            ) = &plan
            && species::validate(&inputs).is_ok()
        {
            return Err(match error {
                TsPlanError::Shape { .. } => SHAPE_NOTE.into(),
                _ => error.to_string(),
            });
        }
        let hydrogen_choice = match &mut plan {
            Ok(plan) if mode == Mode::TransitionState => {
                solve_hydrogens(source, arrow, plan, hydrogens).0
            }
            _ => None,
        };
        let use_plan = plan
            .as_ref()
            .is_ok_and(|plan| mode == Mode::TransitionState || plan.dihydrogen.is_some());
        let changes = (!use_plan).then(|| ts_plan::map_review(source, arrow));
        let fallback = energy_fallback && mode == Mode::Energy;
        let mapping = if fallback {
            Mapping::Drawing
        } else if mode == Mode::TransitionState && !matches!(shape, (1 | 2, 1 | 2)) {
            Mapping::Failed(SHAPE_NOTE.into())
        } else if reaction
            .reactants
            .iter()
            .chain(&reaction.products)
            .any(|p| p.coefficient != 1)
        {
            Mapping::Failed(super::COEFFICIENT_NOTE.into())
        } else if matches!(
            changes,
            Some(Err(TsPlanError::Unmapped { .. }
                | TsPlanError::UnmappedHydrogen
                | TsPlanError::UnmappedIsotopeHydrogen))
        ) {
            Mapping::Finding
        } else {
            Mapping::Drawing
        };
        Ok((
            Self {
                shape,
                mode,
                energy_fallback,
                barrier_note,
                inputs,
                mapping,
                plan,
                hydrogen_choice,
            },
            changes,
        ))
    }

    /// After a map or H pin changes, recompute the plan and keep the H pins that still fit.
    /// An unedited proposal that only supports energy is discarded by the sheet.
    #[doc(hidden)]
    pub fn recompute(
        &mut self,
        candidate: &Document,
        arrow: u64,
        pins: &mut Vec<HydrogenPin>,
        editing_map: bool,
    ) -> (bool, Option<&'static str>) {
        self.plan = species::review_plan(candidate, arrow, &self.inputs);
        self.barrier_note = species::barrier_note(candidate, &self.inputs, &self.plan);
        let fallback = self.energy_fallback
            && !editing_map
            && (self.barrier_note.is_some()
                || self
                    .plan
                    .as_ref()
                    .is_err_and(|e| *e != TsPlanError::NoChange));
        if fallback {
            self.mode = Mode::Energy;
        }
        self.hydrogen_choice = None;
        let mut dropped = None;
        if self.mode == Mode::TransitionState {
            if let Ok(plan) = &mut self.plan {
                let (choice, problem) = solve_hydrogens(candidate, arrow, plan, pins);
                self.hydrogen_choice = choice;
                dropped = problem.map(|why| match why {
                    PinProblem::MapChanged => MAP_CHANGED_NOTE,
                    PinProblem::Fit(_) => PIN_UNFIT_NOTE,
                });
            } else if self.plan == Err(TsPlanError::NoChange) && !pins.is_empty() {
                pins.clear();
                dropped = Some(PIN_UNFIT_NOTE);
            }
        }
        (fallback, dropped)
    }

    #[doc(hidden)]
    pub fn energy_only(&self, scheme: bool) -> bool {
        self.mode == Mode::TransitionState
            && !scheme
            && !matches!(self.mapping, Mapping::Failed(_))
            && self.plan == Err(TsPlanError::NoChange)
    }
    #[doc(hidden)]
    pub fn barrier_refusal(&self) -> Option<BarrierRefusal> {
        if !self.energy_fallback || self.mode != Mode::Energy {
            return None;
        }
        match &self.mapping {
            Mapping::Failed(error) => Some(BarrierRefusal::Unavailable(error.clone())),
            _ => self.barrier_note.map(BarrierRefusal::Note).or_else(|| {
                (self.plan.as_ref().err()).map(|e| BarrierRefusal::Unavailable(e.to_string()))
            }),
        }
    }

    /// Apply the answer from the missing-map worker, including the energy fallback on failure.
    #[doc(hidden)]
    pub fn proposed(
        &mut self,
        source: &Document,
        arrow: u64,
        result: Result<Arc<Proposal>, String>,
        pins: &mut Vec<HydrogenPin>,
    ) -> Option<(Document, bool, Option<&'static str>)> {
        match result.and_then(|proposal| Ok((proposal.apply(source, true)?, proposal))) {
            Ok((candidate, proposal)) => {
                let (fallback, dropped) = self.recompute(&candidate, arrow, pins, false);
                self.mapping = if self.energy_fallback && self.mode == Mode::Energy {
                    Mapping::Drawing
                } else {
                    Mapping::Proposed(proposal)
                };
                Some((candidate, fallback, dropped))
            }
            Err(error) => {
                if self.energy_fallback {
                    self.mode = Mode::Energy;
                }
                self.mapping = Mapping::Failed(error);
                None
            }
        }
    }

    #[doc(hidden)]
    pub fn can_run(
        &self,
        species: &[Species],
        scheme: bool,
        images: &str,
        pin: PinEdit,
    ) -> Result<(), String> {
        self.search_start(species, scheme, images, pin).map(|_| ())
    }

    #[doc(hidden)]
    pub fn accepted_document<'a>(
        &self,
        doc: &'a Document,
        arrow: u64,
        energy_alone: bool,
        released: &[u32],
    ) -> Result<Cow<'a, Document>, String> {
        let mut accepted = if energy_alone {
            with_roles(doc, arrow)?
        } else {
            self.mapping.candidate(detached(doc, arrow, released)?)?
        };
        // Accept atom maps, never replace the two drawn arrows' roles by
        // the net reaction used to obtain them.
        if let Cow::Owned(candidate) = &mut accepted
            && crate::reactions::Previews::new(doc)
                .resolve(arrow)?
                .transition_state
                .is_some()
        {
            candidate.reactions.clone_from(&doc.reactions);
        }
        Ok(accepted)
    }

    /// Validate the editable species and every condition for Run, in display order.
    #[doc(hidden)]
    pub fn reviewed(
        &self,
        scheme: bool,
        images: &str,
        pin: PinEdit,
    ) -> Result<Vec<Species>, String> {
        let species = species::validate(&self.inputs)?;
        self.can_run(&species, scheme, images, pin)?;
        Ok(species)
    }

    fn search_start<'a>(
        &'a self,
        species: &'a [Species],
        scheme: bool,
        images: &str,
        pin: PinEdit,
    ) -> Result<Option<SearchStart<'a>>, String> {
        if matches!(self.mapping, Mapping::Finding) || pin == PinEdit::Finding {
            return Err("Finding atom correspondence…".into());
        }
        if pin == PinEdit::ConfirmImported {
            return Err("Replace the imported map or cancel the pin.".into());
        }
        if self.mode == Mode::Energy {
            return Ok(None);
        }
        if let Some(note) = self.barrier_note {
            return Err(note.into());
        }
        if let Mapping::Failed(error) = &self.mapping {
            return Err(error.clone());
        }
        if self.energy_only(scheme) {
            return Ok(None);
        }
        let plan = self.plan.as_ref().map_err(|error| match error {
            TsPlanError::Shape { .. } => SHAPE_NOTE.into(),
            TsPlanError::NoChange => NO_CHANGE_NOTE.into(),
            _ => error.to_string(),
        })?;
        let images = path_images(images)?;
        let start = ts_state(species, plan.start)?;
        check_joined(plan, species)?;
        if let Some(choice) = self.hydrogen_choice {
            return Err(hydrogen_note(choice).into());
        }
        Ok(Some((plan, images, start)))
    }

    #[doc(hidden)]
    pub fn reviewed_launch(
        &self,
        scheme: bool,
        images: &str,
        pin: PinEdit,
        free_energy: bool,
        energy_alone: bool,
    ) -> Result<ReviewedArrow, String> {
        let species = species::validate(&self.inputs)?;
        let search =
            self.search_start(&species, scheme, images, pin)?
                .map(|(plan, images, start)| Search {
                    plan: plan.clone(),
                    images,
                    charge: start.0,
                    unpaired: start.1 - 1,
                    endpoint_fallback: self.energy_fallback.then(|| species.clone()),
                });
        Ok(ReviewedArrow {
            search,
            species,
            free_energy,
            automatic: !energy_alone && self.mapping.proposal().is_some(),
            barrier_refusal: if self.energy_only(scheme) {
                (self.plan.as_ref().err()).map(|e| BarrierRefusal::Unavailable(e.to_string()))
            } else {
                self.barrier_refusal()
            },
        })
    }
}

#[cfg(test)]
mod tests;
