//! Recognition of a single six-electron redistribution in a complete atom map.
use super::{Atom, BondClass, Graph, Score, edge};
mod aromatic;
use aromatic::Form;
pub(super) use aromatic::{System, needs_review, systems};
use std::collections::HashMap;

pub(super) fn possible(source: &Graph, target: &Graph, pairs: usize) -> bool {
    // Count all aromatic sigma bonds plus the number of doubles in one
    // valence-valid assignment. The latter is invariant across resonance forms.
    let order_sum = |graph: &Graph| -> Option<u32> {
        let sigma_and_fixed = graph
            .edges
            .values()
            .map(|b| if b.order == 4 { 1 } else { u32::from(b.order) })
            .sum::<u32>();
        graph
            .aromatic
            .iter()
            .try_fold(sigma_and_fixed, |sum, system| {
                Some(sum + system.double_count()?)
            })
    };
    let has_two_pi_bonds = |graph: &Graph| {
        graph
            .edges
            .values()
            .filter(|bond| matches!(bond.order, 2..=4))
            .nth(1)
            .is_some()
    };
    pairs >= 5
        && pairs == source.atoms.len()
        && pairs == target.atoms.len()
        && (has_two_pi_bonds(source) || has_two_pi_bonds(target))
        && order_sum(source)
            .zip(order_sum(target))
            .is_none_or(|(a, b)| a == b)
}

/// Return the number of sigma edits if this correspondence could give an
/// alternating cycle, even before its aromatic bond orders are known.
fn eligible_sigma_edits(
    source: &Graph,
    target: &Graph,
    map: &HashMap<usize, usize>,
    score: &Score,
) -> Option<usize> {
    let sigma = source.edges.len() + target.edges.len() - 2 * score.adjacency as usize;
    if sigma > 6 || (sigma == 0 && score.property_delta < 2) {
        return None;
    }
    // A Kekulé assignment or an H transfer can change bond orders, but
    // neither can account for a change in formal charge or radical count.
    if score.property_delta != 0
        && !map.iter().all(|(&a, &b)| {
            source
                .atoms
                .get(a)
                .zip(target.atoms.get(b))
                .is_some_and(|(l, r)| l.charge == r.charge && l.radical == r.radical)
        })
    {
        return None;
    }
    Some(sigma)
}

/// Prefer a candidate when *all* edits are three unit bond-order
/// losses alternating with three unit gains around one ring. A sigma bond
/// must form or break, and at least two of the three electron pairs must
/// come from π bonds or end up in π bonds. This excludes proton-assisted
/// substitutions where a single carbonyl switches oxygens. A transferring
/// undrawn H can close the ring in exactly the same way as a drawn H.
/// This recognizes [3,3], [4+2], ene, [1,5]-H and 6π electrocyclic changes
/// and some polar reactions from their topology. A [1,3] shift has four centers.
/// Atom, charge and radical balance must hold throughout the mapped reaction.
pub(super) fn matches(
    source: &Graph,
    target: &Graph,
    map: &HashMap<usize, usize>,
    inverse: &HashMap<usize, usize>,
    score: &Score,
    extra_work: &mut u64,
) -> bool {
    let adjacent = score.adjacency as usize;
    let Some(sigma) = eligible_sigma_edits(source, target, map, score) else {
        return false;
    };
    let reordered = adjacent - score.unchanged_bonds as usize;
    if reordered >= 2
        && matches!(sigma + reordered, 4 | 6)
        && alternating(source, target, map, inverse, Form::PLAIN, Form::PLAIN)
    {
        return true;
    }
    aromatic::matches(
        source,
        target,
        map,
        inverse,
        sigma,
        score.property_delta,
        extra_work,
    )
}

fn alternating(
    source: &Graph,
    target: &Graph,
    map: &HashMap<usize, usize>,
    inverse: &HashMap<usize, usize>,
    left_form: Form<'_>,
    right_form: Form<'_>,
) -> bool {
    let (mut gains, mut losses) = (Vec::with_capacity(6), Vec::with_capacity(6));
    let (mut pi_gains, mut pi_losses) = (0, 0);
    for (&(a, b), left) in &source.edges {
        let Some((&x, &y)) = map.get(&a).zip(map.get(&b)) else {
            return false;
        };
        let right = target.edges.get(&edge(x, y));
        let order = right_form.order(edge(x, y), right);
        let old_order = left_form.order((a, b), Some(left));
        if old_order == order {
            if left.donor.and_then(|d| map.get(&d).copied()) != right.and_then(|bond| bond.donor) {
                return false;
            }
            continue;
        }
        if old_order.max(order) > 3 || old_order.abs_diff(order) != 1 {
            return false;
        }
        if old_order < order {
            pi_gains += usize::from(old_order != 0);
            gains.extend([a, b]);
        } else {
            pi_losses += usize::from(order != 0);
            losses.extend([a, b]);
        }
    }
    if pi_gains.max(pi_losses) < 2 {
        return false;
    }
    for (&(x, y), right) in &target.edges {
        let Some((&a, &b)) = inverse.get(&x).zip(inverse.get(&y)) else {
            return false;
        };
        let pair = edge(a, b);
        if !source.edges.contains_key(&pair) {
            // Reversing rearomatization may restore a drawn H bond in the
            // left form or remove one from the right form.
            match (
                left_form.order(pair, None),
                right_form.order((x, y), Some(right)),
            ) {
                (0, 1) => gains.extend([a, b]),
                (0, 0) | (1, 1) => (),
                _ => return false,
            }
        }
    }
    let hydrogen = source.atoms.len(); // unique vertex for the migrating undrawn H
    for (&a, &b) in map {
        let Some((left, right)) = source.atoms.get(a).zip(target.atoms.get(b)) else {
            return false;
        };
        match right_form.hydrogens(b, right) - left_form.hydrogens(a, left) {
            0 => (),
            1 => gains.extend([a, hydrogen]),
            -1 => losses.extend([a, hydrogen]),
            _ => return false,
        }
    }
    // Every vertex gains once and loses once. Two disjoint alternating
    // cycles in a simple graph would require at least eight edges.
    if gains.len() != 6 || losses.len() != 6 {
        return false;
    }
    gains.sort_unstable();
    losses.sort_unstable();
    gains == losses
        && gains
            .windows(2)
            .all(|pair| matches!(pair, [a, b] if a != b))
}
