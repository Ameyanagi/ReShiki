use super::{Parity, PathSymmetry, WalshDiagram};
use crate::HARTREE_TO_EV;
use crate::walsh::CharacterTrack;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Configuration {
    Thermal,
    /// Qualitative promotion on the same ground-state tracks. No excited-state energy is computed.
    Photoexcited,
}

/// A path's verdict, the samples it read, and whether the rigid path would settle
/// what this one could not.
#[derive(Clone, Debug, PartialEq)]
pub struct PathVerdict {
    pub verdict: Verdict,
    pub range: std::ops::RangeInclusive<usize>,
    pub rigid: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Forbidden {
        /// Reactant electron counts on the two tracks, more occupied first.
        occupations: [u8; 2],
        /// The track carrying more electrons in the reactant configuration.
        occupied_track: usize,
        /// The less occupied track. It can carry one electron in the promoted state.
        virtual_track: usize,
        distance_angstrom: f64,
        occupied_label: String,
        virtual_label: String,
        product_character: Option<String>,
    },
    Allowed {
        /// True when even the spectator tracks preserve the thermal occupied space.
        all_occupied_stay_occupied: bool,
        smallest_gap_ev: f64,
        distance_angstrom: f64,
    },
    Unknown {
        reason: String,
    },
}

impl Verdict {
    pub fn text(&self, config: Configuration) -> String {
        match self {
            Self::Unknown { reason } => reason.clone(),
            Self::Forbidden {
                distance_angstrom,
                occupied_label,
                virtual_label,
                product_character,
                occupations,
                ..
            } => {
                let product = product_character
                    .as_deref()
                    .map_or(String::new(), |name| format!(" → product {name}"));
                if config == Configuration::Photoexcited {
                    let [a, b] = occupations;
                    return format!(
                        "Symmetry-forbidden (qualitative promotion) · {a}e {occupied_label}{product} crosses {b}e {virtual_label} at {distance_angstrom:.2} Å"
                    );
                }
                format!(
                    "Symmetry-forbidden (thermal) · occupied {occupied_label}{product}, crosses empty {virtual_label} at {distance_angstrom:.2} Å"
                )
            }
            Self::Allowed {
                all_occupied_stay_occupied,
                smallest_gap_ev,
                ..
            } if config == Configuration::Thermal => {
                let correlation = if *all_occupied_stay_occupied {
                    "every occupied orbital stays occupied"
                } else {
                    "no forbidden crossing between reacting orbitals"
                };
                format!("Symmetry-allowed · {correlation} (smallest gap {smallest_gap_ev:.2} eV)")
            }
            Self::Allowed { .. } => {
                "Symmetry-allowed (qualitative promotion) · no reacting orbital changes occupation order"
                    .into()
            }
        }
    }
}

impl Configuration {
    fn occupation(self, level: usize, filled: usize) -> u8 {
        if self == Self::Photoexcited && (level == filled - 1 || level == filled) {
            1
        } else if level < filled {
            2
        } else {
            0
        }
    }
}

// Ten percent of one normalized spatial orbital in the forming-bond valence
// directions. This is a qualitative participation cutoff, shared by both configurations.
const ACTIVE_WEIGHT: f32 = 0.10;

impl WalshDiagram {
    // Rank from electron count, insensitive to Fermi smearing at a crossing.
    fn filled_levels(&self) -> Option<usize> {
        self.filled_levels_at(0)
    }

    fn filled_levels_at(&self, sample: usize) -> Option<usize> {
        let first = self.frames.get(sample)?;
        let [s] = first.channels.as_slice() else {
            return None;
        };
        if !s.shared_beta.is_empty() {
            return None;
        }
        let pairs = s.occupations.iter().sum::<f64>() * 0.5;
        let filled = pairs.round() as usize;
        (filled > 0 && filled < s.occupations.len() && (pairs - filled as f64).abs() < 1e-4)
            .then_some(filled)
    }

    /// Energy-order HOMO of a closed-shell scan, including when Fermi smearing
    /// gives the LUMO a nonzero thermal occupation.
    pub fn scan_homo(&self) -> Option<usize> {
        self.symmetry.as_ref()?;
        self.filled_levels()?.checked_sub(1)
    }

