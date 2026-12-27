//! The UV-Vis tab: the broadened ε curve with oscillator-strength sticks,
//! its line shape, width and range, Copy, Export, Place in drawing, every
//! state in a list, and the chosen state's orbital pairs and NTOs with
//! pictures, one of which can be shown large on the model.
use super::palette::{Shown, StatusKind};
use super::results::View;
use crate::app::figure_export::{Kind, Prepared};
use crate::app::shortcuts::undo_key;
use crate::app::{App, Message};
use iced::Task;
use reshiki::document::{Document, Point};
use reshiki::graphics::{GraphicKind, LineShape, UvFigure};
use reshiki::orbital_levels::{self, Column};
use reshiki::qcdata::uv_vis::{Broadening, HC_EV_NM};
use reshiki::qcdata::{CalcResult, ExcitationConfiguration, ExcitationDirection, ExcitedState};
use reshiki::qcdata::{OrbitalRef, Source, Spin};
use reshiki::science::{self, Freshness, Stored};
use std::cell::RefCell;
use std::sync::{Arc, Weak};

pub(crate) mod figure;
mod pictures;
pub(crate) mod plot;
mod transitions;
mod view;

#[cfg(test)]
mod tests;

pub(crate) use pictures::End;
pub(crate) use plot::Plot;

/// Pairs below this weight are left out of the transitions list.
const PAIR_THRESHOLD: f64 = 0.05;
const MAX_PAIRS: usize = 6;
/// NTO pairs shown for a state.
const MAX_NTOS: usize = 3;

message_from!(Action, |action| Message::Xtb(super::Action::UvVis(action)));

#[derive(Clone, Debug)]
pub(crate) enum Action {
    /// Energy (eV) on the x axis instead of wavelength.
    Energy(bool),
    Shape(LineShape),
    Width(f32),
    From(String),
    To(String),
    /// An excited state, by its position in the result's list.
    Select(usize),
    /// A state clicked on the plot: chosen and brought into view in the list.
    Pick(usize),
    /// Open an orbital of the chosen state's pair in the Orbitals tab.
    ShowOrbital(OrbitalRef),
    /// Show a pictured orbital large on the model, or hide it again.
    Show(End),
    /// A picture's mesh, built off the UI thread, by its key.
    Surface(String, Result<super::orbitals::Meshes, String>),
    /// Pictures drawn off the UI thread.
    Drawn(Result<pictures::Drawn, String>),
    Copy,
    /// A finished copy, with the picture's capped-transitions note, if any.
    Copied(
        u64,
        Option<String>,
        Result<reshiki::clipboard::CopyOutcome, String>,
    ),
    Place,
    /// "svg", "png", "pdf" or "csv".
    Export(&'static str),
    /// Edit a placed figure, by its curve's ID.
    Figure(u64, FigureEdit),
    /// Choose a Gaussian or ORCA output to update a placed figure from.
    UpdateFromFile(u64),
    /// A chosen output, read and checked off the UI thread; routed to the
    /// drawing whose figure asked.
    FileChosen(Box<Request>, Result<Option<Box<FileUpdate>>, String>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FigureEdit {
    Energy(bool),
    Shape(LineShape),
    /// Half-width in eV.
    Width(f32),
    /// Rebuild from the newest calculation of the same molecule.
    Update,
    /// The range fields as typed, applied once both make a valid range.
    From(String),
    To(String),
    /// Fit the range to the transitions again.
    Fit,
}

/// One document's chart settings and chosen state.
pub(crate) struct State {
    pub energy: bool,
    pub shape: LineShape,
    /// Half-width in eV, as the slider holds it.
    pub width: f32,
    /// Short and long wavelength ends in nm, as typed; blank fits the transitions.
    pub from: String,
    pub to: String,
    pub selected: Option<usize>,
    /// A placed figure's range fields as typed: its curve ID, From and To.
    pub card: (u64, String, String),
    /// Only live edits to the same rebuilt curve and revision share Undo.
    live: Option<(u64, u64)>,
    /// What an opened output said about its orbital companions, this session.
    companions: Vec<(Weak<CalcResult>, Vec<String>)>,
    pub(crate) keys: Keys,
    pictures: pictures::Pictures,
    chart: RefCell<Option<(Key, Arc<Chart>)>>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            energy: false,
            shape: LineShape::Gaussian,
            width: Broadening::default().width_ev as f32,
            from: String::new(),
            to: String::new(),
            selected: None,
            card: (0, String::new(), String::new()),
            live: None,
            companions: Vec::new(),
            keys: Keys::default(),
            pictures: pictures::Pictures::default(),
            chart: RefCell::new(None),
        }
    }
}

/// The chart depends on the result and the settings, not on the chosen state.
#[derive(Clone)]
struct Key {
    result: Weak<CalcResult>,
    energy: bool,
    shape: LineShape,
    width_bits: u32,
    from: String,
    to: String,
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.result.ptr_eq(&other.result)
            && (self.energy, self.shape, self.width_bits)
                == (other.energy, other.shape, other.width_bits)
            && (&self.from, &self.to) == (&other.from, &other.to)
    }
}

/// What the tab's chart draws: the figure parameters, the plot, and for
/// each plotted band its state and hover summary.
pub(crate) struct Chart {
    pub figure: UvFigure,
    pub plot: Plot,
    /// The excited state of each of `figure.bands`.
    pub states: Vec<usize>,
    pub summaries: Vec<String>,
    /// Spin columns used by both the transition list and the selected state's level diagram.
    columns: Vec<Column>,
    /// Every state for the list, worked out with the chart, and the widths
    /// of its fixed columns.
    pub rows: Vec<transitions::Row>,
    pub widths: [f32; 4],
    /// Why the typed range is not used, if it is not.
    pub range_error: Option<&'static str>,
    /// Bands of at least 1% of the strongest that the range leaves out.
    pub off_plot: usize,
}

/// Its group gained or lost objects, which a rebuild would delete or miss.
const OWNERSHIP_ERROR: &str = "Spectrum objects changed · place a new spectrum";
const RANGE_ERROR: &str = "Use 50–2000 nm with To at least 20 nm above From.";

/// A typed range in nm, if it is a valid one.
pub(crate) fn card_range(from: &str, to: &str) -> Result<(f64, f64), &'static str> {
    match (from.trim().parse::<f64>(), to.trim().parse::<f64>()) {
        (Ok(from), Ok(to)) if UvFigure::valid_range(from, to) => Ok((from, to)),
        _ => Err(RANGE_ERROR),
    }
}

