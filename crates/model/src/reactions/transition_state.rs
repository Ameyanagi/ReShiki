//! A drawn transition state connects two arrows but is never an energy minimum.
use super::{EndSides, Participant, Previews, Reaction, Role, molecules, review};
use crate::{
    document::{Bond, Document},
    graphics::{BracketSides, GraphicKind},
};
use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
};

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedStep {
    /// Both arrows select this step, identified by its incoming arrow.
    pub reaction: Reaction,
    pub transition_state: Option<DrawnTransitionState>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrawnTransitionState {
    pub bracket: u64,
    pub incoming: u64,
    pub outgoing: u64,
    pub atoms: Vec<u64>,
    pub charge: i32,
    pub formula: String,
    /// Connectivity hints, never bond orders for valence or a starting geometry.
    pub partial_bonds: Vec<(u64, u64)>,
}

/// Only a double dagger, optionally preceded or followed by an ionic charge, marks a TS.
/// The whole label is already raised by the bracket renderer.
pub fn transition_state_charge(text: &str) -> Option<Option<i32>> {
    let text = text.trim();
    let charge = text
        .strip_prefix('‡')
        .or_else(|| text.strip_suffix('‡'))?
        .trim();
    if charge.is_empty() {
        return Some(None);
    }
    let (end, last) = charge.char_indices().next_back()?;
    let sign = match last {
        '-' | '−' | '⁻' => -1,
        '+' | '⁺' => 1,
        _ => return None,
    };
    let digits = charge.get(..end)?;
    let mut magnitude = 0;
    for digit in digits.chars() {
        let value = digit.to_digit(10).or_else(|| {
            "⁰¹²³⁴⁵⁶⁷⁸⁹"
                .chars()
                .position(|c| c == digit)
                .map(|n| n as u32)
        })?;
        if magnitude == 0 && value == 0 {
            return None;
        }
        magnitude = magnitude * 10 + value as i32;
        if magnitude > crate::atom_text::MAX_ENTERED_CHARGE {
            return None;
        }
    }
    Some(Some(sign * magnitude.max(1)))
}

pub(super) fn partial(bond: &Bond) -> bool {
    bond.order == 7 || (bond.is_dative() && bond.base_display() == "dashed")
}

const AMBIGUOUS: &str =
    "A drawn transition state needs one bracket, one incoming arrow and one outgoing arrow.";
const COMPOSITION: &str = "The transition-state composition must match both reaction endpoints.";
const CHARGE: &str = "The transition-state charge must match both reaction endpoints.";

impl Previews<'_> {
    /// Resolve either arrow of an unambiguous A → [TS]‡ → B drawing.
    /// An unmatched bracket stays an endpoint for the existing review warning.
    pub fn resolve(&self, arrow: u64) -> Result<ResolvedStep, &'static str> {
        if let Some(step) = self.transitions().get(&arrow) {
            return step.clone();
        }
        Ok(ResolvedStep {
            reaction: self.raw(arrow)?,
            transition_state: None,
        })
    }

    /// Different arrow IDs share a search only when both resolve to the same step.
    pub fn same_step(&self, a: u64, b: u64) -> bool {
        a == b
            || matches!(
                (self.transitions().get(&a), self.transitions().get(&b)),
                (Some(Ok(left)), Some(Ok(right))) if left.reaction.arrow == right.reaction.arrow
            )
    }

    /// Keep ownership of either half when looking up a projected scheme step.
    pub(super) fn canonical_arrow(&self, arrow: u64) -> u64 {
        match self.transitions().get(&arrow) {
            Some(Ok(step)) => step.reaction.arrow,
            _ => arrow,
        }
    }

    /// Detached roles for the existing map and search code. The authored
    /// half-steps stay on the original document, including when a map is saved.
    pub(super) fn projection(&self, arrow: u64) -> Result<Option<(Document, u64)>, &'static str> {
        let Some(step) = self.transitions().get(&arrow) else {
            return Ok(None);
        };
        let step = step.as_ref().map_err(|&error| error)?;
        let Some(ts) = &step.transition_state else {
            return Ok(None);
        };
        let mut copy = self.doc.clone();
        copy.reactions
            .retain(|r| r.arrow != ts.incoming && r.arrow != ts.outgoing);
        copy.reactions.push(step.reaction.clone());
        Ok(Some((copy, step.reaction.arrow)))
    }

    fn transitions(&self) -> &HashMap<u64, Result<ResolvedStep, &'static str>> {
        self.transitions.get_or_init(|| self.find_transitions())
    }

    fn find_transitions(&self) -> HashMap<u64, Result<ResolvedStep, &'static str>> {
        let doc = self.doc;
        let mut result = HashMap::new();
        let steps = OnceCell::new();
        for graphic in &doc.graphics {
            let Some(bracket_charge) = graphic
                .superscript
                .as_deref()
                .and_then(transition_state_charge)
            else {
                continue;
            };
            if graphic.kind != GraphicKind::Brackets
                || graphic.sides != BracketSides::Both
                || doc
                    .generic
                    .repeats
                    .iter()
                    .any(|unit| unit.drawn_with(graphic.id))
            {
                continue;
            }
            let enclosed: HashSet<_> = doc
                .atoms
                .iter()
                .filter(|a| a.purpose.is_chemistry() && graphic.frame_contains(a.position))
                .map(|a| a.id)
                .collect();
            let partial_bonds: Vec<_> = doc
                .bonds
                .iter()
                .filter(|b| partial(b) && enclosed.contains(&b.a) && enclosed.contains(&b.b))
                .map(|b| (b.a, b.b))
                .collect();
            if partial_bonds.is_empty() && doc.reactions.len() < 2 {
                continue;
            }
            let Some(&first) = enclosed.iter().next() else {
                continue;
            };
            let parts = molecules(doc, &[first]);
            let [atoms] = parts.as_slice() else { continue };
            if atoms.len() != enclosed.len()
                || !atoms.iter().all(|id| enclosed.contains(id))
                || super::resting_state_role(doc, atoms)
            {
                continue;
            }
            let matches = |side: &[Participant]| {
                matches!(side, [item] if item.coefficient == 1 && item.atoms.len() == enclosed.len()
                        && item.atoms.iter().all(|id| enclosed.contains(id)))
            };
            let mut incoming = vec![];
            let mut outgoing = vec![];
            let steps = steps.get_or_init(|| {
                doc.arrows
                    .iter()
                    .filter_map(|a| {
                        let step = self.raw(a.id).ok()?;
                        step.ready().then_some((a, step))
                    })
                    .collect::<Vec<_>>()
            });
            for (arrow, step) in steps {
                let left = matches(&step.products);
                let right = matches(&step.reactants);
                if !left && !right {
                    continue;
                }
                let Ok(axis) = EndSides::new(arrow) else {
                    continue;
                };
                let side = axis.role(
                    atoms
                        .iter()
                        .filter_map(|&id| doc.atom(id).map(|a| a.position)),
                );
                if left && side == Ok(Role::Product) {
                    incoming.push(step);
                }
                if right && side == Ok(Role::Reactant) {
                    outgoing.push(step);
                }
            }
            // Some drawings assign A → B to both arrows instead of saving
            // A → TS and TS → B. Use the layout only to locate the two
            // facing arrow ends. The saved roles can include off-row ions.
            if incoming.is_empty() && outgoing.is_empty() && doc.reactions.len() >= 2 {
                for (arrow, step) in steps {
                    if !doc.reactions.iter().any(|r| r.arrow == arrow.id) {
                        continue;
                    }
                    let assigned: HashSet<_> = Role::ALL
                        .into_iter()
                        .flat_map(|role| step.participants(role))
                        .flat_map(|p| p.atoms.iter().copied())
                        .collect();
                    if atoms.iter().any(|id| assigned.contains(id)) {
                        continue;
                    }
                    let Some((geometry, row)) = self.row(arrow, false) else {
                        continue;
                    };
                    // A recorded ion or reagent may sit over a shaft and
                    // extend into the bracket's side of an arrow.
                    let faces = |end: &[usize]| {
                        end.iter()
                            .filter_map(|&index| geometry.parts.get(index))
                            .filter(|part| !part.iter().all(|id| assigned.contains(id)))
                            .eq([atoms])
                    };
                    let [before, after] = &row.ends;
                    let (end, outer) = if faces(after) {
                        (&mut incoming, Role::Reactant)
                    } else if faces(before) {
                        (&mut outgoing, Role::Product)
                    } else {
                        continue;
                    };
                    let Ok(axis) = EndSides::new(arrow) else {
                        continue;
                    };
                    // One outer molecule establishes the direction. Other
                    // assigned species such as chloride can sit over the shaft.
                    if step.participants(outer).iter().any(|part| {
                        axis.role(
                            part.atoms
                                .iter()
                                .filter_map(|&id| doc.atom(id).map(|a| a.position)),
                        ) == Ok(outer)
                    }) {
                        end.push(step);
                    }
                }
                let ([left, others @ ..], [_, ..]) = (incoming.as_slice(), outgoing.as_slice())
                else {
                    continue;
                };
                let species =
                    |side: &[Participant]| side.iter().map(species_key).collect::<HashSet<_>>();
                let reactants = species(&left.reactants);
                let products = species(&left.products);
                if others.iter().chain(&outgoing).any(|step| {
                    species(&step.reactants) != reactants || species(&step.products) != products
                }) {
                    continue;
                }
            } else if partial_bonds.is_empty() || incoming.is_empty() || outgoing.is_empty() {
                continue;
            }
            let resolved = match (incoming.as_slice(), outgoing.as_slice()) {
                ([left], [right]) => join(
                    self,
                    left,
                    right,
                    graphic.id,
                    bracket_charge,
                    atoms,
                    partial_bonds,
                ),
                _ => Err(AMBIGUOUS),
            };
            for step in incoming.into_iter().chain(outgoing) {
                result
                    .entry(step.arrow)
                    .and_modify(|old| *old = Err(AMBIGUOUS))
                    .or_insert_with(|| resolved.clone());
            }
        }
        result
    }
}

