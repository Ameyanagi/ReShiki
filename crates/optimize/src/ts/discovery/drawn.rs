//! Reorder a normalized drawn minimum into the atom order of an IRC end.
//! Pair distances prune permutations, including symmetric hydrogens. Only
//! the ordinary mapped graph, energy and proper rigid fit can accept one.
use super::{DrawnReference, Minimum, identity_tolerance, same_minimum};
use crate::KCAL_PER_HARTREE;

pub(super) fn matched(
    numbers: &[u8],
    observed: &Minimum,
    reference: &DrawnReference,
) -> Option<Minimum> {
    let drawn = &reference.minimum;
    if (observed.energy - drawn.energy).abs() * KCAL_PER_HARTREE > 0.1
        || (!reference.isotopes.is_empty() && reference.isotopes.len() != numbers.len())
    {
        return None;
    }
    if same_minimum(numbers, observed, drawn) {
        return Some(drawn.clone());
    }
    let isotope = |i| reference.isotopes.get(i).copied().unwrap_or(0);
    let classes: Vec<Vec<usize>> = numbers
        .iter()
        .enumerate()
        .map(|(i, z)| {
            numbers
                .iter()
                .enumerate()
                .filter_map(|(j, other)| (z == other && isotope(i) == isotope(j)).then_some(j))
                .collect()
        })
        .collect();
    let mut order: Vec<_> = (0..numbers.len()).collect();
    order.sort_by_key(|&i| classes[i].len());
    let xyz = |positions: &[f64], i: usize, j: usize| {
        (0..3)
            .map(|k| (positions[3 * i + k] - positions[3 * j + k]).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    // Each fitted atom lies within sqrt(N) times the accepted RMSD. Thus a
    // pair-distance difference greater than this bound rules out a strict fit.
    let tolerance = 2. * (numbers.len() as f64).sqrt() * identity_tolerance();
    let mut used = vec![false; numbers.len()];
    let mut mapping = vec![0; numbers.len()];
    let mut choices = vec![0; numbers.len()];
    let mut depth = 0;
    // Bound CPU for highly symmetric structures. An exhausted mapping is never a match.
    for _ in 0..200_000 {
        let atom = order[depth];
        let Some(&other) = classes[atom].get(choices[depth]) else {
            choices[depth] = 0;
            depth = depth.checked_sub(1)?;
            used[mapping[order[depth]]] = false;
            continue;
        };
        choices[depth] += 1;
        if used[other]
            || order[..depth].iter().any(|&previous| {
                (xyz(&observed.positions, atom, previous)
                    - xyz(&drawn.positions, other, mapping[previous]))
                .abs()
                    > tolerance
            })
        {
            continue;
        }
        mapping[atom] = other;
        if depth + 1 == order.len() {
            let candidate = Minimum {
                positions: mapping
                    .iter()
                    .flat_map(|&j| drawn.positions[3 * j..3 * j + 3].iter().copied())
                    .collect(),
                energy: drawn.energy,
            };
            if same_minimum(numbers, observed, &candidate) {
                return Some(candidate);
            }
        } else {
            used[other] = true;
            depth += 1;
        }
    }
    None
}
