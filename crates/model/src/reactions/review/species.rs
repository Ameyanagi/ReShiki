//! Editable species inputs and their validation for reaction review.
use super::{self as review, Counts, Species, difference, imbalance};
use crate::document::Document;
use crate::reactions::{
    Reaction,
    ts_plan::{TsPlan, TsPlanError, side_molecules},
};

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
