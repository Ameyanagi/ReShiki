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
pub(super) const DEGENERATE_HARTREE: f64 = 1e-4;

#[derive(Clone, Debug, PartialEq)]
pub struct PathSymmetry {
    /// Planes found at the path's saddle, in the order labels use.
    pub mirrors: Vec<Mirror>,
    /// Track-major, then sample-major, then mirror-major expectations.
    expectations: Vec<f32>,
    /// Track-major |⟨ψ(k−1)|ψ(k)⟩| per sample, 1 at the first.
    steps: Vec<f32>,
    /// Track-major AO population directed along the forming bonds, per sample: how
    /// much an orbital takes part in the reaction there.
    forming: Vec<f32>,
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

    /// How much of a track's orbital points along the forming bonds at a sample.
    pub fn forming(&self, track: usize, sample: usize) -> Option<f32> {
        if sample >= self.samples {
            return None;
        }
        self.forming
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
        (self.expectations.len() + self.steps.len() + self.forming.len()) * 4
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
    /// S·ψ on the geometry itself, and ⟨ψ|ψ⟩.
    metric: Vec<Vec<f64>>,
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
        let mut metric_rows = Vec::with_capacity(orbitals.len());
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
            metric_rows.push(sc);
        }
        Ok(Self {
            map: ao::reflection_map(basis, plane.normal)?,
            images,
            metric: metric_rows,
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

/// One orbital's state in a degenerate block: its value under each mirror, and its
/// coefficients over the block's orbitals.
pub(super) type BlockState = (Vec<f64>, Vec<f64>);

/// The mirrors diagonalized together inside a degenerate block: they commute, so a
/// generic combination Σ cₘσₘ has one eigenbasis whose states carry every mirror's
/// label at once. Diagonalizing each mirror alone could pair signs no state has.
/// `matrices` holds ⟨ψ_a|σₘψ_b⟩ per mirror, `previous` each orbital's values at the
/// previous sample per mirror. Each orbital takes the eigenstate it carries most, ties
/// going to the signs it had before; the result is, per orbital, that state's value
/// under each mirror and its coefficients over the block.
pub(super) fn block_values(
    matrices: &[Vec<Vec<f64>>],
    previous: &[Vec<Option<f32>>],
) -> Result<Vec<BlockState>, Error> {
    let n = matrices.first().map_or(0, Vec::len);
    let element = |m: &[Vec<f64>], i: usize, j: usize| (m[i][j] + m[j][i]) / 2.;
    // Irrational weights keep distinct label combinations apart.
    let weight = |m: usize| std::f64::consts::FRAC_1_SQRT_2.powi(m as i32) * (1. + 0.1 * m as f64);
    let combined = Matrix::from_fn(n, n, |i, j| {
        matrices
            .iter()
            .enumerate()
            .map(|(m, matrix)| weight(m) * element(matrix, i, j))
            .sum()
    });
    let eigen = Eigen::symmetric(combined)?;
    // Each mirror's value on each eigenstate: vᵀ σₘ v.
    let labels: Vec<Vec<f64>> = (0..n)
        .map(|j| {
            let v = eigen.vectors.col(j);
            matrices
                .iter()
                .map(|matrix| {
                    (0..n)
                        .flat_map(|a| (0..n).map(move |b| (a, b)))
                        .map(|(a, b)| v[a] * element(matrix, a, b) * v[b])
                        .sum::<f64>()
                        .clamp(-1., 1.)
                })
                .collect()
        })
        .collect();
    let mut pairs: Vec<(f64, usize, usize)> = (0..n)
        .flat_map(|i| (0..n).map(move |j| (i, j)))
        .map(|(i, j)| {
            let agrees = previous[i]
                .iter()
                .zip(&labels[j])
                .filter(|(p, value)| p.is_some_and(|p| f64::from(p).signum() == value.signum()))
                .count();
            (eigen.vectors.col(j)[i].powi(2) + 1e-6 * agrees as f64, i, j)
        })
        .collect();
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut values = vec![None; n];
    let mut taken = vec![false; n];
    for (_, i, j) in pairs {
        if values[i].is_none() && !taken[j] {
            values[i] = Some((labels[j].clone(), eigen.vectors.col(j).to_vec()));
            taken[j] = true;
        }
    }
    Ok(values
        .into_iter()
        .enumerate()
        .map(|(i, v)| {
            v.unwrap_or_else(|| {
                let own = (0..n).map(|a| f64::from(u8::from(a == i))).collect();
                (vec![0.; matrices.len()], own)
            })
        })
        .collect())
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
        forming: &[[usize; 2]],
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
        let mut participation = vec![0_f32; self.tracks.len() * samples];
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
            let reflections = mirrors
                .iter()
                .map(|mirror| Reflection::new(b, &xyz, &mirror.refit(&xyz), &orbitals, &canceled))
                .collect::<Result<Vec<_>, _>>()?;
            for (m, reflection) in reflections.iter().enumerate() {
                for t in 0..self.tracks.len() {
                    expectations[index(t, k, m)] = reflection.value(&orbitals, t, t) as f32;
                }
            }
            let approach = (!forming.is_empty())
                .then(|| ao::Approach::new(b, &xyz, forming))
                .transpose()?;
            if let (Some(reflection), Some(approach)) = (reflections.first(), &approach) {
                for (t, c) in orbitals.iter().enumerate() {
                    participation[t * samples + k] =
                        approach.population(c, &reflection.metric[t], reflection.norms[t]);
                }
            }
            for block in self.degenerate_blocks(k) {
                let matrices: Vec<Vec<Vec<f64>>> = reflections
                    .iter()
                    .map(|reflection| {
                        block
                            .iter()
                            .map(|&a| {
                                block
                                    .iter()
                                    .map(|&c| reflection.value(&orbitals, a, c))
                                    .collect()
                            })
                            .collect()
                    })
                    .collect();
                let previous: Vec<Vec<Option<f32>>> = block
                    .iter()
                    .map(|&t| {
                        (0..mirrors.len())
                            .map(|m| k.checked_sub(1).map(|j| expectations[index(t, j, m)]))
                            .collect()
                    })
                    .collect();
                for (&t, (values, state)) in block.iter().zip(block_values(&matrices, &previous)?) {
                    for (m, value) in values.into_iter().enumerate() {
                        expectations[index(t, k, m)] = value as f32;
                    }
                    // Participation in the same symmetry-adapted state as the labels.
                    if let (Some(reflection), Some(approach)) = (reflections.first(), &approach) {
                        let nao = orbitals.first().map_or(0, |c| c.len());
                        let mut c = vec![0_f32; nao];
                        let mut sc = vec![0_f64; nao];
                        for (&member, &weight) in block.iter().zip(&state) {
                            for (x, &y) in c.iter_mut().zip(orbitals[member]) {
                                *x += (weight * f64::from(y)) as f32;
                            }
                            for (x, &y) in sc.iter_mut().zip(&reflection.metric[member]) {
                                *x += weight * y;
                            }
                        }
                        let norm: f64 = sc.iter().zip(&c).map(|(s, &c)| s * f64::from(c)).sum();
                        if norm > 0. {
                            participation[t * samples + k] = approach.population(&c, &sc, norm);
                        }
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
            forming: participation,
            samples,
        })
    }

    /// Tracks of one channel whose energies at a sample lie within
    /// [`DEGENERATE_HARTREE`] of their neighbours, in blocks of two or more.
    pub(super) fn degenerate_blocks(&self, sample: usize) -> Vec<Vec<usize>> {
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
