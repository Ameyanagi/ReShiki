//! Freeze the calculation inputs and saved identity of a reviewed arrow.
use super::{Drawings, Request};
use crate::{
    document::Document,
    qcdata::{TransitionStateContext, TransitionStateMapping},
    reaction_mapping, reactions,
    reactions::ts_plan::TsPlan,
    xtb_data::{Level, arrow, species::Species},
};

pub struct Options {
    pub level: Level,
    pub images: usize,
    pub free_energy: bool,
    pub endpoint_fallback: Option<Vec<Species>>,
    pub automatic: bool,
    /// The starting species' reviewed charge, which may override the drawing.
    pub charge: i32,
    /// The starting species' reviewed number of unpaired electrons.
    pub unpaired: u32,
}

pub struct Frozen {
    pub arrow: u64,
    pub search: Request,
    pub mapping: TransitionStateMapping,
    pub context: TransitionStateContext,
    pub display_title: String,
    pub endpoint_fallback: Option<Vec<Species>>,
    pub charge: i32,
    pub unpaired: u32,
}

/// Capture the inputs after the reaction and its electronic state have been reviewed.
pub fn prepare(
    doc: &Document,
    arrow: u64,
    plan: TsPlan,
    options: Options,
    cached_name: impl Fn(&[u64]) -> Option<String>,
) -> Result<Frozen, String> {
    let mut mapping = arrow::mapping(doc, &plan);
    mapping.automatic = options.automatic;
    let reaction = reaction_mapping::reaction(doc, arrow)?;
    let preview = reactions::preview(doc, arrow).ok();
    let label = arrow::reaction_label(doc, preview.as_ref(), cached_name);
    let context = arrow::context(
        doc,
        reaction,
        &plan,
        label.stored_title(),
        label.first_reactant(),
    );
    Ok(Frozen {
        arrow,
        mapping,
        context,
        display_title: label.title(),
        search: Request {
            level: options.level.effective(),
            mlip: None,
            plan,
            drawings: Drawings::new(doc),
            free_energy: options.free_energy,
            images: options.images,
            placed_hydrogens: Vec::new(),
        },
        endpoint_fallback: options.endpoint_fallback,
        charge: options.charge,
        unpaired: options.unpaired,
    })
}

/// The drawn covalent bonds among the starting atoms, read when the worker
/// starts so later edits to the drawing are seen.
pub fn drawn_bonds(doc: &Document, plan: &TsPlan) -> Vec<(u64, u64)> {
    // Hydrogen interactions (order 0) are not covalent bonds.
    doc.bonds
        .iter()
        .filter(|bond| {
            bond.order > 0
                && plan.start_atoms.contains(&bond.a)
                && plan.start_atoms.contains(&bond.b)
        })
        .map(|bond| (bond.a, bond.b))
        .collect()
}

#[cfg(test)]
mod tests;