    /// Thermal SCF occupation, or the idealized promoted reactant configuration followed
    /// diabatically on the same tracks (including after their energy ranks exchange).
    pub fn scan_occupation(
        &self,
        config: Configuration,
        track: usize,
        sample: usize,
    ) -> Option<f64> {
        let t = self.tracks.get(track)?;
        self.spectrum(t, sample)?;
        if config == Configuration::Thermal {
            return Some(self.point(t, sample)?.occupation);
        }
        let filled = self.filled_levels()?;
        let level = *t.levels.first()? as usize;
        Some(f64::from(config.occupation(level, filled)))
    }

    /// Compare the product order of reacting tracks with different reactant occupations.
    /// Spectators can shift their exchange above or below the HOMO/LUMO gap.
    /// Locate the first symmetry-distinct crossing for a pair that ends inverted.
    /// When electron and hole both invert, report the exchange with the empty
    /// track first. Crossings between equally occupied tracks preserve the state.
    pub fn scan_verdict(&self, config: Configuration) -> Verdict {
        let unknown = |reason: &str| Verdict::Unknown {
            reason: reason.into(),
        };
        let Some(sym) = &self.symmetry else {
            return unknown("No scan symmetry labels are available");
        };
        if let Some(reason) = &sym.unavailable {
            return unknown(reason);
        }
        let Some(h) = self.filled_levels() else {
            return unknown("A closed-shell reactant with occupied and empty levels is required");
        };
        if !sym.has_forming_weights() {
            return unknown("Recompute the scan orbitals to measure forming-bond participation");
        }
        let active: Vec<usize> = (0..self.tracks.len())
            .zip(&sym.forming_weights)
            .filter(|(_, w)| **w >= ACTIVE_WEIGHT)
            .map(|(t, _)| t)
            .collect();
        let labels = |track: usize, sample: usize| {
            sym.parities(track, sample)
                .map(|p| p.map(Parity::symbol).collect::<String>())
                .unwrap_or_default()
        };
        self.correlate(config, h, &active, 0..=self.frames.len() - 1, &labels)
    }

    /// Orbitals that take part in the reaction at a sample: forming-bond participation
    /// at least [`ACTIVE_WEIGHT`]. A degenerate block takes part as a whole, by its
    /// total, so how the solver rotated its orbitals cannot change the answer.
    pub fn reacting(&self, symmetry: &PathSymmetry, sample: usize) -> Vec<usize> {
        let blocks = self.degenerate_blocks(sample);
        (0..self.tracks.len())
            .filter(|&t| {
                let members = blocks
                    .iter()
                    .find(|b| b.contains(&t))
                    .map_or_else(|| vec![t], Clone::clone);
                members
                    .iter()
                    .filter_map(|&m| symmetry.forming(m, sample))
                    .sum::<f32>()
                    >= ACTIVE_WEIGHT
            })
            .collect()
    }

