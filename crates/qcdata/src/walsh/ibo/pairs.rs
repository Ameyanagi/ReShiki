//! Resolve the σ and π components of a two-orbital bond before path tracking.
use super::dense::Matrix;
use super::{IboKind, character};
use crate::{BasisSet, walsh::character::pi_vector};
use glam::DVec3;
use std::collections::BTreeMap;

/// The PM objective determines a localized bond subspace but its two
/// individual orbitals can be bent hybrids. In each isolated two-orbital
/// bond, diagonalize the angular |m|=1 projector on its two atoms. The
/// lower and higher eigenvectors are σ and π respectively. This final
/// rotation preserves the occupied projector, not necessarily the PM score.
pub(super) fn resolve(
    amps: &mut Matrix,
    ao_atom: &[usize],
    basis: &BasisSet,
    xyz: &[[f64; 3]],
) -> Vec<Option<([usize; 2], IboKind)>> {
    let mut groups = BTreeMap::<[usize; 2], Vec<usize>>::new();
    let mut pops = vec![0.; xyz.len()];
    for j in 0..amps.ncols() {
        pops.fill(0.);
        for (&a, &v) in ao_atom.iter().zip(amps.col(j)) {
            pops[a] += v * v;
        }
        let mut order = (0..pops.len()).collect::<Vec<_>>();
        order.sort_by(|&a, &b| pops[b].total_cmp(&pops[a]));
        if let [a, b, ..] = order[..]
            && character::two_center(pops[a], pops[b])
        {
            groups.entry([a.min(b), a.max(b)]).or_default().push(j);
        }
    }
    let mut labels = vec![None; amps.ncols()];
    for (atoms, cols) in groups {
        let &[p, q] = cols.as_slice() else { continue };
        let [a, b] = atoms;
        let Some(axis) = (DVec3::from(xyz[b]) - DVec3::from(xyz[a])).try_normalize() else {
            continue;
        };
        let (mut pp, mut qq, mut pq) = (0., 0., 0.);
        let mut start = 0;
        for shell in &basis.shells {
            let end = start + shell.n_functions();
            if atoms.contains(&(shell.atom as usize)) {
                let x = pi_vector(shell, &amps.col(p)[start..end], axis);
                let y = pi_vector(shell, &amps.col(q)[start..end], axis);
                pp += x.length_squared();
                qq += y.length_squared();
                pq += x.dot(y);
            }
            start = end;
        }
        // A tied projector cannot resolve a σ/π pair (e.g. two δ orbitals).
        if (pp - qq).hypot(2. * pq) < 1e-8 {
            continue;
        }
        let (s, c) = (0.5 * (2. * pq).atan2(qq - pp)).sin_cos();
        for k in 0..amps.nrows() {
            let (x, y) = (amps[(k, p)], amps[(k, q)]);
            amps[(k, p)] = c * x - s * y;
            amps[(k, q)] = s * x + c * y;
        }
        labels[p] = Some((atoms, IboKind::Sigma));
        labels[q] = Some((atoms, IboKind::Pi));
    }
    labels
}
