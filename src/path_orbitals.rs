//! What the Path tab shows for a transition-state path's orbitals, without the
//! window: the diagram's lines, mirror labels, Woodward–Hoffmann correlation and the
//! figure "Place in drawing" adds. The app and `reshiki --cli path-orbitals` share it.
use crate::qcdata::walsh::{CharacterTrack, CrossingKind, OrbitalKind, OrbitalLabel, WalshDiagram};
use crate::qcdata::{CalcResult, HARTREE_TO_EV, IrcPath, TransitionStateRun};
use std::sync::Arc;

pub mod arrows;
pub mod correlation;
pub mod export;
pub mod figure;
pub mod irc;
pub mod localized;
#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
pub(crate) mod movie;
pub mod report;
#[cfg(all(feature = "xtb", not(target_arch = "wasm32")))]
pub(crate) mod saved;
pub mod scale;
pub mod symmetry;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
pub(crate) enum MovieTrack {
    Canonical(String),
    Localized(String),
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
pub(crate) struct MovieSettings {
    pub size: [u16; 2],
    pub fps: u16,
    pub duration: f64,
    pub hold: f64,
    pub rotation: Option<[f32; 4]>,
    pub iso: f32,
    pub tracks: Vec<MovieTrack>,
}

/// Levels below the HOMO and above the LUMO in the frontier window.
pub const FRONTIER: usize = 4;
/// Narrowest energy window, in eV.
pub const MIN_WINDOW: f64 = 0.4;

fn saved_search(result: &CalcResult) -> Option<&TransitionStateRun> {
    result.run.as_ref()?.transition_state.as_deref()
}

/// Spectra and tracks of the first spin channel, in eV.
#[derive(Clone, Debug)]
pub struct Plot {
    pub diagram: Arc<WalshDiagram>,
    /// Sample index of the saddle.
    pub ts: usize,
    /// Coordinate range of the whole IRC, so the x axis matches the profile above.
    pub span: (f64, f64),
    /// "R", "P" or "End" at each branch.
    pub ends: [&'static str; 2],
    /// A scan's named mirrors, by index into its mirrors, in label order.
    pub mirrors: Vec<(usize, &'static str)>,
    /// "C–C" when every forming bond of a scan joins the same two elements.
    pub bond: Option<String>,
    /// A path's mirror labels in its Symmetry view, measured along its own geometry.
    pub path_labels: Option<Arc<crate::qcdata::walsh::symmetry::PathSymmetry>>,
}

// The only indexing into the diagram. Saved diagrams passed `WalshDiagram::validate`
// and computed ones are built the same way: every frame has the first channel with
// `levels()` energies and occupations, every track one rank below `levels()` per
// frame, and crossings name existing samples and tracks. Callers keep `sample` below
// `samples()`, `rank` below `levels()` and ids from `tracks()` or `crossings()`.
#[allow(clippy::indexing_slicing)]
impl Plot {
    pub fn samples(&self) -> usize {
        self.diagram.frames.len()
    }

    pub fn levels(&self) -> usize {
        self.diagram.frames[0].channels[0].energies_hartree.len()
    }

    pub fn coordinate(&self, sample: usize) -> f64 {
        self.diagram.frames[sample].coordinate
    }

    pub fn energy(&self, sample: usize, rank: usize) -> f64 {
        self.diagram.frames[sample].channels[0].energies_hartree[rank] * HARTREE_TO_EV
    }

    pub fn occupied(&self, sample: usize, rank: usize) -> bool {
        let s = &self.diagram.frames[sample].channels[0];
        s.occupations[rank] + s.shared_beta.get(rank).copied().unwrap_or(0.) > 0.5
    }

    pub fn unrestricted(&self) -> bool {
        self.diagram.frames[0].channels.len() == 2
    }

    /// Energy-order rank of a track at a sample.
    pub fn level(&self, track: &CharacterTrack, sample: usize) -> usize {
        track.levels[sample] as usize
    }

    pub fn track(&self, id: usize) -> &CharacterTrack {
        &self.diagram.tracks[id]
    }

    pub fn crossing(&self, index: usize) -> &crate::qcdata::walsh::Crossing {
        &self.diagram.crossings[index]
    }
}

impl Plot {
    pub fn reference_label(&self) -> &'static str {
        if self.diagram.symmetry.is_some() {
            "Midpoint"
        } else {
            "TS‡"
        }
    }

    pub fn axis_labels(&self) -> [String; 3] {
        if self.diagram.symmetry.is_some() {
            [
                format!("{} · {:.2}\u{a0}Å", self.ends[0], self.coordinate(0)),
                match &self.bond {
                    Some(bond) => format!("Forming {bond} distance (Å)"),
                    None => "Forming distance (Å)".into(),
                },
                format!(
                    "{} · {:.2}\u{a0}Å",
                    self.ends[1],
                    self.coordinate(self.samples() - 1)
                ),
            ]
        } else {
            [self.ends[0].into(), "TS‡".into(), self.ends[1].into()]
        }
    }

    /// The axis labels with the middle title shortened, or left out, where it would
    /// touch an end label. `width` measures a label; the ends sit flush at `left` and
    /// `right`, and the title centers on `center`.
    pub fn fitted_axis_labels(
        &self,
        (left, center, right): (f32, f32, f32),
        width: impl Fn(&str) -> f32,
    ) -> [String; 3] {
        let [start, title, end] = self.axis_labels();
        if !self.is_scan() {
            return [start, title, end];
        }
        let (from, to) = (left + width(&start) + 6., right - width(&end) - 6.);
        let short = self.bond.as_ref().map(|bond| format!("{bond} (Å)"));
        let title = [Some(title), short]
            .into_iter()
            .flatten()
            .find(|t| center - width(t) / 2. >= from && center + width(t) / 2. <= to)
            .unwrap_or_default();
        [start, title, end]
    }

    pub fn new(path: &IrcPath) -> Option<Self> {
        let diagram = path.orbitals.get()?;
        let ts = diagram
            .frames
            .iter()
            .position(|f| f.path_index == path.ts_index)?;
        let first = diagram.frames.first()?.coordinate;
        let last = diagram.frames.last()?.coordinate;
        let arc = path.orbital_coordinates();
        let range = arc
            .iter()
            .fold((first.min(last), first.max(last)), |(lo, hi), &x| {
                (lo.min(x), hi.max(x))
            });
        let span = if first > last {
            (range.1, range.0)
        } else {
            range
        };
        let ends = path.reached.map(|r| match r {
            crate::qcdata::IrcEndpoint::Reactant => "R",
            crate::qcdata::IrcEndpoint::Product => path.product_label(),
            crate::qcdata::IrcEndpoint::Other => "End",
        });
        let levels = diagram
            .frames
            .first()?
            .channels
            .first()?
            .energies_hartree
            .len();
        (span.1 != span.0 && levels > 1).then_some(Self {
            mirrors: diagram
                .symmetry
                .as_ref()
                .map(|s| symmetry::named_mirrors(&s.mirrors, &[]))
                .unwrap_or_default(),
            diagram,
            ts,
            span,
            ends,
            bond: None,
            path_labels: None,
        })
    }

    /// The plot of a result's path. A scan names its mirrors and bond from the forming pairs.
    pub fn of(result: &CalcResult) -> Option<Self> {
        let path = saved_search(result)?.irc.as_ref()?;
        let mut plot = Self::new(path)?;
        if let (Some(sym), Some(search)) = (&plot.diagram.symmetry, saved_search(result)) {
            let forming = &search.forming_bonds;
            plot.mirrors = symmetry::named_mirrors(&sym.mirrors, forming);
            let symbol = |i: usize| {
                let z = usize::from(*path.trajectory.numbers.get(i)?);
                Some(crate::chemistry::ELEMENTS.get(z)?.symbol)
            };
            let names: Vec<_> = forming
                .iter()
                .map(|&[a, b]| Some(format!("{}–{}", symbol(a)?, symbol(b)?)))
                .collect();
            plot.bond = names
                .first()
                .cloned()
                .flatten()
                .filter(|first| names.iter().all(|n| n.as_ref() == Some(first)));
        }
        Some(plot)
    }

    /// Electrons a level of the first channel holds at a sample, and at most.
    fn filling(&self, sample: usize, rank: usize) -> Option<(f64, f64)> {
        let s = self.diagram.frames.get(sample)?.channels.first()?;
        let held = s.occupations.get(rank)? + s.shared_beta.get(rank).copied().unwrap_or(0.);
        let most = if self.unrestricted() { 1. } else { 2. };
        Some((held, most))
    }

    /// The highest level holding at least half an electron, so a thermal tail on an
    /// empty level does not count. Where two degenerate levels share electrons, one
    /// each, it sits above [`Self::lumo`] and the band pinches.
    pub fn homo(&self, sample: usize) -> Option<usize> {
        if let Some(h) = self.diagram.scan_homo() {
            return Some(h);
        }
        (0..self.levels())
            .rev()
            .find(|&r| self.filling(sample, r).is_some_and(|(held, _)| held >= 0.5))
    }

    /// The lowest level with room for at least half an electron.
    pub fn lumo(&self, sample: usize) -> Option<usize> {
        if let Some(h) = self.diagram.scan_homo() {
            return Some(h + 1).filter(|&l| l < self.levels());
        }
        (0..self.levels()).find(|&r| {
            self.filling(sample, r)
                .is_some_and(|(held, most)| held <= most - 0.5)
        })
    }

    /// The HOMO–LUMO band as (coordinate, HOMO, LUMO) at every sample, on the drawn
    /// HOMO and LUMO lines: where two levels share electrons it pinches. The Symmetry
    /// view has none: once filled and empty lines cross, a gap between energy ranks
    /// means nothing.
    pub fn gap_band(&self) -> Option<Vec<(f64, f64, f64)>> {
        if self.path_labels.is_some() {
            return None;
        }
        (0..self.samples())
            .map(|k| {
                let (homo, lumo) = (self.homo(k)?, self.lumo(k)?);
                Some((
                    self.coordinate(k),
                    self.energy(k, homo),
                    self.energy(k, lumo),
                ))
            })
            .collect()
    }

    /// What a screen reader hears for the diagram, counting the rings this view draws
    /// inside the visible energy window.
    pub fn accessible_name(&self, light: bool, range: (f64, f64)) -> String {
        let shown = |energy: f64| (range.0.min(range.1)..=range.0.max(range.1)).contains(&energy);
        if self.is_scan() {
            format!(
                "Orbital correlation diagram · {} levels · colored by mirror symmetry · {}",
                self.levels(),
                self.verdict_text(light)
            )
        } else if let Some(note) = self.symmetry_note(range) {
            format!(
                "Orbital correlation diagram · {} levels · colored by mirror symmetry · {} filled–empty crossings of different symmetry circled · {note}",
                self.levels(),
                self.symmetry_crossings()
                    .iter()
                    .filter(|r| shown(r.energy))
                    .count()
            )
        } else {
            format!(
                "Orbital correlation diagram · {} levels · {} crossings circled · solid lines in energy order, dashed lines follow character",
                self.levels(),
                self.crossings()
                    .filter(|&i| shown(self.crossing_point(i).1))
                    .count()
            )
        }
    }

    pub fn tracks(&self) -> impl Iterator<Item = (usize, &CharacterTrack)> {
        self.diagram
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.channel == 0)
    }

