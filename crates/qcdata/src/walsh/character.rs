//! Qualitative endpoint and saddle orbital labels and saddle reaction-center participation.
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
pub struct OrbitalLabel {
    #[serde(default)]
    pub kind: OrbitalKind,
    pub name: String,
    /// The largest gross populations, in descending order (up to three atoms).
    pub atoms: Vec<AtomPopulation>,
    pub pair: Option<PairPopulation>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrbitalKind {
    #[default]
    Unknown, // A previously saved label without structured character.
    Atom,
    LonePair,
    Sigma,
    SigmaStar,
    Pi,
    PiStar,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OrbitalCharacter {
    #[serde(flatten)]
    pub label: OrbitalLabel,
    /// Fraction of the positive gross population on atoms in forming/breaking bonds.
    pub reacting_weight: f64,
    pub energy_span_hartree: f64,
    pub score_hartree: f64,
}

impl std::ops::Deref for OrbitalCharacter {
    type Target = OrbitalLabel;
    fn deref(&self) -> &Self::Target {
        &self.label
    }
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

    /// Label the start, saddle and end at their own geometries. Rank by the
    /// full energy span times the reacting-atom participation at the saddle.
    pub fn characterize(
        &mut self,
        ts_index: usize,
        geometry: impl Fn(usize) -> Option<Vec<[f64; 3]>>,
        symbols: &[&str],
        changes: &[[usize; 2]],
        canceled: impl Fn() -> bool,
    ) -> Result<(), Error> {
        let invalid = || Error::Invalid("Incomplete spectrum for path orbital populations".into());
        let saddle = self
            .frames
            .iter()
            .position(|f| f.path_index == ts_index)
            .ok_or_else(invalid)?;
        let last = self.frames.len() - 1;
        let mut reacting = vec![false; symbols.len()];
        for &atom in changes.iter().flatten() {
            *reacting.get_mut(atom).ok_or_else(invalid)? = true;
        }
        let mut samples = vec![0, saddle, last];
        samples.dedup();
        for sample in samples {
            let xyz = geometry(self.frames[sample].path_index)
                .filter(|p| p.len() == symbols.len())
                .ok_or_else(invalid)?;
            let basis = self.frames[sample].basis.as_ref().ok_or_else(invalid)?;
            let metric = overlap::matrix(basis, &xyz, basis, &xyz, &canceled)?;
            let ao_atom: Vec<_> = basis
                .shells
                .iter()
                .flat_map(|s| std::iter::repeat_n(s.atom as usize, s.n_functions()))
                .collect();
            let analysis = PopulationAnalysis {
                xyz: &xyz,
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
                let (set, level) = self.spectrum(track, sample).ok_or_else(invalid)?;
                let width = ao_atom.len();
                let row = set
                    .coefficients
                    .get(level * width..(level + 1) * width)
                    .ok_or_else(invalid)?;
                let occupation = *set.occupations.get(level).ok_or_else(invalid)?
                    + set.shared_beta.get(level).copied().unwrap_or(0.);
                let (label, reacting_weight) = analysis.label(row, occupation)?;
                if sample == 0 {
                    self.tracks[i].start_character = Some(label.clone());
                }
                if sample == last {
                    self.tracks[i].end_character = Some(label.clone());
                }
                if sample == saddle {
                    let mut min = f64::INFINITY;
                    let mut max = f64::NEG_INFINITY;
                    for k in 0..self.frames.len() {
                        let (s, j) = self.spectrum(&self.tracks[i], k).ok_or_else(invalid)?;
                        min = min.min(s.energies_hartree[j]);
                        max = max.max(s.energies_hartree[j]);
                    }
                    let span = max - min;
                    self.tracks[i].character = Some(OrbitalCharacter {
                        label,
                        reacting_weight,
                        energy_span_hartree: span,
                        score_hartree: span * reacting_weight,
                    });
                }
            }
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
    fn label(&self, row: &[f32], occupation: f64) -> Result<(OrbitalLabel, f64), Error> {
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
        let (kind, name) = if let Some(pair) =
            pair.filter(|p| p.population.abs() >= 0.06 && p.atoms.iter().all(|&a| gross[a] >= 0.10))
        {
            let [a, b] = pair.atoms;
            let pi = pi_dominant(self.basis, self.xyz, row, a, b)
                && pi_dominant(self.basis, self.xyz, row, b, a);
            let kind = match (pi, pair.population < 0.) {
                (true, true) => OrbitalKind::PiStar,
                (true, false) => OrbitalKind::Pi,
                (false, true) => OrbitalKind::SigmaStar,
                (false, false) => OrbitalKind::Sigma,
            };
            let symbol = if pi { "π" } else { "σ" };
            let star = if pair.population < 0. { "*" } else { "" };
            (
                kind,
                format!("{symbol}{star} {}–{}", atom_label(a), atom_label(b)),
            )
        } else {
            let a = largest[0].atom;
            if occupation > 0.5
                && matches!(
                    self.symbols[a],
                    "N" | "O" | "F" | "P" | "S" | "Cl" | "Se" | "Br" | "I"
                )
            {
                (OrbitalKind::LonePair, format!("n {}", atom_label(a)))
            } else {
                (OrbitalKind::Atom, atom_label(a))
            }
        };
        Ok((
            OrbitalLabel {
                kind,
                name,
                atoms: largest,
                pair,
            },
            reacting_weight,
        ))
    }
}

/// Components transforming as |m|=1 around the bond axis. For real pure d
/// functions the traceless symmetric tensor T has unit Frobenius norm;
/// its mixed axial/transverse part has squared norm 2 |(I−uuᵀ)Tu|².
pub(super) fn pi_vector<T: Copy + Into<f64>>(
    shell: &crate::Shell,
    c: &[T],
    axis: glam::DVec3,
) -> glam::DVec3 {
    use glam::DVec3;
    use std::f64::consts::{FRAC_1_SQRT_2, SQRT_2};
    let v = match shell.l {
        1 => DVec3::new(c[0].into(), c[1].into(), c[2].into()),
        2 if shell.pure => {
            // Canonical real harmonics: xy, yz, z², xz, x²−y².
            let [xy, yz, z2, xz, x2y2] = std::array::from_fn(|i| c[i].into() * FRAC_1_SQRT_2);
            let z = z2 / 3_f64.sqrt();
            SQRT_2
                * DVec3::new(
                    (x2y2 - z) * axis.x + xy * axis.y + xz * axis.z,
                    xy * axis.x + (-x2y2 - z) * axis.y + yz * axis.z,
                    xz * axis.x + yz * axis.y + 2. * z * axis.z,
                )
        }
        _ => return DVec3::ZERO,
    };
    v - axis * v.dot(axis)
}

/// For an individually classified orbital, require more than 60% of the
/// local AO weight to have π symmetry about the actual bond axis.
pub(super) fn pi_dominant(
    basis: &BasisSet,
    xyz: &[[f64; 3]],
    row: &[f32],
    a: usize,
    b: usize,
) -> bool {
    let Some(axis) = (glam::DVec3::from(xyz[b]) - glam::DVec3::from(xyz[a])).try_normalize() else {
        return false;
    };
    let mut total = 0.;
    let mut transverse = 0.;
    let mut start = 0;
    for shell in &basis.shells {
        let end = start + shell.n_functions();
        if shell.atom as usize == a {
            let c = &row[start..end];
            total += c.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
            transverse += pi_vector(shell, c, axis).length_squared();
        }
        start = end;
    }
    total > 0. && transverse > 0.6 * total
}
