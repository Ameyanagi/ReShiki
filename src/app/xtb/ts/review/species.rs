//! Chemical composition and electronic settings from the species drawings.
use super::super::scheme::plan::addition_note;
use reshiki::document::Document;
use reshiki::reactions::review::HYDROGEN;
#[cfg(test)]
pub(super) use reshiki::reactions::review::hydrogen_conditions;
pub(super) use reshiki::reactions::review::species::{added_hydrogen, validate};
#[cfg(test)]
pub(super) use reshiki::reactions::review::species::{barrier_note, inputs, review_plan, shape};
use reshiki::reactions::review::{condition_parts, counts, hydrogen_token};
use reshiki::reactions::{self, Reaction};
use std::collections::HashSet;

pub(in crate::app::xtb::ts) use reshiki::xtb_data::species::{Counts, formula, prepared_counts};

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

pub(in crate::app::xtb::ts) use reshiki::reactions::review::{
    CATALYST_NOTE, ELEMENTARY_STEPS_NOTE,
};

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
