//! Electron density and molecular electrostatic potential from stored Gaussian orbitals.

mod integrals;

use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
};

use crate::{
    ANGSTROM_PER_BOHR, BasisSet, Beta, Error, Frame, MAX_COEFFICIENTS, OrbitalSet, Orbitals, Spin,
};
use integrals::{Pair, prepare, shell_pair};

/// Coefficient rows that contribute to the density. Shared beta occupations
/// use the alpha coefficients and therefore pin those rows only once.
pub fn occupied_rows(orbitals: &Orbitals) -> impl Iterator<Item = (Spin, u32)> + '_ {
    let (shared, beta) = match &orbitals.beta {
        Beta::Restricted => (&[][..], &[][..]),
        Beta::SameOrbitals { occupations } => (occupations.as_slice(), &[][..]),
        Beta::Unrestricted(set) => (&[][..], set.occupations.as_slice()),
    };
    let alpha = &orbitals.alpha.occupations;
    (0..alpha.len().max(shared.len()))
        .filter(move |&i| {
            alpha.get(i).is_some_and(|&n| n > 0.) || shared.get(i).is_some_and(|&n| n > 0.)
        })
        .map(|i| (Spin::Alpha, i as u32))
        .chain(
            beta.iter()
                .enumerate()
                .filter(|&(_, &n)| n > 0.)
                .map(|(i, _)| (Spin::Beta, i as u32)),
        )
}

/// Whether a validated orbital result has the basis and occupied rows needed for ESP.
pub fn has_complete_rows(orbitals: &Orbitals) -> bool {
    let occupations_known = |set: &OrbitalSet, occupations: &[f64]| {
        set.energies_hartree.is_empty() || !occupations.is_empty()
    };
    let alpha = &orbitals.alpha;
    let beta_known = match &orbitals.beta {
        Beta::Restricted => true,
        Beta::SameOrbitals { occupations } => occupations_known(alpha, occupations),
        Beta::Unrestricted(beta) => occupations_known(beta, &beta.occupations),
    };
    let mut rows = occupied_rows(orbitals).peekable();
    orbitals.basis.is_some()
        && occupations_known(alpha, &alpha.occupations)
        && beta_known
        && rows.peek().is_some()
        && rows.all(|(spin, row)| match (&orbitals.beta, spin) {
            (Beta::Unrestricted(beta), Spin::Beta) => beta.rows.binary_search(&row).is_ok(),
            _ => alpha.rows.binary_search(&row).is_ok(),
        })
}

/// The basis and complete set of occupied rows, with occupations in electrons.
pub struct Occupied<'a> {
    pub basis: &'a BasisSet,
    pub rows: Vec<(f64, &'a [f64])>,
}

impl<'a> Occupied<'a> {
    pub fn new(frame: &Frame, orbitals: &'a Orbitals) -> Result<Self, Error> {
        // The frame's spin may be counted over all electrons (the Molden
        // fallback) or over the valence electrons the orbitals describe (xTB
        // CLI frames). They differ only for an odd core, as in CeF₃.
        let core = orbitals.core_electrons.iter().map(|&c| u64::from(c)).sum();
        frame.validate().or_else(|_| frame.validate_valence(core))?;
        orbitals.validate(frame)?;
        let n = orbitals
            .basis
            .as_ref()
            .map_or(0, |b| b.shells.iter().map(crate::Shell::n_functions).sum());
        let mut rows = Vec::new();
        let mut collect = |set: &'a OrbitalSet, shared: Option<&[f64]>| {
            if !set.energies_hartree.is_empty()
                && (set.occupations.is_empty() || shared.is_some_and(<[f64]>::is_empty))
            {
                return Err(Error::Invalid(
                    "The electron density needs orbital occupations".into(),
                ));
            }
            for (i, &alpha) in set.occupations.iter().enumerate() {
                let occupation = alpha.max(0.) + shared.map_or(0., |beta| beta[i].max(0.));
                if occupation == 0. {
                    continue;
                }
                let index = set.rows.binary_search(&(i as u32)).map_err(|_| {
                    Error::Invalid("The electron density needs every occupied orbital, and this result kept only some".into())
                })?;
                rows.push((occupation, &set.coefficients[index * n..][..n]));
            }
            Ok(())
        };
        match &orbitals.beta {
            Beta::Restricted => collect(&orbitals.alpha, None)?,
            Beta::SameOrbitals { occupations } => collect(&orbitals.alpha, Some(occupations))?,
            Beta::Unrestricted(beta) => {
                collect(&orbitals.alpha, None)?;
                collect(beta, None)?;
            }
        }
        let basis = orbitals.basis.as_ref().ok_or_else(|| {
            Error::Invalid("The electron density needs a stored Gaussian basis".into())
        })?;
        Ok(Self { basis, rows })
    }
}

/// Prepared nuclear charges and density-weighted Gaussian shell pairs.
pub struct Potential {
    nuclei: Vec<([f64; 3], f64)>,
    pairs: Vec<Pair>,
}

