//! Mirror labels, occupations and the verdict of a scan diagram, and the same labels
//! measured along a transition-state path.
use super::Plot;
use crate::palette::Hue;
use crate::qcdata::IrcPath;
use crate::qcdata::walsh::symmetry::{Configuration, Mirror, Parity, Verdict};
use crate::qcdata::walsh::{WalshDiagram, carries_over};

pub const BETWEEN_BONDS: &str = "mirror between the forming bonds";
pub const BETWEEN_REACTANTS: &str = "mirror between the reactants";

/// The planes a Woodward–Hoffmann diagram names, in label order: the one exchanging the
/// two forming bonds, then the one exchanging the ends of every forming bond. A plane
/// that leaves the forming atoms in place cannot tell their orbitals apart and is not
/// named. Without either plane, the first two mirrors keep their own order.
pub fn named_mirrors(mirrors: &[Mirror], forming: &[[usize; 2]]) -> Vec<(usize, &'static str)> {
    let mut named: Vec<_> = mirrors
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let p = |a: usize| m.permutation.get(a).copied();
            let swaps_bonds = forming.len() == 2
                && forming
                    .iter()
                    .zip(forming.iter().rev())
                    .all(|(&[a, b], &[c, d])| {
                        (p(a), p(b)) == (Some(c), Some(d)) || (p(a), p(b)) == (Some(d), Some(c))
                    });
            let swaps_ends = !forming.is_empty() && forming.iter().all(|&[a, b]| p(a) == Some(b));
            if swaps_bonds {
                Some((0, i, BETWEEN_BONDS))
            } else if swaps_ends {
                Some((1, i, BETWEEN_REACTANTS))
            } else {
                None
            }
        })
        .collect();
    if named.is_empty() {
        return (0..mirrors.len())
            .zip(["first mirror", "second mirror"])
            .collect();
    }
    named.sort_unstable();
    named.dedup_by_key(|(rank, ..)| *rank);
    named.into_iter().map(|(_, i, name)| (i, name)).collect()
}

/// Blue S and red A for one mirror; four hues for two. Mixed labels stay grey.
pub fn hue(label: &str) -> Option<Hue> {
    Some(match label {
        "S" | "SS" => Hue::Blue,
        "A" | "AA" => Hue::Red,
        "SA" => Hue::Green,
        "AS" => Hue::Orange,
        _ => return None,
    })
}

/// What marks the verdict on the diagram.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// The forbidden exchange, circled at its interpolated distance and energy.
    Crossing { distance: f64, energy: f64 },
    /// The smallest HOMO–LUMO gap of an allowed thermal path.
    Gap { sample: usize, ev: f64 },
}

impl Plot {
    pub fn is_scan(&self) -> bool {
        self.diagram.symmetry.is_some()
    }

    /// Lines colored by mirror label: a scan, or a path shown in its Symmetry view.
    pub fn colored(&self) -> bool {
        self.is_scan() || self.path_labels.is_some()
    }

    /// |⟨ψ(k−1)|ψ(k)⟩| of a track: kept by the tracker, else measured with the labels.
    pub fn step(&self, track: usize, k: usize) -> Option<f32> {
        self.diagram
            .step(self.track(track), k)
            .or_else(|| self.path_labels.as_ref()?.step(track, k))
    }

    /// Whether a track's line runs on from sample k−1 to k, in every view and figure.
    /// Always on a scan; on a path only where the orbital [`carries_over`], so a
    /// weak or unconfirmed steep step breaks the line rather than jump.
    pub fn joined(&self, track: usize, k: usize) -> bool {
        if self.is_scan() {
            return true;
        }
        let Some(step) = self.step(track, k) else {
            return true;
        };
        let t = self.track(track);
        carries_over(
            step,
            (self.track_energy(t, k) - self.track_energy(t, k - 1)).abs(),
        )
    }

    /// The samples a track's unbroken line spans around the step to sample k.
    fn run(&self, track: usize, k: usize) -> (usize, usize) {
        let mut first = k - 1;
        while first > 0 && self.joined(track, first) {
            first -= 1;
        }
        let mut last = k;
        while last + 1 < self.samples() && self.joined(track, last + 1) {
            last += 1;
        }
        (first, last)
    }

    /// Only the α orbitals are read: two spin channels, or one shared set of orbitals
    /// with unequal α and β electrons.
    pub fn alpha_only(&self) -> bool {
        self.unrestricted()
            || self
                .diagram
                .frames
                .first()
                .and_then(|f| f.channels.first())
                .is_some_and(|s| {
                    !s.shared_beta.is_empty()
                        && (s.occupations.iter().sum::<f64>() - s.shared_beta.iter().sum::<f64>())
                            .abs()
                            > 0.5
                })
    }

