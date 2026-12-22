//! Transition-state mapping and endpoint identity in the direction of a drawn arrow.
use super::species::{display_formula, drawn_name, species_formula};
use crate::{
    document::Document,
    qcdata::{
        CalcResult, MappedAtom, TransitionStateContext, TransitionStateMapping, TransitionStateRun,
    },
    reactions::{
        self, Participant, Reaction, Role, review,
        ts_plan::{self, DihydrogenMapping, Side, TsPlan, TsPlanError},
    },
};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

/// Whether the arrow can take reaction roles.
pub use crate::reactions::review::scheme::reaction_arrow as is_reaction_arrow;

pub use crate::reactions::review::scheme::{
    arrow_has_resting_state, path_resting_states, preview as scheme_preview,
};

/// Ordinary searches are bound to accepted roles. A bracketed transition
/// state keeps its two authored arrows and uses their outer endpoints.
pub(crate) fn search_reaction(doc: &Document, arrow: u64) -> Result<Reaction, String> {
    let step = reactions::Previews::new(doc).resolve(arrow)?;
    if step.transition_state.is_none() {
        crate::reaction_mapping::reaction(doc, arrow)?;
    }
    Ok(step.reaction)
}

/// The arrow if the launch atoms still belong to one of its drawn endpoints,
/// or to a complex of both reactants or both products.
pub fn bound_arrow(doc: &Document, arrow: u64, atoms: &[Option<u64>]) -> Option<u64> {
    if !is_reaction_arrow(doc, arrow) {
        return None;
    }
    let reaction = search_reaction(doc, arrow).ok()?;
    let mut linked = atoms.iter().flatten().peekable();
    linked.peek()?;
    let side = |side: &[crate::reactions::Participant]| {
        linked.clone().all(|id| {
            side.iter()
                .any(|participant| participant.atoms.contains(id))
        })
    };
    let complex = [&reaction.reactants, &reaction.products]
        .into_iter()
        .any(|molecules| molecules.len() == 2 && side(molecules));
    (complex
        || reaction
            .reactants
            .iter()
            .chain(&reaction.products)
            .any(|participant| linked.clone().all(|id| participant.atoms.contains(id))))
    .then_some(reaction.arrow)
}

/// The arrow's review plan, including hydrogen supplied by the drawn conditions.
pub fn current_plan(doc: &Document, arrow: u64) -> Result<TsPlan, TsPlanError> {
    let drawn = ts_plan::plan_for_review(doc, arrow);
    if drawn.is_ok() {
        return drawn;
    }
    let Ok(reaction) = reactions::preview(doc, arrow) else {
        return drawn;
    };
    if review::hydrogen_conditions(doc, &reaction).next().is_none() {
        return drawn;
    }
    let (inputs, _) = review::species::inputs(doc, &reaction).map_err(TsPlanError::Unsupported)?;
    review::species::review_plan(doc, reaction.arrow, &inputs)
}

/// Whether the recorded search still describes the arrow and both drawn endpoints.
pub fn saved_search_stale(doc: &Document, search: &TransitionStateRun) -> bool {
    let (Some(arrow), Some(context)) = (search.arrow, &search.context) else {
        return true;
    };
    let Ok(reaction) = search_reaction(doc, arrow) else {
        return true;
    };
    let Ok(plan) = current_plan(doc, arrow) else {
        return true;
    };
    // Fresh means the saved route still fits the drawing: the same bonds
    // change and each atom gives and gets as many H. Which donor fed which
    // acceptor was the run's own choice, pinned or by least motion, and is
    // not solved again here.
    let drawn = mapping(doc, &plan);
    drawn.formed != search.mapping.formed
        || drawn.broken != search.mapping.broken
        || !same_hydrogen_sites(&drawn, &search.mapping)
        || context.reactant_chemistry != endpoint_chemistry(doc, &reaction, Role::Reactant)
        || context.product_chemistry != endpoint_chemistry(doc, &reaction, Role::Product)
}

