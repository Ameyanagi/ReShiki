//! Orbital correlation (Walsh) diagram of every valence level along a sampled IRC.
//! Reactant left, product right. Solid lines keep energy order; dashed lines
//! follow orbital character where it differs.
use super::{Action as TsAction, irc};
use crate::app::energy_plot::profile::{LEFT, RIGHT};
use crate::app::shortcuts::{keys, spans, undo_key};
use crate::app::workspace::accessible_command;
use crate::app::{App, Message};
use iced::keyboard::Modifiers;
use iced::widget::canvas::{self, Frame, Path, Stroke, Text};
#[cfg(not(target_arch = "wasm32"))]
use iced::widget::checkbox;
use iced::widget::{column, rich_text, row, text};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};
use reshiki::qcdata::walsh::{
    CharacterTrack, CrossingKind, OrbitalKind, OrbitalLabel, WalshDiagram,
};
use reshiki::qcdata::{CalcResult, HARTREE_TO_EV, IrcPath};
use std::sync::Arc;

pub(crate) mod correlation;
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
pub(in crate::app) mod evidence;
pub(crate) mod figure;
mod localized;
pub(in crate::app::xtb) mod surfaces;
pub(crate) mod symmetry;
// Uses the xTB path fixtures.
#[cfg(all(test, not(target_arch = "wasm32"), feature = "xtb"))]
pub(in crate::app) mod tests;

/// Levels below the HOMO and above the LUMO in the frontier window.
const FRONTIER: usize = 4;
/// Narrowest energy window, in eV.
const MIN_WINDOW: f64 = 0.4;
const PICK: f32 = 6.;
const TOP: f32 = 8.;
const BOTTOM: f32 = 18.;
const FONT: f32 = 10.;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Action {
    /// The visible energy window in eV. None shows every valence level.
    Range(Option<(f64, f64)>),
    Frontier,
    /// Select a character track, or clear the selection.
    Select(Option<usize>),
    /// Keep the selected track highlighted for comparison, or release the pin.
    Pin,
    Unpin,
    Place,
    Export(&'static str),
    /// The settle timer: the sync after it draws a resting frame in full detail.
    Settle,
    /// A path orbital's meshes finished building, or could not be built.
    Surface(String, Result<surfaces::Built, String>),
    /// Show the localized orbitals instead of the canonical diagram.
    Localized(bool),
    /// Select a ranked localized track, or clear the selection.
    SelectLocalized(Option<usize>),
    /// List the localized tracks that change little.
    MoreLocalized(bool),
    MoreCanonical(bool),
    /// Include a canonical or localized track in an animation export.
    #[cfg(not(target_arch = "wasm32"))]
    ExportSelection(surfaces::Orbital, bool),
    /// Draw the candidate curly arrows of the shown result on its reactant.
    PlaceArrows(Shown),
    /// The reactant, TS and product thumbnail scenes are ready.
    Pictures(Result<surfaces::Pictures, String>),
    /// A forming-bond scan in its ground state, or after one HOMO→LUMO promotion.
    Light(bool),
    /// Color a path's lines by mirror symmetry instead of energy and filling.
    Symmetry(bool),
    /// Show a path's Woodward–Hoffmann correlation diagram.
    Correlation(bool),
    /// A path's mirror labels were worked out, or could not be.
    Labels(
        symmetry::Diagram,
        Result<Arc<reshiki::qcdata::walsh::symmetry::PathSymmetry>, String>,
    ),
}

/// The result a button was drawn for. The weak link keeps its address from
/// being reused, so a late click cannot reach another result.
#[derive(Clone, Debug)]
pub(crate) struct Shown(pub std::sync::Weak<CalcResult>);

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

fn send(action: Action) -> Message {
    Message::Xtb(crate::app::xtb::Action::Ts(TsAction::OrbitalDiagram(
        action,
    )))
}

/// The same update sent by the Path tab's animation checkboxes.
#[cfg(not(target_arch = "wasm32"))]
pub(in crate::app) fn select_for_export(
    orbital: reshiki::graphics::PathOrbital,
    selected: bool,
) -> Message {
    send(Action::ExportSelection(orbital, selected))
}

/// What the Path tab shows for one path's diagram. A different path starts
/// fresh except for the Canonical | Localized choice.
#[derive(Clone, Debug, Default)]
pub(crate) struct View {
    cache: reshiki::qcdata::walsh::OrbitalCache,
    pub(super) range: Option<(f64, f64)>,
    pub(super) selected: Option<usize>,
    pub(super) pinned: Option<usize>,
    pub(super) localized: bool,
    /// The selected localized track, by rank.
    pub(super) ibo: Option<usize>,
    pub(super) more: bool,
    /// A scan shows its photoexcited configuration.
    pub(super) light: bool,
    /// A path's lines are colored by mirror symmetry.
    pub(super) symmetry: bool,
    /// A labelled path shows its Woodward–Hoffmann correlation diagram.
    pub(super) correlation: bool,
    more_canonical: bool,
    /// Shared by the Canonical and Localized lists, scoped to one result.
    exports: Vec<surfaces::Orbital>,
    export_result: std::sync::Weak<CalcResult>,
    /// Candidate arrows of a published diagram, by its address: counted once.
    pub(super) arrows: std::cell::Cell<Option<(usize, usize)>>,
    /// Path atom names for one result at one drawing revision.
    names: std::cell::RefCell<NamesCache>,
}

type NamesCache = Option<(std::sync::Weak<CalcResult>, (u64, u64), localized::Names)>;

impl View {
    /// Candidate arrows of a diagram, counted the first time it is shown.
    /// Call it on the stored view so the count survives the view's clones.
    pub(super) fn arrow_count(&self, diagram: &Arc<WalshDiagram>) -> usize {
        let key = Arc::as_ptr(diagram) as usize;
        match self.arrows.get() {
            Some((shown, count)) if shown == key => count,
            _ => {
                let count = (0..diagram.ibos.len())
                    .filter(|&rank| diagram.curly_arrow(rank).is_some())
                    .count();
                self.arrows.set(Some((key, count)));
                count
            }
        }
    }

    /// Whether this view shows `path` in its Symmetry view: a view of another path
    /// says nothing about this one.
    pub(super) fn symmetry_on(&self, path: &IrcPath) -> bool {
        self.symmetry && self.cache.shares(&path.orbitals)
    }

    /// The orbital on the 3D path animation.
    pub(super) fn shown(&self) -> Option<surfaces::Orbital> {
        if self.localized {
            self.ibo.map(surfaces::Orbital::Localized)
        } else {
            self.selected.map(surfaces::Orbital::Canonical)
        }
    }

    /// The orbital chosen for `path`, if this view belongs to it.
    pub(in crate::app::xtb) fn shown_on(&self, path: &IrcPath) -> Option<surfaces::Orbital> {
        self.cache
            .shares(&path.orbitals)
            .then(|| self.shown())
            .flatten()
    }

    fn of(&self, path: &IrcPath) -> Self {
        if self.cache.shares(&path.orbitals) {
            self.clone()
        } else {
            // The Canonical | Localized choice carries over to the next path.
            Self {
                cache: path.orbitals.clone(),
                localized: self.localized,
                ..Self::default()
            }
        }
    }

    fn of_result(&self, path: &IrcPath, result: &CalcResult) -> Self {
        let mut view = self.of(path);
        if !std::ptr::eq(view.export_result.as_ptr(), result) {
            view.exports.clear();
        }
        view
    }
}

#[cfg(not(target_arch = "wasm32"))]
const FULL_EXPORT_HINT: &str = "Compute path orbitals with full results to export animations";

/// A checkbox beside a track's existing preview row.
#[cfg(not(target_arch = "wasm32"))]
fn export_checkbox(
    orbital: surfaces::Orbital,
    name: &str,
    checked: bool,
    enabled: bool,
) -> Element<'static, Message> {
    let id = match orbital {
        surfaces::Orbital::Canonical(id) => format!("xtb-orbitals-export-canonical-{id}"),
        surfaces::Orbital::Localized(rank) => format!("xtb-orbitals-export-localized-{rank}"),
    };
    let message = enabled.then(|| select_for_export(orbital, !checked));
    reshiki::accessibility::button(
        id,
        if enabled {
            format!("Include {name} in the animation export")
        } else {
            format!("{name}. {FULL_EXPORT_HINT}")
        },
        checkbox(checked)
            .size(14)
            .on_toggle_maybe(message.clone().map(|message| move |_| message.clone())),
    )
    .checked(checked)
    .on_press_maybe(message)
    .padding([4, 2])
    .style(|theme: &Theme, _| iced::widget::button::Style {
        text_color: theme.palette().text,
        ..Default::default()
    })
    .into()
}