    /// Filled, empty, or neither, of a track at a sample: α electrons alone where only
    /// α is read, else both.
    fn filled(&self, track: usize, k: usize) -> Option<bool> {
        let share = if self.alpha_only() {
            let (s, level) = self.diagram.spectrum(self.track(track), k)?;
            *s.occupations.get(level)?
        } else {
            self.electrons(false, track, k) / 2.
        };
        (share >= 0.75)
            .then_some(true)
            .or((share <= 0.25).then_some(false))
    }

    /// Where an orbital filled at one end of its unbroken line trades places with one
    /// empty there and filled at the other end, the two with known, different labels
    /// at the same sample: the crossings a Woodward–Hoffmann diagram circles. Read from
    /// the lines themselves, since the tracker does not record every exchange. A sign
    /// change is interpolated between the samples that bracket it; a degenerate sample
    /// between them is the crossing. Across a break, two such orbitals whose fillings
    /// swap still cross, but where exactly the path is too coarse to tell: that ring is
    /// unresolved. A path that ends elsewhere circles nothing.
    pub fn symmetry_crossings(&self) -> Vec<Ring> {
        let n = self.samples();
        if self.path_labels.is_none() || n < 2 || self.ends.contains(&"End") {
            return vec![];
        }
        // Filled at the start of its unbroken line and empty at its end, or the reverse.
        let fills = |t: usize, k: usize| {
            let (first, last) = self.run(t, k);
            match (self.filled(t, first), self.filled(t, last)) {
                (Some(start), Some(end)) if start != end => Some(start),
                _ => None,
            }
        };
        let differ = |a: usize, b: usize, k: usize| {
            matches!((self.label(a, k), self.label(b, k)),
                (Some(x), Some(y)) if x != y && !x.contains('?') && !y.contains('?'))
        };
        let tracks: Vec<_> = self.tracks().collect();
        let mut found = vec![];
        for (i, &(a, ta)) in tracks.iter().enumerate() {
            for &(b, tb) in tracks.iter().skip(i + 1) {
                let gap = |k: usize| self.track_energy(ta, k) - self.track_energy(tb, k);
                let degenerate = |k: usize| gap(k).abs() < DEGENERATE_EV;
                let joined = |from: usize, to: usize| {
                    (from + 1..=to).all(|k| self.joined(a, k) && self.joined(b, k))
                };
                let exchange = |k: usize| fills(a, k).zip(fills(b, k)).is_some_and(|(x, y)| x != y);
                for k in 1..n {
                    let (before, after) = (gap(k - 1), gap(k));
                    if degenerate(k - 1) {
                        continue;
                    }
                    let at = |t: f64| {
                        let (x0, x1) = (self.coordinate(k - 1), self.coordinate(k));
                        let (e0, e1) = (self.track_energy(ta, k - 1), self.track_energy(ta, k));
                        (x0 + t * (x1 - x0), e0 + t * (e1 - e0))
                    };
                    // Filled and empty on one side of the step, swapped on the other.
                    let swapped = || {
                        let side = |k: usize| self.filled(a, k).zip(self.filled(b, k));
                        matches!((side(k - 1), side(k)), (Some((x, y)), Some((u, v)))
                            if x != y && u == y && v == x)
                    };
                    if before * after < 0. {
                        let (x, energy) = at(before / (before - after));
                        if joined(k - 1, k)
                            && (differ(a, b, k - 1) || differ(a, b, k))
                            && exchange(k)
                        {
                            found.push(Ring {
                                x,
                                energy,
                                step: k,
                                resolved: true,
                            });
                        } else if !joined(k - 1, k)
                            && differ(a, b, k - 1)
                            && differ(a, b, k)
                            && swapped()
                        {
                            found.push(Ring {
                                x,
                                energy,
                                step: k,
                                resolved: false,
                            });
                        }
                    } else if degenerate(k)
                        && let Some(l) = (k + 1..n).find(|&l| !degenerate(l))
                        && before * gap(l) < 0.
                        && joined(k - 1, l)
                        && (differ(a, b, k - 1) || differ(a, b, l))
                        && exchange(k)
                    {
                        found.push(Ring {
                            x: self.coordinate(k),
                            energy: self.track_energy(ta, k),
                            step: k,
                            resolved: true,
                        });
                    }
                }
            }
        }
        found
    }

