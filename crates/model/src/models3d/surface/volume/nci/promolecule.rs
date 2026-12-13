//! Neutral, spherically averaged Slater atoms and interfragment IGM.
//!
//! SPDX-License-Identifier: MIT OR Apache-2.0
//! Clean-room derivation from Slater, Phys. Rev. 36, 57 (1930),
//! doi:10.1103/PhysRev.36.57, and Lefebvre et al., J. Comput. Chem.
//! (2023), Eqs. 4–5, doi:10.1002/jcc.27123. No fitted density tables.

use super::{
    ANGSTROM_PER_BOHR, Arc, AtomicBool, Field, FieldData, Frame, GRID_ERROR, Kind, Lattice,
    check_cancel, pair, samples,
};
use crate::editing::{BOND_TOLERANCE, ELEMENTS, covalent_radius};
use std::f64::consts::PI;

/// Zero-based connected components in frame order, using ReShiki's
/// covalent radii and distance tolerance. No periodic images are inferred.
pub fn fragments(frame: &Frame) -> Vec<usize> {
    if frame.validate().is_err() {
        return Vec::new();
    }
    let positions = &frame.positions_angstrom;
    let radii: Vec<_> = frame
        .numbers
        .iter()
        .map(|&z| covalent_radius(ELEMENTS[usize::from(z - 1)]))
        .collect();
    let mut ids = vec![usize::MAX; positions.len()];
    let mut next = 0;
    let mut stack = Vec::new();
    for start in 0..ids.len() {
        if ids[start] != usize::MAX {
            continue;
        }
        ids[start] = next;
        stack.push(start);
        while let Some(i) = stack.pop() {
            for (j, id) in ids.iter_mut().enumerate() {
                if *id == usize::MAX {
                    let distance2: f64 = (0..3)
                        .map(|k| (positions[i][k] - positions[j][k]).powi(2))
                        .sum();
                    if distance2 < (radii[i] + radii[j] + BOND_TOLERANCE).powi(2) {
                        *id = next;
                        stack.push(j);
                    }
                }
            }
        }
        next += 1;
    }
    ids
}

/// Approximate density (electrons/bohr³) from geometry alone, `step` in Å.
/// Neutral atoms H–Rn, simple Aufbau filling without exceptional configurations.
/// No molecular polarization, electron transfer, or charge/spin corrections.
pub fn promolecular(frame: &Frame, step: f32, canceled: &AtomicBool) -> Result<Field, String> {
    sample(frame, None, step, canceled).map(|(density, _)| density)
}

/// Interfragment δg in electrons/bohr⁴ and sign(λ₂)ρ in electrons/bohr³.
/// Supply one group ID per atom. Fragment derivatives are summed before
/// taking componentwise absolute values. Uses the promolecular model only.
pub fn igm(
    frame: &Frame,
    fragments: &[usize],
    step: f32,
    canceled: &AtomicBool,
) -> Result<[Arc<Field>; 2], String> {
    if fragments.len() != frame.numbers.len() || !fragments.windows(2).any(|w| w[0] != w[1]) {
        return Err("IGM needs at least two fragments and one fragment ID per atom".into());
    }
    let (density, delta) = sample(frame, Some(fragments), step, canceled)?;
    let mut signed = vec![0.; delta.len()];
    for sample in samples(&density)? {
        check_cancel(canceled)?;
        signed[sample.index] = sample.signed_density as f32;
    }
    pair(
        density.data().lattice,
        "IGM δg inter (neutral Slater atoms)".into(),
        delta,
        signed,
    )
}

struct Shell {
    power: f64,
    decay: f64,
    scale: f64,
}

fn shells(z: u8) -> Vec<Shell> {
    // Fill (s,p), d and f groups in Madelung order, then traverse in
    // Slater's shielding order. Each entry is (n, group, capacity).
    let mut occupation = [[0; 3]; 6];
    let mut remaining = z;
    for (n, group, capacity) in [
        (1, 0, 2),
        (2, 0, 8),
        (3, 0, 8),
        (4, 0, 2),
        (3, 1, 10),
        (4, 0, 6),
        (5, 0, 2),
        (4, 1, 10),
        (5, 0, 6),
        (6, 0, 2),
        (4, 2, 14),
        (5, 1, 10),
        (6, 0, 6),
    ] {
        let count = remaining.min(capacity);
        occupation[n - 1][group] += count;
        remaining -= count;
    }
    // (n*, Γ(2n* + 1)) for normalization of r^(2n*−2) exp(−2ζr)
    // against 4πr² dr. The integrated shell density is its occupation.
    let factors: [(f64, f64); 6] = [
        (1., 2.),
        (2., 24.),
        (3., 720.),
        (3.7, 11405.88782001601),
        (4., 40320.),
        (4.2, 95809.45768813447),
    ];
    let mut shells = Vec::new();
    let mut inner = 0.;
    let mut previous = 0.;
    for (counts, (n, gamma)) in occupation.into_iter().zip(factors) {
        for (group, count) in counts.into_iter().enumerate() {
            if count == 0 {
                continue;
            }
            let electrons = f64::from(count);
            let same = (electrons - 1.) * if n == 1. { 0.30 } else { 0.35 };
            let shield = inner + same - if group == 0 { 0.15 * previous } else { 0. };
            let decay = 2. * (f64::from(z) - shield) / n;
            shells.push(Shell {
                power: 2. * n - 2.,
                decay,
                scale: electrons * decay.powf(2. * n + 1.) / (4. * PI * gamma),
            });
            inner += electrons;
        }
        previous = f64::from(counts.into_iter().sum::<u8>());
    }
    shells
}

