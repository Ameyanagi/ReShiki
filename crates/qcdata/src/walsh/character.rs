//! Qualitative orbital labels and reaction-center participation at the saddle.
use super::{CharacterTrack, WalshDiagram, overlap};
use crate::{BasisSet, Error};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AtomPopulation {
    pub atom: usize,
    /// Gross Mulliken population for one normalized spatial orbital.
    pub population: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairPopulation {
    pub atoms: [usize; 2],
    /// Signed overlap population, including both off-diagonal blocks.
    pub population: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrbitalCharacter {
    pub name: String,
    /// The largest gross populations, in descending order (up to three atoms).
    pub atoms: Vec<AtomPopulation>,
    pub pair: Option<PairPopulation>,
    /// Fraction of the positive gross population on atoms in forming/breaking bonds.
    pub reacting_weight: f64,
    pub energy_span_hartree: f64,
    pub score_hartree: f64,
}

pub struct TrackPoint<'a> {
    pub path_index: usize,
    pub coordinate: f64,
    pub level: usize,
    pub energy_hartree: f64,
    /// Total spatial occupation for shared orbitals, spin occupation for UHF.
    pub occupation: f64,
    pub basis: Option<&'a BasisSet>,
    pub coefficients: Option<&'a [f32]>,
}

impl WalshDiagram {
    pub fn point(&self, track: &CharacterTrack, sample: usize) -> Option<TrackPoint<'_>> {
        let frame = self.frames.get(sample)?;
        let (set, level) = self.spectrum(track, sample)?;
        Some(TrackPoint {
            path_index: frame.path_index,
            coordinate: frame.coordinate,
            level,
            energy_hartree: set.energies_hartree[level],
            occupation: *set.occupations.get(level)?
                + set.shared_beta.get(level).copied().unwrap_or(0.),
            basis: frame.basis.as_ref(),
            coefficients: self.coefficients(track, sample),
        })
    }

    /// Name at a single, reproducible geometry (the saddle). Rank by the full
    /// track's energy span times its participation on the reaction center there.
    pub fn characterize(
        &mut self,
        ts_index: usize,
        xyz: &[[f64; 3]],
        symbols: &[&str],
        changes: &[[usize; 2]],
        canceled: impl Fn() -> bool,
    ) -> Result<(), Error> {
        let invalid = || Error::Invalid("Incomplete spectrum for path orbital populations".into());
        if symbols.len() != xyz.len() || changes.iter().flatten().any(|&i| i >= xyz.len()) {
            return Err(invalid());
        }
        let sample = self
            .frames
            .iter()
            .position(|f| f.path_index == ts_index)
            .ok_or_else(invalid)?;
        let basis = self.frames[sample].basis.as_ref().ok_or_else(invalid)?;
        let metric = overlap::matrix(basis, xyz, basis, xyz, &canceled)?;
        let ao_atom: Vec<_> = basis
            .shells
            .iter()
            .flat_map(|s| std::iter::repeat_n(s.atom as usize, s.n_functions()))
            .collect();
        let mut reacting = vec![false; xyz.len()];
        for &atom in changes.iter().flatten() {
            reacting[atom] = true;
        }
        let analysis = PopulationAnalysis {
            xyz,
            symbols,
            basis,
            metric: &metric,
            ao_atom: &ao_atom,
            reacting: &reacting,
        };
        for i in 0..self.tracks.len() {
            if canceled() {
                return Err(Error::Invalid("Path orbital analysis canceled".into()));
            }
            let track = &self.tracks[i];
            let point = self.point(track, sample).ok_or_else(invalid)?;
            let row = point
                .coefficients
                .filter(|r| r.len() == ao_atom.len())
                .ok_or_else(invalid)?;
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for k in 0..self.frames.len() {
                let (s, j) = self.spectrum(track, k).ok_or_else(invalid)?;
                let e = s.energies_hartree[j];
                min = min.min(e);
                max = max.max(e);
            }
            self.tracks[i].character =
                Some(analysis.character(row, point.occupation, max - min)?);
        }
        Ok(())
    }
}

struct PopulationAnalysis<'a> {
    xyz: &'a [[f64; 3]],
    symbols: &'a [&'a str],
    basis: &'a BasisSet,
    metric: &'a [f64],
    ao_atom: &'a [usize],
    reacting: &'a [bool],
}