    /// How much of a path keeps its mirror symmetry, by the rule that greys its lines:
    /// a sample keeps it where every track drawn inside `range` has a kept label.
    /// "Symmetry kept on all 30 sampled frames", or on how many, and whether the saddle
    /// itself lost it. With two spin channels it reads the α orbitals, and says so.
    pub fn symmetry_note(&self, range: (f64, f64)) -> Option<String> {
        self.path_labels.as_ref()?;
        let (lo, hi) = (range.0.min(range.1), range.0.max(range.1));
        let kept = |k: usize| {
            self.tracks()
                .filter(|(_, t)| (lo..=hi).contains(&self.track_energy(t, k)))
                .all(|(id, _)| self.label(id, k).is_some_and(|l| !l.contains('?')))
        };
        let n = self.samples();
        let lost: Vec<usize> = (0..n).filter(|&k| !kept(k)).collect();
        let what = if self.alpha_only() {
            "Symmetry of α orbitals"
        } else {
            "Symmetry"
        };
        let mut note = if lost.is_empty() {
            format!("{what} kept on all {n} sampled frames")
        } else {
            format!("{what} kept on {} / {n} sampled frames", n - lost.len())
        };
        if lost.contains(&self.ts) {
            note.push_str(" · lost at TS‡");
        }
        // A crossing the path is too coarse to place says where it lies.
        for ring in self.symmetry_crossings().iter().filter(|r| !r.resolved) {
            note.push_str(&format!(
                " · crossing between frames {} and {} (path too coarse to resolve)",
                ring.step,
                ring.step + 1
            ));
        }
        Some(note)
    }

    fn configuration(light: bool) -> Configuration {
        if light {
            Configuration::Photoexcited
        } else {
            Configuration::Thermal
        }
    }

    /// A track's label over the named mirrors, with '?' for a mixed parity.
    pub fn label(&self, track: usize, sample: usize) -> Option<String> {
        if self.mirrors.is_empty() {
            return None;
        }
        if let Some(labels) = &self.path_labels {
            return self
                .mirrors
                .iter()
                .map(|&(m, _)| labels.symbol(track, sample, m))
                .collect();
        }
        let parities: Vec<Parity> = self
            .diagram
            .symmetry
            .as_ref()?
            .parities(track, sample)?
            .collect();
        Some(
            self.mirrors
                .iter()
                .map(|&(m, _)| parities.get(m).map_or('?', |p| p.symbol()))
                .collect(),
        )
    }

    /// The label a segment is drawn with: its start, unless mixed there. On a path a
    /// segment touching a mixed sample is mixed, as the symmetry note counts it.
    pub fn segment_label(&self, track: usize, k: usize) -> Option<String> {
        let start = self.label(track, k - 1)?;
        if self.path_labels.is_some() {
            let end = self.label(track, k)?;
            return Some(if end.contains('?') { end } else { start });
        }
        if !start.contains('?') {
            return Some(start);
        }
        self.label(track, k)
            .filter(|end| !end.contains('?'))
            .or(Some(start))
    }

    /// Electrons on a track at a sample: the SCF occupation of that frame in the
    /// ground state, the engine's promoted occupation with light.
    pub fn electrons(&self, light: bool, track: usize, sample: usize) -> f64 {
        let config = if light {
            Configuration::Photoexcited
        } else {
            Configuration::Thermal
        };
        self.diagram
            .scan_occupation(config, track, sample)
            .unwrap_or(0.)
    }

    /// The engine's verdict with its labels read over the named mirrors, as the legend
    /// shows them.
    pub fn verdict(&self, light: bool) -> Verdict {
        let mut verdict = self.diagram.scan_verdict(Self::configuration(light));
        if let Verdict::Forbidden {
            occupied_track,
            virtual_track,
            distance_angstrom,
            occupied_label,
            virtual_label,
            ..
        } = &mut verdict
        {
            // The sample just before the exchange, where the engine read the labels.
            let k = (0..self.samples())
                .rev()
                .find(|&k| self.coordinate(k) >= *distance_angstrom)
                .unwrap_or(0);
            if let (Some(a), Some(b)) = (
                self.label(*occupied_track, k),
                self.label(*virtual_track, k),
            ) {
                *occupied_label = a;
                *virtual_label = b;
            }
        }
        verdict
    }

    /// The verdict line. Numbers keep their units on the same line; a forbidden pair
    /// the named mirrors cannot tell apart says so.
    pub fn verdict_text(&self, light: bool) -> String {
        let verdict = self.verdict(light);
        let mut text = verdict.text(Self::configuration(light));
        if let Verdict::Forbidden {
            occupied_label,
            virtual_label,
            ..
        } = &verdict
            && (occupied_label == virtual_label
                || occupied_label.contains('?')
                || virtual_label.contains('?'))
        {
            text.push_str(" · the shown mirrors do not tell this pair apart");
        }
        with_units(&text)
    }

