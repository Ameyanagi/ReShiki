//! Follow spatial orbitals within each spin channel by maximum total absolute overlap.
use super::{OrbitalFrame, Spectrum, WalshDiagram, overlap};
use crate::Error;
use serde::{Deserialize, Serialize};

// Geometry/SCF noise can split symmetry partners by several microhartrees.
const DEGENERATE_GAP_HARTREE: f64 = 3e-5;

/// Below this |⟨ψ(k−1)|ψ(k)⟩| a line does not carry over between two samples.
pub const CARRIED: f32 = 0.5;
/// A step steeper than this, in eV, carries over only with [`CONFIRMED`] overlap.
pub const STEEP_EV: f64 = 2.;
pub const CONFIRMED: f32 = 0.8;

/// Whether a line carries over a step with this overlap and energy change in eV: a
/// line drawn across a weak or unconfirmed steep step would jump between orbitals.
pub fn carries_over(step: f32, jump_ev: f64) -> bool {
    step >= CARRIED && (jump_ev <= STEEP_EV || step >= CONFIRMED)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharacterTrack {
    /// Index into each sampled frame's channels.
    pub channel: usize,
    /// Energy-order orbital at each sampled frame.
    pub levels: Vec<u32>,
    /// |⟨ψ(k−1)|ψ(k)⟩| between neighbouring samples, 1 at the first: how well the
    /// line's identity carries over. Empty in diagrams followed before it was kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character: Option<super::OrbitalCharacter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_character: Option<super::OrbitalLabel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_character: Option<super::OrbitalLabel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrossingKind {
    /// Adjacent ranks exchanged with observable mixing, or their assignment was ambiguous.
    AvoidedCandidate,
    /// Almost pure characters exchanged order between samples. Either an unresolved
    /// narrow avoided crossing or a crossing of independent states is consistent with this.
    UnresolvedExchange,
    /// Sampled degeneracy, including distinct characters with an unchanged assignment.
    Degenerate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Crossing {
    pub channel: usize,
    pub lower_level: u32,
    /// Position in WalshDiagram::frames at the minimum gap.
    #[serde(default = "missing_sample")]
    pub sample: usize,
    /// Indices in WalshDiagram::tracks, in ascending track id order.
    #[serde(default = "missing_tracks")]
    pub tracks: [usize; 2],
    /// IRC trajectory index of the smallest sampled gap around this encounter.
    pub frame_index: usize,
    pub gap_hartree: f64,
    pub kind: CrossingKind,
}

fn missing_sample() -> usize {
    usize::MAX
}
fn missing_tracks() -> [usize; 2] {
    [usize::MAX; 2]
}

impl WalshDiagram {
    pub fn new(frames: Vec<OrbitalFrame>) -> Self {
        Self {
            frames,
            symmetry: None,
            tracks: vec![],
            crossings: vec![],
            ibos: vec![],
            ibo_warning: None,
            ibo_empty: false,
            primitive_cutoff: None,
        }
    }

    pub fn coefficients(&self, track: &CharacterTrack, sample: usize) -> Option<&[f32]> {
        self.spectrum(track, sample).and_then(|(s, i)| {
            let n = s.energies_hartree.len();
            s.coefficients
                .get(i.checked_mul(n)?..(i + 1).checked_mul(n)?)
        })
    }

    /// |⟨ψ(k−1)|ψ(k)⟩| of every followed orbital across every step, track-major with
    /// one value per sample (1 at the first): how well a line's identity carries over
    /// from one sampled geometry to the next. The orbitals are orthonormal on their
    /// own geometry, so the AO overlap between neighbours is the only metric needed.
    pub fn step_overlaps(
        &self,
        geometry: impl Fn(usize) -> Option<Vec<[f64; 3]>>,
        canceled: impl Fn() -> bool,
    ) -> Result<Vec<f32>, Error> {
        let missing = || Error::Invalid("Missing path geometry or orbital coefficients".into());
        let samples = self.frames.len();
        let mut steps = vec![1_f32; self.tracks.len() * samples];
        let mut xyz = match self.frames.first() {
            Some(f) => geometry(f.path_index).ok_or_else(missing)?,
            None => return Ok(steps),
        };
        for k in 1..samples {
            let (old, new) = (&self.frames[k - 1], &self.frames[k]);
            let next = geometry(new.path_index).ok_or_else(missing)?;
            let s = overlap::matrix(
                old.basis.as_ref().ok_or_else(missing)?,
                &xyz,
                new.basis.as_ref().ok_or_else(missing)?,
                &next,
                &canceled,
            )?;
            for (t, track) in self.tracks.iter().enumerate() {
                stopped(&canceled)?;
                let (a, b) = (
                    self.coefficients(track, k - 1).ok_or_else(missing)?,
                    self.coefficients(track, k).ok_or_else(missing)?,
                );
                let value: f64 = a
                    .iter()
                    .zip(s.chunks_exact(b.len()))
                    .map(|(&ca, row)| {
                        f64::from(ca)
                            * row
                                .iter()
                                .zip(b)
                                .map(|(x, &cb)| x * f64::from(cb))
                                .sum::<f64>()
                    })
                    .sum();
                steps[t * samples + k] = value.abs() as f32;
            }
            xyz = next;
        }
        Ok(steps)
    }

    /// |⟨ψ(k−1)|ψ(k)⟩| of a track at a sample: kept by the tracker, else `None`.
    pub fn step(&self, track: &CharacterTrack, sample: usize) -> Option<f32> {
        track.steps.get(sample).copied()
    }

    /// Steps where a frontier line, HOMO−2 … LUMO+2 of the first channel, does not
    /// [`carries_over`]: by the sample after the step.
    pub fn weak_steps(
        &self,
        geometry: impl Fn(usize) -> Option<Vec<[f64; 3]>>,
        canceled: impl Fn() -> bool,
    ) -> Result<Vec<usize>, Error> {
        let measured = if self
            .tracks
            .iter()
            .all(|t| t.steps.len() == self.frames.len())
        {
            None
        } else {
            Some(self.step_overlaps(geometry, canceled)?)
        };
        let samples = self.frames.len();
        let step = |t: usize, k: usize| match &measured {
            Some(steps) => steps.get(t * samples + k).copied(),
            None => self.tracks.get(t).and_then(|track| self.step(track, k)),
        };
        Ok((1..samples)
            .filter(|&k| {
                let Some(s) = self.frames[k - 1].channels.first() else {
                    return false;
                };
                let filled = (0..s.occupations.len())
                    .filter(|&i| {
                        s.occupations[i] + s.shared_beta.get(i).copied().unwrap_or(0.) > 0.5
                    })
                    .count();
                let window = filled.saturating_sub(3)..filled + 2;
                self.tracks.iter().enumerate().any(|(t, track)| {
                    let energy = |k: usize| {
                        let (s, level) = self.spectrum(track, k)?;
                        s.energies_hartree.get(level).copied()
                    };
                    track.channel == 0
                        && track
                            .levels
                            .get(k - 1)
                            .is_some_and(|&l| window.contains(&(l as usize)))
                        && step(t, k).zip(energy(k - 1)).zip(energy(k)).is_some_and(
                            |((step, before), after)| {
                                !carries_over(step, (after - before).abs() * crate::HARTREE_TO_EV)
                            },
                        )
                })
            })
            .collect())
    }

    pub fn spectrum(&self, track: &CharacterTrack, sample: usize) -> Option<(&Spectrum, usize)> {
        let channel = self.frames.get(sample)?.channels.get(track.channel)?;
        let i = *track.levels.get(sample)? as usize;
        (i < channel.energies_hartree.len()).then_some((channel, i))
    }

    /// Follow levels and orient coefficient rows in place. Distances and centers
    /// are taken from the actual sampled frames, including non-uniform steps.
    pub fn follow(
        &mut self,
        geometry: impl Fn(usize) -> Option<Vec<[f64; 3]>>,
        canceled: impl Fn() -> bool,
    ) -> Result<(), Error> {
        self.follow_from(0, geometry, canceled)
    }

    /// Keep the signs and degenerate eigenvectors at the given sample and
    /// follow outwards in both directions. Track IDs start in its energy order.
    pub fn follow_from(
        &mut self,
        reference: usize,
        geometry: impl Fn(usize) -> Option<Vec<[f64; 3]>>,
        canceled: impl Fn() -> bool,
    ) -> Result<(), Error> {
        let invalid = || {
            Error::Invalid(
                "Path tracking needs complete orbital rows and sampled geometries".into(),
            )
        };
        let samples = self.frames.len();
        let anchor = self.frames.get(reference).ok_or_else(invalid)?;
        let n = anchor
            .channels
            .first()
            .ok_or_else(invalid)?
            .energies_hartree
            .len();
        let spins = anchor.channels.len();
        let square = n
            .checked_mul(n)
            .filter(|&v| v > 0 && v <= crate::MAX_COEFFICIENTS)
            .ok_or_else(invalid)?;
        if self.frames.iter().any(|f| {
            f.basis.as_ref().is_none_or(|b| {
                b.shells
                    .iter()
                    .map(crate::Shell::n_functions)
                    .sum::<usize>()
                    != n
            }) || f.channels.len() != spins
                || f.channels.iter().any(|s| {
                    s.coefficients.len() != square
                        || s.energies_hartree.len() != n
                        || s.coefficients.iter().any(|x| !x.is_finite())
                        || s.energies_hartree.iter().any(|x| !x.is_finite())
                })
        }) {
            return Err(invalid());
        }
        let mut tracks: Vec<_> = (0..spins)
            .flat_map(|channel| {
                (0..n).map(move |i| CharacterTrack {
                    channel,
                    levels: vec![i as u32; samples],
                    steps: vec![1.; samples],
                    character: None,
                    start_character: None,
                    end_character: None,
                })
            })
            .collect();
        let mut encounters = vec![];
        let mut contacts = std::collections::BTreeMap::<[usize; 2], Vec<(usize, f64)>>::new();
        let mut xyz = geometry(anchor.path_index).ok_or_else(invalid)?;
        // Step k always belongs to the gap between k-1 and k, even when
        // following backwards. Only the destination's rows are reoriented.
        for k in (1..=reference).rev().chain(reference + 1..samples) {
            let (before, after) = self.frames.split_at_mut(k);
            let (old, new, source, destination) = if k <= reference {
                (&after[0], &mut before[k - 1], k, k - 1)
            } else {
                (&before[k - 1], &mut after[0], k - 1, k)
            };
            if k == reference + 1 && reference != 0 {
                xyz = geometry(old.path_index).ok_or_else(invalid)?;
            }
            let next = geometry(new.path_index).ok_or_else(invalid)?;
            let s = overlap::matrix(
                old.basis.as_ref().ok_or_else(invalid)?,
                &xyz,
                new.basis.as_ref().ok_or_else(invalid)?,
                &next,
                &canceled,
            )?;
            for (channel, (a, b)) in old.channels.iter().zip(&mut new.channels).enumerate() {
                let mut overlaps = mo_overlaps(n, &s, &a.coefficients, &b.coefficients, &canceled)?;
                let mut assigned = assignment(&overlaps, n, &canceled)?;
                align_blocks(a, b, &mut overlaps, &mut assigned, &canceled)?;
                let mut ids = vec![0; n];
                for (offset, track) in tracks[channel * n..(channel + 1) * n].iter().enumerate() {
                    ids[track.levels[source] as usize] = channel * n + offset;
                }
                for i in 0..n {
                    for j in i + 1..n {
                        let (x, y) = (assigned[i], assigned[j]);
                        let inverted = x > y;
                        if !inverted && (j != i + 1 || y != x + 1) {
                            continue;
                        }
                        let previous_gap = a.energies_hartree[j] - a.energies_hartree[i];
                        let next_gap = (b.energies_hartree[y] - b.energies_hartree[x]).abs();
                        if previous_gap <= DEGENERATE_GAP_HARTREE
                            && next_gap <= DEGENERATE_GAP_HARTREE
                        {
                            continue;
                        }
                        let direct = [overlaps[i * n + x].abs(), overlaps[j * n + y].abs()];
                        let other = [overlaps[i * n + y].abs(), overlaps[j * n + x].abs()];
                        let ambiguous = (0..2).all(|r| {
                            let hi = direct[r].max(other[r]);
                            hi > 0.45 && direct[r].min(other[r]) >= 0.8 * hi
                        });
                        if inverted || ambiguous {
                            let kind = if inverted && other[0].max(other[1]) < 0.02 {
                                CrossingKind::UnresolvedExchange
                            } else {
                                CrossingKind::AvoidedCandidate
                            };
                            let mut pair = [ids[i], ids[j]];
                            pair.sort_unstable();
                            encounters.push((pair, k, kind));
                        }
                    }
                }
                for track in &mut tracks[channel * n..(channel + 1) * n] {
                    let i = track.levels[source] as usize;
                    let j = assigned[i];
                    if overlaps[i * n + j] < 0. {
                        for c in &mut b.coefficients[j * n..(j + 1) * n] {
                            *c = -*c;
                        }
                    }
                    track.levels[destination] = j as u32;
                    track.steps[k] = overlaps[i * n + j].abs() as f32;
                }
            }
            xyz = next;
        }
        // Track identities, rather than fixed ranks, determine both the gap and
        // the encounter. Distinct inversions may share a sample and a lower rank.
        let gap = |pair: [usize; 2], k: usize| {
            let [i, j] = pair.map(|t| tracks[t].levels[k] as usize);
            let e = &self.frames[k].channels[tracks[pair[0]].channel].energies_hartree;
            (e[i] - e[j]).abs()
        };
        let event = |pair: [usize; 2], sample: usize, kind| Crossing {
            channel: tracks[pair[0]].channel,
            lower_level: pair
                .map(|t| tracks[t].levels[sample])
                .into_iter()
                .min()
                .unwrap(),
            sample,
            tracks: pair,
            frame_index: self.frames[sample].path_index,
            gap_hartree: gap(pair, sample),
            kind,
        };
        let mut crossings = Vec::new();
        for (pair, k, kind) in encounters {
            let mut m = if gap(pair, k) < gap(pair, k - 1) {
                k
            } else {
                k - 1
            };
            while m > 0 && gap(pair, m - 1) < gap(pair, m) {
                m -= 1;
            }
            while m + 1 < self.frames.len() && gap(pair, m + 1) < gap(pair, m) {
                m += 1;
            }
            if gap(pair, m) > DEGENERATE_GAP_HARTREE {
                crossings.push(event(pair, m, kind));
            }
        }
        for (k, frame) in self.frames.iter().enumerate() {
            for (channel, spectrum) in frame.channels.iter().enumerate() {
                let mut ids = vec![0; n];
                for (offset, t) in tracks[channel * n..(channel + 1) * n].iter().enumerate() {
                    ids[t.levels[k] as usize] = channel * n + offset;
                }
                for (i, e) in spectrum.energies_hartree.windows(2).enumerate() {
                    if e[1] - e[0] <= DEGENERATE_GAP_HARTREE {
                        let mut pair = [ids[i], ids[i + 1]];
                        pair.sort_unstable();
                        contacts.entry(pair).or_default().push((k, e[1] - e[0]));
                    }
                }
            }
        }
        for (pair, samples) in contacts {
            for run in samples.chunk_by(|a, b| b.0 == a.0 + 1) {
                if run.len() != self.frames.len() {
                    let (m, _) = run.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                    crossings.push(event(pair, *m, CrossingKind::Degenerate));
                }
            }
        }
        crossings.sort_by_key(|e| {
            (
                e.sample,
                e.channel,
                e.tracks,
                match e.kind {
                    CrossingKind::Degenerate => 0,
                    CrossingKind::AvoidedCandidate => 1,
                    CrossingKind::UnresolvedExchange => 2,
                },
            )
        });
        crossings.dedup_by_key(|e| (e.sample, e.tracks));
        self.tracks = tracks;
        self.crossings = crossings;
        Ok(())
    }
}

// Within a degenerate eigenspace individual eigenvectors have arbitrary
// orientation. For M = Cold S Cnewᵀ = U Σ Vᵀ, R = U Vᵀ maximizes
// tr(M Rᵀ). Apply R to the new rows and the same change of basis to overlaps.
fn align_blocks(
    old: &Spectrum,
    new: &mut Spectrum,
    overlaps: &mut [f64],
    assigned: &mut [usize],
    canceled: &impl Fn() -> bool,
) -> Result<(), Error> {
    let n = assigned.len();
    // Intersect the old and new energy blocks by the preliminary assignment:
    // a doublet can survive even when a third member joins or leaves.
    let blocks = |energies: &[f64]| {
        let mut start = 0;
        energies
            .iter()
            .enumerate()
            .map(|(i, e)| {
                if e - energies[start] > DEGENERATE_GAP_HARTREE {
                    start = i;
                }
                start
            })
            .collect::<Vec<_>>()
    };
    let old_blocks = blocks(&old.energies_hartree);
    let new_blocks = blocks(&new.energies_hartree);
    let mut groups = std::collections::BTreeMap::<(usize, usize), Vec<usize>>::new();
    for (i, &j) in assigned.iter().enumerate() {
        groups
            .entry((old_blocks[i], new_blocks[j]))
            .or_default()
            .push(i);
    }
    for source in groups.values().filter(|g| g.len() > 1) {
        stopped(canceled)?;
        let size = source.len();
        let mut target: Vec<_> = source.iter().map(|&i| assigned[i]).collect();
        target.sort_unstable();
        let old_overlaps: &[f64] = overlaps;
        let m: Vec<f64> = source
            .iter()
            .flat_map(|&i| target.iter().map(move |&j| old_overlaps[i * n + j]))
            .collect();
        let (rotation, _) = polar(&m, size)
            .ok_or_else(|| Error::Invalid("Degenerate orbital alignment failed".into()))?;
        // R × (new rows), and (overlap columns) × Rᵀ.
        let mixed = |i: usize, value: &dyn Fn(usize) -> f64| {
            (0..size)
                .map(|l| rotation[i * size + l] * value(l))
                .sum::<f64>()
        };
        let mut aligned = vec![0.; size * n];
        let mut aligned_overlaps = vec![0.; n * size];
        for i in 0..size {
            for j in 0..n {
                aligned[i * n + j] = mixed(i, &|l| f64::from(new.coefficients[target[l] * n + j]));
                aligned_overlaps[j * size + i] = mixed(i, &|l| overlaps[j * n + target[l]]);
            }
        }
        for i in 0..size {
            assigned[source[i]] = target[i];
            for j in 0..n {
                new.coefficients[target[i] * n + j] = aligned[i * n + j] as f32;
                overlaps[j * n + target[i]] = aligned_overlaps[j * size + i];
            }
        }
    }
    Ok(())
}

/// The orthogonal polar factor U Vᵀ of a small square row-major matrix, from a
/// one-sided Jacobi SVD (A V = U Σ). Directions with no singular value are
/// completed to an orthonormal U. The minimum singular value tells the IBO
/// tracker when a preceding occupied space no longer projects reliably.
pub(super) fn polar(m: &[f64], k: usize) -> Option<(Vec<f64>, f64)> {
    if m.len() != k * k || m.iter().any(|x| !x.is_finite()) {
        return None;
    }
    let mut a = m.to_vec();
    let mut v = vec![0.; k * k];
    for i in 0..k {
        v[i * k + i] = 1.;
    }
    let rotate = |x: &mut [f64], p: usize, q: usize, c: f64, s: f64| {
        for i in 0..k {
            let (xp, xq) = (x[i * k + p], x[i * k + q]);
            x[i * k + p] = c * xp - s * xq;
            x[i * k + q] = s * xp + c * xq;
        }
    };
    for _ in 0..64 {
        let mut converged = true;
        for p in 0..k {
            for q in p + 1..k {
                let (mut alpha, mut beta, mut gamma) = (0., 0., 0.);
                for i in 0..k {
                    let (x, y) = (a[i * k + p], a[i * k + q]);
                    alpha += x * x;
                    beta += y * y;
                    gamma += x * y;
                }
                if gamma.abs() <= 1e-15 * (alpha * beta).sqrt() || gamma == 0. {
                    continue;
                }
                converged = false;
                let zeta = (beta - alpha) / (2. * gamma);
                let t = zeta.signum() / (zeta.abs() + (1. + zeta * zeta).sqrt());
                let c = 1. / (1. + t * t).sqrt();
                rotate(&mut a, p, q, c, c * t);
                rotate(&mut v, p, q, c, c * t);
            }
        }
        if converged {
            break;
        }
    }
    // Columns of A are U Σ. Normalize the nonzero ones; complete the rest.
    let norm = |x: &[f64], j: usize| (0..k).map(|i| x[i * k + j].powi(2)).sum::<f64>().sqrt();
    let singular: Vec<_> = (0..k).map(|j| norm(&a, j)).collect();
    let largest = singular.iter().copied().fold(0., f64::max);
    let smallest = singular.iter().copied().fold(f64::INFINITY, f64::min);
    let mut u = vec![0.; k * k];
    let mut missing = vec![];
    for (j, &sigma) in singular.iter().enumerate() {
        if sigma > 1e-12 * largest.max(1e-300) {
            for i in 0..k {
                u[i * k + j] = a[i * k + j] / sigma;
            }
        } else {
            missing.push(j);
        }
    }
    let mut candidates = 0..k;
    for j in missing {
        loop {
            let e = candidates.next()?;
            let mut column: Vec<f64> = (0..k).map(|i| f64::from(u8::from(i == e))).collect();
            for other in 0..k {
                let dot: f64 = (0..k).map(|i| u[i * k + other] * column[i]).sum();
                for (i, x) in column.iter_mut().enumerate() {
                    *x -= dot * u[i * k + other];
                }
            }
            let length = column.iter().map(|x| x * x).sum::<f64>().sqrt();
            if length > 1e-6 {
                for (i, x) in column.iter().enumerate() {
                    u[i * k + j] = x / length;
                }
                break;
            }
        }
    }
    Some((
        (0..k * k)
            .map(|ij| {
                let (i, j) = (ij / k, ij % k);
                (0..k).map(|l| u[i * k + l] * v[j * k + l]).sum()
            })
            .collect(),
        smallest,
    ))
}

pub(super) fn stopped(canceled: &impl Fn() -> bool) -> Result<(), Error> {
    if canceled() {
        Err(Error::Invalid("Path orbital analysis canceled".into()))
    } else {
        Ok(())
    }
}

pub(super) fn mo_overlaps(
    n: usize,
    metric: &[f64],
    old: &[f32],
    new: &[f32],
    canceled: &impl Fn() -> bool,
) -> Result<Vec<f64>, Error> {
    let mut result = Vec::with_capacity((old.len() / n) * (new.len() / n));
    let mut weighted = vec![0.; n];
    for orbital in old.chunks_exact(n) {
        stopped(canceled)?;
        weighted.fill(0.);
        for (&c, s) in orbital.iter().zip(metric.chunks_exact(n)) {
            for (v, &x) in weighted.iter_mut().zip(s) {
                *v += f64::from(c) * x;
            }
        }
        for row in new.chunks_exact(n) {
            result.push(
                weighted
                    .iter()
                    .zip(row)
                    .map(|(x, &c)| x * f64::from(c))
                    .sum(),
            );
        }
    }
    if result.iter().any(|x: &f64| !x.is_finite()) {
        return Err(Error::Invalid(
            "Non-finite molecular orbital overlap".into(),
        ));
    }
    Ok(result)
}

/// Shortest augmenting path Hungarian assignment, minimizing −|overlap|.
/// Ascending order breaks exact ties reproducibly; signs never enter the cost.
pub(super) fn assignment(
    overlap: &[f64],
    n: usize,
    canceled: &impl Fn() -> bool,
) -> Result<Vec<usize>, Error> {
    let mut u = vec![0.; n + 1];
    let mut v = vec![0.; n + 1];
    let mut owner = vec![0; n + 1];
    let mut via = vec![0; n + 1];
    for row in 1..=n {
        stopped(canceled)?;
        owner[0] = row;
        let mut col = 0;
        let mut distance = vec![f64::INFINITY; n + 1];
        let mut used = vec![false; n + 1];
        loop {
            used[col] = true;
            let i = owner[col];
            let mut delta = f64::INFINITY;
            let mut next = 0;
            for j in 1..=n {
                if used[j] {
                    continue;
                }
                let cost = -overlap[(i - 1) * n + j - 1].abs() - u[i] - v[j];
                if cost < distance[j] {
                    distance[j] = cost;
                    via[j] = col;
                }
                if distance[j] < delta {
                    delta = distance[j];
                    next = j;
                }
            }
            for j in 0..=n {
                if used[j] {
                    u[owner[j]] += delta;
                    v[j] -= delta;
                } else {
                    distance[j] -= delta;
                }
            }
            col = next;
            if owner[col] == 0 {
                break;
            }
        }
        while col != 0 {
            let prev = via[col];
            owner[col] = owner[prev];
            col = prev;
        }
    }
    let mut out = vec![0; n];
    for j in 1..=n {
        out[owner[j] - 1] = j - 1;
    }
    Ok(out)
}

#[cfg(test)]
mod polar_tests {
    use super::polar;

    fn product(a: &[f64], b: &[f64], k: usize, transpose_a: bool) -> Vec<f64> {
        (0..k * k)
            .map(|ij| {
                let (i, j) = (ij / k, ij % k);
                (0..k)
                    .map(|l| {
                        let x = if transpose_a {
                            a[l * k + i]
                        } else {
                            a[i * k + l]
                        };
                        x * b[l * k + j]
                    })
                    .sum()
            })
            .collect()
    }

    fn close(a: &[f64], b: &[f64]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-10)
    }

    #[test]
    fn the_polar_factor_is_the_closest_rotation() {
        let identity = |k: usize| -> Vec<f64> {
            (0..k * k)
                .map(|ij| f64::from(u8::from(ij / k == ij % k)))
                .collect()
        };
        for (k, m) in [
            (2, vec![0.6, 0.8, -0.8, 0.6]),
            (2, vec![0.3, -0.9, 0.7, 0.2]),
            (3, vec![0.2, 0.9, -0.1, 0.8, -0.3, 0.4, 0.1, 0.2, 0.95]),
            (
                4,
                vec![
                    0.1, 0.7, 0.0, 0.6, 0.9, 0.0, 0.2, 0.1, 0.0, 0.5, 0.8, -0.2, 0.3, 0.0, -0.4,
                    0.7,
                ],
            ),
        ] {
            let (r, smallest) = polar(&m, k).unwrap();
            assert!(smallest > 0.);
            assert!(close(&product(&r, &r, k, true), &identity(k)), "{r:?}");
            // Rᵀ M = V Σ Vᵀ is symmetric with a non-negative diagonal: R maximizes tr(Rᵀ M).
            let s = product(&r, &m, k, true);
            for i in 0..k {
                assert!(s[i * k + i] >= -1e-12);
                for j in 0..k {
                    assert!((s[i * k + j] - s[j * k + i]).abs() < 1e-10, "{s:?}");
                }
            }
        }
        // An already orthogonal block is its own polar factor.
        let rotation = [0.6, 0.8, -0.8, 0.6];
        assert!(close(&polar(&rotation, 2).unwrap().0, &rotation));
        // A missing direction is completed to a rotation.
        let (r, smallest) = polar(&[1., 0., 0., 0.], 2).unwrap();
        assert_eq!(smallest, 0.);
        assert!(close(&product(&r, &r, 2, true), &identity(2)));
        assert!((r[0] - 1.).abs() < 1e-12);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn assignment_maximizes_total_overlap_with_reproducible_ties() {
        assert_eq!(
            assignment(&[0.8, 0.7, 0.7, 0.1], 2, &|| false).unwrap(),
            [1, 0]
        );
        assert_eq!(assignment(&[0.5; 4], 2, &|| false).unwrap(), [0, 1]);
    }
}
