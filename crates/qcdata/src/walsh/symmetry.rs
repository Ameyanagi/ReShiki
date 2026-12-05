//! Whole-path mirror symmetry and qualitative Woodward–Hoffmann correlations.
use super::{WalshDiagram, overlap};
use crate::{Error, IrcPath};
use serde::{Deserialize, Serialize};

mod ao;
mod path;
mod planes;
mod verdict;
pub use path::{KEPT, PathSymmetry};
pub use planes::Mirror;
pub use verdict::{Configuration, PathVerdict, Verdict};

const DISTANCE_TOLERANCE: f64 = 1e-4;
const PARITY_TOLERANCE: f32 = 1e-3;

/// S/A relative to a single mirror. Mixed rows retain their measured expectation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Parity {
    Symmetric,
    Antisymmetric,
    Mixed(f32),
}

impl Parity {
    fn from_expectation(x: f32) -> Self {
        if (x - 1.).abs() <= PARITY_TOLERANCE {
            Self::Symmetric
        } else if (x + 1.).abs() <= PARITY_TOLERANCE {
            Self::Antisymmetric
        } else {
            Self::Mixed(x)
        }
    }

    pub fn symbol(self) -> char {
        match self {
            Self::Symmetric => 'S',
            Self::Antisymmetric => 'A',
            Self::Mixed(_) => '?',
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScanSymmetry {
    pub mirrors: Vec<Mirror>,
    /// Track-major, then sample-major, then mirror-major normalized AO-metric expectations.
    #[serde(with = "crate::compact::single")]
    expectations: Vec<f32>,
    /// Reactant AO population directed along the forming bonds, in track order.
    /// Absent on legacy diagrams and when there is no retained mirror.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        with = "crate::compact::single"
    )]
    forming_weights: Vec<f32>,
    samples: usize,
    /// Present when the geometry keeps no mirror throughout the scan.
    pub unavailable: Option<String>,
}

fn complete_tracks(d: &WalshDiagram) -> bool {
    !d.tracks.is_empty()
        && d.frames.iter().enumerate().all(|(k, f)| {
            let mut seen: Vec<_> = f
                .channels
                .iter()
                .map(|s| vec![false; s.energies_hartree.len()])
                .collect();
            for track in &d.tracks {
                let Some(slot) = track
                    .levels
                    .get(k)
                    .and_then(|&level| seen.get_mut(track.channel)?.get_mut(level as usize))
                else {
                    return false;
                };
                if std::mem::replace(slot, true) {
                    return false;
                }
            }
            seen.iter().flatten().all(|v| *v)
        })
}

impl ScanSymmetry {
    /// A parity per mirror, in mirror order. Mixed values carry the measured expectation.
    pub fn parities(
        &self,
        track: usize,
        sample: usize,
    ) -> Option<impl Iterator<Item = Parity> + '_> {
        if self.mirrors.is_empty() || sample >= self.samples {
            return None;
        }
        let n = self.mirrors.len();
        let start = track
            .checked_mul(self.samples)?
            .checked_add(sample)?
            .checked_mul(n)?;
        Some(
            self.expectations
                .get(start..start.checked_add(n)?)?
                .iter()
                .copied()
                .map(Parity::from_expectation),
        )
    }

    /// Old scans can be recomputed from their retained geometries to supply these weights.
    pub fn has_forming_weights(&self) -> bool {
        !self.forming_weights.is_empty() || self.unavailable.is_some()
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.unavailable.as_ref().map_or(0, String::len)
            + (self.expectations.len() + self.forming_weights.len()) * 4
            + self
                .mirrors
                .iter()
                .map(|m| size_of_val(m.permutation.as_slice()) + size_of_val(m))
                .sum::<usize>()
    }

