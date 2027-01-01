//! Review and accept a single reaction arrow using the Calculate card and Run choices.
use super::{
    DEFAULT_PATH_POINTS, Species,
    hydrogen::add_pin,
    scheme,
    sheet::{Mapping, Mode, PinEdit, Sheet, detached, pair_refusal},
    with_roles,
};
use crate::{
    document::{Document, MapOrigin},
    reaction_mapping,
    reactions::{self, ts_plan::TsPlan},
};
use std::{borrow::Cow, sync::Arc};

#[derive(Debug)]
#[doc(hidden)]
pub struct Search {
    pub plan: TsPlan,
    pub charge: i32,
    pub unpaired: u32,
    pub images: usize,
    pub endpoint_fallback: Option<Vec<Species>>,
}

#[derive(Debug)]
#[doc(hidden)]
pub struct ReviewedArrow {
    pub species: Vec<Species>,
    pub search: Option<Search>,
    pub automatic: bool,
    pub free_energy: bool,
    pub barrier_refusal: Option<super::sheet::BarrierRefusal>,
}

#[derive(Clone, Copy)]
#[doc(hidden)]
pub struct Card {
    pub barrier: bool,
    pub reaction_energy: bool,
    pub free_energy: bool,
}

impl Default for Card {
    fn default() -> Self {
        Self {
            barrier: true,
            reaction_energy: true,
            free_energy: false,
        }
    }
}

impl Card {
    #[doc(hidden)]
    pub fn mode(self) -> (Mode, bool) {
        let mode = if self.barrier {
            Mode::TransitionState
        } else {
            Mode::Energy
        };
        (
            mode,
            self.barrier && (self.reaction_energy || self.free_energy),
        )
    }
}

#[derive(Default)]
#[doc(hidden)]
pub struct Choices {
    pub card: Card,
    /// None keeps the initial path-point field.
    pub path_points: Option<String>,
    /// Reactant/product atom pairs fixed by the chemist.
    pub atom_pairs: Vec<(u64, u64)>,
    /// User map numbers released in the sheet and imported numbers confirmed for replacement.
    pub released: Vec<u32>,
    pub confirmed: Vec<u32>,
    /// Hydrogen transfers, by drawn donor and acceptor atom IDs in the arrow direction.
    pub hydrogens: Vec<(u64, u64)>,
    /// (Species index, charge, unpaired electrons), in sheet order.
    pub states: Vec<(usize, i32, u32)>,
}

#[doc(hidden)]
pub struct Candidate<'a> {
    document: Cow<'a, Document>,
    run: Result<ReviewedArrow, String>,
    mapping_uncertain: bool,
    energy_fallback: bool,
}

impl Candidate<'_> {
    #[doc(hidden)]
    pub fn document(&self) -> &Document {
        &self.document
    }

    #[doc(hidden)]
    pub fn run(&self) -> Result<&ReviewedArrow, &str> {
        self.run.as_ref().map_err(String::as_str)
    }

    /// Whether Calculate fell back to the energy review, as the desktop
    /// dialog's `needs_review` checks. A transition-state sheet with a valid
    /// map and no bond changes still allows map edits.
    #[doc(hidden)]
    pub fn is_energy_mode(&self) -> bool {
        self.energy_fallback
    }

    /// Whether the atom mapping is uncertain or failed.
    /// The desktop dialog's `needs_review` also considers the first run,
    /// prior acceptance, hydrogen transfers, explicit review of pins,
    /// unmapped isotope hydrogen, endpoint warnings, and input validation.
    #[doc(hidden)]
    pub fn mapping_uncertain(&self) -> bool {
        self.mapping_uncertain
    }
}

#[doc(hidden)]
pub enum Review<'a> {
    Scheme,
    Arrow(Box<Candidate<'a>>),
    Refused(String),
}

/// Calculate an arrow using the desktop's initial card and sheet choices by default.
#[doc(hidden)]
pub fn review(doc: &Document, arrow: u64, choices: Choices) -> Review<'_> {
    if !scheme::reaction_arrow(doc, arrow) {
        return Review::Refused("Select a reaction arrow first".into());
    }
    if !choices.card.reaction_energy && !choices.card.free_energy {
        if !choices.card.barrier {
            return Review::Refused("Choose a calculation first".into());
        }
        if let Err(reason) = barrier_available(doc, arrow) {
            return Review::Refused(reason);
        }
    }
    if scheme::arrow_has_resting_state(doc, arrow) {
        return Review::Scheme;
    }
    match review_arrow(doc, arrow, choices) {
        Ok(candidate) => Review::Arrow(Box::new(candidate)),
        Err(reason) => Review::Refused(reason),
    }
}