impl PopulationAnalysis<'_> {
    fn character(
        &self,
        row: &[f32],
        occupation: f64,
        span: f64,
    ) -> Result<OrbitalCharacter, Error> {
        let n = row.len();
        let atoms = self.xyz.len();
        let mut gross = vec![0.; atoms];
        let mut pairs = vec![0.; atoms * atoms];
        for (i, &ci) in row.iter().enumerate() {
            let a = self.ao_atom[i];
            gross[a] += f64::from(ci).powi(2) * self.metric[i * n + i];
            for (j, &cj) in row[..i].iter().enumerate() {
                let b = self.ao_atom[j];
                let half = f64::from(ci) * f64::from(cj) * self.metric[i * n + j];
                gross[a] += half;
                gross[b] += half;
                if a != b {
                    pairs[a.min(b) * atoms + a.max(b)] += 2. * half;
                }
            }
        }
        let norm: f64 = gross.iter().sum();
        if !norm.is_finite() || norm <= 1e-12 {
            return Err(Error::Invalid(
                "Orbital has zero or non-finite Mulliken norm".into(),
            ));
        }
        for x in &mut gross {
            *x /= norm;
        }
        let mut total_positive = 0.;
        let mut active = 0.;
        for (&p, &is_active) in gross.iter().zip(self.reacting) {
            total_positive += p.max(0.);
            if is_active {
                active += p.max(0.);
            }
        }
        let reacting_weight = active / total_positive;
        let mut largest: Vec<_> = gross
            .iter()
            .enumerate()
            .map(|(atom, &population)| AtomPopulation { atom, population })
            .collect();
        largest.sort_by(|a, b| b.population.total_cmp(&a.population));
        largest.truncate(3);
        let pair = pairs
            .iter()
            .enumerate()
            .filter(|(_, p)| **p != 0.)
            .max_by(|(_, x), (_, y)| x.abs().total_cmp(&y.abs()))
            .map(|(i, &value)| PairPopulation {
                atoms: [i / atoms, i % atoms],
                population: value / norm,
            });
        let atom_label = |a: usize| format!("{}{}", self.symbols[a], a + 1);
        // Require two populated centers and a visible overlap population before
        // assigning a bond. This avoids calling a polarized lone pair a bond
        // on the strength of a small tail on its neighbor.
        let name = if let Some(pair) =
            pair.filter(|p| p.population.abs() >= 0.06 && p.atoms.iter().all(|&a| gross[a] >= 0.10))
        {
            let [a, b] = pair.atoms;
            let pi = self.transverse_p(row, a, b) && self.transverse_p(row, b, a);
            let kind = if pi { "π" } else { "σ" };
            let star = if pair.population < 0. { "*" } else { "" };
            format!("{kind}{star} {}–{}", atom_label(a), atom_label(b))
        } else {
            let a = largest[0].atom;
            if occupation > 0.5
                && matches!(
                    self.symbols[a],
                    "N" | "O" | "F" | "P" | "S" | "Cl" | "Se" | "Br" | "I"
                )
            {
                format!("n {}", atom_label(a))
            } else {
                atom_label(a)
            }
        };
        Ok(OrbitalCharacter {
            name,
            atoms: largest,
            pair,
            reacting_weight,
            energy_span_hartree: span,
            score_hartree: span * reacting_weight,
        })
    }

    /// On each center, the transverse p component must dominate *all* local
    /// AO coefficient weight. The projection follows the actual bond axis.
    fn transverse_p(&self, row: &[f32], a: usize, b: usize) -> bool {
        let axis: [f64; 3] = std::array::from_fn(|k| self.xyz[b][k] - self.xyz[a][k]);
        let r2 = axis.iter().map(|x| x * x).sum::<f64>();
        if r2 <= 1e-14 {
            return false;
        }
        let mut total = 0.;
        let mut transverse = 0.;
        let mut start = 0;
        for shell in &self.basis.shells {
            let end = start + shell.n_functions();
            let c = &row[start..end];
            if shell.atom as usize == a {
                let weight = c.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
                total += weight;
                if shell.l == 1 {
                    let parallel = c
                        .iter()
                        .zip(axis)
                        .map(|(&x, d)| f64::from(x) * d)
                        .sum::<f64>();
                    transverse += weight - parallel.powi(2) / r2;
                }
            }
            start = end;
        }
        total > 0. && transverse > 0.6 * total
    }
}
