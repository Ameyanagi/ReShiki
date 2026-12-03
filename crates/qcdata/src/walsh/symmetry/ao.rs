//! Reflection of real solid harmonics. Transform each Cartesian monomial
//! under I−2nnᵀ, then resolve it back into the canonical pure shell using
//! the Fischer inner product (monomials have squared norm α!).
use super::super::overlap::harmonics;
use crate::{BasisSet, Error};
use std::collections::BTreeMap;

fn angular(l: u8, normal: [f64; 3]) -> Result<Vec<Vec<f64>>, Error> {
    let harmonics = harmonics(l)?;
    let factorial = [1., 1., 2., 6.];
    let inner_weight = |powers: [usize; 3]| powers.iter().map(|&p| factorial[p]).product::<f64>();
    Ok(harmonics
        .iter()
        .map(|source| {
            let mut transformed = BTreeMap::new();
            for &(powers, coefficient) in source {
                let mut terms = BTreeMap::from([([0usize; 3], coefficient)]);
                for axis in 0..3 {
                    for _ in 0..powers[axis] {
                        let mut next = BTreeMap::new();
                        for (exp, c) in terms {
                            for k in 0..3 {
                                let mut higher = exp;
                                higher[k] += 1;
                                *next.entry(higher).or_default() +=
                                    c * (f64::from(axis == k) - 2. * normal[axis] * normal[k]);
                            }
                        }
                        terms = next;
                    }
                }
                for (exp, c) in terms {
                    *transformed.entry(exp).or_insert(0.) += c;
                }
            }
            harmonics
                .iter()
                .map(|target| {
                    let mut dot = 0.;
                    let mut norm = 0.;
                    for &(exp, c) in target {
                        let w = inner_weight(exp);
                        dot += transformed.get(&exp).copied().unwrap_or(0.) * c * w;
                        norm += c * c * w;
                    }
                    dot / norm
                })
                .collect()
        })
        .collect())
}

pub(super) struct ShellMap {
    from: usize,
    to: usize,
    transform: Vec<Vec<f64>>,
}

pub(super) fn shell_map(basis: &BasisSet, mirror: &super::Mirror) -> Result<Vec<ShellMap>, Error> {
    let mut offsets = Vec::new();
    let mut offset = 0;
    for shell in &basis.shells {
        offsets.push(offset);
        offset += shell.n_functions();
    }
    basis
        .shells
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let partner = mirror.permutation[s.atom as usize];
            let same = |t: &crate::Shell| t.l == s.l && t.pure == s.pure;
            let ordinal = basis.shells[..i]
                .iter()
                .filter(|t| t.atom == s.atom && same(t))
                .count();
            let j = basis
                .shells
                .iter()
                .enumerate()
                .filter(|(_, t)| t.atom as usize == partner && same(t))
                .nth(ordinal)
                .map(|(j, _)| j)
                .ok_or_else(|| {
                    Error::Invalid("Mirror-related atoms have different basis shells".into())
                })?;
            Ok(ShellMap {
                from: offsets[i],
                to: offsets[j],
                transform: angular(s.l, mirror.normal)?,
            })
        })
        .collect()
}

pub(super) fn expectation(c: &[f32], sc: &[f64], norm: f64, map: &[ShellMap]) -> f32 {
    let mut dot = 0.;
    for shell in map {
        for (i, row) in shell.transform.iter().enumerate() {
            dot += f64::from(c[shell.from + i])
                * row
                    .iter()
                    .zip(&sc[shell.to..])
                    .map(|(u, s)| u * s)
                    .sum::<f64>();
        }
    }
    (dot / norm) as f32
}