    /// The track at a rank of the first spin channel.
    pub fn track_at(&self, sample: usize, rank: usize) -> Option<usize> {
        self.tracks()
            .find(|(_, t)| self.level(t, sample) == rank)
            .map(|(id, _)| id)
    }

    pub fn track_energy(&self, track: &CharacterTrack, sample: usize) -> f64 {
        self.energy(sample, self.level(track, sample))
    }

    /// A scan opens on its frontier orbitals, where the verdict is; a path on every level.
    pub fn default_range(&self) -> (f64, f64) {
        if self.is_scan() {
            self.frontier_range()
        } else {
            self.all_range()
        }
    }

    pub fn all_range(&self) -> (f64, f64) {
        self.window(0..self.levels())
    }

    /// HOMO−4 to LUMO+4 at every sample.
    pub fn frontier_range(&self) -> (f64, f64) {
        let Some(homo) = self.homo(self.ts) else {
            return self.all_range();
        };
        self.window(homo.saturating_sub(FRONTIER)..(homo + FRONTIER + 2).min(self.levels()))
    }

    fn window(&self, ranks: std::ops::Range<usize>) -> (f64, f64) {
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        for k in 0..self.samples() {
            for r in ranks.clone() {
                lo = lo.min(self.energy(k, r));
                hi = hi.max(self.energy(k, r));
            }
        }
        let pad = ((hi - lo) * 0.04).max(0.1);
        (lo - pad, hi + pad)
    }