impl State {
    /// Keep an opened output's companion notes for its result.
    pub(crate) fn remember_companions(&mut self, result: &Arc<CalcResult>, warnings: &[String]) {
        let notes: Vec<_> = warnings
            .iter()
            .filter(|w| w.starts_with("Orbital companion "))
            .cloned()
            .collect();
        self.companions.retain(|(weak, _)| weak.strong_count() > 0);
        if !notes.is_empty() {
            self.companions.push((Arc::downgrade(result), notes));
        }
    }

    /// The typed range in nm, `None` for blank fields, or an error.
    fn range(&self) -> Result<Option<(f64, f64)>, &'static str> {
        let (from, to) = (self.from.trim(), self.to.trim());
        if from.is_empty() && to.is_empty() {
            return Ok(None);
        }
        card_range(from, to).map(Some)
    }

    pub(crate) fn chart(&self, result: &Arc<CalcResult>) -> Arc<Chart> {
        let key = Key {
            result: Arc::downgrade(result),
            energy: self.energy,
            shape: self.shape,
            width_bits: self.width.to_bits(),
            from: self.from.clone(),
            to: self.to.clone(),
        };
        let mut cache = self.chart.borrow_mut();
        if let Some((cached, chart)) = cache.as_ref()
            && *cached == key
        {
            return Arc::clone(chart);
        }
        let (mut figure, states) = bands(result);
        figure.shape = self.shape;
        figure.width_ev = f64::from(self.width);
        figure.energy_axis = self.energy;
        let range = self.range();
        let typed = range.ok().flatten();
        figure.auto_range = typed.is_none();
        (figure.from_nm, figure.to_nm) =
            typed.unwrap_or_else(|| auto_range(&figure.bands, figure.width_ev));
        let columns = columns(result);
        let summaries = states
            .iter()
            .map(|&i| summary(&result.excited_states, i, &columns))
            .collect();
        let rows = transitions::rows(&result.excited_states, &columns);
        let chart = Arc::new(Chart {
            columns,
            widths: transitions::widths(&rows),
            rows,
            plot: Plot::new(&figure),
            off_plot: off_plot(&figure).count(),
            figure,
            states,
            summaries,
            range_error: range.err(),
        });
        *cache = Some((key, Arc::clone(&chart)));
        chart
    }
}

/// Plotted transitions: positive energies with a positive oscillator strength.
fn plotted(result: &CalcResult) -> impl Iterator<Item = (usize, [f64; 2])> {
    result
        .excited_states
        .iter()
        .enumerate()
        .filter_map(|(i, state)| {
            let f = state
                .oscillator_strength
                .filter(|f| f.is_finite() && *f > 0.)?;
            (state.energy_ev.is_finite() && state.energy_ev > 0.)
                .then_some((i, [state.energy_ev, f]))
        })
}

fn bands(result: &CalcResult) -> (UvFigure, Vec<usize>) {
    let (states, bands) = plotted(result).unzip();
    let figure = UvFigure {
        result: science::result_key(result),
        bands,
        ..UvFigure::default()
    };
    (figure, states)
}

/// The bands a figure stores: all of them up to [`UvFigure::MAX_BANDS`],
/// else the strongest that many, in their original order, with the total.
/// The shown range never decides, so editing it keeps every band.
fn kept(bands: Vec<[f64; 2]>) -> (Vec<[f64; 2]>, Option<usize>) {
    let total = bands.len();
    if total <= UvFigure::MAX_BANDS {
        return (bands, None);
    }
    let mut ranked: Vec<_> = bands.into_iter().enumerate().collect();
    ranked.sort_by(|(_, a), (_, b)| b[1].total_cmp(&a[1]));
    ranked.truncate(UvFigure::MAX_BANDS);
    ranked.sort_unstable_by_key(|&(i, _)| i);
    (
        ranked.into_iter().map(|(_, band)| band).collect(),
        Some(total),
    )
}

/// What Place, Copy, Export and Properties say when a figure keeps only
/// the strongest transitions.
fn kept_text(total: usize) -> String {
    format!(
        "Shows the strongest {} of {total} transitions",
        UvFigure::MAX_BANDS
    )
}

/// The visible bands and three widths around them, to the nearest 10 nm
/// (50 nm on wide ranges). Bands under 1% of the strongest do not widen it.
pub(crate) fn auto_range(bands: &[[f64; 2]], width_ev: f64) -> (f64, f64) {
    let strongest = bands.iter().map(|b| b[1]).fold(0., f64::max);
    let (low, high) = bands
        .iter()
        .filter(|b| b[1] >= strongest * 0.01)
        .fold((f64::INFINITY, 0_f64), |(lo, hi), b| {
            (lo.min(b[0]), hi.max(b[0]))
        });
    if strongest <= 0. || !low.is_finite() {
        return (200., 600.);
    }
    let (nm_range, margin) = (UvFigure::NM_RANGE, 3. * width_ev);
    let short = HC_EV_NM / (high + margin);
    let long = HC_EV_NM / (low - margin).max(HC_EV_NM / nm_range.end());
    let step = if long - short > 300. { 50. } else { 10. };
    let from = ((short / step).floor() * step).clamp(*nm_range.start(), nm_range.end() - 20.);
    let to = ((long / step).ceil() * step).clamp(from + 20., *nm_range.end());
    (from, to)
}

/// The bands of at least 1% of the strongest outside the figure's range.
fn off_plot(figure: &UvFigure) -> impl Iterator<Item = usize> + '_ {
    let strongest = figure.bands.iter().map(|b| b[1]).fold(0., f64::max);
    figure
        .bands
        .iter()
        .enumerate()
        .filter(move |(_, b)| b[1] >= strongest * 0.01 && !in_range(figure, b[0]))
        .map(|(i, _)| i)
}

fn in_range(figure: &UvFigure, energy_ev: f64) -> bool {
    (figure.from_nm..=figure.to_nm).contains(&(HC_EV_NM / energy_ev))
}

/// A warning when the strongest band is outside the figure's range.
pub(crate) fn range_warning(figure: &UvFigure) -> Option<String> {
    let strongest = figure.bands.iter().max_by(|a, b| a[1].total_cmp(&b[1]))?;
    (!in_range(figure, strongest[0])).then(|| {
        format!(
            "The strongest state ({:.0} nm) is outside {:.0}–{:.0} nm",
            HC_EV_NM / strongest[0],
            figure.from_nm,
            figure.to_nm
        )
    })
}

/// "S3", "T1" or "State 4": numbered within its multiplicity, in list order.
pub(crate) fn state_name(states: &[ExcitedState], index: usize) -> String {
    let Some(state) = states.get(index) else {
        return String::new();
    };
    let prefix = match state.multiplicity {
        Some(1) => "S",
        Some(2) => "D",
        Some(3) => "T",
        _ => return format!("State {}", state.index),
    };
    let n = states
        .iter()
        .take(index + 1)
        .filter(|s| s.multiplicity == state.multiplicity)
        .count();
    format!("{prefix}{n}")
}