    /// Where the verdict shows on the diagram. The gap is marked for the ground state only.
    pub fn mark(&self, verdict: &Verdict, light: bool) -> Option<Mark> {
        match *verdict {
            Verdict::Forbidden {
                occupied_track,
                virtual_track,
                distance_angstrom,
                ..
            } => {
                let k = (1..self.samples()).find(|&k| {
                    let (a, b) = (self.coordinate(k - 1), self.coordinate(k));
                    (a.min(b)..=a.max(b)).contains(&distance_angstrom)
                })?;
                let (a, b) = (self.coordinate(k - 1), self.coordinate(k));
                let t = if a == b {
                    0.
                } else {
                    (distance_angstrom - a) / (b - a)
                };
                let at = |track: usize| {
                    let track = self.track(track);
                    let (e0, e1) = (self.track_energy(track, k - 1), self.track_energy(track, k));
                    e0 + (e1 - e0) * t
                };
                Some(Mark::Crossing {
                    distance: distance_angstrom,
                    energy: (at(occupied_track) + at(virtual_track)) / 2.,
                })
            }
            Verdict::Allowed {
                smallest_gap_ev,
                distance_angstrom,
                ..
            } if !light => {
                let sample = (0..self.samples()).min_by(|&a, &b| {
                    (self.coordinate(a) - distance_angstrom)
                        .abs()
                        .total_cmp(&(self.coordinate(b) - distance_angstrom).abs())
                })?;
                let homo = self.diagram.scan_homo()?;
                (homo + 1 < self.levels()).then_some(Mark::Gap {
                    sample,
                    ev: smallest_gap_ev,
                })
            }
            _ => None,
        }
    }

    /// Label hues in legend order, and what the letters mean.
    pub fn legend(&self) -> Option<(Vec<&'static str>, String)> {
        let labels: &[&str] = match self.mirrors.len() {
            1 => &["S", "A"],
            2 => &["SS", "SA", "AS", "AA"],
            _ => return None,
        };
        let meaning = match self.mirrors.as_slice() {
            [(_, name)] => format!("S · symmetric, A · antisymmetric — {name}"),
            [(_, first), (_, second)] => format!(
                "S · symmetric, A · antisymmetric — 1st letter: {first}, 2nd: {}",
                second.trim_start_matches("mirror ")
            ),
            _ => return None,
        };
        Some((labels.to_vec(), meaning))
    }
}

/// Shown with the light configuration: the promotion is not an excited-state calculation.
pub const LIGHT_NOTE: &str = "Qualitative: one electron moved from HOMO to LUMO on the same orbitals, no excited-state calculation.";

/// Planes are found within this many Å at the saddle of a relaxed path.
const PLANE_TOLERANCE: f64 = 0.25;
/// Two orbitals closer than this, in eV, are degenerate at a sample.
const DEGENERATE_EV: f64 = 1e-3;
/// A crossing circled in the Symmetry view, at (coordinate, energy), on the step to
/// sample `step`. Unresolved where a break hides exactly where the lines cross.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub x: f64,
    pub energy: f64,
    pub step: usize,
    pub resolved: bool,
}
pub const NO_FORMING: &str = "No bond forms on this path";
pub const NO_ORBITALS: &str = "This save has no orbital coefficients";
pub const NO_MIRROR: &str = "No mirror plane between the reacting atoms";

pub const WORKING: &str = "Working out symmetry…";
pub const OUTDATED: &str = "This path no longer matches the drawing";
/// Keep a number and its unit together: "2.27 Å" never wraps before the unit.
pub fn with_units(text: &str) -> String {
    text.replace(" Å", "\u{a0}Å").replace(" eV", "\u{a0}eV")
}

/// How a track segment is drawn: its label, then its electrons class.
/// The mirrors a path's labels are measured against, or why it has none.
pub fn reacting_mirrors(
    path: &IrcPath,
    diagram: &WalshDiagram,
    forming: &[[usize; 2]],
) -> Result<Vec<Mirror>, &'static str> {
    if forming.is_empty() {
        Err(NO_FORMING)
    } else if diagram.frames.iter().any(|f| f.basis.is_none()) {
        Err(NO_ORBITALS)
    } else {
        Some(diagram.path_mirrors(path, forming, PLANE_TOLERANCE))
            .filter(|m| !m.is_empty())
            .ok_or(NO_MIRROR)
    }
}

pub type LineStyle = (Option<String>, u8);

/// 2 for a filled track, 1 for one electron, 0 when empty.
pub fn electrons_class(electrons: f64) -> u8 {
    if electrons >= 1.5 {
        2
    } else if electrons >= 0.5 {
        1
    } else {
        0
    }
}
