//! Sample the spin-summed density on the same lattice used for orbitals.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use reshiki_qcdata::{ANGSTROM_PER_BOHR, Frame, Orbitals, esp::Occupied};

use super::{Angular, FieldShell, Lattice, field_grid, volume_grid};

pub(super) struct Basis<'a> {
    pub shells: Vec<(FieldShell, Vec<Angular>)>,
    pub rows: Vec<(f64, &'a [f64])>,
    pub n_ao: usize,
    pub electrons: f64,
}

impl<'a> Basis<'a> {
    // Occupied validates atom indices and MO dimensions before use.
    #[allow(clippy::indexing_slicing)]
    pub fn new(frame: &Frame, orbitals: &'a Orbitals) -> Result<Self, String> {
        let Occupied { basis, rows } = Occupied::new(frame, orbitals).map_err(|e| e.to_string())?;
        let mut offset = 0;
        let mut shells = Vec::new();
        for s in &basis.shells {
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

        Ok(Self {
            shells,
            rows,
            n_ao: offset,
            electrons,
        })
    }

    pub fn lattice(&self, frame: &Frame, iso: f32, step: f32, max: usize) -> Option<Lattice> {
        let cutoff = (f64::from(iso) / self.electrons).sqrt() / self.shells.len().max(1) as f64;
        let points: Vec<_> = frame
            .positions_angstrom
            .iter()
            .map(|p| p.map(|x| x as f32))
            .collect();
        let bounds = field_grid(self.shells.iter().map(|(s, _)| s), &points, cutoff)?;
        Some(volume_grid(bounds, step, max)?.1)
    }
}

/// Density in bohr⁻³ on a cubic lattice with spacing `step` Å.
/// Returns `Ok(None)` if the grid is invalid or the sample count exceeds `max`.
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

    let basis = Basis::new(frame, orbitals)?;
    let Some(lattice) = basis.lattice(frame, iso, step, max) else {
        return Ok(None);
    };
    let values = sample_grid(
        lattice,
        basis.n_ao,
        workers,
        canceled,
        |point, ao: &mut [f64]| {
            let mut remaining = &mut *ao;
            for (shell, angular) in &basis.shells {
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
            basis
                .rows
                .iter()
                .map(|&(occupation, row)| {
                    let amplitude: f64 = row.iter().zip(ao.iter()).map(|(c, phi)| c * phi).sum();
                    occupation * amplitude * amplitude
                })
                .sum::<f64>() as f32
        },
    )?;
    Ok(Some((lattice, values)))
}

/// Canonical bohr coordinates and one AO scratch buffer per worker.
pub(super) fn sample_grid<T: Default + Clone + Send, U: Default + Clone>(
    lattice: Lattice,
    n_ao: usize,
    workers: usize,
    canceled: &AtomicBool,
    evaluate: impl Fn([f64; 3], &mut [U]) -> T + Sync,
) -> Result<Vec<T>, String> {
    let Some(count) = lattice.sample_count() else {
        return Err("Invalid density grid".into());
    };
    let [nx, ny, _] = lattice.size;
    let fill = |first: usize, out: &mut [T]| {
        let mut ao = vec![U::default(); n_ao];
        for (chunk, out) in out.chunks_mut(64).enumerate() {
            if canceled.load(Ordering::Relaxed) {
                return;
            }
            for (i, value) in (first + 64 * chunk..).zip(out) {
                let point = lattice
                    .point([i % nx, i / nx % ny, i / (nx * ny)].map(|n| n as f64))
                    .map(|v| v / ANGSTROM_PER_BOHR);
                *value = evaluate(point, &mut ao);
            }
        }
    };
    let mut values = vec![T::default(); count];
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
    Ok(values)
}
