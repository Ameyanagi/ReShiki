//! Mirror parities along a relaxed path, such as an IRC, whose geometry may leave the
//! mirror. Each sample refits the plane for one fixed atom permutation and reflects
//! every AO to the mirror image of its own centre, so an orbital on atoms that left the
//! plane loses its parity; where |⟨ψ|σ|ψ⟩| falls below [`KEPT`] its label is not
//! trusted. Within a degenerate block σ is diagonalized first: a degenerate pair can
//! come back from the solver as (S ± A)/√2.
use super::super::ibo::dense::{Eigen, Matrix};
use super::{Mirror, ao, overlap, planes};
use crate::walsh::WalshDiagram;
use crate::{BasisSet, Error, IrcPath};
use glam::DVec3;

/// |⟨ψ|σ|ψ⟩| at or above this keeps an S or A label on a relaxed path.
pub const KEPT: f32 = 0.8;
/// Orbitals of one channel within this many hartree form a degenerate block.
const DEGENERATE_HARTREE: f64 = 1e-4;

#[derive(Clone, Debug, PartialEq)]
pub struct PathSymmetry {
    /// Planes found at the path's saddle, in the order labels use.
    pub mirrors: Vec<Mirror>,
    /// Track-major, then sample-major, then mirror-major expectations.
    expectations: Vec<f32>,
    /// Track-major |⟨ψ(k−1)|ψ(k)⟩| per sample, 1 at the first.
    steps: Vec<f32>,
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

    /// How well a line carries over from the previous sample to this one.
    pub fn step(&self, track: usize, sample: usize) -> Option<f32> {
        if sample >= self.samples {
            return None;
        }
        self.steps
            .get(track.checked_mul(self.samples)? + sample)
            .copied()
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
        (self.expectations.len() + self.steps.len()) * 4
            + self
                .mirrors
                .iter()
                .map(|m| size_of_val(m.permutation.as_slice()) + size_of_val(m))
                .sum::<usize>()
    }
}

fn centroid(xyz: &[[f64; 3]]) -> DVec3 {
    xyz.iter().copied().map(DVec3::from).sum::<DVec3>() / xyz.len().max(1) as f64
}

impl Mirror {
    /// The plane for this permutation that best fits a geometry: its normal is the
    /// principal axis of every exchanged pair's separation taken together, oriented
    /// like this plane's normal, so no single pair can flip it. A permutation that
    /// moves no atom keeps its normal.
    pub fn refit(&self, xyz: &[[f64; 3]]) -> Mirror {
        let reference = DVec3::from(self.normal);
        let mut spread = [[0.; 3]; 3];
        for (i, &j) in self.permutation.iter().enumerate().filter(|&(i, &j)| i < j) {
            let (Some(&a), Some(&b)) = (xyz.get(i), xyz.get(j)) else {
                continue;
            };
            let d = DVec3::from(a) - DVec3::from(b);
            for (r, row) in spread.iter_mut().enumerate() {
                for (c, x) in row.iter_mut().enumerate() {
                    *x += d[r] * d[c];
                }
            }
        }
        let normal = Eigen::symmetric(Matrix::from_fn(3, 3, |r, c| spread[r][c]))
            .ok()
            .filter(|e| e.values.last().is_some_and(|&v| v > 1e-12))
            .and_then(|e| DVec3::from_slice(e.vectors.col(2)).try_normalize())
            .map_or(reference, |n| if n.dot(reference) < 0. { -n } else { n });
        Mirror {
            normal: normal.to_array(),
            permutation: self.permutation.clone(),
        }
    }

    /// Every position reflected through this plane, which passes through their centroid.
    fn reflect(&self, xyz: &[[f64; 3]]) -> Vec<[f64; 3]> {
        let (center, n) = (centroid(xyz), DVec3::from(self.normal));
        xyz.iter()
            .map(|&p| {
                let p = DVec3::from(p);
                (p - 2. * n * n.dot(p - center)).to_array()
            })
            .collect()
    }