fn sample(
    frame: &Frame,
    fragments: Option<&[usize]>,
    step: f32,
    canceled: &AtomicBool,
) -> Result<(Field, Vec<f32>), String> {
    check_cancel(canceled)?;
    frame.validate().map_err(|e| e.to_string())?;
    if !step.is_finite() || step <= 0. {
        return Err("The grid spacing must be finite and positive".into());
    }
    if frame.numbers.iter().any(|&z| z > 86) {
        return Err("The neutral Slater approximation supports elements H through Rn".into());
    }
    let step = f64::from(step);
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut atoms = Vec::with_capacity(frame.numbers.len());
    for (i, (&z, &point)) in frame
        .numbers
        .iter()
        .zip(&frame.positions_angstrom)
        .enumerate()
    {
        for k in 0..3 {
            lo[k] = lo[k].min(point[k] - 2.5);
            hi[k] = hi[k].max(point[k] + 2.5);
        }
        atoms.push((
            fragments.map_or(0, |ids| ids[i]),
            point.map(|x| x / ANGSTROM_PER_BOHR),
            shells(z),
        ));
    }
    atoms.sort_by_key(|atom| atom.0);
    let size =
        std::array::from_fn(|i| (((hi[i] - lo[i]) / step).ceil() as usize).saturating_add(1));
    let lattice = Lattice {
        size,
        origin: lo,
        axes: [[step, 0., 0.], [0., step, 0.], [0., 0., step]],
    };
    let count = lattice.sample_count().ok_or(GRID_ERROR)?;
    let [nx, ny, _] = size;
    let mut values = Vec::with_capacity(count);
    let mut delta = if fragments.is_some() {
        Vec::with_capacity(count)
    } else {
        Vec::new()
    };
    for i in 0..count {
        check_cancel(canceled)?;
        let p = lattice
            .point([i % nx, i / nx % ny, i / (nx * ny)].map(|n| n as f64))
            .map(|x| x / ANGSTROM_PER_BOHR);
        let mut rho = 0.;
        let mut total = [0.; 3];
        let mut independent = [0.; 3];
        for group in atoms.chunk_by(|a, b| a.0 == b.0) {
            let mut gradient = [0.; 3];
            for (_, center, shells) in group {
                let d: [f64; 3] = std::array::from_fn(|k| p[k] - center[k]);
                let r = d.iter().map(|x| x * x).sum::<f64>().sqrt();
                let mut derivative = 0.;
                for shell in shells {
                    let value = shell.scale * r.powf(shell.power) * (-shell.decay * r).exp();
                    rho += value;
                    // Use the symmetric derivative at a nuclear cusp.
                    if fragments.is_some() && r > 0. {
                        derivative += value * (shell.power / r - shell.decay);
                    }
                }
                if fragments.is_some() && r > 0. {
                    for k in 0..3 {
                        gradient[k] += derivative * d[k] / r;
                    }
                }
            }
            for k in 0..3 {
                total[k] += gradient[k];
                independent[k] += gradient[k].abs();
            }
        }
        values.push(rho as f32);
        if fragments.is_some() {
            let norm = |g: [f64; 3]| g.iter().map(|v| v * v).sum::<f64>().sqrt();
            delta.push((norm(independent) - norm(total)).max(0.) as f32);
        }
    }
    let field = FieldData {
        label: "Promolecular density (neutral Slater atoms)".into(),
        kind: Kind::Density,
        lattice,
        values,
    }
    .try_into()?;
    Ok((field, delta))
}

#[cfg(test)]
#[test]
fn radial_quadrature_recovers_neutral_electron_counts() {
    for z in [1, 8, 26, 30, 44, 78, 86] {
        let atom = shells(z);
        let dr = 0.001;
        let integrated: f64 = (0..30000)
            .map(|i| {
                let r = (f64::from(i) + 0.5) * dr;
                let density: f64 = atom
                    .iter()
                    .map(|s| s.scale * r.powf(s.power) * (-s.decay * r).exp())
                    .sum();
                density * 4. * PI * r * r * dr
            })
            .sum();
        assert!(
            (integrated - f64::from(z)).abs() < 1e-4,
            "{z}: {integrated}"
        );
    }
}
