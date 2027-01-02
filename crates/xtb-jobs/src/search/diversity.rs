//! Diversity within one fixed atom list. These descriptors guide sampling only.
//! Exact duplicate handling and final energy ranking are independent.
use super::{Candidate, Structure};
use glam::{DMat3, DVec3};
use reshiki_model::materials3d::reduce_cell_minkowski;
use std::collections::HashMap;

/// Sorted pair distances by species, including the three shortest cell axes.
/// Reduce the cell and check adjacent images to avoid jumps at periodic boundaries.
fn fingerprint(s: &Structure) -> Vec<f64> {
    let basis = DMat3::from_cols_array_2d(&reduce_cell_minkowski(s.cell_ang).0);
    let inv = basis.inverse();
    let mut lengths = [basis.x_axis, basis.y_axis, basis.z_axis].map(|v| v.length());
    lengths.sort_unstable_by(f64::total_cmp);
    let mut result = lengths.to_vec();
    let groups: Vec<_> = s.numbers.chunk_by(|a, b| a == b).map(|g| g.len()).collect();
    let positions: Vec<_> = s
        .positions_ang
        .iter()
        .map(|&p| inv * DVec3::from_array(p))
        .collect();
    let mut left = 0;
    for (i, &n) in groups.iter().enumerate() {
        let mut right = left;
        for &m in &groups[i..] {
            let offset = result.len();
            for a in left..left + n {
                for b in right.max(a + 1)..right + m {
                    let delta = positions[a] - positions[b];
                    let delta = delta - delta.round();
                    let mut best = f64::INFINITY;
                    for x in -1..=1 {
                        for y in -1..=1 {
                            for z in -1..=1 {
                                let shift = DVec3::new(x as f64, y as f64, z as f64);
                                best = best.min((basis * (delta - shift)).length_squared());
                            }
                        }
                    }
                    result.push(best.sqrt());
                }
            }
            result[offset..].sort_unstable_by(f64::total_cmp);
            right += m;
        }
        left += n;
    }
    result
}

/// Keep the lowest energies, then fill the remaining slots by repeatedly
/// choosing the structure farthest from its nearest selected neighbour.
pub(super) fn parents<'a>(
    minima: &'a [Candidate],
    keep: usize,
    cache: &mut HashMap<usize, Vec<f64>>,
) -> Vec<&'a Candidate> {
    if keep == minima.len() || keep < 2 {
        return minima[..keep].iter().collect();
    }
    // Include a sample of the whole energy range without comparing every
    // member of a large archive against every parent on each generation.
    let elite = keep.div_ceil(2);
    let tail = (minima.len() - elite).min(keep * 4);
    // Candidate ids identify immutable relaxations. Cache only the current
    // shortlist so a large archive does not keep quadratic descriptors for every cell.
    let shortlist: Vec<_> = (0..elite)
        .chain((0..tail).map(|i| elite + i * (minima.len() - elite - 1) / (tail - 1)))
        .map(|i| &minima[i])
        .collect();
    let mut previous = std::mem::take(cache);
    cache.extend(shortlist.iter().map(|c| {
        (
            c.id,
            previous
                .remove(&c.id)
                .unwrap_or_else(|| fingerprint(&c.structure)),
        )
    }));
    let mut choices: Vec<_> = shortlist
        .into_iter()
        .map(|c| (c, &cache[&c.id], f64::INFINITY))
        .collect();
    for i in 0..keep - 1 {
        let (chosen, rest) = choices.split_at_mut(i + 1);
        let last = &chosen[i].1;
        for (_, desc, nearest) in rest.iter_mut() {
            let d = last
                .iter()
                .zip(desc.iter())
                .map(|(a, b)| (a - b).powi(2))
                .sum();
            *nearest = nearest.min(d);
        }
        if i + 1 >= elite {
            let mut best = 0;
            for j in 1..rest.len() {
                if rest[j].2 > rest[best].2 {
                    best = j
                }
            }
            rest.swap(0, best);
        }
    }
    choices.into_iter().take(keep).map(|(c, _, _)| c).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fingerprint_wraps_and_respects_species() {
        let mut s = Structure {
            numbers: vec![3, 3, 8],
            cell_ang: [[5., 0., 0.], [0., 6., 0.], [0., 0., 7.]],
            positions_ang: vec![[0.; 3], [1., 0., 0.], [1., 2., 0.]],
        };
        let f = fingerprint(&s);
        s.positions_ang.swap(0, 1);
        s.positions_ang[0][0] += 5.;
        assert!(
            fingerprint(&s)
                .iter()
                .zip(&f)
                .all(|(a, b)| (a - b).abs() < 1e-10)
        );
        s.positions_ang.swap(1, 2);
        assert_ne!(fingerprint(&s), f);
    }
    #[test]
    fn parent_pool_keeps_elite_and_distant_minima() {
        let cases: Vec<_> = [3., 3.01, 3.02, 4., 5.]
            .into_iter()
            .enumerate()
            .map(|(id, a)| Candidate {
                id,
                species: vec!["Si"],
                structure: Structure {
                    numbers: vec![14],
                    cell_ang: [[a, 0., 0.], [0., a, 0.], [0., 0., a]],
                    positions_ang: vec![[0.; 3]],
                },
                energy_ev_per_atom: id as f64,
                formation_ev_per_atom: None,
                above_hull_ev_per_atom: None,
                fmax_ev_per_ang: 0.,
                stress_max_gpa: 0.,
                backend: String::new(),
            })
            .collect();
        let mut cache = HashMap::new();
        assert_eq!(
            parents(&cases, 3, &mut cache)
                .iter()
                .map(|c| c.id)
                .collect::<Vec<_>>(),
            [0, 1, 4]
        );
        let addr = cache[&2].as_ptr();
        parents(&cases[1..], 2, &mut cache);
        assert_eq!(cache[&2].as_ptr(), addr);
        assert!(!cache.contains_key(&0));
    }
}