    /// Maps the forming bonds onto themselves, bond to bond, and exchanges at least
    /// one forming atom: a plane that fixes them all cannot tell their orbitals apart.
    pub(super) fn exchanges_forming_bonds(&self, forming: &[[usize; 2]]) -> bool {
        let bond = |[a, b]: [usize; 2]| [a.min(b), a.max(b)];
        let bonds: Vec<_> = forming.iter().copied().map(bond).collect();
        let image = |a: usize| self.permutation.get(a).copied();
        !bonds.is_empty()
            && bonds.iter().all(|&[a, b]| {
                image(a)
                    .zip(image(b))
                    .is_some_and(|(x, y)| bonds.contains(&bond([x, y])))
            })
            && bonds.iter().flatten().any(|&a| image(a) != Some(a))
    }
}

/// ⟨ψ_a|σψ_b⟩ / √(⟨ψ_a|ψ_a⟩⟨ψ_b|ψ_b⟩) for orbitals on one geometry. σψ is built from
/// each AO moved to the mirror image of its own centre, so an atom off the plane lowers
/// the value even where σ maps that atom onto itself.
pub(super) struct Reflection {
    map: Vec<ao::ShellMap>,
    /// ⟨χ'_k|ψ_b⟩ for the AOs χ' at the reflected centres.
    images: Vec<Vec<f64>>,
    norms: Vec<f64>,
}

impl Reflection {
    pub(super) fn new(
        basis: &BasisSet,
        xyz: &[[f64; 3]],
        plane: &Mirror,
        orbitals: &[&[f32]],
        canceled: &impl Fn() -> bool,
    ) -> Result<Self, Error> {
        let missing = || Error::Invalid("Missing path geometry or orbital coefficients".into());
        let metric = overlap::matrix(basis, xyz, basis, xyz, canceled)?;
        let crossed = overlap::matrix(basis, &plane.reflect(xyz), basis, xyz, canceled)?;
        let times = |matrix: &[f64], c: &[f32]| -> Vec<f64> {
            matrix
                .chunks_exact(c.len())
                .map(|row| row.iter().zip(c).map(|(s, &c)| s * f64::from(c)).sum())
                .collect()
        };
        let mut norms = Vec::with_capacity(orbitals.len());
        let mut images = Vec::with_capacity(orbitals.len());
        for &c in orbitals {
            if c.is_empty() || metric.len() != c.len() * c.len() {
                return Err(missing());
            }
            let sc = times(&metric, c);
            let norm: f64 = sc.iter().zip(c).map(|(s, &c)| s * f64::from(c)).sum();
            if norm <= 0. || !norm.is_finite() {
                return Err(missing());
            }
            norms.push(norm);
            images.push(times(&crossed, c));
        }
        Ok(Self {
            map: ao::reflection_map(basis, plane.normal)?,
            images,
            norms,
        })
    }

    pub(super) fn value(&self, orbitals: &[&[f32]], a: usize, b: usize) -> f64 {
        f64::from(ao::expectation(
            orbitals[a],
            &self.images[b],
            (self.norms[a] * self.norms[b]).sqrt(),
            &self.map,
        ))
    }
}

/// σ diagonalized inside a degenerate block: each orbital takes the eigenvalue whose
/// eigenvector it carries most, ties going to the sign it had at the previous sample.
pub(super) fn block_values(
    matrix: &[Vec<f64>],
    previous: &[Option<f32>],
) -> Result<Vec<f64>, Error> {
    let n = matrix.len();
    let eigen = Eigen::symmetric(Matrix::from_fn(n, n, |i, j| {
        (matrix[i][j] + matrix[j][i]) / 2.
    }))?;
    let mut pairs: Vec<(f64, usize, usize)> = (0..n)
        .flat_map(|i| (0..n).map(move |j| (i, j)))
        .map(|(i, j)| {
            let weight = eigen.vectors.col(j)[i].powi(2);
            let agrees =
                previous[i].is_some_and(|p| f64::from(p).signum() == eigen.values[j].signum());
            (weight + if agrees { 1e-6 } else { 0. }, i, j)
        })
        .collect();
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut values = vec![None; n];
    let mut taken = vec![false; n];
    for (_, i, j) in pairs {
        if values[i].is_none() && !taken[j] {
            values[i] = Some(eigen.values[j].clamp(-1., 1.));
            taken[j] = true;
        }
    }
    Ok(values.into_iter().map(|v| v.unwrap_or(0.)).collect())
}

