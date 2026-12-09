//! Prepare detached scheme review inputs for the desktop runner.
use reshiki::document::{Document, Point};
use reshiki::reaction_profile::plan::DrawnTerm;
use reshiki::reactions::{Participant, Reaction};
use reshiki::xtb_data::species::calculation;
use std::collections::{BTreeMap, BTreeSet};

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(super) use reshiki::reaction_profile::plan::Species;
pub(in crate::app::xtb::ts) use reshiki::reaction_profile::plan::{Plan, addition_note};
pub(super) use reshiki::reaction_profile::plan::{RestingState, Step, Term, sum_energy};
pub(in crate::app::xtb::ts) use reshiki::xtb_data::arrow::scheme_preview as preview;

#[cfg(test)]
mod tests;

pub(super) fn skipped_barrier(step: &Step) -> Option<&str> {
    step.notes
        .iter()
        .find_map(|note| note.strip_prefix(super::BARRIER_SKIPPED).map(str::trim))
}

pub(super) fn has_added_copies(step: &Step) -> bool {
    let added = |terms: &[Term], drawn: &[DrawnTerm]| {
        terms
            .iter()
            .map(|term| u64::from(term.coefficient))
            .sum::<u64>()
            > drawn.len() as u64
    };
    added(&step.reactants, step.drawn_side(false)) || added(&step.products, step.drawn_side(true))
}

#[cfg(test)]
pub(in crate::app::xtb::ts) fn example() -> (Document, Plan) {
    tests::two_step()
}

pub(super) fn has_endpoint_warning(doc: &Document, arrows: &[u64], cycle: Option<u64>) -> bool {
    if let Some(cycle) = cycle {
        // The projected cycle steps do not carry bracket graphics.
        return reshiki::cycles::steps::reactions(doc, cycle).is_ok_and(|(drawing, _)| {
            drawing.reactions.iter().any(|reaction| {
                super::super::review::species::has_drawn_transition_state(doc, reaction)
            })
        });
    }
    arrows
        .iter()
        .filter_map(|&arrow| preview(doc, arrow).ok())
        .any(|reaction| super::super::review::species::has_drawn_transition_state(doc, &reaction))
}

pub(super) fn changed_message(plan: &Plan) -> &'static str {
    if plan.cycle.is_some() {
        "The catalytic cycle changed. Calculate it again."
    } else {
        "The scheme changed. Select its arrows and calculate again."
    }
}

pub(super) fn refresh_calculations(plan: &mut Plan, doc: &Document) {
    for species in &mut plan.species {
        if !species.atoms.is_empty() {
            species.calculation = calculation(doc, &species.atoms);
        }
    }
}

pub(super) fn step_label(plan: &Plan, index: usize) -> String {
    plan.steps.get(index).map_or_else(
        || "Reaction step".into(),
        |_| {
            format!(
                "{} → {}",
                plan.endpoint_label(index, false),
                plan.endpoint_label(index, true)
            )
        },
    )
}

pub(super) fn title(plan: &Plan) -> String {
    if plan.steps.is_empty() {
        return "Reaction scheme".into();
    }
    let mut labels = vec![plan.endpoint_label(0, false)];
    labels.extend((0..plan.steps.len()).map(|index| plan.endpoint_label(index, true)));
    labels.join(" → ")
}

pub(super) fn detached_reference(plan: &Plan) -> Option<usize> {
    match plan.reference {
        Some(RestingState::Detached { species, .. }) => Some(species),
        _ => None,
    }
}