/// A pair's weight as a fraction: the printed weight, or the squared
/// amplitude (twice for a restricted pair).
fn weight(config: &ExcitationConfiguration) -> Option<f64> {
    config.weight.or_else(|| {
        config.coefficient.map(|c| {
            if config.from.spin.is_none() {
                2. * c * c
            } else {
                c * c
            }
        })
    })
}

/// "HOMO" or "α LUMO+1" when the result has levels, else "MO 8".
pub(crate) fn orbital_name(columns: &[Column], orbital: OrbitalRef) -> String {
    let row = orbital.row_index() as usize;
    let column = usize::from(columns.len() > 1 && orbital.spin == Some(Spin::Beta));
    columns
        .get(column)
        .filter(|c| row < c.energies_ev.len())
        .map_or_else(|| format!("MO {}", row + 1), |c| c.name(row))
}

/// The state's main excitations, strongest first.
pub(crate) fn pairs(state: &ExcitedState) -> Vec<(&ExcitationConfiguration, f64)> {
    let mut pairs: Vec<_> = state
        .configurations
        .iter()
        .filter(|c| c.direction == ExcitationDirection::Excitation)
        .filter_map(|c| Some((c, weight(c)?)))
        .filter(|(_, w)| *w >= PAIR_THRESHOLD)
        .collect();
    pairs.sort_by(|a, b| b.1.total_cmp(&a.1));
    pairs.truncate(MAX_PAIRS);
    pairs
}

/// The state's NTO pairs with at least [`reshiki::qcdata::NTO_SHOWN_SHARE`]
/// of its printed NTO weight: position, pair and share, strongest first.
pub(crate) fn ntos(state: &ExcitedState) -> Vec<(usize, &reshiki::qcdata::NtoPair, f64)> {
    let mut ntos: Vec<_> = state
        .ntos
        .iter()
        .enumerate()
        .map(|(i, nto)| (i, nto, state.nto_share(nto)))
        .filter(|(.., share)| *share >= reshiki::qcdata::NTO_SHOWN_SHARE)
        .collect();
    ntos.sort_by(|a, b| b.2.total_cmp(&a.2));
    ntos.truncate(MAX_NTOS);
    ntos
}

pub(crate) fn pair_text(
    columns: &[Column],
    config: &ExcitationConfiguration,
    weight: f64,
) -> String {
    format!(
        "{}→{} {:.0}%",
        orbital_name(columns, config.from),
        orbital_name(columns, config.to),
        weight * 100.
    )
}

/// "S3 · 4.21 eV · 294 nm · f 0.123 · HOMO→LUMO 92%".
pub(crate) fn summary(states: &[ExcitedState], index: usize, columns: &[Column]) -> String {
    let Some(state) = states.get(index) else {
        return String::new();
    };
    let mut text = format!(
        "{} · {:.2} eV · {:.0} nm",
        state_name(states, index),
        state.energy_ev,
        HC_EV_NM / state.energy_ev
    );
    if let Some(f) = state.oscillator_strength {
        text.push_str(&format!(" · f {}", strength(f)));
    }
    if let Some((config, weight)) = pairs(state).first() {
        text.push_str(&format!(" · {}", pair_text(columns, config, *weight)));
    }
    text
}

/// Three significant decimals, or scientific notation below 0.001.
pub(crate) fn strength(f: f64) -> String {
    if f >= 0.001 || f == 0. {
        format!("{f:.3}")
    } else {
        format!("{f:.1e}")
    }
}

fn columns(result: &CalcResult) -> Vec<Column> {
    result
        .orbitals
        .as_ref()
        .map(orbital_levels::columns)
        .unwrap_or_default()
}

/// Tab-separated rows for spreadsheets: one per plotted transition, with ε at its center.
pub(crate) fn table(chart: &Chart, states: &[ExcitedState]) -> String {
    let mut text = String::from("State\tλ (nm)\tE (eV)\tε (M⁻¹ cm⁻¹)\tf\tNote\n");
    if let Ok(spectrum) = chart.plot.spectrum(&chart.figure) {
        for stick in &spectrum.sticks {
            let state = chart
                .states
                .get(stick.state)
                .copied()
                .unwrap_or(stick.state);
            let point = stick.point;
            let note = if in_range(&chart.figure, point.energy_ev) {
                ""
            } else {
                "outside the plot"
            };
            text.push_str(&format!(
                "{}\t{:.1}\t{:.3}\t{:.0}\t{}\t{note}\n",
                state_name(states, state),
                point.wavelength_nm,
                point.energy_ev,
                point.molar_absorptivity,
                strength(stick.oscillator_strength),
            ));
        }
    }
    text
}

/// A result to update a placed figure from, and its molecule's attachment.
pub(crate) struct Update {
    pub result: Arc<CalcResult>,
    pub attachment: u64,
}

/// Each result's molecule key, worked out once per result: perceiving the
/// molecule takes milliseconds, which a view must not spend on every frame.
#[derive(Default)]
pub(crate) struct Keys {
    molecules: RefCell<Vec<(Weak<CalcResult>, Option<String>)>>,
    plotted: RefCell<Option<PlacedBands>>,
}

/// The stored subset and its truncation note depend only on the immutable
/// calculation. The drawing's attachment and freshness are checked separately.
struct PlacedBands {
    result: Weak<CalcResult>,
    bands: Vec<[f64; 2]>,
    total: Option<usize>,
}

impl Keys {
    /// The key of the molecule the calculation itself was for, from its own
    /// geometry, charge and multiplicity: never the molecule as drawn now.
    pub(crate) fn of(&self, doc: &Document, stored: &Stored) -> Option<String> {
        let mut keys = self.molecules.borrow_mut();
        if let Some((_, key)) = keys
            .iter()
            .find(|(weak, _)| super::is(weak, &stored.result))
        {
            return key.clone();
        }
        keys.retain(|(weak, _)| weak.strong_count() > 0);
        let key = doc
            .science
            .frame(&stored.result.frame)
            .and_then(|f| frame_key(f));
        keys.push((Arc::downgrade(&stored.result), key.clone()));
        key
    }
}

