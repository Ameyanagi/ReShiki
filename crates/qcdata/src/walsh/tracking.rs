//! Follow spatial orbitals within each spin channel by maximum total absolute overlap.
use super::{OrbitalFrame, Spectrum, WalshDiagram, overlap};
use crate::Error;
use serde::{Deserialize, Serialize};

const DEGENERATE_GAP_HARTREE: f64 = 1e-7;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CharacterTrack {
    /// Index into each sampled frame's channels.
    pub channel: usize,
    /// Energy-order orbital at each sampled frame.
    pub levels: Vec<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub character: Option<super::OrbitalCharacter>,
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
    /// IRC trajectory index of the smallest sampled gap around this encounter.
    pub frame_index: usize,
    pub gap_hartree: f64,
    pub kind: CrossingKind,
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
                })
            })
            .collect();
        let mut encounters = vec![];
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
                let overlaps = mo_overlaps(n, &s, &a.coefficients, &b.coefficients, &canceled)?;
                let assigned = assignment(&overlaps, n, &canceled)?;
                for lower in 0..n - 1 {
                    let upper = lower + 1;
                    let pair = [
                        overlaps[lower * n + lower].abs(),
                        overlaps[lower * n + upper].abs(),
                        overlaps[upper * n + lower].abs(),
                        overlaps[upper * n + upper].abs(),
                    ];
                    let swapped = assigned[lower] == upper && assigned[upper] == lower;
                    let kept = assigned[lower] == lower && assigned[upper] == upper;
                    // A pair must compete for the same two levels. Two nearly
                    // zero overlaps to unrelated orbitals are not ambiguity.
                    let ambiguous =
                        pair.as_chunks::<2>().0.iter().all(|r| {
                            r[0].min(r[1]) >= 0.8 * r[0].max(r[1]) && r[0].max(r[1]) > 0.45
                        });
                    if swapped || (kept && ambiguous) {
                        let kind = if swapped && pair[0].max(pair[3]) < 0.02 {
                            CrossingKind::UnresolvedExchange
                        } else {
                            CrossingKind::AvoidedCandidate
                        };
                        encounters.push((channel, lower, k, kind));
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
        let mut crossings = Vec::new();
        for (channel, lower, k, kind) in encounters {
            let gap = |i: usize| self.gap(i, channel, lower);
            let mut m = if gap(k) < gap(k - 1) { k } else { k - 1 };
            // Descend to the adjacent minimum, never past an intervening maximum.
            while m > 0 && gap(m - 1) < gap(m) {
                m -= 1;
            }
            while m + 1 < self.frames.len() && gap(m + 1) < gap(m) {
                m += 1;
            }
            // Resolve a numerically degenerate interval once, below.
            if gap(m) <= DEGENERATE_GAP_HARTREE {
                continue;
            }
            crossings.push(Crossing {
                channel,
                lower_level: lower as u32,
                frame_index: self.frames[m].path_index,
                gap_hartree: gap(m),
                kind,
            });
        }
        // An exact sampled contact can occur with independent, perfectly
        // trackable characters. Record the contact even without any rank swap.
        for channel in 0..spins {
            for lower in 0..n - 1 {
                let gaps: Vec<_> = (0..self.frames.len())
                    .map(|k| (k, self.gap(k, channel, lower)))
                    .collect();
                for interval in gaps.chunk_by(|a, b| {
                    (a.1 <= DEGENERATE_GAP_HARTREE) == (b.1 <= DEGENERATE_GAP_HARTREE)
                }) {
                    if interval[0].1 > DEGENERATE_GAP_HARTREE || interval.len() == gaps.len() {
                        continue;
                    }
                    let &(k, gap) = interval.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
                    crossings.push(Crossing {
                        channel,
                        lower_level: lower as u32,
                        frame_index: self.frames[k].path_index,
                        gap_hartree: gap,
                        kind: CrossingKind::Degenerate,
                    });
                }
            }
        }
        crossings.sort_by_key(|e| {
            (
                e.frame_index,
                e.channel,
                e.lower_level,
                match e.kind {
                    CrossingKind::Degenerate => 0,
                    CrossingKind::AvoidedCandidate => 1,
                    CrossingKind::UnresolvedExchange => 2,
                },
            )
        });
        crossings.dedup_by_key(|e| (e.frame_index, e.channel, e.lower_level));
        self.tracks = tracks;
        self.crossings = crossings;
        Ok(())
    }

    fn gap(&self, k: usize, channel: usize, lower: usize) -> f64 {
        let e = &self.frames[k].channels[channel].energies_hartree;
        e[lower + 1] - e[lower]
    }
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