    /// Crossings worth circling: sampled degeneracies are not encounters, and neither
    /// is an exchange on a step either line does not carry over. The tracker moves a
    /// crossing from the step that produced it down the narrowing gap to its smallest
    /// sample, so the whole stretch where the gap narrows toward the circle must carry
    /// over. A scan circles only its verdict's crossing, and the Symmetry view its
    /// `symmetry_crossings`.
    pub fn crossings(&self) -> impl Iterator<Item = usize> + '_ {
        let scan = self.is_scan();
        self.diagram
            .crossings
            .iter()
            .enumerate()
            .filter(move |(_, c)| {
                !scan
                    && self.path_labels.is_none()
                    && c.channel == 0
                    && c.kind != CrossingKind::Degenerate
                    && self.carried_around(c.tracks, c.sample)
            })
            .map(|(i, _)| i)
    }

    /// Whether both lines carry over every step of the stretch where their gap narrows
    /// toward `sample`, and the steps on either side of it.
    fn carried_around(&self, tracks: [usize; 2], sample: usize) -> bool {
        let n = self.samples();
        let [a, b] = tracks.map(|t| self.track(t));
        let gap = |k: usize| (self.track_energy(a, k) - self.track_energy(b, k)).abs();
        let mut first = sample.saturating_sub(1);
        while first > 0 && gap(first - 1) > gap(first) {
            first -= 1;
        }
        let mut last = (sample + 1).min(n - 1);
        while last + 1 < n && gap(last + 1) > gap(last) {
            last += 1;
        }
        (first + 1..=last).all(|k| tracks.iter().all(|&t| self.joined(t, k)))
    }

