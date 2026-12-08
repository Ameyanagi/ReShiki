//! Chemical composition and electronic settings from the species drawings.
use super::super::energy::Species;
use super::super::scheme::plan::addition_note;
use reshiki::document::Document;
use reshiki::reactions::review::HYDROGEN;
#[cfg(test)]
pub(super) use reshiki::reactions::review::hydrogen_conditions;
pub(super) use reshiki::reactions::review::ts_state;
use reshiki::reactions::review::{
    self, condition_parts, counts, difference, hydrogen_token, imbalance,
};
use reshiki::reactions::ts_plan::{TsPlan, TsPlanError};
use reshiki::reactions::{self, Participant, Reaction};
use std::collections::HashSet;

pub(in crate::app::xtb::ts) use reshiki::xtb_data::species::{Counts, formula, prepared_counts};

pub(super) struct Input {
    pub label: String,
    pub charge: String,
    pub unpaired: String,
    counts: Counts,
    species: Species,
}

pub(in crate::app::xtb::ts) fn has_drawn_transition_state(
    doc: &Document,
    reaction: &Reaction,
) -> bool {
    let endpoints: HashSet<_> = reaction
        .reactants
        .iter()
        .chain(&reaction.products)
        .flat_map(|participant| participant.atoms.iter().copied())
        .collect();
    doc.bonds.iter().any(|bond| {
        // Partial and dashed coordination bonds also occur in stable species.
        // Both ends must be enclosed by a transition-state bracket.
        let partial = bond.order == 7 || (bond.is_dative() && bond.base_display() == "dashed");
        partial
            && endpoints.contains(&bond.a)
            && endpoints.contains(&bond.b)
            && doc.graphics.iter().any(|graphic| {
                graphic.kind.brackets()
                    && graphic.superscript.as_deref() == Some("‡")
                    && [bond.a, bond.b].into_iter().all(|id| {
                        doc.atom(id)
                            .is_some_and(|atom| graphic.frame_contains(atom.position))
                    })
            })
    })
}

pub(super) fn inputs(
    doc: &Document,
    reaction: &Reaction,
) -> Result<(Vec<Input>, (usize, usize)), String> {
    let (drawn, (reactants, products)) = review::inputs(doc, reaction)?;
    let inputs = drawn
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let side_index = if item.species.product {
                index - reactants
            } else {
                index
            };
            Input {
                label: item.label(side_index),
                charge: item.species.charge.to_string(),
                unpaired: item.species.multiplicity.saturating_sub(1).to_string(),
                counts: item.counts,
                species: item.species,
            }
        })
        .collect();
    Ok((inputs, (reactants, products)))
}

pub(super) fn added_hydrogen(inputs: &[Input]) -> Option<u32> {
    inputs
        .iter()
        .find(|input| input.species.atoms.is_empty())
        .map(|input| input.species.coefficient)
}

pub(super) fn review_plan(
    doc: &Document,
    arrow: u64,
    inputs: &[Input],
) -> Result<TsPlan, TsPlanError> {
    let reactants = inputs.iter().filter(|input| !input.species.product).count();
    review::plan(
        doc,
        arrow,
        added_hydrogen(inputs),
        (reactants, inputs.len() - reactants),
    )
}

pub(in crate::app::xtb::ts) use reshiki::reactions::review::{
    CATALYST_NOTE, ELEMENTARY_STEPS_NOTE,
};

pub(super) fn barrier_note(
    doc: &Document,
    inputs: &[Input],
    plan: &Result<TsPlan, TsPlanError>,
) -> Option<&'static str> {
    review::barrier_note(
        doc,
        inputs.iter().map(|input| (&input.counts, &input.species)),
        plan,
    )
}

/// Match the planner's molecular shape without requiring a map or preparing
/// chemistry. One role participant can contain several disconnected species.
pub(super) fn shape(doc: &Document, reaction: &Reaction) -> Result<(usize, usize), ()> {
    let count = |participants: &[Participant]| {
        let ids: Vec<_> = participants
            .iter()
            .flat_map(|participant| participant.atoms.iter().copied())
            .collect();
        let selected: HashSet<_> = ids.iter().copied().collect();
        let molecules = reactions::molecules(doc, &ids);
        (reactions::whole_molecules(doc, &selected)
            && molecules.iter().map(Vec::len).sum::<usize>() == ids.len())
        .then_some(molecules.len())
        .ok_or(())
    };
    Ok((count(&reaction.reactants)?, count(&reaction.products)?))
}

pub(super) fn ignored(
    doc: &Document,
    reaction: &Reaction,
    hydrogen: Option<u32>,
) -> Option<String> {
    let mut labels: Vec<_> = reaction
        .agents
        .iter()
        .enumerate()
        .map(|(index, reagent)| {
            counts(doc, &reagent.atoms)
                .map(|counts| crate::app::xtb::results::display_formula(&formula(&counts)))
                .unwrap_or_else(|_| format!("Reagent {}", index + 1))
        })
        .collect();
    labels.extend(reactions::condition_text(doc, reaction).filter_map(|text| {
        let text = if hydrogen.is_some() {
            condition_parts(text)
                .filter_map(|part| {
                    // Keep slashes inside other conditions, such as Pd/C.
                    let rest = part
                        .split('/')
                        .filter(|item| hydrogen_token(item).is_none())
                        .collect::<Vec<_>>()
                        .join("/");
                    let rest = rest.trim();
                    (!rest.is_empty()).then(|| rest.to_owned())
                })
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        (!text.is_empty() && text != "+").then_some(text)
    }));
    let note = hydrogen.map(|coefficient| addition_note(HYDROGEN, coefficient));
    let ignored = (!labels.is_empty()).then(|| format!("Not calculated: {}", labels.join(", ")));
    let combined = note.into_iter().chain(ignored).collect::<Vec<_>>();
    (!combined.is_empty()).then(|| combined.join("\n"))
}

pub(super) fn validate(inputs: &[Input]) -> Result<Vec<Species>, String> {
    let mut species = Vec::with_capacity(inputs.len());
    for input in inputs {
        let mut item = input.species.clone();
        item.charge = input
            .charge
            .trim()
            .replace('−', "-")
            .parse()
            .map_err(|_| format!("{} needs a whole-number charge", input.label))?;
        if item.atoms.is_empty() && (item.charge != 0 || input.unpaired.trim() != "0") {
            return Err("Added H₂ must be neutral and closed-shell".into());
        }
        species.push(item);
    }
    let (atoms, total_charge) = difference(
        inputs
            .iter()
            .zip(&species)
            .map(|(input, item)| (&input.counts, item)),
    );
    if let Some(error) = imbalance(atoms, total_charge) {
        return Err(error);
    }
    for (input, item) in inputs.iter().zip(&mut species) {
        item.multiplicity = input
            .unpaired
            .trim()
            .parse::<u32>()
            .ok()
            .and_then(|unpaired| unpaired.checked_add(1))
            .ok_or_else(|| {
                format!(
                    "{} needs a nonnegative whole-number count of unpaired electrons",
                    input.label
                )
            })?;
        review::check_electrons(&input.counts, item)
            .map_err(|error| format!("{} · {error}", input.label))?;
    }
    Ok(species)
}
