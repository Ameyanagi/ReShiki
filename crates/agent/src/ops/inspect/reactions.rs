//! Read-only reaction steps using the same perception and chemistry as reaction review.
use super::{MAX_TEXT_CHARS, object_ids};
use crate::{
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
    source: Source,
    ts_eligible: Option<bool>,
    ts_reason: Option<String>,
    errors: Vec<String>,
}

pub(super) struct Step {
    reaction: Reaction,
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
    let all = |r: &Reaction| {
        selected.is_none()
            || (r.ids().iter().all(has)
                && reactions::condition_annotations(doc, r).all(|text| has(&text.id)))
    };
    let previews = reactions::Previews::new(doc);
    let explicit: HashSet<_> = doc.reactions.iter().map(|r| r.arrow).collect();
    let mut steps: Vec<_> = doc
        .reactions
        .iter()
        .filter_map(|reaction| previews.preview(reaction.arrow).ok())
        .filter(&all)
        .map(|reaction| Step {
            reaction,
            source: Source::Assigned,
        })
        .collect();
    let cycled = crate::cycles::part_ids(doc);
    for arrow in doc
        .arrows
        .iter()
        .filter(|a| has(&a.id) && !explicit.contains(&a.id) && !cycled.contains(&a.id))
    {
        match previews.preview(arrow.id) {
            Ok(reaction) if all(&reaction) => steps.push(Step {
                reaction,
                source: Source::Inferred,
            }),
            _ => {}
        }
    }
    steps
}

impl Step {
    pub(super) fn inspect(self, doc: &Document, candidate: &mut Option<Document>) -> ReactionJson {
        let Self { reaction, source } = self;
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
            source,
            ts_eligible: None,
            ts_reason: None,
            errors: Vec::new(),
        };
        let inputs = if reaction.ready() {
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