    /// The Woodward–Hoffmann verdict on a relaxed path: the scan's rule, read on the
    /// stretch around the saddle where every reacting orbital keeps one resolved label
    /// over `mirrors` and carries over from frame to frame. Whatever that stretch
    /// cannot settle is [`PathVerdict::rigid`]: reacting orbitals that change order
    /// beyond it, or a filled and an empty one tied at one of its ends.
    pub fn path_verdict(
        &self,
        symmetry: &PathSymmetry,
        mirrors: &[usize],
        saddle: usize,
        config: Configuration,
    ) -> PathVerdict {
        let samples = self.frames.len();
        let undecided = |reason: &str, range: std::ops::RangeInclusive<usize>, rigid| PathVerdict {
            verdict: Verdict::Unknown {
                reason: reason.into(),
            },
            range,
            rigid,
        };
        let none = saddle..=saddle;
        let Some(h) = self.filled_levels_at(saddle) else {
            return undecided(
                "A closed-shell path with occupied and empty levels is required",
                none,
                false,
            );
        };
        let active = self.reacting(symmetry, saddle);
        if active.is_empty() {
            return undecided(
                "No orbital takes part in the forming bonds at the saddle",
                none,
                true,
            );
        }
        let labels = |track: usize, sample: usize| -> String {
            mirrors
                .iter()
                .map(|&m| symmetry.symbol(track, sample, m).unwrap_or('?'))
                .collect()
        };
        let kept = |k: usize| active.iter().all(|&t| !labels(t, k).contains('?'));
        if !kept(saddle) {
            return undecided("Symmetry is lost at the saddle", none, true);
        }
        let step = |t: usize, k: usize| {
            self.tracks
                .get(t)
                .and_then(|track| self.step(track, k))
                .or_else(|| symmetry.step(t, k))
        };
        let energy = |t: usize, k: usize| {
            let track = self.tracks.get(t)?;
            let (s, level) = self.spectrum(track, k)?;
            s.energies_hartree.get(level).copied()
        };
        // Every reacting line carries over the step into sample k.
        let carried = |k: usize| {
            active.iter().all(|&t| {
                step(t, k)
                    .zip(energy(t, k - 1))
                    .zip(energy(t, k))
                    .is_none_or(|((step, a), b)| {
                        crate::walsh::carries_over(step, (b - a).abs() * HARTREE_TO_EV)
                    })
            })
        };
        // The step into sample k keeps every reacting label resolved and unchanged.
        let same = |k: usize| kept(k) && active.iter().all(|&t| labels(t, k) == labels(t, k - 1));
        let mut first = saddle;
        while first > 0 && carried(first) && same(first) {
            first -= 1;
        }
        let mut last = saddle;
        while last + 1 < samples && carried(last + 1) && same(last + 1) {
            last += 1;
        }
        let range = first..=last;
        if first == saddle || last == saddle {
            return undecided("Symmetry holds only at the saddle", range, true);
        }
        // The carried path around the stretch, labels or not.
        let mut start = first;
        while start > 0 && carried(start) {
            start -= 1;
        }
        let mut end = last;
        while end + 1 < samples && carried(end + 1) {
            end += 1;
        }
        // Reacting orbitals that differ in filling at the stretch's start.
        let filled = |t: usize| self.tracks[t].levels[first] < h as u32;
        let pairs: Vec<(usize, usize)> = active
            .iter()
            .flat_map(|&a| active.iter().map(move |&b| (a, b)))
            .filter(|&(a, b)| filled(a) && !filled(b))
            .collect();
        let below =
            |a: usize, b: usize, k: usize| self.tracks[a].levels[k] < self.tracks[b].levels[k];
        let tied = |a: usize, b: usize, k: usize| {
            energy(a, k)
                .zip(energy(b, k))
                .is_some_and(|(x, y)| (x - y).abs() < super::path::DEGENERATE_HARTREE)
        };
        if pairs
            .iter()
            .any(|&(a, b)| tied(a, b, first) || tied(a, b, last))
        {
            return undecided(
                "A filled and an empty reacting orbital are degenerate at the ends",
                range,
                true,
            );
        }
        // An exchange beyond the stretch, where the labels cannot be read, is hidden.
        let hidden = pairs.iter().any(|&(a, b)| {
            below(a, b, first) != below(a, b, start) || below(a, b, last) != below(a, b, end)
        }) || (start > 0
            && kept(start - 1)
            && pairs
                .iter()
                .any(|&(a, b)| below(a, b, start) != below(a, b, start - 1)))
            || (end + 1 < samples
                && kept(end + 1)
                && pairs
                    .iter()
                    .any(|&(a, b)| below(a, b, end) != below(a, b, end + 1)));
        if hidden {
            return undecided(
                "The reacting orbitals exchange where their symmetry cannot be read",
                range,
                true,
            );
        }
        PathVerdict {
            verdict: self.correlate(config, h, &active, range.clone(), &labels),
            range,
            rigid: false,
        }
    }