/// Whether a placed figure still shows its calculation (with a warning when
/// its strongest state is off the plot), and the result to update from.
pub(crate) enum Link {
    Current(Option<String>, Option<usize>),
    Outdated(&'static str, Option<Update>),
}

/// The drawing atoms of an attachment.
fn molecule(doc: &Document, attachment: u64) -> Vec<u64> {
    doc.science
        .attachment(attachment)
        .map(|a| a.atoms.iter().flatten().copied().collect())
        .unwrap_or_default()
}

/// Whether a result's calculation was for the figure's molecule.
fn same_molecule(doc: &Document, figure: &UvFigure, keys: &Keys, stored: &Stored) -> bool {
    !figure.molecule.is_empty() && keys.of(doc, stored).as_deref() == Some(figure.molecule.as_str())
}

/// The newest result with excited states for the figure's molecule, from
/// position `after` on: a reopened output gets another attachment. Near its
/// own calculation, only attachments sharing its atoms count, so a duplicate
/// of the molecule keeps its own results.
fn newest_for<'a>(
    doc: &'a Document,
    figure: &UvFigure,
    keys: &Keys,
    near: Option<&[u64]>,
    after: usize,
) -> Option<&'a Stored> {
    doc.science.results.iter().skip(after).rev().find(|s| {
        !s.result.excited_states.is_empty()
            && near.is_none_or(|atoms| {
                molecule(doc, s.attachment)
                    .iter()
                    .any(|a| atoms.contains(a))
            })
            && same_molecule(doc, figure, keys, s)
    })
}

/// The figure's own result: its key on its attachment. A detached figure
/// (pasted from another drawing) has none.
fn own<'a>(doc: &'a Document, figure: &UvFigure) -> Option<(usize, &'a Stored)> {
    doc.science.results.iter().enumerate().rev().find(|(_, s)| {
        figure.attachment == Some(s.attachment) && science::result_key(&s.result) == figure.result
    })
}

fn update(stored: &Stored) -> Update {
    Update {
        result: Arc::clone(&stored.result),
        attachment: stored.attachment,
    }
}

pub(crate) fn link(doc: &Document, figure: &UvFigure, keys: &Keys) -> Link {
    let keyed = |s: &&Stored| science::result_key(&s.result) == figure.result;
    let Some(attachment) = figure.attachment else {
        return Link::Outdated("Not linked to a molecule", None);
    };
    let Some((index, stored)) = own(doc, figure) else {
        // Its molecule may have a newer result; never another molecule's.
        let atoms = molecule(doc, attachment);
        let near = (!atoms.is_empty()).then_some(atoms.as_slice());
        return Link::Outdated(
            "Outdated · its calculation is not in this file",
            near.and_then(|atoms| newest_for(doc, figure, keys, Some(atoms), 0))
                .map(update),
        );
    };
    let atoms = molecule(doc, stored.attachment);
    if let Some(newer) =
        newest_for(doc, figure, keys, Some(&atoms), index + 1).filter(|s| !keyed(s))
    {
        return Link::Outdated(
            "Outdated · the molecule has a newer calculation",
            Some(update(newer)),
        );
    }
    if doc
        .science
        .attachment(stored.attachment)
        .is_some_and(|a| a.freshness(doc) == Freshness::Stale)
    {
        return Link::Outdated(
            "Outdated · the molecule changed since the calculation",
            None,
        );
    }
    let mut cached = keys.plotted.borrow_mut();
    if cached
        .as_ref()
        .is_some_and(|previous| !super::is(&previous.result, &stored.result))
    {
        *cached = None;
    }
    let source = cached.get_or_insert_with(|| {
        let (bands, total) = kept(plotted(&stored.result).map(|(_, band)| band).collect());
        PlacedBands {
            result: Arc::downgrade(&stored.result),
            bands,
            total,
        }
    });
    if source.bands != figure.bands {
        return Link::Outdated("Outdated · the calculation changed", Some(update(stored)));
    }
    Link::Current(range_warning(figure), source.total)
}

/// The identity of a calculation's own geometry: its perceived graph with
/// charges and isotopes, and its total charge and multiplicity.
fn frame_key(frame: &reshiki::qcdata::Frame) -> Option<String> {
    let (drawing, _) = crate::app::frames_import::drawing(frame).ok()?;
    let atoms: Vec<_> = drawing.atoms.iter().map(|a| a.id).collect();
    let graph = science::molecule_key(&drawing, &atoms)?;
    Some(format!("{graph} {} {}", frame.charge, frame.multiplicity))
}

/// Whether two geometries of the same atoms, in the same order, have the
/// same bonds between the same positions.
fn same_bonds(a: &reshiki::qcdata::Frame, b: &reshiki::qcdata::Frame) -> bool {
    let bonds = |frame| -> Option<std::collections::BTreeSet<(usize, usize)>> {
        let (drawing, _) = crate::app::frames_import::drawing(frame).ok()?;
        let index = |id| drawing.atoms.iter().position(|a| a.id == id);
        drawing
            .bonds
            .iter()
            .map(|bond| {
                let (i, j) = (index(bond.a)?, index(bond.b)?);
                Some((i.min(j), i.max(j)))
            })
            .collect()
    };
    bonds(a).is_some_and(|a| Some(a) == bonds(b))
}

