//! Read-only reaction steps using the same perception and chemistry as reaction review.
use super::{MAX_TEXT_CHARS, object_ids};
use crate::{
    document::Document,
    ops::wire::ObjectId,
    reactions::{
        self, DrawnTransitionState, Participant, Reaction, Role,
        review::{self, Input},
        ts_plan::TsPlanError,
    },
};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Debug, Serialize)]
struct SpeciesJson {
    atoms: Vec<ObjectId>,
    coefficient: u32,
    formula: Option<String>,
    charge: Option<i32>,
    unpaired_electrons: Option<u32>,
}

impl From<&Participant> for SpeciesJson {
    fn from(participant: &Participant) -> Self {
        Self {
            atoms: object_ids(&participant.atoms),
            coefficient: u32::from(participant.coefficient),
            formula: None,
            charge: None,
            unpaired_electrons: None,
        }
    }
}

impl From<&Input> for SpeciesJson {
    fn from(input: &Input) -> Self {
        let species = &input.species;
        Self {
            atoms: object_ids(&species.atoms),
            coefficient: species.coefficient,
            formula: Some(review::formula(&input.counts)),
            charge: Some(species.charge),
            unpaired_electrons: Some(species.multiplicity - 1),
        }
    }
}

#[derive(Debug, Serialize)]
struct Balance {
    balanced: bool,
    mass_balanced: bool,
    charge_balanced: bool,
}

#[derive(Debug, Serialize)]
struct TransitionStateJson {
    bracket: ObjectId,
    incoming: ObjectId,
    outgoing: ObjectId,
    atoms: Vec<ObjectId>,
    formula: String,
    charge: i32,
    partial_bonds: Vec<[ObjectId; 2]>,
}

impl From<DrawnTransitionState> for TransitionStateJson {
    fn from(ts: DrawnTransitionState) -> Self {
        Self {
            bracket: ObjectId(ts.bracket),
            incoming: ObjectId(ts.incoming),
            outgoing: ObjectId(ts.outgoing),
            atoms: object_ids(&ts.atoms),
            formula: ts.formula,
            charge: ts.charge,
            partial_bonds: ts
                .partial_bonds
                .into_iter()
                .map(|(a, b)| [ObjectId(a), ObjectId(b)])
                .collect(),
        }
    }
}

#[derive(Debug, Serialize)]
pub(super) struct ReactionJson {
    arrow: ObjectId,
    #[serde(skip_serializing_if = "Option::is_none")]
    transition_state: Option<TransitionStateJson>,
    reactants: Vec<SpeciesJson>,
    products: Vec<SpeciesJson>,
    agents: Vec<SpeciesJson>,
    annotations: Vec<ObjectId>,
    conditions: Vec<String>,
    stoichiometry: Option<String>,
    balance: Option<Balance>,
    source: Source,
    ts_eligible: Option<bool>,
    ts_reason: Option<String>,
    errors: Vec<String>,
}

