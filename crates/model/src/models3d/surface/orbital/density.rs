//! Sample the spin-summed density on the same lattice used for orbitals.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use reshiki_qcdata::{ANGSTROM_PER_BOHR, Frame, Orbitals, esp::Occupied};

use super::{Angular, FieldShell, Lattice, field_grid, volume_grid};

/// Density in bohr⁻³ on a cubic lattice with spacing `step` Å.
/// Returns `Ok(None)` if the grid is invalid or the sample count exceeds `max`.
#[allow(clippy::indexing_slicing)]
pub fn density_volume(
    frame: &Frame,
    orbitals: &Orbitals,
    iso: f32,
    step: f32,
    max: usize,
    workers: usize,
    canceled: &AtomicBool,
) -> Result<Option<(Lattice, Vec<f32>)>, String> {
    if canceled.load(Ordering::Relaxed) {
        return Err("Density calculation canceled".into());
    }
    if !iso.is_finite() || iso <= 0. {
        return Err("The density isovalue must be finite and positive".into());
    }
    let Occupied { basis, rows } = Occupied::new(frame, orbitals).map_err(|e| e.to_string())?;
    let mut offset = 0;
    let mut shells = Vec::new();
    for s in &basis.shells {
        if canceled.load(Ordering::Relaxed) {
            return Err("Density calculation canceled".into());
        }
        let count = s.n_functions();
        let centre = frame.positions_angstrom[s.atom as usize].map(|x| x / ANGSTROM_PER_BOHR);
        let bound = rows
            .iter()
            .map(|(_, row)| {
                row[offset..offset + count]
                    .iter()
                    .map(|x| x.abs())
                    .sum::<f64>()
            })
            .fold(1., f64::max);
        let angular: Vec<_> = (0..count)
            .map(|i| {
                let row: Vec<_> = (0..count).map(|j| f64::from(i == j)).collect();
                Angular::new(s, &row)
            })
            .collect();
        shells.push((FieldShell::new(s, centre, bound)?, angular));
        offset += count;
    }
    let electrons: f64 = rows.iter().map(|&(occupation, _)| occupation).sum();
    let cutoff = (f64::from(iso) / electrons).sqrt() / shells.len().max(1) as f64;
    let points: Vec<_> = frame
        .positions_angstrom
        .iter()
        .map(|p| p.map(|x| x as f32))
        .collect();
    let Some((_, lattice)) = field_grid(shells.iter().map(|(s, _)| s), &points, cutoff)
        .and_then(|grid| volume_grid(grid, step, max))
    else {
        return Ok(None);
    };
    let Some(count) = lattice.sample_count() else {
        return Ok(None);
    };
    let [nx, ny, _] = lattice.size;
    let fill = |first: usize, out: &mut [f32]| {
        let mut ao = vec![0.; offset];
        for (chunk, out) in out.chunks_mut(64).enumerate() {
            if canceled.load(Ordering::Relaxed) {
                return;
            }
            for (i, value) in (first + 64 * chunk..).zip(out) {
                let point = lattice
                    .point([i % nx, i / nx % ny, i / (nx * ny)].map(|n| n as f64))
                    .map(|v| v / ANGSTROM_PER_BOHR);
                let mut remaining = ao.as_mut_slice();
                for (shell, angular) in &shells {
                    let (values, rest) = remaining.split_at_mut(angular.len());
                    if let Some(([x, y, z], r2, radial)) = shell.at(point) {
                        for (ao, a) in values.iter_mut().zip(angular) {
                            *ao = radial * a.at(x, y, z, r2);
                        }
                    } else {
                        values.fill(0.);
                    }
                    remaining = rest;
                }
                *value = rows
                    .iter()
                    .map(|&(occupation, row)| {
                        let amplitude: f64 = row.iter().zip(&ao).map(|(c, phi)| c * phi).sum();
                        occupation * amplitude * amplitude
                    })
                    .sum::<f64>() as f32;
            }
        }
    };
    let mut values = vec![0.; count];
    let workers = reshiki_qcdata::esp::worker_count(workers).min(count.div_ceil(64));
    if workers > 1 {
        let chunk = count.div_ceil(workers);
        thread::scope(|scope| {
            let mut slabs = values.chunks_mut(chunk).enumerate();
            if let Some((_, out)) = slabs.next() {
                for (i, out) in slabs {
                    scope.spawn(move || fill(i * chunk, out));
                }
                fill(0, out);
            }
        });
    } else {
        fill(0, &mut values);
    }
    if canceled.load(Ordering::Relaxed) {
        return Err("Density calculation canceled".into());
    }
    Ok(Some((lattice, values)))
}
