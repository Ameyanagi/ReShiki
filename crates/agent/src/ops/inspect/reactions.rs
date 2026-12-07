//! Read-only reaction steps using the same perception and chemistry as reaction review.
use super::{MAX_TEXT_CHARS, object_ids};
use crate::{
    arrows::Preset,
    document::Document,
    ops::wire::ObjectId,
    reactions::{
        self, Participant, Reaction, Role,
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
pub(super) struct ReactionJson {
    arrow: ObjectId,
    reactants: Vec<SpeciesJson>,
    products: Vec<SpeciesJson>,
    agents: Vec<SpeciesJson>,
    annotations: Vec<ObjectId>,
    conditions: Vec<String>,
    stoichiometry: Option<String>,
    balance: Option<Balance>,
    ts_eligible: bool,
    ts_reason: Option<String>,
    errors: Vec<String>,
}

pub(super) struct Step {
    reaction: Reaction,
    error: Option<&'static str>,
}

/// Keep stored links and add steps for ordinary arrows that have no links yet.
pub(super) fn steps(doc: &Document, selected: Option<&HashSet<u64>>) -> Vec<Step> {
    let has = |id: &u64| selected.is_none_or(|ids| ids.contains(id));
    let all = |r: &Reaction| {
        selected.is_none()
            || (r.ids().iter().all(has)
                && reactions::condition_annotations(doc, r).all(|text| has(&text.id)))
    };
    let explicit: HashSet<_> = doc.reactions.iter().map(|r| r.arrow).collect();
    let mut steps: Vec<_> = doc
        .reactions
        .iter()
        .filter(|reaction| all(reaction))
        .map(|reaction| Step {
            reaction: reaction.clone(),
            error: None,
        })
        .collect();
    let cycled = crate::cycles::part_ids(doc);
    for arrow in doc.arrows.iter().filter(|a| {
        has(&a.id)
            && a.purpose.is_chemistry()
            && !explicit.contains(&a.id)
            && !cycled.contains(&a.id)
            && Preset::from_kind(&a.kind).reaction_role_refusal().is_none()
    }) {
        match reactions::preview(doc, arrow.id) {
            Ok(reaction) if all(&reaction) => steps.push(Step {
                reaction,
                error: None,
            }),
            Err(error) if selected.is_none() => steps.push(Step {
                reaction: Reaction::new(arrow.id),
                error: Some(error),
            }),
            _ => {}
        }
    }
    steps
}

impl Step {
    pub(super) fn inspect(self, doc: &Document) -> ReactionJson {
        let Self { reaction, error } = self;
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
            reactants: raw(Role::Reactant),
            products: raw(Role::Product),
            agents,
            annotations: object_ids(&reaction.annotations),
            conditions,
            stoichiometry: None,
            balance: None,
            ts_eligible: false,
            ts_reason: None,
            errors: Vec::new(),
        };
        let inputs = match error {
            Some(error) => Err(error.into()),
            None if !reaction.ready() => Err("Assign reactants and products first".into()),
            None => review::inputs(doc, &reaction),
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
        report.ts_reason = report
            .errors
            .first()
            .cloned()
            .or_else(|| ts_preflight(doc, &reaction, &inputs, (reactants, products)).err());
        report.ts_eligible = report.ts_reason.is_none();
        report
    }
}

fn ts_preflight(
    doc: &Document,
    reaction: &Reaction,
    inputs: &[Input],
    shape: (usize, usize),
) -> Result<(), String> {
    let added_hydrogen = inputs
        .iter()
        .find(|item| item.species.atoms.is_empty())
        .map(|item| item.species.coefficient);
    let plan = if !matches!(shape, (1, 1 | 2) | (2, 1)) {
        Err(TsPlanError::Shape {
            reactants: shape.0,
            products: shape.1,
        })
    } else {
        let candidate = if doc.reactions.iter().any(|r| r.arrow == reaction.arrow) {
            std::borrow::Cow::Borrowed(doc)
        } else {
            let mut candidate = doc.clone();
            candidate.reactions.push(reaction.clone());
            std::borrow::Cow::Owned(candidate)
        };
        review::plan(&candidate, reaction.arrow, added_hydrogen, shape)
    };
    let inventory = inputs.iter().map(|input| (&input.counts, &input.species));
    if let Some(note) = review::barrier_note(doc, inventory, &plan) {
        return Err(note.into());
    }
    let plan = plan.map_err(|error| match error {
        TsPlanError::Shape { .. } => review::SHAPE_NOTE.into(),
        TsPlanError::NoChange => review::NO_CHANGE_NOTE.into(),
        other => other.to_string(),
    })?;
    let species: Vec<_> = inputs.iter().map(|input| input.species.clone()).collect();
    review::ts_state(&species, plan.start).map(|_| ())
}
