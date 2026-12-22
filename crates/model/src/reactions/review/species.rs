//! Editable species inputs and their validation for reaction review.
use super::{
    self as review, Counts, HYDROGEN, Species, addition_note, condition_parts, counts, difference,
    display_formula, formula, hydrogen_token, imbalance,
};
use crate::document::Document;
use crate::reactions::{
    self as reactions, Reaction,
    ts_plan::{TsPlan, TsPlanError, side_molecules},
};
use std::collections::HashSet;

pub struct Input {
    pub label: String,
    pub charge: String,
    pub unpaired: String,
    counts: Counts,
    species: Species,
}

impl Input {
    pub fn counts(&self) -> &Counts {
        &self.counts
    }

    pub fn species(&self) -> &Species {
        &self.species
    }
}

/// Number of complete molecules on each side of the drawn arrow, before adding conditions.
#[doc(hidden)]
pub fn shape(doc: &Document, reaction: &Reaction) -> Result<(usize, usize), TsPlanError> {
    Ok((
        side_molecules(doc, &reaction.reactants)?.len(),
        side_molecules(doc, &reaction.products)?.len(),
    ))
}

pub fn inputs(doc: &Document, reaction: &Reaction) -> Result<(Vec<Input>, (usize, usize)), String> {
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

pub fn validate(inputs: &[Input]) -> Result<Vec<Species>, String> {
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

#[doc(hidden)]
pub fn added_hydrogen(inputs: &[Input]) -> Option<u32> {
    inputs
        .iter()
        .find(|input| input.species().atoms.is_empty())
        .map(|input| input.species().coefficient)
}

#[doc(hidden)]
pub fn review_plan(doc: &Document, arrow: u64, inputs: &[Input]) -> Result<TsPlan, TsPlanError> {
    let reactants = inputs
        .iter()
        .filter(|input| !input.species().product)
        .count();
    review::plan(
        doc,
        arrow,
        added_hydrogen(inputs),
        (reactants, inputs.len() - reactants),
    )
}

#[doc(hidden)]
pub fn barrier_note(
    doc: &Document,
    inputs: &[Input],
    plan: &Result<TsPlan, TsPlanError>,
) -> Option<&'static str> {
    review::barrier_note(
        doc,
        inputs.iter().map(|input| (input.counts(), input.species())),
        plan,
    )
}

#[doc(hidden)]
pub fn has_drawn_transition_state(doc: &Document, reaction: &Reaction) -> bool {
    let endpoints: HashSet<_> = reaction
        .reactants
        .iter()
        .chain(&reaction.products)
        .flat_map(|participant| participant.atoms.iter().copied())
        .collect();
    doc.bonds.iter().any(|bond| {
        // Partial and dashed coordination bonds also occur in stable species.
        // Both ends must be enclosed by a transition-state bracket.
        reactions::transition_state::partial(bond)
            && endpoints.contains(&bond.a)
            && endpoints.contains(&bond.b)
            && doc.graphics.iter().any(|graphic| {
                graphic.kind.brackets()
                    && graphic
                        .superscript
                        .as_deref()
                        .and_then(reactions::transition_state_charge)
                        .is_some()
                    && [bond.a, bond.b].into_iter().all(|id| {
                        doc.atom(id)
                            .is_some_and(|atom| graphic.frame_contains(atom.position))
                    })
            })
    })
}

#[doc(hidden)]
pub fn ignored(doc: &Document, reaction: &Reaction, hydrogen: Option<u32>) -> Option<String> {
    let mut labels: Vec<_> = reaction
        .agents
        .iter()
        .enumerate()
        .map(|(index, reagent)| {
            counts(doc, &reagent.atoms)
                .map(|counts| display_formula(&formula(&counts)))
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
    let ignored = (!labels.is_empty()).then(|| {
        format!(
            "Treated as conditions, not calculated: {}",
            labels.join(", ")
        )
    });
    let combined = note.into_iter().chain(ignored).collect::<Vec<_>>();
    (!combined.is_empty()).then(|| combined.join("\n"))
}

/// Warn when a constrained search leaves a drawn stereo configuration unchecked.
/// The caller supplies the same selected SMILES identity used by naming.
#[doc(hidden)]
pub fn target_stereo_note(
    doc: &Document,
    reaction: &Reaction,
    shape: (usize, usize),
    selected_smiles: impl Fn(&Document, &[u64]) -> Option<String>,
) -> Option<&'static str> {
    let (target, note) = match shape {
        (1, 1 | 2) | (2, 2) => (
            &reaction.products,
            "Stereochemistry of the drawn product is not checked; compare it with the result.",
        ),
        (2, 1) => (
            &reaction.reactants,
            "Stereochemistry of the drawn reactant is not checked; compare it with the result.",
        ),
        _ => return None,
    };
    target
        .iter()
        .flat_map(|participant| reactions::molecules(doc, &participant.atoms))
        .any(|atoms| selected_smiles(doc, &atoms).is_some_and(|s| s.contains(['@', '/', '\\'])))
        .then_some(note)
}