/// Whether the mapping is pending, failed, or has an uncertain proposal.
#[doc(hidden)]
pub fn proposal_needs_review(mapping: &Mapping) -> bool {
    match mapping {
        Mapping::Drawing => false,
        Mapping::Proposed(proposal) => {
            !proposal.complete
                || proposal.multiple_best
                || proposal.unmatched_reactants != 0
                || proposal.unmatched_products != 0
        }
        Mapping::Finding | Mapping::Failed(_) => true,
    }
}

/// Whether the Calculate card can offer a barrier for this drawing.
#[doc(hidden)]
pub fn barrier_available(doc: &Document, arrow: u64) -> Result<(), String> {
    if !scheme::reaction_arrow(doc, arrow) {
        return Err("Select a reaction arrow first".into());
    }
    let reaction = reactions::preview(doc, arrow)?;
    if !reaction.ready() {
        return Err("Assign reactants and products first".into());
    }
    if reaction
        .reactants
        .iter()
        .chain(&reaction.products)
        .any(|p| p.coefficient != 1)
    {
        return Err(super::COEFFICIENT_NOTE.into());
    }
    match super::species::shape(doc, &reaction).map_err(|e| e.to_string())? {
        (1 | 2, 1 | 2) => Ok(()),
        _ => Err(super::SHAPE_NOTE.into()),
    }
}

fn review_arrow(doc: &Document, arrow: u64, choices: Choices) -> Result<Candidate<'_>, String> {
    let reaction = reactions::preview(doc, arrow)?;
    let arrow = reaction.arrow;
    let source = with_roles(doc, arrow)?;
    let mut pins = Vec::new();
    let (mode, energy_fallback) = choices.card.mode();
    let (mut sheet, _) = Sheet::open(&source, &reaction, mode, energy_fallback, false, &mut pins)?;
    if let Some(result) = sheet
        .mapping
        .missing_map(|| reaction_mapping::propose(&source, arrow, Default::default()).map(Arc::new))
    {
        sheet.proposed(&source, arrow, result, &mut pins);
    }
    let editing_map = !choices.atom_pairs.is_empty() || !choices.released.is_empty();
    if sheet.mode == Mode::Energy && (editing_map || !choices.hydrogens.is_empty()) {
        return Err("Atom and hydrogen pins need a transition-state review".into());
    }
    if editing_map {
        let edited = detached(doc, arrow, &choices.released)?;
        // The sheet refuses each click in turn, against earlier pairs and user map numbers.
        for (index, &(a, b)) in choices.atom_pairs.iter().enumerate() {
            let taken = [a, b].iter().any(|&id| {
                choices
                    .atom_pairs
                    .iter()
                    .take(index)
                    .any(|&(x, y)| x == id || y == id)
                    || edited
                        .atom(id)
                        .is_some_and(|atom| atom.map_num != 0 && atom.map_origin == MapOrigin::User)
            });
            if let Some(reason) = pair_refusal(&edited, a, b, taken) {
                return Err(reason);
            }
        }
        let proposal = reaction_mapping::remap_replacing_imported(
            &edited,
            arrow,
            &choices.atom_pairs,
            &choices.confirmed,
            Default::default(),
        )
        .map_err(|error| error.to_string())?;
        let candidate = proposal.apply(&edited, true)?;
        sheet.mapping = Mapping::Proposed(Arc::new(proposal));
        sheet.recompute(&candidate, arrow, &mut pins, true);
    }
    for (index, charge, unpaired) in choices.states {
        let input = sheet
            .inputs
            .get_mut(index)
            .ok_or_else(|| format!("No species {index} in this reaction"))?;
        input.charge = charge.to_string();
        input.unpaired = unpaired.to_string();
    }
    let energy_alone = sheet.energy_only(false);
    let document = sheet.accepted_document(doc, arrow, energy_alone, &choices.released)?;
    for (donor, acceptor) in choices.hydrogens {
        let plan = sheet.plan.as_mut().map_err(|error| error.to_string())?;
        let mapped = with_roles(&document, arrow)?;
        sheet.hydrogen_choice = add_pin(&mapped, arrow, plan, &mut pins, donor, acceptor)?;
    }
    let images = choices
        .path_points
        .as_deref()
        .unwrap_or(DEFAULT_PATH_POINTS);
    let run = sheet.reviewed_launch(
        false,
        images,
        PinEdit::Ready,
        choices.card.free_energy,
        energy_alone,
    );
    Ok(Candidate {
        document,
        run,
        mapping_uncertain: proposal_needs_review(&sheet.mapping),
        energy_fallback: sheet.energy_fallback && sheet.mode == Mode::Energy,
    })
}

#[doc(hidden)]
pub fn accept(review: Review<'_>) -> Result<(Document, ReviewedArrow), String> {
    match review {
        Review::Arrow(candidate) => {
            let run = candidate.run?;
            Ok((candidate.document.into_owned(), run))
        }
        Review::Scheme => Err("This arrow uses a reaction scheme".into()),
        Review::Refused(reason) => Err(reason),
    }
}