/// The current TS arrow eligible for reaction-row placement.
pub fn placement_arrow(doc: &Document, result: &CalcResult) -> Option<u64> {
    let search = super::ts::saved_search(result)?;
    let arrow = search.arrow?;
    (!saved_search_stale(doc, search)).then_some(arrow)
}

pub fn mapping(doc: &Document, plan: &TsPlan) -> TransitionStateMapping {
    let (formed, broken) = match plan.start {
        Side::Reactant => (&plan.form, &plan.break_),
        Side::Product => (&plan.break_, &plan.form),
    };
    let atom = |id| mapped_atom(doc, id, plan.dihydrogen.as_ref(), plan.start);
    let labels = |bonds: &[(u64, u64)], reverse| {
        bonds
            .iter()
            .filter_map(|&(a, b)| {
                if reverse {
                    Some([atom(b)?, atom(a)?])
                } else {
                    Some([atom(a)?, atom(b)?])
                }
            })
            .collect()
    };
    TransitionStateMapping {
        formed: labels(formed, false),
        broken: labels(broken, false),
        hydrogen_moves: labels(&plan.hydrogen_moves, plan.start == Side::Product),
        automatic: false,
    }
}

/// Each atom gives and gets as many hydrogens in both. Which donor feeds
/// which acceptor is a run's own choice, pinned or by least motion, so a
/// saved route stays current while the drawing still allows it.
pub fn same_hydrogen_sites(a: &TransitionStateMapping, b: &TransitionStateMapping) -> bool {
    let ends = |mapping: &TransitionStateMapping| {
        let [mut donors, mut acceptors] = [Vec::new(), Vec::new()];
        for [donor, acceptor] in &mapping.hydrogen_moves {
            donors.push((donor.element.clone(), donor.number));
            acceptors.push((acceptor.element.clone(), acceptor.number));
        }
        donors.sort_unstable();
        acceptors.sort_unstable();
        (donors, acceptors)
    };
    ends(a) == ends(b)
}

pub fn mapped_atom(
    doc: &Document,
    id: u64,
    mapping: Option<&DihydrogenMapping>,
    side: Side,
) -> Option<MappedAtom> {
    if let Some(assignment) = mapping.and_then(|mapping| {
        mapping.assignments.iter().find(|assignment| match side {
            Side::Reactant => assignment.reactant_atom == id,
            Side::Product => assignment.product_atom == id,
        })
    }) {
        return Some(MappedAtom {
            element: "H".into(),
            number: assignment.map,
        });
    }
    let atom = doc.atom(id)?;
    Some(MappedAtom {
        element: atom.element.clone(),
        number: atom.map_num,
    })
}

pub fn endpoint_chemistry(doc: &Document, reaction: &Reaction, role: Role) -> String {
    let members: HashSet<_> = reaction
        .participants(role)
        .iter()
        .flat_map(|participant| participant.atoms.iter().copied())
        .collect();
    let mut atoms: Vec<_> = doc
        .atoms
        .iter()
        .filter(|atom| members.contains(&atom.id))
        .collect();
    // Insertion reassigns drawing IDs, so break map-number ties in drawing order.
    atoms.sort_by_key(|atom| atom.map_num);
    let ids: Vec<_> = atoms.iter().map(|atom| atom.id).collect();
    format!("{:x}", Sha256::digest(crate::science::baseline(doc, &ids)))
}

pub fn context(
    doc: &Document,
    reaction: &Reaction,
    plan: &TsPlan,
    title: String,
    reactant: Option<&str>,
) -> TransitionStateContext {
    TransitionStateContext {
        reactant_chemistry: endpoint_chemistry(doc, reaction, Role::Reactant),
        product_chemistry: endpoint_chemistry(doc, reaction, Role::Product),
        title,
        reactant: reactant.unwrap_or("Reaction").to_owned(),
        endpoint_complex: Some(plan.shape != (1, 1)),
    }
}