impl Potential {
    /// Prepare the valence or all-electron potential of this frame.
    pub fn new(frame: &Frame, orbitals: &Orbitals, canceled: &AtomicBool) -> Result<Self, Error> {
        check_cancel(canceled)?;
        let occupied = Occupied::new(frame, orbitals)?;
        let (shells, n) = prepare(occupied.basis, &frame.positions_angstrom)?;
        let count = n
            .checked_mul(n)
            .filter(|&count| count <= MAX_COEFFICIENTS)
            .ok_or_else(|| {
                Error::Invalid("The ESP density matrix exceeds the coefficient limit".into())
            })?;
        let mut density = vec![0.; count];
        for (occupation, row) in occupied.rows {
            check_cancel(canceled)?;
            for (i, &a) in row.iter().enumerate() {
                for (p, &b) in density[i * n..].iter_mut().zip(&row[..=i]) {
                    *p += (occupation * a) * b;
                }
            }
        }
        let mut pairs = Vec::new();
        for (i, a) in shells.iter().enumerate() {
            check_cancel(canceled)?;
            for b in &shells[..=i] {
                pairs.extend(shell_pair(a, b, |u, v| {
                    let (u, v) = (a.offset + u, b.offset + v);
                    if a.offset != b.offset {
                        2. * density[u * n + v]
                    } else {
                        density[u.max(v) * n + u.min(v)]
                    }
                }));
            }
        }
        let nuclei = frame
            .positions_angstrom
            .iter()
            .zip(&frame.numbers)
            .enumerate()
            .filter_map(|(i, (point, &z))| {
                let charge = u32::from(z) - orbitals.core_electrons.get(i).copied().unwrap_or(0);
                (charge != 0).then(|| (point.map(|x| x / ANGSTROM_PER_BOHR), f64::from(charge)))
            })
            .collect();
        Ok(Self { nuclei, pairs })
    }

    /// Evaluate the ESP at points in bohr, in input order, in hartree per elementary charge.
    /// A point at a positively charged nucleus returns positive infinity, which cannot be stored as a field sample.
    /// Reports each percentage of completed points crossed by a chunk. Workers may call
    /// the callback concurrently and percentages can arrive out of order.
    pub fn values(
        &self,
        points_bohr: &[[f64; 3]],
        workers: usize,
        canceled: &AtomicBool,
        progress: &(dyn Fn(u8) + Sync),
    ) -> Result<Vec<f64>, Error> {
        check_cancel(canceled)?;
        if points_bohr.iter().flatten().any(|x| !x.is_finite()) {
            return Err(Error::Invalid("ESP points must be finite".into()));
        }
        let mut values = vec![0.; points_bohr.len()];
        let workers = worker_count(workers).min(points_bohr.len().div_ceil(32));
        let completed = AtomicUsize::new(0);
        let total = points_bohr.len();
        let fill = |points: &[[f64; 3]], out: &mut [f64]| {
            for (points, out) in points.chunks(32).zip(out.chunks_mut(32)) {
                for (&point, value) in points.iter().zip(out) {
                    if canceled.load(Ordering::Relaxed) {
                        return;
                    }
                    *value = self.value(point);
                }
                let previous = completed.fetch_add(points.len(), Ordering::Relaxed);
                let percent = 100 * (previous + points.len()) / total;
                if percent > 100 * previous / total {
                    progress(percent as u8);
                }
            }
        };
        if workers > 1 {
            let size = points_bohr.len().div_ceil(workers);
            thread::scope(|scope| {
                let mut chunks = points_bohr.chunks(size).zip(values.chunks_mut(size));
                if let Some((points, out)) = chunks.next() {
                    for (points, out) in chunks {
                        scope.spawn(move || fill(points, out));
                    }
                    fill(points, out);
                }
            });
        } else {
            fill(points_bohr, &mut values);
        }
        check_cancel(canceled)?;
        Ok(values)
    }

    fn value(&self, point: [f64; 3]) -> f64 {
        let nuclear: f64 = self
            .nuclei
            .iter()
            .map(|&(center, z)| {
                let [x, y, w] = difference(point, center);
                z / (x * x + y * y + w * w).sqrt()
            })
            .sum();
        let electronic: f64 = self.pairs.iter().map(|pair| pair.value(point)).sum();
        nuclear - electronic
    }
}

fn difference(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

/// On WebAssembly the caller's background worker evaluates points serially.
pub fn worker_count(max: usize) -> usize {
    if cfg!(target_arch = "wasm32") {
        1
    } else {
        thread::available_parallelism()
            .map_or(1, usize::from)
            .min(max.max(1))
    }
}

fn check_cancel(canceled: &AtomicBool) -> Result<(), Error> {
    if canceled.load(Ordering::Relaxed) {
        Err(Error::Invalid("ESP calculation canceled".into()))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
