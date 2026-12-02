//! The UV-Vis tab: the broadened ε curve with oscillator-strength sticks,
//! its line shape, width and range, Copy, Export, Place in drawing, and the
//! orbital pairs of a chosen excited state.
use super::palette::{Shown, StatusKind};
use super::results::View;
use crate::app::figure_export::{Kind, Prepared};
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
pub(crate) mod plot;
mod view;

#[cfg(test)]
mod tests;

pub(crate) use plot::Plot;

/// Curve samples in the tab's chart and in a placed or exported figure.
const CHART_SAMPLES: usize = 400;
pub(crate) const FIGURE_SAMPLES: usize = 600;
/// Pairs below this weight are left out of the transitions list.
const PAIR_THRESHOLD: f64 = 0.05;
const MAX_PAIRS: usize = 6;

fn send(action: Action) -> Message {
    Message::Xtb(super::Action::UvVis(action))
}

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
    /// Open an orbital of the chosen state's pair in the Orbitals tab.
    ShowOrbital(OrbitalRef),
    Copy,
    Copied(u64, Result<reshiki::clipboard::CopyOutcome, String>),
    Place,
    /// "svg", "png", "pdf" or "csv".
    Export(&'static str),
    /// Edit a placed figure, by its curve's ID.
    Figure(u64, FigureEdit),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FigureEdit {
    Energy(bool),
    Shape(LineShape),
    /// Rebuild from the newest calculation of the same molecule.
    Update,
    /// The range fields, as typed, and Apply.
    From(String),
    To(String),
    Range,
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
    /// Why the typed range is not used, if it is not.
    pub range_error: Option<&'static str>,
    /// Bands of at least 1% of the strongest that the range leaves out.
    pub off_plot: usize,
}

const RANGE_ERROR: &str = "Use 50–2000 nm with To at least 20 nm above From.";

impl State {
    /// The typed range in nm, `None` for blank fields, or an error.
    fn range(&self) -> Result<Option<(f64, f64)>, &'static str> {
        let (from, to) = (self.from.trim(), self.to.trim());
        if from.is_empty() && to.is_empty() {
            return Ok(None);
        }
        match (from.parse::<f64>(), to.parse::<f64>()) {
            (Ok(from), Ok(to)) if UvFigure::valid_range(from, to) => Ok(Some((from, to))),
            _ => Err(RANGE_ERROR),
        }
    }

    pub(crate) fn chart(&self, result: &Arc<CalcResult>, columns: &[Column]) -> Arc<Chart> {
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
        let summaries = states
            .iter()
            .map(|&i| summary(&result.excited_states, i, columns))
            .collect();
        let chart = Arc::new(Chart {
            plot: Plot::new(&figure, CHART_SAMPLES),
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
fn bands(result: &CalcResult) -> (UvFigure, Vec<usize>) {
    let (states, bands) = result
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
        .take(UvFigure::MAX_BANDS)
        .unzip();
    let figure = UvFigure {
        result: science::result_key(result),
        bands,
        ..UvFigure::default()
    };
    (figure, states)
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

/// Whether a placed figure still shows its calculation (with a warning when
/// its strongest state is off the plot), and the result to update from.
pub(crate) enum Link {
    Current(Option<String>),
    Outdated(&'static str, Option<Update>),
}

/// The drawing atoms of an attachment.
fn molecule(doc: &Document, attachment: u64) -> Vec<u64> {
    doc.science
        .attachment(attachment)
        .map(|a| a.atoms.iter().flatten().copied().collect())
        .unwrap_or_default()
}

/// The newest result with excited states on any attachment of these atoms,
/// from position `after` on: a reopened output gets another attachment.
fn newest_for<'a>(doc: &'a Document, atoms: &[u64], after: usize) -> Option<&'a Stored> {
    doc.science.results.iter().skip(after).rev().find(|s| {
        !s.result.excited_states.is_empty()
            && molecule(doc, s.attachment)
                .iter()
                .any(|a| atoms.contains(a))
    })
}

fn update(stored: &Stored) -> Update {
    Update {
        result: Arc::clone(&stored.result),
        attachment: stored.attachment,
    }
}

pub(crate) fn link(doc: &Document, figure: &UvFigure) -> Link {
    let results = &doc.science.results;
    let keyed = |s: &&Stored| science::result_key(&s.result) == figure.result;
    // Its own molecule first: duplicated molecules share result keys. Pasting
    // renumbers attachments, so a key on another attachment still counts.
    let own = results
        .iter()
        .enumerate()
        .rev()
        .find(|(_, s)| keyed(s) && figure.attachment.is_none_or(|a| s.attachment == a))
        .or_else(|| results.iter().enumerate().rev().find(|(_, s)| keyed(s)));
    let Some((index, stored)) = own else {
        let atoms = figure
            .attachment
            .map(|a| molecule(doc, a))
            .unwrap_or_default();
        return Link::Outdated(
            "Outdated · its calculation is not in this file",
            newest_for(doc, &atoms, 0).map(update),
        );
    };
    let atoms = molecule(doc, stored.attachment);
    if let Some(newer) = newest_for(doc, &atoms, index + 1).filter(|s| !keyed(s)) {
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
    if bands(&stored.result).0.bands != figure.bands {
        return Link::Outdated("Outdated · the calculation changed", Some(update(stored)));
    }
    Link::Current(range_warning(figure))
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
    pub(in crate::app::xtb) fn xtb_uv_chart(&self, result: &Arc<CalcResult>) -> Arc<Chart> {
        self.tab.xtb.uv_vis.chart(result, &columns(result))
    }

    /// The tab's figure with the drawing's name and the result's method.
    fn xtb_uv_figure(&self) -> Option<(Shown<'_>, UvFigure)> {
        let shown = self.xtb_shown()?;
        let chart = self.xtb_uv_chart(&shown.stored.result);
        if chart.figure.bands.is_empty() || chart.range_error.is_some() {
            return None;
        }
        let mut figure = chart.figure.clone();
        figure.name = self.export_stem().unwrap_or_else(|| {
            let name = self.document_name();
            std::path::Path::new(&name)
                .file_stem()
                .map_or(name.clone(), |stem| stem.to_string_lossy().into_owned())
        });
        figure.method = method(&shown.stored.result);
        figure.attachment = Some(shown.stored.attachment);
        figure.trim_text();
        Some((shown, figure))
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
                settings.selected = Some(index);
                if let Some(shown) = self.xtb_shown() {
                    let result = &shown.stored.result;
                    let text = summary(&result.excited_states, index, &columns(result));
                    self.xtb_set_palette_status(StatusKind::Palette, text, false);
                }
            }
            Action::ShowOrbital(orbital) => return self.xtb_uv_show_orbital(orbital),
            Action::Copy => {
                return self.xtb_uv_copy();
            }
            Action::Copied(epoch, result) => {
                self.copy_as_busy = false;
                if self.tab.file_epoch == epoch {
                    let error = result.is_err();
                    let text = result.map_or_else(
                        |error| format!("Could not copy the UV-Vis spectrum\n{error}"),
                        |_| "Copied the UV-Vis spectrum and its table".into(),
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
        let Some((shown, figure)) = self.xtb_uv_figure() else {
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
            move |result| send(Action::Copied(epoch, result)),
        )
    }

    fn xtb_uv_export(&self, format: &'static str) -> Task<Result<Prepared, String>> {
        let Some((shown, figure)) = self.xtb_uv_figure() else {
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
                Ok(Prepared::new(
                    exported.bytes,
                    format,
                    stem,
                    exported.details,
                    Kind::Uv,
                ))
            },
            std::convert::identity,
        )
    }

    /// Place the figure to the right of the molecule, selected, as one Undo step.
    fn xtb_uv_place(&mut self) {
        let Some((shown, figure)) = self.xtb_uv_figure() else {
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
        self.set_selection(members);
        if let Some((lo, hi)) = reshiki::scene::selection_bounds(&self.tab.doc, &self.tab.selected)
        {
            self.reveal_if_clipped(lo, hi);
        }
        self.tool = crate::canvas::Tool::Select;
        self.xtb_set_palette_status(
            StatusKind::Palette,
            "Placed the UV-Vis spectrum · ⌘Z undoes",
            false,
        );
    }

    /// The selected placed figure: its curve ID, parameters and the members of
    /// its own group. A group that also holds other kinds of objects (such as
    /// the molecule) is not the figure's, so nothing outside it is rebuilt.
    pub(in crate::app) fn selected_uv_figure(&self) -> Option<(u64, &UvFigure, Vec<u64>)> {
        let doc = &self.tab.doc;
        doc.graphics.iter().find_map(|graphic| {
            let figure = graphic.uv.as_deref()?;
            if !self.tab.selected.contains(&graphic.id) || graphic.kind != GraphicKind::Path {
                return None;
            }
            let group = doc
                .groups
                .iter()
                .filter(|group| group.members.contains(&graphic.id))
                .min_by_key(|group| group.members.len())?;
            let owned = |id: &u64| {
                doc.annotations.iter().any(|a| a.id == *id)
                    || doc.graphics.iter().any(|g| {
                        g.id == *id
                            && matches!(g.kind, GraphicKind::Line | GraphicKind::Path)
                            && (g.id == graphic.id || (g.uv.is_none() && g.ir.is_none()))
                            && g.panel.is_none()
                            && g.table.is_none()
                            && g.tlc.is_none()
                            && g.piece.is_none()
                            && g.leader.is_none()
                            && g.heads.is_none()
                            && g.text.is_none()
                    })
            };
            group
                .members
                .iter()
                .all(owned)
                .then(|| (graphic.id, figure, group.members.clone()))
        })
    }

    fn uv_figure_edit(&mut self, id: u64, edit: FigureEdit) {
        let Some((curve, stored, members)) = self.selected_uv_figure() else {
            return;
        };
        if curve != id {
            return;
        }
        let stored = stored.clone();
        // Lines or text added to the figure's group would be lost in a rebuild.
        if figure::spectrum(&self.tab.doc, &stored, Point::default())
            .group
            .members
            .len()
            != members.len()
        {
            self.status = "Ungroup what was added to the spectrum, then edit it".into();
            self.error = true;
            return;
        }
        let mut figure = stored.clone();
        let mut from = None;
        match edit {
            FigureEdit::Energy(on) => figure.energy_axis = on,
            FigureEdit::Shape(shape) => figure.shape = shape,
            FigureEdit::From(text) => {
                let to = self.uv_card_fields(id, &figure).1;
                self.tab.xtb.uv_vis.card = (id, text, to);
                return;
            }
            FigureEdit::To(text) => {
                let from = self.uv_card_fields(id, &figure).0;
                self.tab.xtb.uv_vis.card = (id, from, text);
                return;
            }
            FigureEdit::Range => {
                let (low, high) = self.uv_card_fields(id, &figure);
                match (low.trim().parse(), high.trim().parse()) {
                    (Ok(low), Ok(high)) if UvFigure::valid_range(low, high) => {
                        (figure.from_nm, figure.to_nm) = (low, high);
                        figure.auto_range = false;
                    }
                    _ => {
                        self.status = RANGE_ERROR.into();
                        self.error = true;
                        return;
                    }
                }
            }
            FigureEdit::Fit => {
                figure.auto_range = true;
                (figure.from_nm, figure.to_nm) = auto_range(&figure.bands, figure.width_ev);
            }
            FigureEdit::Update => {
                let Link::Outdated(_, Some(newer)) = link(&self.tab.doc, &figure) else {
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
                from = Some(describe(&newer.result));
            }
        }
        self.tab.xtb.uv_vis.card.0 = 0;
        if figure == stored {
            return;
        }
        self.rebuild_uv_figure(&members, &figure);
        if self.error {
            return;
        }
        if let Some(from) = from {
            self.status = format!("Updated the UV-Vis spectrum from {from} · ⌘Z undoes");
        }
        if let Some(warning) = range_warning(&figure) {
            self.status = format!("{} · {warning}", self.status);
        }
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

    /// Replace the figure's own objects in place, keeping its groups and position.
    fn rebuild_uv_figure(&mut self, members: &[u64], figure: &UvFigure) {
        let doc = &self.tab.doc;
        let Some((at, _)) = reshiki::scene::selection_bounds(doc, members) else {
            return;
        };
        // Allocate IDs while the old objects are still in the drawing.
        let rebuilt = figure::spectrum(doc, figure, at);
        let ids = rebuilt.group.members.clone();
        let before = doc.clone();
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
        self.changed(before);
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
