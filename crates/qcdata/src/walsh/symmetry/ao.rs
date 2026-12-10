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

/// Each shell onto itself, transformed as the plane reflects its angular part: with
/// AOs placed at the reflected centres this is σ acting on every AO.
pub(super) fn reflection_map(basis: &BasisSet, normal: [f64; 3]) -> Result<Vec<ShellMap>, Error> {
    let mut offset = 0;
    basis
        .shells
        .iter()
        .map(|s| {
            let from = offset;
            offset += s.n_functions();
            Ok(ShellMap {
                from,
                to: from,
                transform: angular(s.l, normal)?,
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

/// Reactant valence AOs directed along a forming bond. For face-to-face
/// cycloadditions these are the out-of-plane p orbitals of the π systems.
/// An s-only atom contributes its isotropic s shell. An in-plane C–H or C–C
/// orbital can have large gross carbon population and still be a spectator.
pub(super) struct Approach {
    s: Vec<usize>,
    p: Vec<(usize, glam::DVec3)>,
}

impl Approach {
    pub fn new(basis: &BasisSet, xyz: &[[f64; 3]], forming: &[[usize; 2]]) -> Result<Self, Error> {
        let invalid =
            || Error::Invalid("Invalid forming bonds for scan orbital populations".into());
        if forming.is_empty() {
            return Err(invalid());
        }
        let mut axes = vec![Vec::<glam::DVec3>::new(); xyz.len()];
        for &[a, b] in forming {
            let axis = (glam::DVec3::from(*xyz.get(a).ok_or_else(invalid)?)
                - glam::DVec3::from(*xyz.get(b).ok_or_else(invalid)?))
            .try_normalize()
            .ok_or_else(invalid)?;
            for atom in [a, b] {
                // Orthonormalize when more than one forming bond shares an atom.
                let mut v = axis;
                for u in &axes[atom] {
                    v -= v.dot(*u) * *u;
                }
                if v.length_squared() > 1e-10 {
                    axes[atom].push(v.normalize());
                }
            }
        }
        let mut approach = Self {
            s: Vec::new(),
            p: Vec::new(),
        };
        let mut offset = 0;
        for shell in &basis.shells {
            let directions = axes.get(shell.atom as usize).ok_or_else(invalid)?;
            if !directions.is_empty() {
                match shell.l {
                    1 => approach.p.extend(directions.iter().map(|&u| (offset, u))),
                    0 if !basis
                        .shells
                        .iter()
                        .any(|other| other.atom == shell.atom && other.l > 0) =>
                    {
                        approach.s.push(offset)
                    }
                    _ => {}
                }
            }
            offset += shell.n_functions();
        }
        Ok(approach)
    }

    /// Gross Mulliken population cᵀ P S c / cᵀ S c, where P projects on the
    /// selected s and bond-directed p components. Bound small overlap tails.
    pub fn population(&self, c: &[f32], sc: &[f64], norm: f64) -> f32 {
        let mut weight: f64 = self.s.iter().map(|&i| f64::from(c[i]) * sc[i]).sum();
        for &(i, u) in &self.p {
            let p = glam::DVec3::new(c[i].into(), c[i + 1].into(), c[i + 2].into());
            let sp = glam::DVec3::from_slice(&sc[i..i + 3]);
            weight += p.dot(u) * sp.dot(u);
        }
        (weight / norm).clamp(0., 1.) as f32
    }
}
