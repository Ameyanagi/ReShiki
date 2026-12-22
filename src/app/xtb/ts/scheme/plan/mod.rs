//! Prepare detached scheme review inputs for the desktop runner.
use reshiki::document::Document;
use reshiki::reaction_profile::plan::DrawnTerm;
use reshiki::xtb_data::species::calculation;

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub(super) use reshiki::reaction_profile::plan::Species;
pub(in crate::app::xtb::ts) use reshiki::reaction_profile::plan::{Plan, addition_note};
pub(super) use reshiki::reaction_profile::plan::{RestingState, Step, Term, sum_energy};
/// The detached review keeps drawn atom IDs and maps; added copies get none.
pub(super) use reshiki::reaction_profile::run::review_document;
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