/// Whether every interatomic distance agrees within 0.5 Å: a rerun at another
/// level moves atoms by hundredths of an ångström, while atoms listed in
/// another order (even ones the bonds cannot tell apart, such as the two
/// waters of a dimer) change distances by ångströms. Distances need no
/// alignment of the two geometries.
fn same_shape(a: &reshiki::qcdata::Frame, b: &reshiki::qcdata::Frame) -> bool {
    const TOLERANCE_ANGSTROM: f64 = 0.5;
    let distance = |p: &[f64; 3], q: &[f64; 3]| {
        p.iter()
            .zip(q)
            .map(|(x, y)| (x - y).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let (a, b) = (&a.positions_angstrom, &b.positions_angstrom);
    a.len() == b.len()
        && a.iter().zip(b).enumerate().all(|(i, (ai, bi))| {
            a.iter()
                .zip(b)
                .skip(i + 1)
                .all(|(aj, bj)| (distance(ai, aj) - distance(bi, bj)).abs() <= TOLERANCE_ANGSTROM)
        })
}

/// A rerun's output, read and checked against the figure's molecule and
/// displayed geometry.
#[derive(Clone, Debug)]
pub(crate) struct FileUpdate {
    name: String,
    result: CalcResult,
    /// The geometry the result starts from: its attachment's frame.
    input: reshiki::qcdata::Frame,
    /// The job's other geometries.
    others: Vec<reshiki::qcdata::Frame>,
    warnings: Vec<String>,
    /// The displayed geometry it was checked against, or none for a detached figure.
    checked: Option<reshiki::qcdata::FrameHash>,
}

/// The figure an Update from file was chosen for, as it was then.
#[derive(Clone, Debug)]
pub(crate) struct Request {
    id: u64,
    /// The tab's file epoch: a replaced drawing drops the reply.
    epoch: u64,
    /// The drawing's revision: any edit meanwhile refuses the reply.
    revision: u64,
}

/// Parse an output and check it against the figure: excited states for the
/// same molecule and, when the figure shows a geometry, the same element,
/// bonds and shape at every position of the result's final geometry.
fn prepare_update(
    path: &std::path::Path,
    contents: &[u8],
    molecule: &str,
    shown: Option<&reshiki::qcdata::Frame>,
) -> Result<FileUpdate, String> {
    let name = crate::app::import::name(path);
    #[cfg(not(target_arch = "wasm32"))]
    let file = reshiki::qcread::read_with_companions(path, contents);
    #[cfg(target_arch = "wasm32")]
    let file = reshiki::qcread::read(&name, contents);
    let file = file.map_err(|e| format!("Could not read {name}\n{e}"))?;
    let job = file
        .default_job()
        .and_then(|index| file.jobs.get(index))
        .ok_or_else(|| format!("{name} has no calculation"))?;
    let result = job
        .result
        .clone()
        .filter(|r| !r.excited_states.is_empty())
        .ok_or_else(|| format!("{name} has no excited states"))?;
    let step = |hash| {
        job.steps
            .iter()
            .map(|s| &s.frame)
            .find(|f| f.hash() == hash)
    };
    let frame = step(result.frame)
        .ok_or_else(|| format!("{name} has no geometry for its excited states"))?;
    let input = step(result.input_frame.unwrap_or(result.frame))
        .ok_or_else(|| format!("{name} has no starting geometry"))?
        .clone();
    if molecule.is_empty() || frame_key(frame).as_deref() != Some(molecule) {
        return Err(format!(
            "{name} is for a different molecule than the spectrum"
        ));
    }
    if let Some(shown) = shown
        && (frame.numbers != shown.numbers
            || !same_bonds(frame, shown)
            || !same_shape(frame, shown))
    {
        return Err(format!(
            "{name} lists the atoms in another order · open it normally to attach it"
        ));
    }
    let others = job
        .steps
        .iter()
        .map(|step| step.frame.clone())
        .filter(|f| f.hash() != input.hash())
        .collect();
    Ok(FileUpdate {
        name,
        result,
        input,
        others,
        warnings: file.warnings,
        checked: shown.map(reshiki::qcdata::Frame::hash),
    })
}

/// "water.out (CAM-B3LYP/def2-TZVP)" or "xTB (GFN2-xTB)".
fn describe(result: &CalcResult) -> String {
    let source = match &result.provenance.source {
        Source::Imported { file_name, .. } => file_name.clone(),
        Source::Calculated { .. } => result.provenance.program.clone(),
    };
    match method(result) {
        level if level.is_empty() => source,
        level => format!("{source} ({level})"),
    }
}

impl App {
    /// The note under the orbital pairs: what an orbital companion beside
    /// the output did not match, or which file would add orbital pictures.
    pub(in crate::app) fn xtb_uv_shape_hint(&self, result: &Arc<CalcResult>) -> String {
        let notes = self
            .tab
            .xtb
            .uv_vis
            .companions
            .iter()
            .find(|(weak, _)| super::is(weak, result))
            .map(|(_, notes)| notes.join(" · "));
        let shapes = result.orbitals.as_ref().is_some_and(|o| o.basis.is_some());
        match (shapes, notes) {
            (true, notes) => notes.unwrap_or_default(),
            (false, Some(notes)) => format!("No orbital pictures · {notes}"),
            (false, None) => view::shape_hint(result).into(),
        }
    }

    pub(in crate::app::xtb) fn xtb_uv_chart(&self, result: &Arc<CalcResult>) -> Arc<Chart> {
        self.tab.xtb.uv_vis.chart(result)
    }

    /// The tab's figure with the drawing's name and the result's method.
    /// The figure to place, export or copy as a picture, with at most
    /// [`UvFigure::MAX_BANDS`] of the transitions; the table keeps them all.
    pub(in crate::app::xtb) fn xtb_uv_figure(
        &self,
    ) -> Option<(Shown<'_>, UvFigure, Option<String>)> {
        let shown = self.xtb_shown()?;
        let chart = self.xtb_uv_chart(&shown.stored.result);
        if chart.figure.bands.is_empty() || chart.range_error.is_some() {
            return None;
        }
        let mut figure = chart.figure.clone();
        let (bands, reaching) = kept(std::mem::take(&mut figure.bands));
        figure.bands = bands;
        figure.name = self.export_stem().unwrap_or_else(|| {
            let name = self.document_name();
            std::path::Path::new(&name)
                .file_stem()
                .map_or(name.clone(), |stem| stem.to_string_lossy().into_owned())
        });
        figure.method = method(&shown.stored.result);
        figure.attachment = Some(shown.stored.attachment);
        figure.molecule = self
            .tab
            .xtb
            .uv_vis
            .keys
            .of(&self.tab.doc, shown.stored)
            .unwrap_or_default();
        figure.trim_text();
        Some((shown, figure, reaching.map(kept_text)))
    }

    pub(super) fn xtb_uv_action(&mut self, action: Action) -> Task<Message> {
        let settings = &mut self.tab.xtb.uv_vis;
        match action {
            Action::Energy(on) => settings.energy = on,
            Action::Shape(shape) => settings.shape = shape,
            Action::Width(width) => settings.width = width,
            Action::From(value) => settings.from = value,
            Action::To(value) => settings.to = value,
            Action::Select(index) => {
                if settings.selected != Some(index) {
                    settings.pictures.shown = None;
                }
                settings.selected = Some(index);
                if let Some(shown) = self.xtb_shown() {
                    let result = &shown.stored.result;
                    let text = summary(
                        &result.excited_states,
                        index,
                        &self.xtb_uv_chart(result).columns,
                    );
                    self.xtb_set_palette_status(StatusKind::Palette, text, false);
                }
            }
            Action::Pick(index) => {
                let task = self.xtb_uv_action(Action::Select(index));
                // Scrolls to the row's laid-out bounds, however the rows
                // above it wrap, and the page too when the list is off it.
                let reveal = iced::advanced::widget::operate(
                    reshiki::accessibility::FocusControl::reveal(transitions::row_id(index)),
                )
                .discard();
                return Task::batch([task, reveal]);
            }
            Action::ShowOrbital(orbital) => return self.xtb_uv_show_orbital(orbital),
            Action::Show(end) => return self.xtb_uv_show(end),
            Action::Surface(key, built) => self.xtb_uv_surface_built(key, built),
            Action::Drawn(drawn) => self.xtb_uv_drawn(drawn),
            Action::Copy => {
                return self.xtb_uv_copy();
            }
            Action::Copied(epoch, note, result) => {
                self.copy_as_busy = false;
                if self.tab.file_epoch == epoch {
                    let error = result.is_err();
                    let done = "Copied the UV-Vis spectrum and its table";
                    let text = result.map_or_else(
                        |error| format!("Could not copy the UV-Vis spectrum\n{error}"),
                        |_| note.map_or_else(|| done.into(), |note| format!("{done} · {note}")),
                    );
                    self.xtb_set_palette_status(StatusKind::Palette, text, error);
                }
            }
            Action::Place => self.xtb_uv_place(),
            Action::Export(format) => {
                return self.xtb_uv_export(format).map(|result| match result {
                    Ok(export) => Message::ExportReady(export),
                    Err(error) => Message::Xtb(super::Action::Palette(
                        super::palette::Action::UvExported(Err(error)),
                    )),
                });
            }
            Action::Figure(id, edit) => self.uv_figure_edit(id, edit),
            Action::UpdateFromFile(id) => {
                return self.uv_file_task(
                    id,
                    crate::app::files::pick(
                        "Update the spectrum from a Gaussian or ORCA output",
                        Some(("Gaussian or ORCA output", &["out", "log"])),
                        false,
                        crate::app::import::open_limit,
                    ),
                );
            }
            // The tab's drawing was replaced while the file was read.
            Action::FileChosen(request, _) if request.epoch != self.tab.file_epoch => {}
            Action::FileChosen(request, update) => match update {
                Ok(Some(update)) => {
                    if let Err(why) = self.uv_update_from_file(&request, *update) {
                        self.status = why;
                        self.error = true;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = error;
                    self.error = true;
                }
            },
        }
        Task::none()
    }

    /// Show `end` large on the model without leaving the tab, or hide it when
    /// it is shown. Without a model to show it on, an orbital opens in the
    /// Orbitals tab, which says why; an NTO says why in the status.
    fn xtb_uv_show(&mut self, end: End) -> Task<Message> {
        let Some(shown) = self.xtb_shown() else {
            return Task::none();
        };
        let result = Arc::clone(&shown.stored.result);
        let settings = &self.tab.xtb.uv_vis;
        let Some(state) = settings.selected else {
            return Task::none();
        };
        let pictures = &settings.pictures;
        if pictures.is_shown(&result, state, end) {
            self.tab.xtb.uv_vis.pictures.shown = None;
            return Task::none();
        }
        if pictures.key(&result, state, end).is_none() {
            return Task::none();
        }
        match (self.xtb_uv_model(), end) {
            (Ok(_), _) => self.tab.xtb.uv_vis.pictures.shown = Some(end),
            (Err(_), End::Mo(spin, row)) => {
                return self.xtb_uv_show_orbital(OrbitalRef {
                    index: row,
                    spin: Some(spin),
                    row: None,
                });
            }
            (Err(why), End::Nto(..)) => {
                self.xtb_set_palette_status(StatusKind::Palette, why, false);
            }
        }
        Task::none()
    }

    fn xtb_uv_show_orbital(&mut self, orbital: OrbitalRef) -> Task<Message> {
        let Some(shown) = self.xtb_shown() else {
            return Task::none();
        };
        let columns = columns(&shown.stored.result);
        let column = usize::from(columns.len() > 1 && orbital.spin == Some(Spin::Beta));
        let row = orbital.row_index() as usize;
        if columns
            .get(column)
            .is_none_or(|c| row >= c.energies_ev.len())
        {
            return Task::none();
        }
        let open = self.xtb_action(super::Action::Palette(super::palette::Action::View(
            View::Orbitals,
        )));
        let choose = self.xtb_action(super::Action::Orbitals(super::orbitals::Action::Choose(
            column, row,
        )));
        Task::batch([open, choose])
    }

    /// A standalone drawing holding only the figure, in the drawing's style.
    fn xtb_uv_figure_document(&self, figure: &UvFigure) -> Document {
        let source = &self.tab.doc;
        let mut doc = Document {
            drawing_style: source.drawing_style.clone(),
            canvas_theme: source.canvas_theme,
            color_theme: source.color_theme,
            custom_theme: source.custom_theme.clone(),
            ..Document::default()
        };
        figure::spectrum(&doc, figure, Point::default()).add_to(&mut doc);
        doc
    }

    fn xtb_uv_copy(&mut self) -> Task<Message> {
        let Some((shown, figure, note)) = self.xtb_uv_figure() else {
            return Task::none();
        };
        let result = Arc::clone(&shown.stored.result);
        if self.clipboard_working() {
            self.status = "A clipboard operation is already in progress".into();
            return Task::none();
        }
        let chart = self.xtb_uv_chart(&result);
        let text = table(&chart, &result.excited_states);
        let doc = self.xtb_uv_figure_document(&figure);
        let epoch = self.tab.file_epoch;
        self.copy_as_busy = true;
        self.xtb_set_palette_status(StatusKind::Palette, "Copying the UV-Vis spectrum…", false);
        Task::perform(
            reshiki::clipboard::copy_image_with_text(
                self.engine.clone(),
                doc,
                self.copy_pictures(None),
                text,
            ),
            move |result| Action::Copied(epoch, note.clone(), result).into(),
        )
    }

    fn xtb_uv_export(&self, format: &'static str) -> Task<Result<Prepared, String>> {
        let Some((shown, figure, note)) = self.xtb_uv_figure() else {
            return Task::none();
        };
        let stem = Some(format!("{} UV-Vis spectrum", figure.name));
        if format == "csv" {
            let chart = self.xtb_uv_chart(&shown.stored.result);
            let csv = chart
                .plot
                .export_grid(&chart.figure)
                .map(|spectrum| spectrum.to_csv());
            return Task::done(
                csv.map_err(|e| e.to_string())
                    .map(|csv| Prepared::new(csv.into_bytes(), "csv", stem, vec![], Kind::Uv)),
            );
        }
        let doc = self.xtb_uv_figure_document(&figure);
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
                // A capped picture says so with the export's own notes.
                let details = exported.details.into_iter().chain(note).collect();
                Ok(Prepared::new(
                    exported.bytes,
                    format,
                    stem,
                    details,
                    Kind::Uv,
                ))
            },
            std::convert::identity,
        )
    }

    /// Place the figure to the right of the molecule, selected, as one Undo step.
    fn xtb_uv_place(&mut self) {
        let Some((shown, figure, note)) = self.xtb_uv_figure() else {
            return;
        };
        let doc = &self.tab.doc;
        let atoms: Vec<_> = shown.atoms.iter().flatten().copied().collect();
        let at = reshiki::scene::selection_bounds(doc, &atoms).map_or_else(
            || {
                reshiki::scene::selection_bounds(doc, &doc.object_ids().collect::<Vec<_>>())
                    .map_or(Point::default(), |(lo, hi)| Point::new(hi.x, lo.y))
            },
            |(lo, hi)| Point::new(hi.x + doc.drawing_style.bond_length_world, lo.y),
        );
        let placed = figure::spectrum(doc, &figure, at);
        let members = placed.group.members.clone();
        let before = doc.clone();
        placed.add_to(&mut self.tab.doc);
        self.changed(before);
        if self.error {
            return;
        }
        self.select_placed_figure(members);
        self.tool = crate::canvas::Tool::Select;
        // A figure that keeps only the strongest transitions says so plainly.
        let text =
            note.unwrap_or_else(|| format!("Placed the UV-Vis spectrum · {} undoes", undo_key()));
        self.xtb_set_palette_status(StatusKind::Palette, text, false);
    }

    /// The selected placed figure: its curve ID, parameters and members. Only
    /// a figure whose own group holds exactly the objects it was built from
    /// (no other object, none missing) is edited, so a rebuild never deletes
    /// anything else.
    pub(in crate::app) fn selected_uv_figure(&self) -> Option<(u64, &UvFigure, Vec<u64>)> {
        self.tab.doc.graphics.iter().find_map(|graphic| {
            graphic.uv.as_deref()?;
            self.tab.selected.contains(&graphic.id).then_some(())?;
            let (figure, members) = self.owned_uv_figure(graphic)?;
            Some((graphic.id, figure, members))
        })
    }

    /// The placed figure whose curve is `curve`, with its members.
    fn uv_figure(&self, curve: u64) -> Option<(&UvFigure, Vec<u64>)> {
        let graphic = self.tab.doc.graphics.iter().find(|g| g.id == curve)?;
        self.owned_uv_figure(graphic)
    }

    /// `graphic`'s figure and members, when it is a figure's curve and the
    /// figure's own group holds exactly those objects.
    fn owned_uv_figure<'a>(
        &'a self,
        graphic: &'a reshiki::graphics::Graphic,
    ) -> Option<(&'a UvFigure, Vec<u64>)> {
        let figure = graphic.uv.as_deref()?;
        if graphic.kind != GraphicKind::Path {
            return None;
        }
        let owned: std::collections::HashSet<_> = figure.members.iter().copied().collect();
        let own_group = self.tab.doc.groups.iter().any(|group| {
            group.members.len() == owned.len() && group.members.iter().all(|id| owned.contains(id))
        });
        (own_group && owned.contains(&graphic.id)).then(|| (figure, figure.members.clone()))
    }

    fn uv_figure_edit(&mut self, id: u64, edit: FigureEdit) {
        let Some((curve, stored, members)) = self.selected_uv_figure() else {
            if self
                .tab
                .doc
                .graphics
                .iter()
                .any(|g| g.id == id && g.uv.is_some())
            {
                self.status = OWNERSHIP_ERROR.into();
                self.error = true;
            }
            return;
        };
        if curve != id {
            return;
        }
        let stored = stored.clone();
        let mut figure = stored.clone();
        let mut from = None;
        let typed = matches!(edit, FigureEdit::From(_) | FigureEdit::To(_));
        let live = typed || matches!(edit, FigureEdit::Width(_));
        let continuing = live && self.tab.xtb.uv_vis.live == Some((curve, self.tab.revision));
        match edit {
            FigureEdit::Energy(on) => figure.energy_axis = on,
            FigureEdit::Shape(shape) => figure.shape = shape,
            FigureEdit::Width(width) => {
                figure.width_ev = f64::from(width);
                if figure.auto_range {
                    (figure.from_nm, figure.to_nm) = auto_range(&figure.bands, figure.width_ev);
                }
            }
            FigureEdit::From(_) | FigureEdit::To(_) => {
                let (mut low, mut high) = self.uv_card_fields(id, &figure);
                match edit {
                    FigureEdit::From(text) => low = text,
                    FigureEdit::To(text) => high = text,
                    _ => {}
                }
                // The card says why a range is not used yet.
                let range = card_range(&low, &high);
                self.tab.xtb.uv_vis.card = (id, low, high);
                let Ok((low, high)) = range else {
                    return;
                };
                (figure.from_nm, figure.to_nm) = (low, high);
                figure.auto_range = false;
            }
            FigureEdit::Fit => {
                figure.auto_range = true;
                (figure.from_nm, figure.to_nm) = auto_range(&figure.bands, figure.width_ev);
            }
            FigureEdit::Update => {
                let Link::Outdated(_, Some(newer)) =
                    link(&self.tab.doc, &figure, &self.tab.xtb.uv_vis.keys)
                else {
                    return;
                };
                let (fresh, _) = bands(&newer.result);
                (figure.result, figure.bands) = (fresh.result, fresh.bands);
                figure.attachment = Some(newer.attachment);
                figure.method = method(&newer.result);
                figure.trim_text();
                if figure.auto_range {
                    (figure.from_nm, figure.to_nm) = auto_range(&figure.bands, figure.width_ev);
                }
                figure.bands = kept(std::mem::take(&mut figure.bands)).0;
                from = Some(describe(&newer.result));
            }
        }
        if !typed {
            self.tab.xtb.uv_vis.card.0 = 0;
        }
        if figure == stored {
            return;
        }
        let before = self.tab.doc.clone();
        self.rebuild_uv_figure_from(before, &members, &figure, continuing);
        if self.error {
            return;
        }
        // Rebuilding assigns a new curve ID even within the same drag.
        self.tab.xtb.uv_vis.live = None;
        if live && let Some((curve, ..)) = self.selected_uv_figure() {
            self.tab.xtb.uv_vis.live = Some((curve, self.tab.revision));
            if typed {
                self.tab.xtb.uv_vis.card.0 = curve;
            }
        }
        if let Some(from) = from {
            self.status = format!(
                "Updated the UV-Vis spectrum from {from} · {} undoes",
                undo_key()
            );
        }
        if let Some(warning) = range_warning(&figure) {
            self.status = format!("{} · {warning}", self.status);
        }
    }

    /// Read and check the file `picked` names off the UI thread, against the
    /// figure as it is now; the answer goes to this drawing.
    pub(in crate::app) fn uv_file_task(
        &self,
        id: u64,
        picked: impl std::future::Future<Output = Result<Vec<crate::app::files::Picked>, String>>
        + iced_runtime::futures::MaybeSend
        + 'static,
    ) -> Task<Message> {
        let Some((_, figure, _)) = self.selected_uv_figure().filter(|(c, ..)| *c == id) else {
            return Task::none();
        };
        let doc = &self.tab.doc;
        let molecule = figure.molecule.clone();
        let shown = own(doc, figure)
            .and_then(|(_, stored)| doc.science.frame(&stored.result.frame))
            .cloned();
        let tab = self.tab.id;
        let request = Box::new(Request {
            id,
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
        });
        Task::perform(
            async move {
                let Some(file) = picked.await?.into_iter().next() else {
                    return Ok(None);
                };
                let (path, contents) = (file.path, file.contents);
                reshiki::task::spawn_blocking(move || {
                    prepare_update(&path, &contents, &molecule, shown.as_deref())
                })
                .await
                .map_err(|e| e.to_string())?
                .map(|update| Some(Box::new(update)))
            },
            move |update| Message::Tab(tab, Box::new(Action::FileChosen(request, update).into())),
        )
    }

    /// Attach a checked rerun to the figure's molecule and redraw the figure
    /// from it, as one Undo step; a detached figure only takes its states.
    fn uv_update_from_file(&mut self, request: &Request, update: FileUpdate) -> Result<(), String> {
        // Any edit while the file was read (the figure edited, or deleted and
        // pasted back under the same IDs) means it may not be the figure the
        // file was chosen for.
        if self.tab.revision != request.revision {
            return Err("The drawing changed while the file was read · choose it again".into());
        }
        // A rebuild would replace a label being edited.
        if self.tab.inline_text.is_some() {
            return Err("Finish editing the label, then choose the file again".into());
        }
        // Unchanged drawing: the figure is the one asked for, wherever the
        // selection moved meanwhile.
        let Some((stored, members)) = self.uv_figure(request.id) else {
            return Err(OWNERSHIP_ERROR.into());
        };
        let stored = stored.clone();
        let FileUpdate {
            name,
            result,
            input,
            others,
            warnings,
            checked,
        } = update;
        let doc = &self.tab.doc;
        let calculated = own(doc, &stored);
        if calculated.map(|(_, s)| s.result.frame) != checked {
            return Err("The spectrum changed while the file was read · choose it again".into());
        }
        let Some((_, calculated)) = calculated else {
            // Detached: take the file's states without attaching it.
            let before = doc.clone();
            let mut figure = stored.clone();
            let (fresh, _) = bands(&result);
            (figure.result, figure.bands) = (fresh.result, fresh.bands);
            figure.attachment = None;
            figure.method = method(&result);
            figure.trim_text();
            if figure.auto_range {
                (figure.from_nm, figure.to_nm) = auto_range(&figure.bands, figure.width_ev);
            }
            figure.bands = kept(std::mem::take(&mut figure.bands)).0;
            self.rebuild_uv_figure_from(before, &members, &figure, false);
            if !self.error {
                self.status = format!(
                    "Updated from {} · not linked to a molecule",
                    describe(&result)
                );
            }
            return Ok(());
        };
        let own = doc
            .science
            .attachment(calculated.attachment)
            .filter(|a| a.freshness(doc) == Freshness::Current)
            .ok_or("The spectrum's molecule is no longer as calculated in the drawing")?;
        // The attachment maps frame atoms to drawing atoms; the result's own
        // start geometry is the input it belongs to.
        let atoms: Vec<_> = own.atoms.iter().flatten().copied().collect();
        let launch = science::Launch {
            frame: Arc::new(input),
            atoms: own.atoms.clone(),
            baseline: science::baseline(doc, &atoms),
        };
        let before = doc.clone();
        let attached = science::attach(&mut self.tab.doc, &launch, others, result)
            .map_err(|e| format!("Could not attach {name}\n{e}"))?;
        let newer = self
            .tab
            .doc
            .science
            .results
            .last()
            .map(|s| Arc::clone(&s.result))
            .ok_or("Could not attach the file")?;
        self.tab.xtb.uv_vis.remember_companions(&newer, &warnings);
        let mut figure = stored.clone();
        let (fresh, _) = bands(&newer);
        (figure.result, figure.bands) = (fresh.result, fresh.bands);
        figure.attachment = Some(attached.attachment);
        figure.method = method(&newer);
        figure.trim_text();
        if figure.auto_range {
            (figure.from_nm, figure.to_nm) = auto_range(&figure.bands, figure.width_ev);
        }
        figure.bands = kept(std::mem::take(&mut figure.bands)).0;
        self.rebuild_uv_figure_from(before, &members, &figure, false);
        if !self.error {
            self.status = format!(
                "Updated the UV-Vis spectrum from {} · {} undoes",
                describe(&newer),
                undo_key()
            );
            if let Some(warning) = range_warning(&figure) {
                self.status = format!("{} · {warning}", self.status);
            }
        }
        Ok(())
    }

    /// The range fields as typed for this figure, or its stored range.
    pub(in crate::app) fn uv_card_fields(&self, id: u64, figure: &UvFigure) -> (String, String) {
        let (curve, from, to) = &self.tab.xtb.uv_vis.card;
        if *curve == id {
            (from.clone(), to.clone())
        } else {
            (
                format!("{:.0}", figure.from_nm),
                format!("{:.0}", figure.to_nm),
            )
        }
    }

    /// Replace the figure's own objects in place, keeping its groups and
    /// position: one Undo step with the changes already made since `before`,
    /// or `continuing` the previous one.
    fn rebuild_uv_figure_from(
        &mut self,
        before: Document,
        members: &[u64],
        figure: &UvFigure,
        continuing: bool,
    ) {
        let doc = &self.tab.doc;
        let Some((at, _)) = reshiki::scene::selection_bounds(doc, members) else {
            return;
        };
        // Allocate IDs while the old objects are still in the drawing.
        let rebuilt = figure::spectrum(doc, figure, at);
        let ids = rebuilt.group.members.clone();
        let doc = &mut self.tab.doc;
        for group in &mut doc.groups {
            if members.iter().all(|id| group.members.contains(id)) {
                crate::app::ir_figure::replace_members(&mut group.members, members, &ids);
                if let Some(layout) = &mut group.layout {
                    crate::app::ir_figure::replace_members(&mut layout.order, members, &ids);
                }
            }
        }
        doc.graphics.extend(rebuilt.graphics);
        doc.annotations.extend(rebuilt.annotations);
        doc.delete(members);
        if let Some((lo, _)) = reshiki::scene::selection_bounds(doc, &ids) {
            doc.translate(&ids, at.x - lo.x, at.y - lo.y);
        }
        self.set_selection(ids);
        self.tab.erase_stroke = false;
        self.reconcile_edit(before, continuing, None);
    }
}

/// The method line without the date, as the IR figure names it.
fn method(result: &CalcResult) -> String {
    let provenance = &result.provenance;
    [provenance.method.as_deref(), provenance.basis.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("/")
}
