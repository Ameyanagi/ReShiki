//! Resolve the current drawing sources of saved energy profiles.

use super::{plan::Plan, reaction_key, source_key};
use crate::document::Document;
use crate::graphics::EnergyProfile;
use crate::reactions::{self, Reaction, Role};
use crate::xtb_data::arrow::{arrow_has_resting_state, scheme_preview};
use std::collections::BTreeSet;

impl Plan {
    pub fn follows(&self, doc: &Document, figure: &EnergyProfile) -> bool {
        self.can_follow(figure)
            && source_reactions(doc, figure).is_some_and(|steps| self.follows_steps(&steps))
    }

    pub fn can_follow(&self, figure: &EnergyProfile) -> bool {
        if let Some(cycle) = self.cycle {
            return figure.linked && figure.source == Some(cycle) && !figure.cycle_steps.is_empty();
        }
        figure.linked
            && figure.cycle_steps.is_empty()
            && (self.arrows.len() > 1 || figure.steps.len() > 1 || self.reference.is_some())
            && figure.source == self.arrows.first().copied()
    }

    pub fn follows_steps(&self, steps: &[Reaction]) -> bool {
        if self.cycle.is_some() {
            return true;
        }
        let mut arrows: Vec<_> = steps.iter().map(|step| step.arrow).collect();
        arrows.dedup();
        arrows == self.arrows
    }
}

/// Resolve every authored step before treating a linked figure as current.
/// Version 43 figures may carry only a chemistry key for a later step.
pub fn source_reactions(doc: &Document, profile: &EnergyProfile) -> Option<Vec<Reaction>> {
    let cycle = linked_cycle(doc, profile);
    let reactions = source_reaction_prefix_from(doc, profile, cycle.as_ref());
    matches_sources(doc, profile, cycle.as_ref(), &reactions).then_some(reactions)
}

fn linked_cycle(doc: &Document, profile: &EnergyProfile) -> Option<Document> {
    if profile.cycle_steps.is_empty() {
        return None;
    }
    crate::cycles::steps::calculation_reactions(doc, profile.source?)
        .ok()
        .map(|(drawing, _)| drawing)
}

#[doc(hidden)]
pub fn matches_sources(
    doc: &Document,
    profile: &EnergyProfile,
    cycle: Option<&Document>,
    reactions: &[Reaction],
) -> bool {
    if reactions.is_empty() || reactions.len() != profile.steps.len() {
        return false;
    }
    let drawing = cycle.unwrap_or(doc);
    let cycle_id = cycle.and(profile.source);
    Plan::resting_fingerprint(drawing, reactions, cycle_id) == profile.resting_source_key
}

/// A stale later step may still leave earlier, independently verified scheme
/// highlights available. Refreshes require the complete sequence above.
pub fn source_reaction_prefix(doc: &Document, profile: &EnergyProfile) -> Vec<Reaction> {
    let cycle = linked_cycle(doc, profile);
    source_reaction_prefix_from(doc, profile, cycle.as_ref())
}

#[doc(hidden)]
pub fn source_reaction_prefix_from(
    doc: &Document,
    profile: &EnergyProfile,
    cycle: Option<&Document>,
) -> Vec<Reaction> {
    if profile.steps.is_empty() {
        return vec![];
    }
    let matches = |drawing: &Document, reaction: &Reaction, key: &str| {
        source_key(drawing, reaction) == key
            || (profile.resting_source_key.is_none()
                && reaction_key(drawing, reaction, true) == key)
    };
    if !profile.cycle_steps.is_empty() {
        let Some(drawing) = cycle else {
            return vec![];
        };
        if profile.cycle_steps.last().copied() != drawing.reactions.len().checked_sub(1) {
            return vec![];
        }
        return profile
            .steps
            .iter()
            .zip(&profile.cycle_steps)
            .enumerate()
            .map_while(|(index, (step, &source_step))| {
                let reaction = drawing.reactions.get(source_step)?;
                let key = if index == 0 {
                    &profile.source_key
                } else {
                    step.source_key.as_ref()?
                };
                matches(drawing, reaction, key).then(|| reaction.clone())
            })
            .collect();
    }
    // Before format 44, inferred roles used reactions::preview even for a
    // scheme. Its end-side inference can include a molecule above the shaft
    // as a reactant/product where the newer scheme preview calls it an agent.
    // Resolve against the roles that produced the saved key so playback also
    // highlights the saved participants until a rerun replaces the figure.
    let legacy = profile.steps.iter().all(|step| step.source.is_none());
    let preview = |id, key: &str| {
        let same = |reaction: &Reaction| matches(doc, reaction, key);
        let scheme = || scheme_preview(doc, id).ok().filter(same);
        let ordinary = || reactions::preview(doc, id).ok().filter(same);
        if profile.steps.len() > 1
            || profile.reference.is_some()
            || profile.resting_source_key.is_some()
            || arrow_has_resting_state(doc, id)
        {
            let current = scheme();
            if current.is_some() || !legacy {
                return current;
            }
            ordinary()
        } else {
            // A one-step scheme and a single-arrow search have the same
            // shape. The saved key distinguishes their inference rules.
            ordinary().or_else(scheme)
        }
    };
    let Some(first) = profile
        .source
        .and_then(|id| preview(id, &profile.source_key))
    else {
        return vec![];
    };
    let first_arrow = first.arrow;
    let mut reactions = vec![first];
    let mut visited = BTreeSet::from([first_arrow]);
    for step in profile.steps.iter().skip(1) {
        let Some(key) = step.source_key.as_deref() else {
            break;
        };
        if let Some(id) = step.source {
            let Some(reaction) = preview(id, key) else {
                break;
            };
            if !visited.insert(id) && reactions.last().is_some_and(|last| last.arrow != id) {
                break;
            }
            reactions.push(reaction);
            continue;
        }
        // Older figures have no arrow ID. Resolve only an unambiguous match.
        let candidates: Vec<_> = doc
            .arrows
            .iter()
            .filter(|arrow| !visited.contains(&arrow.id))
            .filter_map(|arrow| preview(arrow.id, key))
            .collect();
        let side = |reaction: &Reaction, role| {
            reaction
                .participants(role)
                .iter()
                .flat_map(|part| part.atoms.iter().copied())
                .collect::<BTreeSet<_>>()
        };
        let Some(current) = reactions.last() else {
            break;
        };
        let products = side(current, Role::Product);
        let connected: Vec<_> = candidates
            .iter()
            .filter(|candidate| !side(candidate, Role::Reactant).is_disjoint(&products))
            .collect();
        let next = match (connected.as_slice(), candidates.as_slice()) {
            ([reaction], _) => (*reaction).clone(),
            ([], [reaction]) => reaction.clone(),
            _ => break,
        };
        visited.insert(next.arrow);
        reactions.push(next);
    }
    reactions
}