/// A detached, calculation-only step for the existing atom-map review.
/// Original atoms retain their IDs/maps. Stoichiometric copies and the
/// balancing molecule get fresh IDs and no invented correspondence.
pub(super) fn review_document(
    plan: &Plan,
    index: usize,
    doc: &Document,
) -> Result<Document, String> {
    if !plan.current(doc) {
        return Err("The reaction scheme changed; review the selected arrows again".into());
    }
    let drawing = plan.source_document(doc)?;
    let doc = &drawing;
    let step = plan.steps.get(index).ok_or("Unknown reaction step")?;
    let count = |side: &[Term]| {
        side.iter()
            .map(|term| u64::from(term.coefficient))
            .sum::<u64>()
    };
    if !matches!(
        (count(&step.reactants), count(&step.products)),
        (1, 1) | (1, 2) | (2, 1)
    ) {
        return Err(
            "Scheme transition-state search handles 1→1, 1→2 and 2→1 steps. Reaction energy works for any stoichiometry."
                .into(),
        );
    }
    let ids: Vec<_> = std::iter::once(step.arrow)
        .chain(
            step.drawn_side(false)
                .iter()
                .chain(step.drawn_side(true))
                .flat_map(|term| term.atoms.iter().copied()),
        )
        .collect();
    let mut result = reshiki::editing::selection(doc, &ids);
    result.reactions.clear();
    let mut used = BTreeSet::new();
    let mut copy_number = 0;
    let mut reaction = Reaction::new(step.arrow);
    reaction.reactants = review_side(
        plan,
        &mut result,
        step.drawn_side(false),
        &step.reactants,
        &mut used,
        &mut copy_number,
    )?;
    reaction.products = review_side(
        plan,
        &mut result,
        step.drawn_side(true),
        &step.products,
        &mut used,
        &mut copy_number,
    )?;
    result.reactions.push(reaction);
    Ok(result)
}

fn review_side(
    plan: &Plan,
    doc: &mut Document,
    drawn: &[DrawnTerm],
    balanced: &[Term],
    used: &mut BTreeSet<Vec<u64>>,
    copy_number: &mut u32,
) -> Result<Vec<Participant>, String> {
    let mut side = Vec::new();
    let mut counts = BTreeMap::<usize, u32>::new();
    for term in drawn {
        for _ in 0..term.coefficient {
            let atoms = if used.insert(term.atoms.clone()) {
                term.atoms.clone()
            } else {
                append_copy(plan, doc, term.species, copy_number)?
            };
            side.push(Participant {
                atoms,
                coefficient: 1,
            });
            let count = counts.entry(term.species).or_default();
            *count = count.checked_add(1).ok_or("The coefficient is too large")?;
        }
    }
    for term in balanced {
        let drawn = counts.get(&term.species).copied().unwrap_or(0);
        for _ in drawn..term.coefficient {
            side.push(Participant {
                atoms: append_copy(plan, doc, term.species, copy_number)?,
                coefficient: 1,
            });
        }
    }
    Ok(side)
}

fn append_copy(
    plan: &Plan,
    doc: &mut Document,
    species: usize,
    copy_number: &mut u32,
) -> Result<Vec<u64>, String> {
    let species = plan
        .species
        .get(species)
        .ok_or("Unknown reaction species")?;
    let mut copy = species.calculation.clone();
    for atom in &mut copy.atoms {
        atom.map_num = 0;
        atom.map_origin = Default::default();
    }
    *copy_number = copy_number
        .checked_add(1)
        .ok_or("Too many molecular copies")?;
    let ids: Vec<_> = copy.atoms.iter().map(|atom| atom.id).collect();
    let center = reshiki::editing::center(&copy, &ids);
    let anchor = doc
        .arrows
        .first()
        .map_or(Point::default(), |arrow| arrow.start);
    let offset = Point::new(
        anchor.x - center.x,
        anchor.y - center.y - 100. * *copy_number as f32,
    );
    let inserted = reshiki::editing::append_preserving_layout(doc, &copy, offset);
    let atoms: Vec<_> = inserted
        .into_iter()
        .filter(|id| doc.atom(*id).is_some())
        .collect();
    if atoms.len() != copy.atoms.len() {
        return Err("Could not prepare a separate molecular copy for calculation".into());
    }
    Ok(atoms)
}