#[cfg(not(target_arch = "wasm32"))]
fn export_heading(ready: bool) -> Element<'static, Message> {
    text(if ready {
        "Select orbitals to export"
    } else {
        FULL_EXPORT_HINT
    })
    .size(11)
    .style(crate::app::workspace::muted_text)
    .into()
}

fn export_animation_button(view: &View, enabled: bool) -> Option<Element<'static, Message>> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        (!view.exports.is_empty()).then(|| {
            accessible_command(
                "xtb-orbitals-export-animation",
                "Export the selected orbital animations",
                "Export animation…",
            )
            .padding([2, 6])
            .style(crate::app::workspace::control(false))
            .on_press_maybe(enabled.then_some(Message::GifExport(
                crate::app::gif_export::Action::OpenOrbitals,
            )))
            .into()
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (view, enabled);
        None
    }
}

/// Spectra and tracks of the first spin channel, in eV.
#[derive(Clone, Debug)]
pub(crate) struct Plot {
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
    pub path_labels: Option<Arc<reshiki::qcdata::walsh::symmetry::PathSymmetry>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Hit {
    Track(usize),
    Crossing(usize),
}

// The only indexing into the diagram. Saved diagrams passed `WalshDiagram::validate`
// and computed ones are built the same way: every frame has the first channel with
// `levels()` energies and occupations, every track one rank below `levels()` per
// frame, and crossings name existing samples and tracks. Callers keep `sample` below
// `samples()`, `rank` below `levels()` and ids from `tracks()` or `crossings()`.
#[allow(clippy::indexing_slicing)]
impl Plot {
    pub(crate) fn samples(&self) -> usize {
        self.diagram.frames.len()
    }

    pub(crate) fn levels(&self) -> usize {
        self.diagram.frames[0].channels[0].energies_hartree.len()
    }

    pub(crate) fn coordinate(&self, sample: usize) -> f64 {
        self.diagram.frames[sample].coordinate
    }

    pub(crate) fn energy(&self, sample: usize, rank: usize) -> f64 {
        self.diagram.frames[sample].channels[0].energies_hartree[rank] * HARTREE_TO_EV
    }

    fn occupied(&self, sample: usize, rank: usize) -> bool {
        let s = &self.diagram.frames[sample].channels[0];
        s.occupations[rank] + s.shared_beta.get(rank).copied().unwrap_or(0.) > 0.5
    }

    pub(crate) fn unrestricted(&self) -> bool {
        self.diagram.frames[0].channels.len() == 2
    }

    /// Energy-order rank of a track at a sample.
    pub(crate) fn level(&self, track: &CharacterTrack, sample: usize) -> usize {
        track.levels[sample] as usize
    }

    pub(crate) fn track(&self, id: usize) -> &CharacterTrack {
        &self.diagram.tracks[id]
    }

    pub(crate) fn crossing(&self, index: usize) -> &reshiki::qcdata::walsh::Crossing {
        &self.diagram.crossings[index]
    }
}

impl Plot {
    fn reference_label(&self) -> &'static str {
        if self.diagram.symmetry.is_some() {
            "Midpoint"
        } else {
            "TS‡"
        }
    }