fn species_key(item: &Participant) -> (Vec<u64>, u16) {
    let mut ids = item.atoms.clone();
    ids.sort_unstable();
    (ids, item.coefficient)
}

fn join(
    previews: &Previews<'_>,
    incoming: &Reaction,
    outgoing: &Reaction,
    bracket: u64,
    bracket_charge: Option<i32>,
    atoms: &[u64],
    partial_bonds: Vec<(u64, u64)>,
) -> Result<ResolvedStep, &'static str> {
    let doc = previews.doc;
    let mut reaction = incoming.clone();
    reaction.products.clone_from(&outgoing.products);
    let mut agents: HashSet<_> = reaction.agents.iter().map(species_key).collect();
    for agent in &outgoing.agents {
        if agents.insert(species_key(agent)) {
            reaction.agents.push(agent.clone());
        }
    }
    for &id in &outgoing.annotations {
        if !reaction.annotations.contains(&id) {
            reaction.annotations.push(id);
        }
    }
    let mut seen = HashSet::new();
    if Role::ALL
        .into_iter()
        .flat_map(|role| reaction.participants(role))
        .flat_map(|p| p.atoms.iter().copied())
        .any(|id| !seen.insert(id))
    {
        return Err("The two arrows give the same molecule conflicting reaction roles.");
    }

    // Use ordinary chemistry only on the two minima. Their balanced inventory
    // supplies any implicit H left unspecified on the partial-bond drawing.
    let inventory = |step: &Reaction| {
        let (inputs, _) = review::inputs(doc, step).map_err(
            |_| "Check the starting materials and products outside the transition-state bracket.",
        )?;
        let species = inputs.iter().map(|i| (&i.counts, &i.species));
        Ok::<_, &'static str>((
            review::difference(species.clone()),
            review::difference(species.filter(|(_, item)| item.product)),
        ))
    };
    let (mut balance, (counts, endpoint_charge)) = inventory(&reaction)?;
    // A nucleophile may sit above the row, linked to the substrate only
    // by electron flow. Require attached ends and a deficit on the inferred
    // reactant side. Never second-guess assigned roles or a balanced row.
    if balance.0.values().any(|&count| count > 0)
        && !doc.reactions.iter().any(|r| r.arrow == incoming.arrow)
    {
        use crate::arrows::Preset;
        // A molecule above the incoming shaft may have been inferred as
        // an agent. Keep every role on the other arrow intact.
        seen.clear();
        seen.extend(
            incoming
                .reactants
                .iter()
                .chain(&outgoing.products)
                .chain(&outgoing.agents)
                .flat_map(|p| p.atoms.iter().copied()),
        );
        let mut linked = HashSet::new();
        for arrow in &doc.arrows {
            if !arrow.purpose.is_chemistry()
                || !matches!(
                    Preset::from_kind(&arrow.kind),
                    Preset::Curved | Preset::Fishhook
                )
            {
                continue;
            }
            let (Some(from), Some(to)) = (&arrow.start_anchor, &arrow.end_anchor) else {
                continue;
            };
            let ends = || from.target.atoms().chain(to.target.atoms());
            if ends().any(|id| incoming.reactants.iter().any(|p| p.atoms.contains(&id))) {
                linked.extend(ends().filter(|id| !seen.contains(id) && !atoms.contains(id)));
            }
        }
        for part in &previews.geometry().parts {
            if !part.iter().any(|id| linked.contains(id)) || super::resting_state_role(doc, part) {
                continue;
            }
            reaction.agents.retain(|agent| agent.atoms != *part);
            reaction.reactants.push(Participant {
                atoms: part.clone(),
                coefficient: 1,
            });
        }
        if reaction.reactants.len() > incoming.reactants.len() {
            balance = inventory(&reaction)?.0;
        }
    }
    let (difference, charge_difference) = balance;
    if !difference.is_empty() {
        return Err(COMPOSITION);
    }
    let mut drawn = review::Counts::new();
    let mut formal = 0;
    let mut implicit = false;
    for &id in atoms {
        let atom = doc.atom(id).ok_or(COMPOSITION)?;
        let number = crate::chemistry::ELEMENTS
            .iter()
            .position(|e| e.symbol == atom.element)
            .ok_or(COMPOSITION)?;
        *drawn
            .entry((
                number as u8,
                u16::try_from(atom.isotope).map_err(|_| COMPOSITION)?,
            ))
            .or_default() += 1;
        if atom.explicit_h > 0 {
            *drawn.entry((1, 0)).or_default() += i64::from(atom.explicit_h);
        }
        implicit |= !atom.no_implicit && atom.element != "H";
        formal += atom.charge;
    }
    if implicit
        && let Some(&h) = counts.get(&(1, 0))
        && drawn.get(&(1, 0)).copied().unwrap_or(0) < h
    {
        drawn.insert((1, 0), h);
    }
    if drawn != counts {
        return Err(COMPOSITION);
    }
    let charge = bracket_charge.unwrap_or(formal);
    if formal != 0 && charge != formal {
        return Err("The transition-state bracket charge conflicts with its atom charges.");
    }
    if charge_difference != 0 || i64::from(charge) != endpoint_charge {
        return Err(CHARGE);
    }
    Ok(ResolvedStep {
        reaction,
        transition_state: Some(DrawnTransitionState {
            incoming: incoming.arrow,
            outgoing: outgoing.arrow,
            bracket,
            atoms: atoms.to_vec(),
            charge,
            formula: review::formula(&counts),
            partial_bonds,
        }),
    })
}

#[cfg(test)]
mod tests;