    pub(super) fn valid_for(&self, d: &WalshDiagram, p: &IrcPath) -> bool {
        let atoms = p.trajectory.numbers.len();
        !p.forming_distances_angstrom.is_empty()
            && self.samples == d.frames.len()
            && self.samples == p.steps()
            && complete_tracks(d)
            && self.unavailable.is_some() == self.mirrors.is_empty()
            && d.tracks
                .len()
                .checked_mul(self.samples)
                .and_then(|n| n.checked_mul(self.mirrors.len()))
                == Some(self.expectations.len())
            && (self.forming_weights.is_empty() || self.forming_weights.len() == d.tracks.len())
            && self.forming_weights.iter().all(|x| (0.0..=1.0).contains(x))
            && self.expectations.iter().all(|x| x.is_finite())
            && self.mirrors.iter().all(|m| {
                m.permutation.len() == atoms
                    && (glam::DVec3::from(m.normal).length_squared() - 1.).abs() < 1e-8
                    && m.permutation.iter().enumerate().all(|(i, &j)| {
                        m.permutation.get(j) == Some(&i)
                            && p.trajectory.numbers[i] == p.trajectory.numbers[j]
                            && p.trajectory.isotopes.get(i) == p.trajectory.isotopes.get(j)
                    })
            })
    }
}

impl WalshDiagram {
    /// Label followed coefficient rows using every mirror retained at every geometry.
    /// Publication is atomic even if cancellation occurs during AO integration.
    pub fn label_scan(
        &mut self,
        path: &IrcPath,
        forming: &[[usize; 2]],
        canceled: impl Fn() -> bool,
    ) -> Result<(), Error> {
        let missing =
            || Error::Invalid("Missing scan geometry or tracked orbital coefficients".into());
        let check = || {
            if canceled() {
                Err(Error::Invalid("Path orbital analysis canceled".into()))
            } else {
                Ok(())
            }
        };
        check()?;
        if path.forming_distances_angstrom.len() != path.steps()
            || self.frames.len() != path.steps()
            || !complete_tracks(self)
        {
            return Err(missing());
        }
        let first = path.orbital_frame(0).ok_or_else(missing)?;
        let mut mirrors = planes::candidates(
            &first.numbers,
            &first.isotopes,
            &first.positions_angstrom,
            &path
                .orbital_frame(path.steps() - 1)
                .ok_or_else(missing)?
                .positions_angstrom,
            DISTANCE_TOLERANCE,
        );
        for k in 1..path.steps() {
            check()?;
            let f = path.orbital_frame(k).ok_or_else(missing)?;
            mirrors.retain(|m| m.retained(&f.positions_angstrom, DISTANCE_TOLERANCE));
        }
        let samples = self.frames.len();
        let count = self
            .tracks
            .len()
            .checked_mul(samples)
            .and_then(|n| n.checked_mul(mirrors.len()))
            .filter(|&n| n <= crate::MAX_COMPACT_VALUES)
            .ok_or_else(missing)?;
        let mut expectations = vec![0.; count];
        let mut forming_weights = Vec::new();
        let unavailable = mirrors
            .is_empty()
            .then(|| "No mirror plane is retained throughout the scan".into());
        if unavailable.is_none() {
            for (k, f) in self.frames.iter().enumerate() {
                check()?;
                let xyz = path
                    .orbital_frame(f.path_index)
                    .ok_or_else(missing)?
                    .positions_angstrom;
                let b = f.basis.as_ref().ok_or_else(missing)?;
                let approach = (k == 0)
                    .then(|| ao::Approach::new(b, &xyz, forming))
                    .transpose()?;
                let metric = overlap::matrix(b, &xyz, b, &xyz, &canceled)?;
                let maps = mirrors
                    .iter()
                    .map(|m| ao::shell_map(b, m))
                    .collect::<Result<Vec<_>, _>>()?;
                for (t, track) in self.tracks.iter().enumerate() {
                    check()?;
                    let c = self.coefficients(track, k).ok_or_else(missing)?;
                    if c.is_empty() || metric.len() != c.len() * c.len() {
                        return Err(missing());
                    }
                    let sc: Vec<f64> = metric
                        .chunks_exact(c.len())
                        .map(|row| row.iter().zip(c).map(|(s, &c)| s * f64::from(c)).sum())
                        .collect();
                    let norm: f64 = sc.iter().zip(c).map(|(s, &c)| s * f64::from(c)).sum();
                    if norm <= 0. || !norm.is_finite() {
                        return Err(missing());
                    }
                    if let Some(approach) = &approach {
                        forming_weights.push(approach.population(c, &sc, norm));
                    }
                    for (m, map) in maps.iter().enumerate() {
                        expectations[(t * samples + k) * maps.len() + m] =
                            ao::expectation(c, &sc, norm, map);
                    }
                }
            }
        }
        self.symmetry = Some(ScanSymmetry {
            mirrors,
            expectations,
            forming_weights,
            samples,
            unavailable,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