    pub fn crossing_point(&self, index: usize) -> (f64, f64) {
        let c = &self.crossing(index);
        let [a, b] = c.tracks.map(|t| self.track_energy(self.track(t), c.sample));
        (self.coordinate(c.sample), (a + b) / 2.)
    }

    /// "HOMO−1" or "LUMO+2" by energy order at a sample.
    pub fn frontier_name(&self, sample: usize, rank: usize) -> String {
        let Some(homo) = self.homo(sample) else {
            return format!("MO {}", rank + 1);
        };
        match rank.cmp(&homo) {
            std::cmp::Ordering::Equal => "HOMO".into(),
            std::cmp::Ordering::Less => format!("HOMO−{}", homo - rank),
            std::cmp::Ordering::Greater if rank == homo + 1 => "LUMO".into(),
            std::cmp::Ordering::Greater => format!("LUMO+{}", rank - homo - 1),
        }
    }

    /// "π C1=C2 → σ C1–C6", or the reactant frontier name without character.
    pub fn track_name(&self, id: usize) -> String {
        let track = &self.track(id);
        match (&track.start_character, &track.end_character) {
            (Some(a), Some(b)) if bond_name(a) != bond_name(b) => {
                format!("{} → {}", bond_name(a), bond_name(b))
            }
            (Some(a), _) | (None, Some(a)) => bond_name(a),
            (None, None) => track.character.as_ref().map_or_else(
                || self.frontier_name(0, self.level(track, 0)),
                |c| bond_name(c),
            ),
        }
    }

    pub fn spin_label(&self, name: String) -> String {
        if self.unrestricted() {
            format!("α {name}")
        } else {
            name
        }
    }

    /// The selected orbital's one-line summary, in the shown configuration.
    pub fn describe(&self, id: usize, light: bool) -> String {
        let track = &self.track(id);
        let mut parts = vec![self.track_name(id), self.occupancy_word(id, light).into()];
        let (lo, hi) = (0..self.samples())
            .map(|k| self.track_energy(track, k))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), e| {
                (lo.min(e), hi.max(e))
            });
        parts.push(format!("moves {:.1} eV", hi - lo));
        if let Some(c) = &track.character {
            parts.push(format!(
                "{:.0}% on reacting atoms",
                c.reacting_weight * 100.
            ));
        }
        if let Some(share) = self.forming_share(id) {
            parts.push(format!("{share:.0}% on the forming bonds at TS‡"));
        }
        parts.join(" · ")
    }

    /// Occupancy at the saddle, or at a scan's midpoint in its shown configuration.
    pub fn occupancy_word(&self, id: usize, light: bool) -> &'static str {
        if self.colored() {
            return match symmetry::electrons_class(self.electrons(light, id, self.ts)) {
                2 => "occupied",
                1 => "one electron",
                _ => "empty",
            };
        }
        let track = &self.track(id);
        if self.occupied(self.ts, self.level(track, self.ts)) {
            "occupied"
        } else {
            "empty"
        }
    }

    pub fn crossing_text(&self, index: usize) -> String {
        let c = &self.crossing(index);
        let kind = match c.kind {
            CrossingKind::AvoidedCandidate => "Possible avoided crossing",
            CrossingKind::UnresolvedExchange => "Order swap",
            CrossingKind::Degenerate => "Degenerate",
        };
        format!(
            "{kind} · {} ↔ {} · ΔE {:.2} eV",
            self.track_name(c.tracks[0]),
            self.track_name(c.tracks[1]),
            c.gap_hartree * HARTREE_TO_EV
        )
    }
}

/// π bonds read as double bonds: "π C1=C2".
fn bond_name(label: &OrbitalLabel) -> String {
    if matches!(label.kind, OrbitalKind::Pi | OrbitalKind::PiStar) {
        label.name.replace('–', "=")
    } else {
        label.name.clone()
    }
}
