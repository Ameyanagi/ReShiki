//! Follow spatial orbitals within each spin channel by maximum total absolute overlap.
use super::{OrbitalFrame, Spectrum, WalshDiagram, overlap};
use crate::Error;
use serde::{Deserialize, Serialize};

// Geometry/SCF noise can split symmetry partners by several microhartrees.
const DEGENERATE_GAP_HARTREE: f64 = 3e-5;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharacterTrack {
    /// Index into each sampled frame's channels.
    pub channel: usize,
    /// Energy-order orbital at each sampled frame.
    pub levels: Vec<u32>,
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
            tracks: vec![],
            crossings: vec![],
        }
    }

    pub fn coefficients(&self, track: &CharacterTrack, sample: usize) -> Option<&[f32]> {
        self.spectrum(track, sample).and_then(|(s, i)| {
            let n = s.energies_hartree.len();
            s.coefficients
                .get(i.checked_mul(n)?..(i + 1).checked_mul(n)?)
        })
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
        let invalid = || {
            Error::Invalid(
                "Path tracking needs complete orbital rows and sampled geometries".into(),
            )
        };
        let first = self.frames.first().ok_or_else(invalid)?;
        let n = first
            .channels
            .first()
            .ok_or_else(invalid)?
            .energies_hartree
            .len();
        let spins = first.channels.len();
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
                    levels: vec![i as u32],
                    character: None,
                    start_character: None,
                    end_character: None,
                })
            })
            .collect();
        let mut encounters = vec![];
        let mut contacts = std::collections::BTreeMap::<[usize; 2], Vec<(usize, f64)>>::new();
        let mut xyz = geometry(first.path_index).ok_or_else(invalid)?;
        for k in 1..self.frames.len() {
            let (before, after) = self.frames.split_at_mut(k);
            let old = &before[k - 1];
            let new = &mut after[0];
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
                    ids[track.levels[k - 1] as usize] = channel * n + offset;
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
                    let i = track.levels[k - 1] as usize;
                    let j = assigned[i];
                    if overlaps[i * n + j] < 0. {
                        for c in &mut b.coefficients[j * n..(j + 1) * n] {
                            *c = -*c;
                        }
                    }
                    track.levels.push(j as u32);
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
        let m = faer::Mat::from_fn(size, size, |i, j| overlaps[source[i] * n + target[j]]);
        let svd = m
            .svd()
            .map_err(|_| Error::Invalid("Degenerate orbital alignment failed".into()))?;
        let rotation = svd.U() * svd.V().transpose();
        let rows = faer::Mat::from_fn(size, n, |i, j| {
            f64::from(new.coefficients[target[i] * n + j])
        });
        let aligned = &rotation * rows;
        let columns = faer::Mat::from_fn(n, size, |i, j| overlaps[i * n + target[j]]);
        let aligned_overlaps = columns * rotation.transpose();
        for i in 0..size {
            assigned[source[i]] = target[i];
            for j in 0..n {
                new.coefficients[target[i] * n + j] = aligned[(i, j)] as f32;
                overlaps[j * n + target[i]] = aligned_overlaps[(j, i)];
            }
        }
    }
    Ok(())
}

fn stopped(canceled: &impl Fn() -> bool) -> Result<(), Error> {
    if canceled() {
        Err(Error::Invalid("Path orbital analysis canceled".into()))
    } else {
        Ok(())
    }
}

fn mo_overlaps(
    n: usize,
    metric: &[f64],
    old: &[f32],
    new: &[f32],
    canceled: &impl Fn() -> bool,
) -> Result<Vec<f64>, Error> {
    let mut result = Vec::with_capacity(n * n);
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
fn assignment(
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