    pub(crate) fn axis_labels(&self) -> [String; 3] {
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
    pub(crate) fn fitted_axis_labels(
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

    pub(crate) fn new(path: &IrcPath) -> Option<Self> {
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
            reshiki::qcdata::IrcEndpoint::Reactant => "R",
            reshiki::qcdata::IrcEndpoint::Product => path.product_label(),
            reshiki::qcdata::IrcEndpoint::Other => "End",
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
    pub(crate) fn of(result: &CalcResult) -> Option<Self> {
        let path = irc::saved(result)?;
        let mut plot = Self::new(path)?;
        if let (Some(sym), Some(search)) = (&plot.diagram.symmetry, super::saved_search(result)) {
            let forming = &search.forming_bonds;
            plot.mirrors = symmetry::named_mirrors(&sym.mirrors, forming);
            let symbol = |i: usize| {
                let z = usize::from(*path.trajectory.numbers.get(i)?);
                Some(reshiki::chemistry::ELEMENTS.get(z)?.symbol)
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
    pub(crate) fn homo(&self, sample: usize) -> Option<usize> {
        if let Some(h) = self.diagram.scan_homo() {
            return Some(h);
        }
        (0..self.levels())
            .rev()
            .find(|&r| self.filling(sample, r).is_some_and(|(held, _)| held >= 0.5))
    }

    /// The lowest level with room for at least half an electron.
    pub(crate) fn lumo(&self, sample: usize) -> Option<usize> {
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
    pub(crate) fn gap_band(&self) -> Option<Vec<(f64, f64, f64)>> {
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
    pub(crate) fn accessible_name(&self, light: bool, range: (f64, f64)) -> String {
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

    pub(crate) fn tracks(&self) -> impl Iterator<Item = (usize, &CharacterTrack)> {
        self.diagram
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.channel == 0)
    }

    /// The track at a rank of the first spin channel.
    pub(crate) fn track_at(&self, sample: usize, rank: usize) -> Option<usize> {
        self.tracks()
            .find(|(_, t)| self.level(t, sample) == rank)
            .map(|(id, _)| id)
    }

    pub(crate) fn track_energy(&self, track: &CharacterTrack, sample: usize) -> f64 {
        self.energy(sample, self.level(track, sample))
    }

    /// A scan opens on its frontier orbitals, where the verdict is; a path on every level.
    pub(crate) fn default_range(&self) -> (f64, f64) {
        if self.is_scan() {
            self.frontier_range()
        } else {
            self.all_range()
        }
    }

    pub(crate) fn all_range(&self) -> (f64, f64) {
        self.window(0..self.levels())
    }

    /// HOMO−4 to LUMO+4 at every sample.
    pub(crate) fn frontier_range(&self) -> (f64, f64) {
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
    pub(crate) fn crossings(&self) -> impl Iterator<Item = usize> + '_ {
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

    pub(crate) fn crossing_point(&self, index: usize) -> (f64, f64) {
        let c = &self.crossing(index);
        let [a, b] = c.tracks.map(|t| self.track_energy(self.track(t), c.sample));
        (self.coordinate(c.sample), (a + b) / 2.)
    }

    /// "HOMO−1" or "LUMO+2" by energy order at a sample.
    pub(crate) fn frontier_name(&self, sample: usize, rank: usize) -> String {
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
    pub(crate) fn track_name(&self, id: usize) -> String {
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

    fn spin_label(&self, name: String) -> String {
        if self.unrestricted() {
            format!("α {name}")
        } else {
            name
        }
    }

    /// The selected orbital's one-line summary, in the shown configuration.
    pub(crate) fn describe(&self, id: usize, light: bool) -> String {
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
    pub(crate) fn occupancy_word(&self, id: usize, light: bool) -> &'static str {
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

    pub(crate) fn crossing_text(&self, index: usize) -> String {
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

/// Every palette color, so a theme of the same darkness still redraws a cache.
fn palette_key(theme: &Theme) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::hash::DefaultHasher::new();
    format!("{:?}", theme.palette()).hash(&mut hash);
    hash.finish()
}

/// Plot area and energy window, shared by drawing and picking.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Axes {
    pub plot: Rectangle,
    pub span: (f64, f64),
    pub range: (f64, f64),
}

impl Axes {
    pub(crate) fn new(size: Size, span: (f64, f64), range: (f64, f64)) -> Self {
        Self {
            plot: Rectangle::new(
                Point::new(LEFT, TOP),
                Size::new(
                    (size.width - LEFT - RIGHT).max(1.),
                    (size.height - TOP - BOTTOM).max(1.),
                ),
            ),
            span,
            range,
        }
    }
    pub(crate) fn x(&self, coordinate: f64) -> f32 {
        self.plot.x
            + ((coordinate - self.span.0) / (self.span.1 - self.span.0)) as f32 * self.plot.width
    }
    pub(crate) fn y(&self, energy: f64) -> f32 {
        self.plot.y + self.plot.height
            - ((energy - self.range.0) / (self.range.1 - self.range.0)) as f32 * self.plot.height
    }
    fn energy(&self, y: f32) -> f64 {
        self.range.0
            + f64::from((self.plot.y + self.plot.height - y) / self.plot.height)
                * (self.range.1 - self.range.0)
    }
    fn coordinate(&self, x: f32) -> f64 {
        self.span.0 + f64::from((x - self.plot.x) / self.plot.width) * (self.span.1 - self.span.0)
    }
}

/// Zoom the window around `energy`, within the full range.
pub(crate) fn zoomed(
    range: (f64, f64),
    full: (f64, f64),
    energy: f64,
    factor: f64,
) -> Option<(f64, f64)> {
    let width = ((range.1 - range.0) * factor).max(MIN_WINDOW);
    if width >= full.1 - full.0 {
        return None;
    }
    let at = (energy - range.0) / (range.1 - range.0);
    Some(clamped(
        (energy - width * at, energy + width * (1. - at)),
        full,
    ))
}

fn clamped((lo, hi): (f64, f64), full: (f64, f64)) -> (f64, f64) {
    let shift = (full.0 - lo).max(0.) + (full.1 - hi).min(0.);
    (lo + shift, hi + shift)
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f32 {
    let ab = b - a;
    let length = ab.x * ab.x + ab.y * ab.y;
    let t = if length > 0. {
        (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / length).clamp(0., 1.)
    } else {
        0.
    };
    p.distance(a + ab * t)
}

const TIP_LINE: f32 = 14.;
/// Conservative width of one character of the 10 px UI font.
const TIP_CHAR: f32 = FONT * 0.62;

/// Wrap a tooltip at spaces to the panel width; return its box and lines.
pub(crate) fn tooltip_layout(content: &str, width: f32) -> (Size, Vec<String>) {
    let columns = (((width - 14.) / TIP_CHAR).floor() as usize).max(8);
    let mut lines: Vec<String> = vec![];
    for word in content.split(' ') {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= columns => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    let longest = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
    let size = Size::new(
        (longest as f32 * TIP_CHAR + 10.).min(width - 4.),
        TIP_LINE * lines.len() as f32 + 4.,
    );
    (size, lines)
}

/// Above and right of the pointer, flipped and clamped to stay inside the canvas.
pub(crate) fn tooltip_origin(point: Point, size: Size, bounds: Size) -> Point {
    let x = if point.x + 10. + size.width <= bounds.width - 2. {
        point.x + 10.
    } else {
        point.x - 10. - size.width
    };
    let y = if point.y - 8. - size.height >= 2. {
        point.y - 8. - size.height
    } else {
        point.y + 16.
    };
    Point::new(
        x.clamp(2., (bounds.width - size.width - 2.).max(2.)),
        y.clamp(2., (bounds.height - size.height - 2.).max(2.)),
    )
}

/// The canvas and everything it needs, rebuilt with each view.
pub(crate) struct Chart {
    pub plot: Plot,
    pub range: (f64, f64),
    pub full: (f64, f64),
    pub selected: Option<usize>,
    pub pinned: Option<usize>,
    /// Coordinate of the frame shown by the path scrubber.
    pub cursor: Option<f64>,
    /// IRC frame coordinates a click can seek to; empty without frames.
    pub frames: Vec<f64>,
    pub stale: bool,
    /// Whether the window is HOMO−4 … LUMO+4.
    pub frontier: bool,
    /// A scan or a correlation diagram shows its photoexcited configuration.
    pub light: bool,
    /// A labelled path drawn as its Woodward–Hoffmann correlation diagram.
    pub correlation: bool,
}

#[derive(Default)]
pub(crate) struct ChartState {
    drag: Option<Drag>,
    /// Plain scrolling scrolls the panel; ⌘ or Ctrl zooms the plot.
    modifiers: iced::keyboard::Modifiers,
    cache: canvas::Cache,
    key: std::cell::Cell<Option<Key>>,
}

#[derive(Clone, Copy)]
struct Drag {
    start: Point,
    range: (f64, f64),
    moved: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    diagram: usize,
    range: [u64; 2],
    selected: Option<usize>,
    pinned: Option<usize>,
    size: [u32; 2],
    /// Every palette colour, so a theme of the same darkness still redraws.
    palette: u64,
    stale: bool,
    light: bool,
    colored: bool,
    correlation: bool,
}

impl Chart {
    pub(crate) fn axes(&self, size: Size) -> Axes {
        Axes::new(size, self.plot.span, self.range)
    }

    /// Crossing circles win over lines; otherwise the nearest visible line within
    /// reach wins. A solid energy-order segment belongs to the track at that rank
    /// on its nearer sample; a dashed segment belongs to its own track. Colored
    /// lines are only tracks, so only they are hit.
    pub(crate) fn pick(&self, axes: &Axes, point: Point) -> Option<Hit> {
        if !axes.plot.contains(point) {
            return None;
        }
        let plot = &self.plot;
        for i in plot.crossings() {
            let (x, e) = plot.crossing_point(i);
            if Point::new(axes.x(x), axes.y(e)).distance(point) <= 8. {
                return Some(Hit::Crossing(i));
            }
        }
        let at = |k: usize, e: f64| Point::new(axes.x(plot.coordinate(k)), axes.y(e));
        let mut best: Option<(f32, usize)> = None;
        let mut consider = |d: f32, id: Option<usize>| {
            if let Some(id) = id
                && d <= PICK
                && best.is_none_or(|(nearest, _)| d < nearest)
            {
                best = Some((d, id));
            }
        };
        for k in 1..plot.samples() {
            let (x0, x1) = (axes.x(plot.coordinate(k - 1)), axes.x(plot.coordinate(k)));
            if point.x < x0.min(x1) - PICK || point.x > x0.max(x1) + PICK {
                continue;
            }
            let nearer = if (point.x - x0).abs() <= (point.x - x1).abs() {
                k - 1
            } else {
                k
            };
            // Colored lines are only tracks: hidden energy-order lines are empty space.
            for rank in (0..plot.levels()).filter(|_| !plot.colored()) {
                let d = distance_to_segment(
                    point,
                    at(k - 1, plot.energy(k - 1, rank)),
                    at(k, plot.energy(k, rank)),
                );
                if d <= PICK {
                    consider(d, plot.track_at(nearer, rank));
                }
            }
            for (id, track) in plot.tracks().filter(|&(id, _)| plot.joined(id, k)) {
                if plot.colored() || plot.level(track, k - 1) != plot.level(track, k) {
                    let d = distance_to_segment(
                        point,
                        at(k - 1, plot.track_energy(track, k - 1)),
                        at(k, plot.track_energy(track, k)),
                    );
                    consider(d, Some(id));
                }
            }
        }
        best.map(|(_, id)| Hit::Track(id))
    }

    pub(crate) fn hover_text(&self, axes: &Axes, point: Point) -> Option<String> {
        Some(match self.pick(axes, point)? {
            Hit::Crossing(i) => self.plot.crossing_text(i),
            Hit::Track(id) => {
                let track = &self.plot.track(id);
                let mut text = format!(
                    "{} · {}",
                    self.plot.frontier_name(0, self.plot.level(track, 0)),
                    self.plot.track_name(id)
                );
                if let Some(label) = self.plot.label(id, 0) {
                    text.push_str(" · ");
                    text.push_str(&label);
                }
                text
            }
        })
    }

    /// The IRC frame nearest a click, for the shared scrubber.
    pub(crate) fn seek(&self, axes: &Axes, x: f32) -> Option<usize> {
        let coordinate = axes.coordinate(x);
        self.frames
            .iter()
            .enumerate()
            .min_by(|a, b| {
                (a.1 - coordinate)
                    .abs()
                    .total_cmp(&(b.1 - coordinate).abs())
            })
            .map(|(i, _)| i)
    }

    fn key(&self, size: Size, theme: &Theme) -> Key {
        Key {
            diagram: Arc::as_ptr(&self.plot.diagram) as usize,
            range: [self.range.0.to_bits(), self.range.1.to_bits()],
            selected: self.selected,
            pinned: self.pinned,
            size: [size.width.to_bits(), size.height.to_bits()],
            palette: palette_key(theme),
            stale: self.stale,
            light: self.light,
            colored: self.plot.colored(),
            correlation: self.correlation,
        }
    }

    fn draw_static(&self, frame: &mut Frame, theme: &Theme) {
        let axes = self.axes(frame.size());
        let muted = crate::appearance::muted(theme);
        let ink = if self.stale {
            muted
        } else {
            theme.palette().text
        };
        let accent = crate::appearance::readable(
            theme.palette().primary,
            &[theme.palette().background],
            reshiki::color_contrast::TEXT_TARGET,
        );
        let amber = crate::appearance::readable(
            theme.palette().warning,
            &[theme.palette().background],
            reshiki::color_contrast::TEXT_TARGET,
        );
        let grid = Color { a: 0.22, ..muted };
        let label = |frame: &mut Frame, content: String, at: Point, color, align| {
            frame.fill_text(Text {
                content,
                position: at,
                color,
                size: FONT.into(),
                align_x: align,
                align_y: iced::alignment::Vertical::Center,
                ..Text::default()
            });
        };
        frame.with_save(|frame| {
            frame.translate(iced::Vector::new(8., axes.plot.center_y()));
            frame.rotate(-std::f32::consts::FRAC_PI_2);
            label(
                frame,
                "E (eV)".into(),
                Point::ORIGIN,
                muted,
                iced::alignment::Horizontal::Center.into(),
            );
        });
        let (_, _, ticks) = crate::app::energy_plot::scale::nice_scale(self.range.0, self.range.1);
        let mut last = f32::INFINITY;
        for tick in ticks
            .into_iter()
            .filter(|t| (self.range.0..=self.range.1).contains(t))
        {
            let y = axes.y(tick);
            frame.stroke(
                &Path::line(
                    Point::new(axes.plot.x, y),
                    Point::new(axes.plot.x + axes.plot.width, y),
                ),
                Stroke::default().with_color(grid).with_width(0.7),
            );
            if last - y >= 12. {
                label(
                    frame,
                    format!("{tick:.1}").replace('-', "−"),
                    Point::new(LEFT - 7., y),
                    muted,
                    iced::alignment::Horizontal::Right.into(),
                );
                last = y;
            }
        }
        let bottom = axes.plot.y + axes.plot.height + 9.;
        if self.correlation {
            // An undecided diagram has no bars, so no columns to name.
            let [start, end] = self
                .plot
                .correlation(self.light)
                .filter(|c| !c.levels.is_empty())
                .map(|c| c.columns(&self.plot))
                .unwrap_or_default();
            for (text, fractions) in [
                (start, correlation::LEFT_BARS),
                (end, correlation::RIGHT_BARS),
            ] {
                let x = axes.plot.x + axes.plot.width * (fractions.0 + fractions.1) / 2.;
                label(
                    frame,
                    text,
                    Point::new(x, bottom),
                    muted,
                    iced::alignment::Horizontal::Center.into(),
                );
            }
            frame.with_clip(axes.plot, |frame| {
                self.draw_correlation(frame, theme, &axes, (ink, muted, amber));
            });
            return;
        }
        let labels = self.plot.fitted_axis_labels(
            (
                axes.plot.x,
                axes.x(self.plot.coordinate(self.plot.ts)),
                axes.plot.x + axes.plot.width,
            ),
            |text| text.chars().count() as f32 * TIP_CHAR,
        );
        for (x, text, align) in [
            (
                axes.plot.x,
                labels[0].as_str(),
                iced::alignment::Horizontal::Left,
            ),
            (
                axes.x(self.plot.coordinate(self.plot.ts)),
                labels[1].as_str(),
                iced::alignment::Horizontal::Center,
            ),
            (
                axes.plot.x + axes.plot.width,
                labels[2].as_str(),
                iced::alignment::Horizontal::Right,
            ),
        ] {
            label(
                frame,
                text.into(),
                Point::new(x, bottom),
                muted,
                align.into(),
            );
        }
        let plot = &self.plot;
        let point = |k: usize, e: f64| Point::new(axes.x(plot.coordinate(k)), axes.y(e));
        frame.with_clip(axes.plot, |frame| {
            if let Some(edges) = plot.gap_band() {
                let at = |x: f64, e: f64| Point::new(axes.x(x), axes.y(e));
                let band = Path::new(|p| {
                    for (i, &(x, homo, _)) in edges.iter().enumerate() {
                        if i == 0 {
                            p.move_to(at(x, homo));
                        } else {
                            p.line_to(at(x, homo));
                        }
                    }
                    for &(x, _, lumo) in edges.iter().rev() {
                        p.line_to(at(x, lumo));
                    }
                    p.close();
                });
                frame.fill(&band, Color { a: 0.10, ..accent });
            }
            let dashed = |color: Color, width: f32| Stroke {
                line_dash: canvas::LineDash {
                    segments: &[3., 2.],
                    offset: 0,
                },
                ..Stroke::default().with_color(color).with_width(width)
            };
            if plot.colored() {
                self.draw_scan(frame, theme, &axes, ink, muted);
            } else {
                for rank in 0..plot.levels() {
                    for k in 1..plot.samples() {
                        let occupied = plot.occupied(k - 1, rank);
                        frame.stroke(
                            &Path::line(
                                point(k - 1, plot.energy(k - 1, rank)),
                                point(k, plot.energy(k, rank)),
                            ),
                            Stroke::default()
                                .with_color(if occupied {
                                    ink
                                } else {
                                    Color { a: 0.55, ..muted }
                                })
                                .with_width(if occupied { 1.2 } else { 1. }),
                        );
                    }
                }
                // A character line that does not carry over a step breaks there.
                for (id, track) in plot.tracks() {
                    for k in 1..plot.samples() {
                        if plot.level(track, k - 1) != plot.level(track, k) && plot.joined(id, k) {
                            frame.stroke(
                                &Path::line(
                                    point(k - 1, plot.track_energy(track, k - 1)),
                                    point(k, plot.track_energy(track, k)),
                                ),
                                dashed(Color { a: 0.8, ..accent }, 0.9),
                            );
                        }
                    }
                }
            }
            for (id, color, width) in [(self.pinned, amber, 2.2), (self.selected, accent, 2.6)]
                .into_iter()
                .filter_map(|(id, color, width)| Some((id?, color, width)))
            {
                // A colored highlight keeps the track's occupation style.
                if plot.colored() {
                    self.draw_scan_track(frame, &axes, id, color, width);
                    continue;
                }
                let track = &plot.track(id);
                let line = Path::new(|p| {
                    p.move_to(point(0, plot.track_energy(track, 0)));
                    for k in 1..plot.samples() {
                        let at = point(k, plot.track_energy(track, k));
                        if plot.joined(id, k) {
                            p.line_to(at);
                        } else {
                            p.move_to(at);
                        }
                    }
                });
                frame.stroke(
                    &line,
                    Stroke::default()
                        .with_color(color)
                        .with_width(width)
                        .with_line_join(canvas::LineJoin::Round),
                );
            }
            for i in plot.crossings() {
                let (x, e) = plot.crossing_point(i);
                let circle = Path::circle(Point::new(axes.x(x), axes.y(e)), 5.5);
                let stroke = Stroke::default().with_color(amber).with_width(1.3);
                frame.stroke(
                    &circle,
                    if plot.crossing(i).kind == CrossingKind::AvoidedCandidate {
                        stroke
                    } else {
                        Stroke {
                            line_dash: canvas::LineDash {
                                segments: &[2., 2.],
                                offset: 0,
                            },
                            ..stroke
                        }
                    },
                );
            }
            if plot.is_scan() {
                self.draw_mark(frame, &axes, amber);
            }
            // An unresolved ring, where a break hides the exact crossing, is dashed.
            for ring in plot.symmetry_crossings() {
                let circle = Path::circle(Point::new(axes.x(ring.x), axes.y(ring.energy)), 7.);
                let stroke = Stroke::default().with_color(amber).with_width(1.8);
                frame.stroke(
                    &circle,
                    if ring.resolved {
                        stroke
                    } else {
                        Stroke {
                            line_dash: canvas::LineDash {
                                segments: &[3., 2.],
                                offset: 0,
                            },
                            ..stroke
                        }
                    },
                );
            }
        });
    }

    /// The scrubber's frame line, drawn above the cached diagram.
    fn draw_cursor(&self, frame: &mut Frame, theme: &Theme) {
        let Some(cursor) = self.cursor else {
            return;
        };
        let axes = self.axes(frame.size());
        let x = axes.x(cursor);
        let accent = crate::appearance::readable(
            theme.palette().primary,
            &[theme.palette().background],
            reshiki::color_contrast::TEXT_TARGET,
        );
        frame.stroke(
            &Path::line(
                Point::new(x, axes.plot.y),
                Point::new(x, axes.plot.y + axes.plot.height),
            ),
            Stroke::default()
                .with_color(Color { a: 0.7, ..accent })
                .with_width(1.2),
        );
    }

    fn draw_hover(&self, frame: &mut Frame, theme: &Theme, point: Point) {
        let axes = self.axes(frame.size());
        let Some(content) = self.hover_text(&axes, point) else {
            return;
        };
        let (size, lines) = tooltip_layout(&content, frame.width());
        let origin = tooltip_origin(point, size, frame.size());
        frame.fill_rectangle(origin, size, theme.palette().background);
        frame.stroke(
            &Path::rectangle(origin, size),
            Stroke::default()
                .with_color(crate::appearance::muted(theme))
                .with_width(0.8),
        );
        for (i, line) in lines.into_iter().enumerate() {
            frame.fill_text(Text {
                content: line,
                position: origin + iced::Vector::new(5., 9. + TIP_LINE * i as f32),
                color: theme.palette().text,
                size: FONT.into(),
                align_y: iced::alignment::Vertical::Center,
                ..Text::default()
            });
        }
    }
}

impl canvas::Program<Message> for Chart {
    type State = ChartState;

    fn update(
        &self,
        state: &mut ChartState,
        event: &iced::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let axes = self.axes(bounds.size());
        if let iced::Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)) = event {
            state.modifiers = *modifiers;
            return None;
        }
        let iced::Event::Mouse(event) = event else {
            return None;
        };
        match event {
            mouse::Event::CursorMoved { .. } => {
                if let (Some(drag), Some(at)) = (&mut state.drag, cursor.position_in(bounds)) {
                    let dy = at.y - drag.start.y;
                    drag.moved |= dy.abs() > 3.;
                    if drag.moved {
                        let shift =
                            f64::from(dy / axes.plot.height) * (drag.range.1 - drag.range.0);
                        let range =
                            clamped((drag.range.0 + shift, drag.range.1 + shift), self.full);
                        return Some(canvas::Action::publish(send(Action::Range(Some(range)))));
                    }
                }
                Some(canvas::Action::request_redraw())
            }
            mouse::Event::CursorLeft => Some(canvas::Action::request_redraw()),
            mouse::Event::WheelScrolled { delta } => {
                if !(state.modifiers.command() || state.modifiers.control()) {
                    return None;
                }
                let at = cursor.position_in(bounds)?;
                let lines = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => f64::from(*y),
                    mouse::ScrollDelta::Pixels { y, .. } => f64::from(*y) / 40.,
                };
                // Showing every level already: let the panel scroll instead.
                if lines <= 0. && self.range == self.full {
                    return None;
                }
                let range = zoomed(
                    self.range,
                    self.full,
                    axes.energy(at.y),
                    0.85_f64.powf(lines),
                );
                Some(canvas::Action::publish(send(Action::Range(range))).and_capture())
            }
            // Movement decides: a drag pans; a click selects a line or seeks.
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let at = cursor.position_in(bounds)?;
                state.drag = Some(Drag {
                    start: at,
                    range: self.range,
                    moved: false,
                });
                Some(canvas::Action::capture())
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                let drag = state.drag.take()?;
                // The correlation diagram has no lines to pick and no frames to seek.
                if drag.moved || self.correlation {
                    return Some(canvas::Action::capture());
                }
                let message = match self.pick(&axes, drag.start) {
                    Some(Hit::Track(id)) => {
                        send(Action::Select((self.selected != Some(id)).then_some(id)))
                    }
                    Some(Hit::Crossing(_)) => return Some(canvas::Action::capture()),
                    None => Message::Xtb(crate::app::xtb::Action::Ts(TsAction::IrcSeek(
                        self.seek(&axes, drag.start.x)?,
                    ))),
                };
                Some(canvas::Action::publish(message).and_capture())
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        state: &ChartState,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if state.drag.is_some_and(|d| d.moved) {
            return mouse::Interaction::Grabbing;
        }
        match cursor.position_in(bounds) {
            Some(at) if !self.correlation && self.pick(&self.axes(bounds.size()), at).is_some() => {
                mouse::Interaction::Pointer
            }
            Some(_) => mouse::Interaction::Grab,
            None => mouse::Interaction::default(),
        }
    }

    fn draw(
        &self,
        state: &ChartState,
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let key = self.key(bounds.size(), theme);
        if state.key.get() != Some(key) {
            state.cache.clear();
            state.key.set(Some(key));
        }
        let fixed = state.cache.draw(renderer, bounds.size(), |frame| {
            self.draw_static(frame, theme)
        });
        let mut hover = Frame::new(renderer, bounds.size());
        // The correlation diagram's x is the two ends, not the path: no frame line or
        // hover over traces it does not draw.
        if !self.correlation {
            self.draw_cursor(&mut hover, theme);
            if let Some(at) = cursor.position_in(bounds).filter(|_| state.drag.is_none()) {
                self.draw_hover(&mut hover, theme, at);
            }
        }
        vec![fixed, hover.into_geometry()]
    }
}

impl App {
    /// Drop checked tracks once their underlying calculation is removed or replaced.
    fn xtb_orbital_export_sync(&mut self) {
        let view = &self.tab.xtb.orbital_diagram;
        if view.exports.is_empty()
            || self.xtb_shown_entry().is_some_and(|(_, stored)| {
                std::ptr::eq(view.export_result.as_ptr(), Arc::as_ptr(&stored.result))
            })
        {
            return;
        }
        // A canvas selection can temporarily show another molecule. Keep the
        // original tracks until that result is removed or replaced. of_result
        // hides them when the dock displays any other result.
        if !self
            .tab
            .doc
            .science
            .results
            .iter()
            .any(|stored| std::ptr::eq(view.export_result.as_ptr(), Arc::as_ptr(&stored.result)))
        {
            let view = &mut self.tab.xtb.orbital_diagram;
            view.exports.clear();
            view.export_result = std::sync::Weak::new();
        }
    }

    /// The shown result, its attachment and its path.
    fn xtb_orbital_path(&self) -> Option<(Arc<CalcResult>, u64, &IrcPath)> {
        let stored = self.xtb_shown()?.stored;
        Some((
            stored.result.clone(),
            stored.attachment,
            irc::saved(&stored.result)?,
        ))
    }

    pub(super) fn xtb_orbital_diagram_action(&mut self, action: Action) -> Task {
        match action {
            Action::Surface(key, built) => {
                self.xtb_path_surface_built(key, built);
                return iced::Task::none();
            }
            Action::Settle => return iced::Task::none(),
            Action::Labels(diagram, labels) => {
                symmetry::finish(&self.tab.xtb.path_labels, &diagram.0, labels);
                return iced::Task::none();
            }
            Action::Pictures(pictures) => {
                self.xtb_path_pictures(pictures);
                return iced::Task::none();
            }
            _ => {}
        }
        let Some((result, attachment, path)) = self.xtb_orbital_path() else {
            return iced::Task::none();
        };
        let stale = self.xtb_ts_result_stale(&result);
        let Some(plot) = self.xtb_plot(&result, stale) else {
            return iced::Task::none();
        };
        let mut labels = iced::Task::none();
        let mut view = self.tab.xtb.orbital_diagram.of_result(path, &result);
        view.export_result = Arc::downgrade(&result);
        // Only a click on a line or row opens the 3D path, not a view switch.
        // Light changes the scan's verdict: the status line follows.
        let light = matches!(action, Action::Light(_));
        let reveal = matches!(
            action,
            Action::Select(Some(_)) | Action::SelectLocalized(Some(_))
        );
        match action {
            // None is the default window, which for a scan is the frontier: keep "all" explicit.
            Action::Range(range) => {
                view.range = range.or_else(|| plot.is_scan().then(|| plot.all_range()));
            }
            // From any other window Frontier zooms in; from the frontier it shows all.
            Action::Frontier => {
                let frontier = plot.frontier_range();
                let shown = view.range.unwrap_or_else(|| plot.default_range());
                let next = if shown == frontier {
                    plot.all_range()
                } else {
                    frontier
                };
                view.range = (next != plot.default_range()).then_some(next);
            }
            Action::Select(id) => {
                view.selected = id.filter(|&i| plot.diagram.tracks.get(i).is_some());
                if view.selected.is_some() && view.selected == view.pinned {
                    view.pinned = None;
                }
            }
            // Pinning the selection replaces an earlier pin.
            Action::Pin => {
                if let Some(id) = view.selected.take() {
                    view.pinned = Some(id);
                }
            }
            Action::Unpin => view.pinned = None,
            Action::Localized(on) => view.localized = on,
            Action::Light(on) => view.light = on,
            Action::Symmetry(on) => {
                view.symmetry = on;
                view.correlation = false;
                if on && !stale {
                    labels = self.xtb_symmetry_begin(&result);
                }
            }
            // The correlation diagram reads the same labels.
            // The correlation diagram opens on its own levels, whatever the zoom was.
            Action::Correlation(on) => {
                view.symmetry = on;
                view.correlation = on;
                view.range = None;
                if on && !stale {
                    labels = self.xtb_symmetry_begin(&result);
                }
            }
            Action::SelectLocalized(rank) => {
                view.ibo = rank.filter(|&r| r < plot.diagram.ibos.len());
            }
            Action::MoreLocalized(more) => view.more = more,
            Action::MoreCanonical(more) => view.more_canonical = more,
            #[cfg(not(target_arch = "wasm32"))]
            Action::ExportSelection(orbital, selected) => {
                let valid = match orbital {
                    surfaces::Orbital::Canonical(id) => plot
                        .diagram
                        .tracks
                        .get(id)
                        .is_some_and(|track| track.channel == 0),
                    surfaces::Orbital::Localized(rank) => rank < plot.diagram.ibos.len(),
                };
                if valid && selected && !view.exports.contains(&orbital) {
                    view.exports.push(orbital);
                } else if !selected {
                    view.exports.retain(|&chosen| chosen != orbital);
                }
            }
            // The button may outlive its path: place only on the same, current result.
            Action::PlaceArrows(Shown(shown)) => {
                if !std::ptr::eq(shown.as_ptr(), Arc::as_ptr(&result))
                    || self.xtb_ts_result_stale(&result)
                {
                    self.xtb_set_palette_status(
                        crate::app::xtb::palette::StatusKind::Palette,
                        "No arrows placed: this path no longer matches the drawing",
                        true,
                    );
                } else {
                    self.xtb_place_curly_arrows(&result, attachment, &plot);
                }
                return crate::app::focus_drawing();
            }
            Action::Place => {
                self.tab.xtb.orbital_diagram = view.clone();
                self.xtb_place_orbital_diagram(&result, attachment, &plot, &view);
                // The path timeline keeps arrow keys while focused: hand them back.
                return crate::app::focus_drawing();
            }
            Action::Surface(..) | Action::Settle | Action::Pictures(..) | Action::Labels(..) => {}
            Action::Export(format) => {
                self.tab.xtb.orbital_diagram = view.clone();
                return self.xtb_export_orbital_diagram(&result, &plot, &view, format);
            }
        }
        self.tab.xtb.orbital_diagram = view;
        if light && plot.is_scan() {
            self.xtb_path_headline(true);
        }
        // A clicked line also shows on the placed path animations of this path.
        if reveal {
            let link = reshiki::graphics::OrbitalPathLink {
                result: reshiki::science::result_key(&result),
                attachment,
            };
            let shown = self.tab.xtb.orbital_diagram.shown();
            self.xtb_path_animations_follow(&link, shown);
        }
        // A chosen orbital appears at once: open the 3D path at the scrubber's frame.
        // Without coefficients (a light save) there is no surface, and the
        // endpoint preview stays.
        if reveal
            && self
                .tab
                .xtb
                .orbital_diagram
                .shown()
                .is_some_and(|orbital| surfaces::row(&plot.diagram, orbital, 0).is_some())
            && self.xtb_irc_frame().is_none()
            && let Some(frame) = self.xtb_irc_shown_frame()
        {
            self.xtb_seek_irc(frame);
        }
        labels
    }

    /// A scan's verdict in the configuration its diagram shows.
    pub(in crate::app::xtb) fn xtb_scan_status(&self, result: &CalcResult) -> Option<String> {
        let path = irc::saved(result)?;
        let plot = Plot::of(result).filter(Plot::is_scan)?;
        Some(plot.verdict_text(self.tab.xtb.orbital_diagram.of(path).light))
    }

    /// Start the shown path's labels again when its Symmetry or WH view is open and
    /// its orbitals were recomputed: the new diagram has none yet.
    #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
    pub(in crate::app::xtb) fn xtb_relabel_shown(&self) -> Task {
        match self.xtb_orbital_path() {
            Some((result, _, path))
                if self.tab.xtb.orbital_diagram.symmetry_on(path)
                    && !self.xtb_ts_result_stale(&result) =>
            {
                self.xtb_symmetry_begin(&result)
            }
            _ => iced::Task::none(),
        }
    }

    /// What a path's Symmetry view can show: its labels once worked out, or why not.
    /// An outdated path shows none.
    pub(in crate::app::xtb) fn xtb_path_labels(
        &self,
        result: &CalcResult,
        stale: bool,
    ) -> symmetry::Labels {
        let off = |reason: &str| symmetry::Labels::Off(reason.to_owned());
        if stale {
            return off(symmetry::OUTDATED);
        }
        let Some((path, diagram)) =
            irc::saved(result).and_then(|path| Some((path, path.orbitals.get()?)))
        else {
            return off(symmetry::NO_ORBITALS);
        };
        let forming = super::saved_search(result).map_or(&[][..], |s| &s.forming_bonds);
        symmetry::labels(&self.tab.xtb.path_labels, path, &diagram, forming)
    }

    /// Work out a path's labels off the UI thread, once: Energy stays shown meanwhile.
    fn xtb_symmetry_begin(&self, result: &CalcResult) -> Task {
        let Some((path, diagram)) =
            irc::saved(result).and_then(|path| Some((path, path.orbitals.get()?)))
        else {
            return iced::Task::none();
        };
        let forming = super::saved_search(result).map_or(&[][..], |s| &s.forming_bonds);
        let Some(mirrors) = symmetry::begin(&self.tab.xtb.path_labels, path, &diagram, forming)
        else {
            return iced::Task::none();
        };
        let key = symmetry::Diagram(Arc::downgrade(&diagram));
        let path = path.clone();
        let forming = forming.to_vec();
        let work = move || {
            diagram
                .label_path(&path, &mirrors, &forming, || false)
                .map(Arc::new)
                .map_err(|e| e.to_string())
        };
        iced::Task::perform(
            async move {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let (tx, rx) = iced::futures::channel::oneshot::channel();
                    let spawned = std::thread::Builder::new()
                        .name("xtb-path-symmetry".into())
                        .spawn(move || {
                            let _ = tx.send(work());
                        });
                    match spawned {
                        Ok(_) => rx
                            .await
                            .unwrap_or_else(|_| Err("Symmetry stopped".to_owned())),
                        Err(e) => Err(e.to_string()),
                    }
                }
                #[cfg(target_arch = "wasm32")]
                work()
            },
            move |labels| send(Action::Labels(key.clone(), labels)),
        )
    }

    /// A result's plot as the Path tab shows it: in the Symmetry view, a current path
    /// carries its mirror labels once they are worked out.
    pub(super) fn xtb_plot(&self, result: &CalcResult, stale: bool) -> Option<Plot> {
        let mut plot = Plot::of(result)?;
        if irc::saved(result).is_some_and(|path| self.tab.xtb.orbital_diagram.symmetry_on(path))
            && !plot.is_scan()
            && let symmetry::Labels::Ready(labels) = self.xtb_path_labels(result, stale)
        {
            let forming = super::saved_search(result).map_or(&[][..], |s| &s.forming_bonds);
            plot.mirrors = symmetry::named_mirrors(&labels.mirrors, forming);
            plot.path_labels = Some(labels);
        }
        Some(plot)
    }

    /// The canvas program for a result's path, with the frame shown by the scrubber.
    pub(super) fn xtb_orbital_chart(
        &self,
        result: &CalcResult,
        cursor: Option<usize>,
        interactive: bool,
        stale: bool,
    ) -> Option<(Chart, View)> {
        let path = irc::saved(result)?;
        let plot = self.xtb_plot(result, stale)?;
        let view = self.tab.xtb.orbital_diagram.of_result(path, result);
        let full = plot.all_range();
        let correlation = view.correlation && plot.path_labels.is_some();
        let chart = Chart {
            cursor: cursor.and_then(|f| path.orbital_coordinates().get(f).copied()),
            range: view.range.unwrap_or_else(|| {
                correlation
                    .then(|| plot.correlation_range(view.light))
                    .flatten()
                    .unwrap_or_else(|| plot.default_range())
            }),
            full,
            selected: view.selected,
            pinned: view.pinned,
            frames: if path.has_frames() && interactive {
                path.orbital_coordinates().to_vec()
            } else {
                vec![]
            },
            stale,
            frontier: view.range.unwrap_or_else(|| plot.default_range()) == plot.frontier_range(),
            light: view.light && (plot.is_scan() || correlation),
            correlation,
            plot,
        };
        Some((chart, view))
    }

    /// The diagram section under the Path tab's energy profile.
    pub(in crate::app::xtb) fn xtb_orbital_diagram(
        &self,
        result: &Arc<CalcResult>,
        cursor: Option<usize>,
        height: f32,
        interactive: bool,
        stale: bool,
    ) -> Option<Element<'static, Message>> {
        let (chart, view) = self.xtb_orbital_chart(result, cursor, interactive, stale)?;
        let export_ready = interactive
            && !stale
            && chart.plot.diagram.has_coefficients()
            && irc::saved(result).is_some_and(IrcPath::has_frames);
        let frontier = chart.frontier;
        let command = |id: &'static str, name: &'static str, label: &'static str, action| {
            accessible_command(id, name, label)
                .padding([2, 6])
                .style(crate::app::workspace::control(false))
                .on_press_maybe(interactive.then(|| send(action)))
        };
        let mut title = String::from("Orbitals");
        if chart.plot.unrestricted() && !view.localized {
            title.push_str(" (α)");
        }
        let mode = |id: &'static str, name: &'static str, label: &'static str, on: bool| {
            let active = view.localized == on;
            accessible_command(id, name, label)
                .padding([2, 6])
                .checked(active)
                .style(crate::app::workspace::control(active))
                .on_press(send(Action::Localized(on)))
        };
        // Two short rows fit the 320 pt inspector.
        let switch = row![
            text(title).size(12).width(Length::Fill),
            mode(
                "xtb-orbitals-canonical",
                "Show canonical orbitals",
                "Canonical",
                false
            ),
            mode(
                "xtb-orbitals-localized",
                "Show localized orbitals",
                "Localized",
                true
            ),
        ]
        .spacing(4)
        .align_y(iced::Alignment::Center);
        if view.localized {
            return Some(
                column![
                    switch,
                    export_animation_button(&view, export_ready),
                    self.xtb_localized_orbitals(&chart, &view, result, interactive, export_ready)
                ]
                .spacing(4)
                .into(),
            );
        }
        let mut header = column![switch, export_animation_button(&view, export_ready)].spacing(4);
        if chart.plot.is_scan() {
            header = header.push(symmetry::light_switch(chart.light));
        } else {
            let shown = if chart.correlation {
                symmetry::Coloring::Correlation
            } else if chart.plot.path_labels.is_some() {
                symmetry::Coloring::Symmetry
            } else {
                symmetry::Coloring::Energy
            };
            header = header.push(symmetry::symmetry_switch(
                shown,
                &self.xtb_path_labels(result, stale),
            ));
            if chart.correlation {
                header = header.push(symmetry::light_switch(chart.light));
            }
        }
        let header = header.push(
            row![
                accessible_command(
                    "xtb-orbitals-frontier",
                    "Zoom to HOMO−4 … LUMO+4",
                    "Frontier"
                )
                .padding([2, 6])
                .checked(frontier)
                .style(crate::app::workspace::control(frontier))
                .on_press(send(Action::Frontier)),
                command(
                    "xtb-orbitals-place",
                    "Place the orbital diagram in the drawing",
                    "Place orbital correlation diagram",
                    Action::Place
                )
                .padding(crate::app::xtb::PLACE_BUTTON_PADDING)
                .style(crate::appearance::outline),
                command(
                    "xtb-orbitals-export-svg",
                    "Export the orbital diagram as SVG",
                    "SVG…",
                    Action::Export("svg")
                ),
                command(
                    "xtb-orbitals-export-png",
                    "Export the orbital diagram as PNG",
                    "PNG…",
                    Action::Export("png")
                ),
            ]
            .spacing(4)
            .wrap(),
        );
        let ends = chart.plot.ends;
        let reference = chart.plot.reference_label();
        let mut thumbnails = view.selected.and_then(|track| {
            self.tab.xtb.path_surfaces.thumbnails(
                &chart.plot.diagram,
                surfaces::Orbital::Canonical(track),
                self.tab.xtb.orbitals.appearance().0,
            )
        });
        let infos: Vec<_> = [(view.selected, false), (view.pinned, true)]
            .into_iter()
            .filter_map(|(id, pinned)| Some((chart.plot.describe(id?, chart.light), pinned)))
            .collect();
        // The correlation, worked out once for everything this view shows.
        let wh = chart
            .correlation
            .then(|| chart.plot.correlation(chart.light))
            .flatten();
        let scan = if let Some(c) = &wh {
            Some(correlation::below(&chart.plot, c, chart.light))
        } else {
            chart
                .plot
                .colored()
                .then(|| symmetry::below(&chart.plot, chart.light, chart.range, result))
        };
        let correlation_shown = chart.correlation;
        // The rigid path gives a verdict where the path's symmetry does not: a WH
        // verdict lost to symmetry, or a path with no reacting mirror at all.
        let unresolved = wh.as_ref().is_some_and(|c| c.rigid)
            || (!chart.plot.is_scan()
                && matches!(self.xtb_path_labels(result, stale),
                symmetry::Labels::Off(reason) if reason == symmetry::NO_MIRROR));
        let name = if let Some(c) = &wh {
            correlation::describe(&chart.plot, c, chart.light)
        } else {
            chart.plot.accessible_name(chart.light, chart.range)
        };
        let homo = chart.plot.homo(chart.plot.ts);
        let mut tracks = Vec::new();
        let mut has_other_tracks = false;
        for (id, track) in chart.plot.tracks() {
            let rank = chart.plot.level(track, chart.plot.ts);
            let frontier = homo
                .is_none_or(|h| (h.saturating_sub(FRONTIER)..=h + 1 + FRONTIER).contains(&rank));
            has_other_tracks |= !frontier;
            if frontier
                || view.more_canonical
                || view.selected == Some(id)
                || view.pinned == Some(id)
                || view.exports.contains(&surfaces::Orbital::Canonical(id))
            {
                tracks.push((id, chart.plot.spin_label(chart.plot.track_name(id))));
            }
        }
        let mut section = column![
            header,
            reshiki::accessibility::image(
                "xtb-orbitals-diagram",
                name,
                iced::widget::Canvas::new(chart)
                    .width(Length::Fill)
                    .height(height),
            )
        ]
        .spacing(4);
        if let Some(scan) = scan {
            section = section.push(scan);
        }
        // Without a verdict on the path, the rigid path gives one.
        if unresolved && let Some(arrow) = super::saved_search(result).and_then(|s| s.arrow) {
            section = section.push(
                accessible_command(
                    "xtb-wh-follow-orbitals",
                    "Follow the orbitals from reactants to product on a rigid path",
                    "Orbitals along the path",
                )
                .style(crate::appearance::secondary)
                .on_press_maybe(interactive.then(|| {
                    Message::Xtb(crate::app::xtb::Action::Ts(TsAction::FollowOrbitals(arrow)))
                })),
            );
        }
        // The correlation diagram has no lines to click.
        let hint = infos.is_empty() && !correlation_shown;
        for (info, pinned) in infos {
            let (button, label) = if pinned {
                ("Unpin", "Release the pinned orbital")
            } else {
                ("Pin to compare", "Keep this orbital highlighted")
            };
            section = section.push(
                row![
                    text(info).size(12).width(Length::Fill),
                    accessible_command(
                        if pinned {
                            "xtb-orbitals-unpin"
                        } else {
                            "xtb-orbitals-pin"
                        },
                        label,
                        button
                    )
                    .padding([2, 6])
                    .on_press(send(if pinned {
                        Action::Unpin
                    } else {
                        Action::Pin
                    })),
                ]
                .spacing(6)
                .align_y(iced::Alignment::Center),
            );
            if let Some(thumbnails) = thumbnails.take().filter(|_| !pinned) {
                section = section.push(reshiki::accessibility::image(
                    "xtb-orbitals-thumbnails",
                    "The selected orbital at the start, reference geometry and end",
                    iced::widget::Canvas::new(surfaces::Strip {
                        thumbnails,
                        labels: [ends[0], reference, ends[1]],
                    })
                    .width(Length::Fill)
                    .height(78),
                ));
            }
        }
        if hint {
            let zoom = keys(Modifiers::COMMAND, "");
            let hint =
                format!("Click a line to see its orbital. Drag to pan, {zoom}-scroll to zoom.");
            section = section.push(
                rich_text(spans(&hint))
                    .size(11)
                    .style(crate::app::workspace::muted_text),
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            section = section.push(export_heading(export_ready));
        }
        for (id, name) in tracks {
            let selected = view.selected == Some(id);
            #[cfg(not(target_arch = "wasm32"))]
            let checks = {
                let orbital = surfaces::Orbital::Canonical(id);
                row![export_checkbox(
                    orbital,
                    &name,
                    view.exports.contains(&orbital),
                    export_ready
                )]
            };
            #[cfg(target_arch = "wasm32")]
            let checks = row![];
            section = section.push(
                checks
                    .push(
                        reshiki::accessibility::button(
                            format!("xtb-orbitals-track-{id}"),
                            name.clone(),
                            text(name).size(12),
                        )
                        .width(Length::Fill)
                        .padding([3, 4])
                        .checked(selected)
                        .style(crate::app::workspace::control(selected))
                        .on_press_maybe(
                            interactive.then(|| send(Action::Select((!selected).then_some(id)))),
                        ),
                    )
                    .spacing(4)
                    .align_y(iced::Alignment::Center),
            );
        }
        if has_other_tracks {
            let label = if view.more_canonical {
                "Show frontier tracks"
            } else {
                "Show all tracks"
            };
            section = section.push(
                reshiki::accessibility::button(
                    "xtb-orbitals-more-tracks",
                    label,
                    text(label).size(12),
                )
                .on_press(send(Action::MoreCanonical(!view.more_canonical))),
            );
        }
        Some(section.into())
    }

    /// Exact list names in display order, independent of the order of clicks.
    pub(in crate::app::xtb) fn xtb_orbital_export_selection(
        &self,
        result: &Arc<CalcResult>,
        path: &IrcPath,
        plot: &Plot,
    ) -> Vec<(surfaces::Orbital, String)> {
        let view = self.tab.xtb.orbital_diagram.of_result(path, result);
        let names = self.xtb_ibo_names(result);
        plot.tracks()
            .map(|(id, _)| {
                (
                    surfaces::Orbital::Canonical(id),
                    plot.spin_label(plot.track_name(id)),
                )
            })
            .chain(plot.diagram.ibos.iter().enumerate().map(|(rank, track)| {
                (
                    surfaces::Orbital::Localized(rank),
                    plot.spin_label(localized::label(track, &names)),
                )
            }))
            .filter(|(orbital, _)| view.exports.contains(orbital))
            .collect()
    }
}

type Task = iced::Task<Message>;

impl App {
    fn xtb_place_orbital_diagram(
        &mut self,
        result: &CalcResult,
        attachment: u64,
        plot: &Plot,
        view: &View,
    ) {
        let doc = &self.tab.doc;
        // Below everything already drawn, aligned with its left edge.
        let at = reshiki::scene::selection_bounds(doc, &doc.all_ids()).map_or(
            reshiki::document::Point::default(),
            |(lo, hi)| {
                reshiki::document::Point::new(lo.x, hi.y + doc.drawing_style.bond_length_world)
            },
        );
        let figure = figure::build(
            doc,
            plot,
            view,
            (reshiki::science::result_key(result), attachment),
            at,
        );
        let before = doc.clone();
        let members = figure.group.members.clone();
        figure.add_to(&mut self.tab.doc);
        self.changed(before);
        if self.error {
            return;
        }
        self.set_selection(members);
        if let Some((lo, hi)) = reshiki::scene::selection_bounds(&self.tab.doc, &self.tab.selected)
        {
            self.reveal_if_clipped(lo, hi);
        }
        self.tool = crate::canvas::Tool::Select;
        self.xtb_set_palette_status(
            crate::app::xtb::palette::StatusKind::Palette,
            format!("Placed the orbital diagram · {} undoes", undo_key()),
            false,
        );
    }

    fn xtb_export_orbital_diagram(
        &self,
        result: &CalcResult,
        plot: &Plot,
        view: &View,
        format: &'static str,
    ) -> Task {
        use crate::app::figure_export::{Kind, Prepared};
        let source = &self.tab.doc;
        let mut doc = reshiki::document::Document {
            drawing_style: source.drawing_style.clone(),
            canvas_theme: source.canvas_theme,
            color_theme: source.color_theme,
            custom_theme: source.custom_theme.clone(),
            ..Default::default()
        };
        figure::build(
            &doc,
            plot,
            view,
            (reshiki::science::result_key(result), 0),
            reshiki::document::Point::default(),
        )
        .add_to(&mut doc);
        let engine = self.engine.clone();
        let appearance = &self.appearance;
        let render_format = if format == "svg" && !appearance.export_svg_live_text {
            "svg-office"
        } else {
            format
        };
        let editable = appearance.export_editable_drawing;
        let dpi = appearance.export_dpi.get();
        let background = appearance
            .export_background
            .paper(appearance.custom_background);
        Task::perform(
            async move {
                #[cfg(target_arch = "wasm32")]
                crate::web::after_paint().await;
                #[cfg(target_arch = "wasm32")]
                use reshiki::browser_render::publication;
                #[cfg(not(target_arch = "wasm32"))]
                use reshiki::export::publication;
                let exported = publication(
                    &engine,
                    doc,
                    render_format,
                    false,
                    editable,
                    background,
                    dpi,
                    reshiki::export::FILE_PIXELS,
                )
                .await?;
                Ok(Prepared::new(
                    exported.bytes,
                    format,
                    Some("Orbital diagram".into()),
                    exported.details,
                    Kind::Xtb,
                ))
            },
            |result: Result<Prepared, String>| match result {
                Ok(export) => Message::ExportReady(export),
                Err(error) => Message::Xtb(crate::app::xtb::Action::Palette(
                    crate::app::xtb::palette::Action::Exported(Err(error)),
                )),
            },
        )
    }

    /// Placed orbital diagrams and path animations whose path result is gone
    /// or no longer matches the drawing.
    pub(in crate::app) fn outdated_figures(&self) -> Vec<u64> {
        let mut ids = self.outdated_orbital_diagrams();
        ids.extend(self.tab.doc.graphics.iter().filter_map(|g| {
            let animation = g.path_animation.as_deref().filter(|a| !a.still_only)?;
            (!self.path_animation_current(animation)).then_some(g.id)
        }));
        ids
    }

    /// Placed diagrams whose path result is gone or no longer matches the drawing.
    /// Only the result stored with the original attachment counts; a repeated
    /// calculation elsewhere has the same key but describes other atoms.
    pub(in crate::app) fn outdated_orbital_diagrams(&self) -> Vec<u64> {
        let doc = &self.tab.doc;
        doc.graphics
            .iter()
            .filter_map(|g| {
                let link = g.orbital_path.as_deref()?;
                let current = doc.science.results.iter().enumerate().any(|(i, s)| {
                    s.attachment == link.attachment
                        && irc::saved(&s.result).is_some_and(|p| !p.orbitals.is_empty())
                        && reshiki::science::result_key(&s.result) == link.result
                        && self.xtb_stored_current((i, s))
                });
                (!current).then_some(g.id)
            })
            .collect()
    }
}