pub fn reaction_label(
    doc: &Document,
    reaction: Option<&Reaction>,
    cached_name: impl Fn(&[u64]) -> Option<String>,
) -> ReactionLabel {
    let Some(reaction) = reaction else {
        return ReactionLabel {
            reactants: vec![],
            products: vec![],
        };
    };
    let names = |participants: &[Participant]| {
        participants
            .iter()
            .flat_map(|participant| {
                reactions::molecules(doc, &participant.atoms)
                    .into_iter()
                    .map(|atoms| {
                        let formula = species_formula(doc, &atoms)
                            .unwrap_or_else(|| "Unnamed molecule".into());
                        let name = drawn_name(doc, &atoms)
                            .map(str::to_owned)
                            .or_else(|| reactions::legacy_species_caption(doc, reaction, &atoms))
                            .or_else(|| cached_name(&atoms));
                        SpeciesLabel {
                            coefficient: participant.coefficient,
                            name,
                            formula,
                        }
                    })
            })
            .collect()
    };
    ReactionLabel {
        reactants: names(&reaction.reactants),
        products: names(&reaction.products),
    }
}

pub struct ReactionLabel {
    reactants: Vec<SpeciesLabel>,
    products: Vec<SpeciesLabel>,
}

struct SpeciesLabel {
    coefficient: u16,
    name: Option<String>,
    formula: String,
}

impl ReactionLabel {
    pub fn shape(&self) -> (usize, usize) {
        (self.reactants.len(), self.products.len())
    }

    pub fn has_multiple_species(&self) -> bool {
        [&self.reactants, &self.products]
            .into_iter()
            .any(|side| side.len() > 1 || side.iter().any(|species| species.coefficient > 1))
    }

    pub fn title(&self) -> String {
        self.line(false, display_formula)
    }

    pub fn stored_title(&self) -> String {
        self.line(false, str::to_owned)
    }

    pub fn endpoint_names(&self) -> [String; 2] {
        [
            species_line(&self.reactants, false, "Reactants", display_formula),
            species_line(&self.products, false, "Products", display_formula),
        ]
    }

    pub fn formula(&self) -> String {
        self.line(true, display_formula)
    }

    pub fn distinct_title(&self) -> Option<String> {
        let [reactants, products] = self.endpoint_names();
        (reactants != products && !self.reactants.is_empty() && !self.products.is_empty())
            .then(|| format!("{reactants} → {products}"))
    }

    fn line(&self, formula: bool, counts: fn(&str) -> String) -> String {
        format!(
            "{} → {}",
            species_line(&self.reactants, formula, "Reactants", counts),
            species_line(&self.products, formula, "Products", counts)
        )
    }

    pub fn first_reactant(&self) -> Option<&str> {
        self.reactants
            .first()
            .map(|species| species.name.as_deref().unwrap_or(&species.formula))
    }

    pub fn first_reactant_formula(&self) -> Option<&str> {
        self.reactants
            .first()
            .map(|species| species.formula.as_str())
    }
}

fn species_line(
    species: &[SpeciesLabel],
    formula: bool,
    empty: &str,
    counts: fn(&str) -> String,
) -> String {
    if species.is_empty() {
        return empty.to_owned();
    }
    species
        .iter()
        .map(|species| {
            let name = species
                .name
                .as_ref()
                .filter(|_| !formula)
                .cloned()
                .unwrap_or_else(|| counts(&species.formula));
            if species.coefficient == 1 {
                name
            } else {
                format!("{} {name}", species.coefficient)
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

#[cfg(any(test, feature = "test-fixtures"))]
use crate as fixture_crate;
#[cfg(any(test, feature = "test-fixtures"))]
#[doc(hidden)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used)]
pub mod test_fixtures;

#[cfg(test)]
mod tests;