    /// The shared rule: follow the reacting tracks with different occupations from
    /// the start to the end of `range` and find the first labelled exchange of a pair
    /// that ends inverted. `h` is the number of filled levels.
    fn correlate(
        &self,
        config: Configuration,
        h: usize,
        active: &[usize],
        range: std::ops::RangeInclusive<usize>,
        labels: &dyn Fn(usize, usize) -> String,
    ) -> Verdict {
        let unknown = |reason: &str| Verdict::Unknown {
            reason: reason.into(),
        };
        let (start, end) = (*range.start(), *range.end());
        let active: Vec<_> = active.iter().map(|&t| (t, &self.tracks[t])).collect();
        if active.is_empty() {
            return unknown("No tracked orbital has sufficient forming-bond participation");
        }
        if active.iter().all(|&(i, _)| {
            range
                .clone()
                .all(|k| labels(i, k).chars().all(|c| c == '?'))
        }) {
            return unknown("No reacting orbital has a resolved mirror label");
        }
        let q = |t: &CharacterTrack| config.occupation(t.levels[start] as usize, h);
        let mut unresolved = false;
        let lesser_occupations: &[u8] = match config {
            Configuration::Thermal => &[0],
            Configuration::Photoexcited => &[0, 1],
        };
        for &lower in lesser_occupations {
            let mut inversions = Vec::new();
            for &(ti, t) in &active {
                if q(t) <= lower {
                    continue;
                }
                for &(ui, u) in &active {
                    if q(u) == lower && t.levels[end] > u.levels[end] {
                        inversions.push((ti, t, ui, u));
                    }
                }
            }
            for k in start + 1..=end {
                for &(ti, t, ui, u) in &inversions {
                    if t.levels[k - 1] >= u.levels[k - 1] || t.levels[k] <= u.levels[k] {
                        continue;
                    }
                    if let Some(v) = self.labeled_exchange(labels, k, [ti, ui], [q(t), lower]) {
                        return v;
                    }
                    unresolved = true;
                }
            }
        }
        if unresolved {
            return unknown("The exchanging orbitals have no resolved opposite mirror labels");
        }
        let (smallest_gap_ev, distance_angstrom) = self.frames[range.clone()]
            .iter()
            .map(|f| {
                let e = &f.channels[0].energies_hartree;
                ((e[h] - e[h - 1]) * HARTREE_TO_EV, f.coordinate)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .expect("a nonempty range of closed-shell samples");
        let all_occupied_stay_occupied = self
            .tracks
            .iter()
            .filter(|t| t.levels[start] < h as u32)
            .all(|t| t.levels[range.clone()].iter().all(|&rank| rank < h as u32));
        Verdict::Allowed {
            all_occupied_stay_occupied,
            smallest_gap_ev,
            distance_angstrom,
        }
    }

    fn labeled_exchange(
        &self,
        labels: &dyn Fn(usize, usize) -> String,
        k: usize,
        [ti, ui]: [usize; 2],
        occupations: [u8; 2],
    ) -> Option<Verdict> {
        let a = labels(ti, k - 1);
        let b = labels(ui, k - 1);
        let distinct = a
            .chars()
            .zip(b.chars())
            .zip(labels(ti, k).chars().zip(labels(ui, k).chars()))
            .any(|((a, b), (c, d))| a != b && a != '?' && b != '?' && a == c && b == d);
        if !distinct {
            return None;
        }
        let (t, u) = (&self.tracks[ti], &self.tracks[ui]);
        let gap = |sample: usize| {
            let e = &self.frames[sample].channels[0].energies_hartree;
            (e[u.levels[sample] as usize] - e[t.levels[sample] as usize]).abs()
        };
        let (g0, g1) = (gap(k - 1), gap(k));
        let fraction = if g0 + g1 > 0. { g0 / (g0 + g1) } else { 0.5 };
        let previous = self.frames[k - 1].coordinate;
        Some(Verdict::Forbidden {
            occupations,
            occupied_track: ti,
            virtual_track: ui,
            distance_angstrom: previous + fraction * (self.frames[k].coordinate - previous),
            occupied_label: a,
            virtual_label: b,
            product_character: t.end_character.as_ref().map(|l| l.name.clone()),
        })
    }
}