pub(super) struct Step {
    reaction: Reaction,
    transition_state: Option<DrawnTransitionState>,
    resolution_error: Option<&'static str>,
    source: Source,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
enum Source {
    Assigned,
    Inferred,
}

/// Keep stored links and add steps for ordinary arrows that have no links yet.
pub(super) fn steps(doc: &Document, selected: Option<&HashSet<u64>>) -> Vec<Step> {
    let has = |id: &u64| selected.is_none_or(|ids| ids.contains(id));
    // A failed resolution may depend on a bracket, second arrow or species
    // outside a selection. Only a complete inspection can report that error.
    let complete = selected.is_none_or(|ids| doc.object_ids().all(|id| ids.contains(&id)));
    let all = |r: &Reaction| {
        selected.is_none()
            || (r.ids().iter().all(has)
                && reactions::condition_annotations(doc, r).all(|text| has(&text.id)))
    };
    let previews = reactions::Previews::new(doc);
    let explicit: HashSet<_> = doc.reactions.iter().map(|r| r.arrow).collect();
    let cycled = crate::cycles::part_ids(doc);
    let inferred = doc
        .arrows
        .iter()
        .filter(|a| has(&a.id) && !explicit.contains(&a.id) && !cycled.contains(&a.id))
        .map(|a| a.id);
    // Both arrows of A → [TS]‡ → B refer to the same step. Keep the drawn
    // links for the object count, but list the outer reaction just once.
    let mut seen = HashSet::new();
    doc.reactions
        .iter()
        .map(|r| r.arrow)
        .chain(inferred)
        .filter_map(|id| {
            let (reaction, transition_state, resolution_error) = match previews.resolve(id) {
                Ok(step) => (step.reaction, step.transition_state, None),
                Err(error) if complete => (previews.raw(id).ok()?, None, Some(error)),
                Err(_) => return None,
            };
            if !seen.insert(reaction.arrow) || !all(&reaction) {
                return None;
            }
            if let Some(ts) = &transition_state
                && !(has(&ts.outgoing) && has(&ts.bracket) && ts.atoms.iter().all(has))
            {
                return None;
            }
            let assigned = explicit.contains(&reaction.arrow)
                && transition_state
                    .as_ref()
                    .is_none_or(|ts| explicit.contains(&ts.outgoing));
            Some(Step {
                reaction,
                transition_state,
                resolution_error,
                source: if assigned {
                    Source::Assigned
                } else {
                    Source::Inferred
                },
            })
        })
        .collect()
}

impl Step {
    pub(super) fn inspect(self, doc: &Document, candidate: &mut Option<Document>) -> ReactionJson {
        let Self {
            reaction,
            source,
            transition_state,
            resolution_error,
        } = self;
        let conditions = reactions::condition_text(doc, &reaction)
            .map(str::trim)
            .filter(|text| !text.is_empty() && *text != "+")
            .map(|text| text.chars().take(MAX_TEXT_CHARS).collect())
            .collect();
        let raw = |role| {
            reaction
                .participants(role)
                .iter()
                .map(SpeciesJson::from)
                .collect()
        };
        let agents = match review::side(doc, &reaction, Role::Agent) {
            Ok(inputs) => inputs.iter().map(SpeciesJson::from).collect(),
            Err(_) => raw(Role::Agent),
        };
        let mut report = ReactionJson {
            arrow: ObjectId(reaction.arrow),
            transition_state: transition_state.map(Into::into),
            reactants: raw(Role::Reactant),
            products: raw(Role::Product),
            agents,
            annotations: object_ids(&reaction.annotations),
            conditions,
            stoichiometry: None,
            balance: None,
            source,
            ts_eligible: None,
            ts_reason: None,
            errors: Vec::new(),
        };
        let inputs = if let Some(error) = resolution_error {
            Err(error.into())
        } else if reaction.ready() {
            review::inputs(doc, &reaction)
        } else {
            Err("Assign reactants and products first".into())
        };
        let (inputs, (reactants, products)) = match inputs {
            Ok(inputs) => inputs,
            Err(error) => {
                report.ts_reason = Some(error.clone());
                report.errors.push(error);
                return report;
            }
        };
        report.stoichiometry = Some(format!("{reactants}→{products}"));
        report.reactants = inputs
            .iter()
            .take(reactants)
            .map(SpeciesJson::from)
            .collect();
        report.products = inputs
            .iter()
            .skip(reactants)
            .map(SpeciesJson::from)
            .collect();
        let (atoms, charge) =
            review::difference(inputs.iter().map(|item| (&item.counts, &item.species)));
        report.balance = Some(Balance {
            balanced: atoms.is_empty() && charge == 0,
            mass_balanced: atoms.is_empty(),
            charge_balanced: charge == 0,
        });
        if let Some(error) = review::imbalance(atoms, charge) {
            report.errors.push(error);
        } else {
            for (i, item) in inputs.iter().enumerate() {
                if let Err(error) = review::check_electrons(&item.counts, &item.species) {
                    let index = if item.species.product {
                        i - reactants
                    } else {
                        i
                    };
                    report
                        .errors
                        .push(format!("{} · {error}", item.label(index)));
                }
            }
        }
        report.ts_reason = report.errors.first().cloned().or_else(|| {
            if report.transition_state.is_some() {
                return match review::with_roles(doc, reaction.arrow) {
                    Ok(projected) => {
                        ts_preflight(&projected, reaction.arrow, &inputs, (reactants, products))
                            .err()
                    }
                    Err(error) => Some(error.into()),
                };
            }
            let source = if matches!(source, Source::Inferred)
                && matches!((reactants, products), (1 | 2, 1 | 2))
            {
                let inferred = candidate.get_or_insert_with(|| doc.clone());
                inferred.reactions.push(reaction.clone());
                inferred
            } else {
                doc
            };
            ts_preflight(source, reaction.arrow, &inputs, (reactants, products)).err()
        });
        report.ts_eligible = Some(report.ts_reason.is_none());
        report
    }
}

fn ts_preflight(
    doc: &Document,
    arrow: u64,
    inputs: &[Input],
    shape: (usize, usize),
) -> Result<(), String> {
    let added_hydrogen = inputs
        .iter()
        .find(|item| item.species.atoms.is_empty())
        .map(|item| item.species.coefficient);
    let plan = if !matches!(shape, (1 | 2, 1 | 2)) {
        Err(TsPlanError::Shape {
            reactants: shape.0,
            products: shape.1,
        })
    } else {
        review::plan(doc, arrow, added_hydrogen, shape)
    };
    let inventory = inputs.iter().map(|input| (&input.counts, &input.species));
    if let Some(note) = review::barrier_note(doc, inventory, &plan) {
        return Err(note.into());
    }
    let plan = plan.map_err(|error| match error {
        TsPlanError::Shape { .. } => review::SHAPE_NOTE.into(),
        TsPlanError::NoChange => review::NO_CHANGE_NOTE.into(),
        error @ (TsPlanError::Unmapped { .. }
        | TsPlanError::UnmappedHydrogen
        | TsPlanError::UnmappedIsotopeHydrogen) => {
            format!("{error} The app can propose an atom map for review.")
        }
        other => other.to_string(),
    })?;
    review::path_images(review::DEFAULT_PATH_POINTS)?;
    let species: Vec<_> = inputs.iter().map(|input| input.species.clone()).collect();
    review::ts_state(&species, plan.start)?;
    review::check_joined(&plan, &species)?;
    if let Some(note) = crate::reactions::ts_plan::pin_transfers(doc, arrow, &plan, &[])
        .ok()
        .and_then(|transfers| transfers.ambiguous)
        .map(review::hydrogen_note)
    {
        return Err(note.into());
    }
    Ok(())
}
