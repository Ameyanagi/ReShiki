//! Editable species inputs and their validation for reaction review.
use super::{self as review, Counts, Species, difference, imbalance};
use crate::document::Document;
use crate::reactions::Reaction;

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
