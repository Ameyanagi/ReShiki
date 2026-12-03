//! Mirror parities along a relaxed path, such as an IRC, whose geometry may leave the
//! mirror. Each sample refits the plane for one fixed atom permutation; where an orbital's
//! |⟨ψ|σ|ψ⟩| falls below [`KEPT`] its label is not trusted.
use super::{Mirror, ao, overlap, planes};
use crate::walsh::WalshDiagram;
use crate::{Error, IrcPath};
use glam::DVec3;

/// |⟨ψ|σ|ψ⟩| at or above this keeps an S or A label on a relaxed path.
pub const KEPT: f32 = 0.8;

#[derive(Clone, Debug, PartialEq)]
pub struct PathSymmetry {
    /// Planes found at the path's ends, in the order labels use.
    pub mirrors: Vec<Mirror>,
    /// Track-major, then sample-major, then mirror-major expectations.
    expectations: Vec<f32>,
    samples: usize,
}

impl PathSymmetry {
    pub fn expectation(&self, track: usize, sample: usize, mirror: usize) -> Option<f32> {
        if sample >= self.samples || mirror >= self.mirrors.len() {
            return None;
        }
        let index =
            (track.checked_mul(self.samples)? + sample).checked_mul(self.mirrors.len())? + mirror;
        self.expectations.get(index).copied()
    }

    /// 'S' or 'A', or '?' where the orbital no longer has the plane's symmetry.
    pub fn symbol(&self, track: usize, sample: usize, mirror: usize) -> Option<char> {
        let x = self.expectation(track, sample, mirror)?;
        Some(if x >= KEPT {
            'S'
        } else if x <= -KEPT {
            'A'
        } else {
            '?'
        })
    }

    pub fn heap_bytes(&self) -> usize {
        self.expectations.len() * 4
            + self
                .mirrors
                .iter()
                .map(|m| size_of_val(m.permutation.as_slice()) + size_of_val(m))
                .sum::<usize>()
    }
}

impl Mirror {
    /// The plane for this permutation that best fits a geometry: the mean exchanged-pair
    /// direction, oriented like this plane's normal. A permutation that moves no atom
    /// keeps its normal.
    pub fn refit(&self, xyz: &[[f64; 3]]) -> Mirror {
        let reference = DVec3::from(self.normal);
        let sum: DVec3 = self
            .permutation
            .iter()
            .enumerate()
            .filter(|&(i, &j)| i < j)
            .filter_map(|(i, &j)| {
                let d = DVec3::from(*xyz.get(i)?) - DVec3::from(*xyz.get(j)?);
                Some(if d.dot(reference) < 0. { -d } else { d })
            })
            .sum();
        Mirror {
            normal: sum.try_normalize().unwrap_or(reference).to_array(),
            permutation: self.permutation.clone(),
        }
    }
}

impl WalshDiagram {
    /// Planes of the saddle, within `tolerance` Å, that map every forming atom onto a
    /// forming atom and exchange at least one. A plane that fixes every forming atom
    /// cannot tell their orbitals apart. The ends may leave the plane: their labels
    /// fade where the orbitals stop following it.
    pub fn path_mirrors(
        &self,
        path: &IrcPath,
        forming: &[[usize; 2]],
        tolerance: f64,
    ) -> Vec<Mirror> {
        let Some(ts) = path.orbital_frame(path.ts_index) else {
            return vec![];
        };
        let reacting: Vec<usize> = forming.iter().flatten().copied().collect();
        planes::candidates(
            &ts.numbers,
            &ts.isotopes,
            &ts.positions_angstrom,
            &ts.positions_angstrom,
            tolerance,
        )
        .into_iter()
        .filter(|m| {
            !reacting.is_empty()
                && reacting
                    .iter()
                    .all(|a| m.permutation.get(*a).is_some_and(|b| reacting.contains(b)))
                && reacting.iter().any(|&a| m.permutation.get(a) != Some(&a))
        })
        .collect()
    }

    /// ⟨ψ|σ|ψ⟩ of every followed orbital at every sample, the plane refitted to each
    /// geometry. Nothing is stored on the diagram.
    pub fn label_path(
        &self,
        path: &IrcPath,
        mirrors: &[Mirror],
        canceled: impl Fn() -> bool,
    ) -> Result<PathSymmetry, Error> {
        let missing = || Error::Invalid("Missing path geometry or orbital coefficients".into());
        let samples = self.frames.len();
        let count = self
            .tracks
            .len()
            .checked_mul(samples)
            .and_then(|n| n.checked_mul(mirrors.len()))
            .filter(|&n| n <= crate::MAX_COMPACT_VALUES)
            .ok_or_else(missing)?;
        if !super::complete_tracks(self) {
            return Err(missing());
        }
        let mut expectations = vec![0.; count];
        for (k, f) in self.frames.iter().enumerate() {
            if canceled() {
                return Err(Error::Invalid("Path symmetry canceled".into()));
            }
            let xyz = path
                .orbital_frame(f.path_index)
                .ok_or_else(missing)?
                .positions_angstrom;
            let b = f.basis.as_ref().ok_or_else(missing)?;
            let metric = overlap::matrix(b, &xyz, b, &xyz, &canceled)?;
            let maps = mirrors
                .iter()
                .map(|m| ao::shell_map(b, &m.refit(&xyz)))
                .collect::<Result<Vec<_>, _>>()?;
            for (t, track) in self.tracks.iter().enumerate() {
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
                for (m, map) in maps.iter().enumerate() {
                    expectations[(t * samples + k) * maps.len() + m] =
                        ao::expectation(c, &sc, norm, map);
                }
            }
        }
        Ok(PathSymmetry {
            mirrors: mirrors.to_vec(),
            expectations,
            samples,
        })
    }
}