impl WalshDiagram {
    /// Planes of the saddle, within `tolerance` Å, that map the forming bonds onto
    /// themselves and exchange at least one forming atom. The ends may leave the
    /// plane: their labels fade where the orbitals stop following it.
    pub fn path_mirrors(
        &self,
        path: &IrcPath,
        forming: &[[usize; 2]],
        tolerance: f64,
    ) -> Vec<Mirror> {
        let Some(ts) = path.orbital_frame(path.ts_index) else {
            return vec![];
        };
        planes::candidates(
            &ts.numbers,
            &ts.isotopes,
            &ts.positions_angstrom,
            &ts.positions_angstrom,
            tolerance,
        )
        .into_iter()
        .filter(|m| m.exchanges_forming_bonds(forming))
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
        let mut expectations = vec![0_f32; count];
        let index = |t: usize, k: usize, m: usize| (t * samples + k) * mirrors.len() + m;
        for (k, f) in self.frames.iter().enumerate() {
            if canceled() {
                return Err(Error::Invalid("Path symmetry canceled".into()));
            }
            let xyz = path
                .orbital_frame(f.path_index)
                .ok_or_else(missing)?
                .positions_angstrom;
            let b = f.basis.as_ref().ok_or_else(missing)?;
            let orbitals = self
                .tracks
                .iter()
                .map(|t| self.coefficients(t, k))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(missing)?;
            let blocks = self.degenerate_blocks(k);
            for (m, mirror) in mirrors.iter().enumerate() {
                let reflection =
                    Reflection::new(b, &xyz, &mirror.refit(&xyz), &orbitals, &canceled)?;
                for t in 0..self.tracks.len() {
                    expectations[index(t, k, m)] = reflection.value(&orbitals, t, t) as f32;
                }
                for block in &blocks {
                    let matrix: Vec<Vec<f64>> = block
                        .iter()
                        .map(|&a| {
                            block
                                .iter()
                                .map(|&c| reflection.value(&orbitals, a, c))
                                .collect()
                        })
                        .collect();
                    let previous: Vec<_> = block
                        .iter()
                        .map(|&t| k.checked_sub(1).map(|j| expectations[index(t, j, m)]))
                        .collect();
                    for (&t, value) in block.iter().zip(block_values(&matrix, &previous)?) {
                        expectations[index(t, k, m)] = value as f32;
                    }
                }
            }
        }
        let steps = self.step_overlaps(
            |i| path.orbital_frame(i).map(|f| f.positions_angstrom),
            &canceled,
        )?;
        Ok(PathSymmetry {
            mirrors: mirrors.to_vec(),
            expectations,
            steps,
            samples,
        })
    }

    /// Tracks of one channel whose energies at a sample lie within
    /// [`DEGENERATE_HARTREE`] of their neighbours, in blocks of two or more.
    fn degenerate_blocks(&self, sample: usize) -> Vec<Vec<usize>> {
        let mut tracks: Vec<(usize, f64, usize)> = self
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(t, track)| {
                let (spectrum, level) = self.spectrum(track, sample)?;
                Some((track.channel, *spectrum.energies_hartree.get(level)?, t))
            })
            .collect();
        tracks.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let mut blocks: Vec<Vec<usize>> = vec![];
        let mut last: Option<(usize, f64)> = None;
        for (channel, energy, t) in tracks {
            match (last, blocks.last_mut()) {
                (Some((c, e)), Some(block)) if c == channel && energy - e <= DEGENERATE_HARTREE => {
                    block.push(t)
                }
                _ => blocks.push(vec![t]),
            }
            last = Some((channel, energy));
        }
        blocks.retain(|b| b.len() > 1);
        blocks
    }
}
