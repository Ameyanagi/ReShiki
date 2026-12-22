use super::*;
use crate::{arrow_labels, arrows::Preset, reactions::Role};
use serde::Deserialize;

/// Read a native file with the editor's version checks and validation.
pub fn read_rsk(bytes: &[u8]) -> Result<Notebook, String> {
    let doc = Document::from_native_file(bytes)?;
    // Native deserialization supplies one for omitted coefficients. Inspect
    // only the role lists to retain that distinction in older input files.
    #[derive(Deserialize)]
    struct File {
        #[serde(default)]
        reactions: Vec<Recorded>,
    }
    #[derive(Deserialize)]
    struct Recorded {
        arrow: u64,
        #[serde(default)]
        reactants: Vec<Term>,
        #[serde(default)]
        products: Vec<Term>,
        #[serde(default)]
        agents: Vec<Term>,
    }
    #[derive(Deserialize)]
    struct Term {
        atoms: Vec<u64>,
        coefficient: Option<u16>,
    }
    let file: File = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut defaults = HashSet::new();
    for step in file.reactions {
        for term in step
            .reactants
            .into_iter()
            .chain(step.products)
            .chain(step.agents)
        {
            if term.coefficient.is_none() {
                defaults.extend(term.atoms.into_iter().map(|id| (step.arrow, id)));
            }
        }
    }
    Ok(recorded(&doc, &defaults))
}

/// Extract recorded roles from an editor snapshot. The native model stores a
/// coefficient for every participant. Use [read_rsk] for original file omissions.
pub fn extract(doc: &Document) -> Notebook {
    recorded(doc, &HashSet::new())
}

fn object(id: u64) -> Source {
    Source {
        page_id: None,
        object_id: Some(id),
        drawing_ids: vec![id],
        resolution: Resolution::Resolved,
    }
}

fn recorded(doc: &Document, defaults: &HashSet<(u64, u64)>) -> Notebook {
    let labels: HashMap<_, _> = doc.annotations.iter().map(|a| (a.id, &a.text)).collect();
    let assigned: HashSet<_> = doc.reactions.iter().map(|r| r.arrow).collect();
    let unassigned_arrows = doc
        .arrows
        .iter()
        .filter(|a| {
            a.purpose.is_chemistry()
                && !assigned.contains(&a.id)
                && Preset::from_kind(&a.kind).reaction_role_refusal().is_none()
        })
        .map(|a| object(a.id))
        .collect();
    let mut steps = Vec::with_capacity(doc.reactions.len());
    for reaction in &doc.reactions {
        let mut step = Step::new(reaction.arrow);
        step.arrows.push(object(reaction.arrow));
        if let Some(reason) = doc
            .arrows
            .iter()
            .find(|a| a.id == reaction.arrow)
            .and_then(|a| Preset::from_kind(&a.kind).reaction_role_refusal())
        {
            step.problem("arrows[0]", reason);
        }
        for (role, field) in [
            (Role::Reactant, "reactants"),
            (Role::Product, "products"),
            (Role::Agent, "agents"),
        ] {
            for (index, term) in reaction.participants(role).iter().enumerate() {
                let mut ids = term.atoms.clone();
                ids.sort_unstable();
                let smiles = match smiles(doc, &ids) {
                    Ok(value) => Some(value),
                    Err(reason) => {
                        step.problem(format!("{field}[{index}].smiles"), reason);
                        None
                    }
                };
                let coefficient = if ids
                    .first()
                    .is_some_and(|id| defaults.contains(&(reaction.arrow, *id)))
                {
                    Coefficient::Defaulted(term.coefficient)
                } else {
                    Coefficient::Recorded(term.coefficient)
                };
                let participant = Participant {
                    source: Source {
                        page_id: None,
                        object_id: None,
                        drawing_ids: ids,
                        resolution: Resolution::Resolved,
                    },
                    smiles,
                    text: None,
                    coefficient,
                };
                match role {
                    Role::Reactant => step.reactants.push(participant),
                    Role::Product => step.products.push(participant),
                    Role::Agent => step.agents.push(participant),
                }
            }
        }
        // Reaction.annotations also contains ordinary captions and legends.
        // Only arrow labels record an explicit condition and its side.
        for label in arrow_labels::of(doc, reaction.arrow) {
            let mut source = object(label.annotation);
            let text = labels.get(&label.annotation).copied().cloned();
            if text.is_none() {
                source.resolution = Resolution::Missing;
                source.drawing_ids.clear();
                step.problem(
                    format!("conditions[{}].text", step.conditions.len()),
                    format!("Arrow label {} is missing.", label.annotation),
                );
            }
            step.conditions.push(Condition {
                source,
                member_id: None,
                side: label.side,
                text,
                smiles: None,
            });
        }
        steps.push(step);
    }
    finish(Format::Rsk, steps, unassigned_arrows)
}
