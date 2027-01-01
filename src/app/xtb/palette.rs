//! The calculation results palette: docked in the inspector or above the status
//! bar, with result tabs, the stale banner, energy labels,
//! "Saved in file" and the large-results question on Save.
use super::level::Level;
use super::results::{self, RunInfo, View};
use super::{Request, is, state, ts};
use crate::app::shortcuts::undo_key;
use crate::app::{App, Message};
use iced::Task;
use reshiki::atom_labels::{Number, shift_label_style};
use reshiki::document::Document;
use reshiki::qcdata::{AtomicCharges, CalcResult, ChargeScheme, Frame, Spin};
use reshiki::science::{self, Freshness, Stored};
use std::{
    cell::{OnceCell, RefCell, RefMut},
    collections::{HashMap, HashSet},
    sync::{Arc, Weak},
};

#[derive(Clone, Debug)]
pub(crate) enum Action {
    /// Open the palette on the newest result of the card's molecule.
    Show,
    /// Open this reaction path: the "Scan · TS path" switch.
    Path(Arc<CalcResult>),
    Close,
    Collapse,
    Previous,
    /// Move between the bottom dock and the inspector.
    Dock,
    View(View),
    ReactionSpecies(u64, usize),
    /// Transient feedback for a Summary bond-order row.
    HoverBond(BondHover, bool),
    /// Preview this optimization step on the 3D model.
    Step(usize),
    /// Back to the result's own geometry.
    StepBack,
    /// "Use this geometry": the previewed step, as one Undo step.
    UseStep,
    UseStepAnyway,
    KeepModel,
    CopyMethods,
    CopyTable,
    Export,
    Exported(Result<Option<crate::app::figure_export::Saved>, String>),
    IrcExported(Result<Option<crate::app::figure_export::Saved>, String>),
    IrExported(Result<Option<std::path::PathBuf>, String>),
    UvExported(Result<Option<crate::app::figure_export::Saved>, String>),
    CopyLog,
    Labels(bool),
    PlaceCharges,
    Recalculate,
    RecalculateMolecule,
    KeepFull(bool),
    /// Open one of the small popups, or close it.
    Details(Option<Details>),
    /// Unfold (true) or fold Summary's ESP controls.
    EspControls(bool),
    /// Show the narrow result tabs from this one.
    TabsPage(usize),
    /// Save as `name` after the large-results question.
    SaveNamed(String),
    /// A separate .rsk export, using the Save As destination if already picked.
    SaveLighterCopy(Option<std::path::PathBuf>, String),
    LighterCopySaved(Result<Option<std::path::PathBuf>, String>),
    #[cfg(not(target_arch = "wasm32"))]
    LighterCopyConflict(crate::app::document_tab::TabId),
    /// From a placed figure's Properties back to the result tab it came from.
    BackToResults,
}

/// The palette's small popups, one open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Details {
    Storage,
    /// The semi-empirical caveat behind the headline's "i".
    Limitations,
}

/// The same objects, in any order.
fn same(members: &[u64], selected: &[u64]) -> bool {
    members.len() == selected.len() && members.iter().all(|id| selected.contains(id))
}

/// Which reaction paths a pick considers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::app::xtb) enum PathKind {
    Any,
    Search,
    Scan,
}

impl PathKind {
    fn admits(self, result: &CalcResult) -> bool {
        let (search, scan) = (ts::is_ts(result), ts::wh::is_scan(result));
        match self {
            Self::Any => search || scan,
            Self::Search => search,
            Self::Scan => scan,
        }
    }
}

/// File epoch, drawing revision, stored results, arrow and kind.
type PickKey = (u64, u64, usize, u64, PathKind);

/// The window's palette placement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Dock {
    pub inspector: bool,
}

impl Default for Dock {
    fn default() -> Self {
        Self { inspector: true }
    }
}

#[cfg(test)]
thread_local! {
    static FRESHNESS_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The chemistry of a linked molecule is independent of which result,
/// inspector or dock row is asking for it. Arrow and path checks stay live.
#[derive(Default)]
struct AttachmentChecks {
    drawing: Option<(crate::app::document_tab::TabId, u64, u64)>,
    freshness: HashMap<u64, Freshness>,
}

/// One document's palette.
#[derive(Default)]
pub(crate) struct Palette {
    /// The result shown, and its replacements after pinning orbital data:
    /// identities that Undo, Redo and other results' edits keep, unlike an
    /// index or an attachment ID.
    result: Vec<Weak<CalcResult>>,
    pub(super) open: bool,
    pub(in crate::app) collapsed: bool,
    pub(super) previous: bool,
    pub(super) view: View,
    pub(super) labels: bool,
    /// The live search explicitly chosen for the dock, independently of saved results.
    live_ts: Option<u64>,
    step: Option<Step>,
    pub(super) profile: Option<ts::irc::Profile>,
    pub(super) irc_playback: Option<ts::irc::Playback>,
    /// The Path tab's 3D box: its frames and the view chosen per result.
    pub(super) irc_viewer: ts::irc::viewer::State,
    ts_views: Vec<TsView>,
    /// Why the previewed step was not used: the stereo check's findings.
    pub(super) confirm: Vec<String>,
    /// The Conformers tab's overlay choice and its table.
    pub(super) ensemble: super::conformers::Ensemble,
    status: Option<(StatusKind, String)>,
    /// Save already checked whether this document's large results can shrink.
    size_checked: bool,
    details: Option<Details>,
    /// Summary's ESP controls are folded away.
    pub(super) esp_folded: bool,
    /// The first result tab a narrow tab track shows; `None` follows the active tab.
    pub(super) tabs: Option<usize>,
    /// File sizes for one document state; serializing is too slow per frame.
    sizes: RefCell<Option<Sizes>>,
    metrics: RefCell<Option<Metrics>>,
    /// The path headline this palette last wrote to the status line: the tag that
    /// lets it replace its own message and nothing else.
    headline: Option<String>,
    /// Arrow path choices for one drawing revision; freshness is too slow per frame.
    picks: RefCell<Vec<(PickKey, Option<usize>)>>,
    attachments: RefCell<AttachmentChecks>,
    hovered_bond: Option<hover::Preview>,
    /// The reaction and its species calculation level, if the overview has one.
    pub(super) reaction_energy: Option<(u64, Option<Level>)>,
    /// A figure placed from the inspector's results took the selection, and
    /// Properties with it: the figure, and the result and tab it came from.
    placed_from: Option<(Placed, Weak<CalcResult>, View)>,
}

/// A placed figure as the selection holds it. A spectrum's group keeps its
/// ID when an edit rebuilds the members, and through Undo and Redo.
#[derive(Debug)]
enum Placed {
    Group(u64),
    Objects(Vec<u64>),
}

struct Step {
    point: PreviewPoint,
    attachment: u64,
    result: Weak<CalcResult>,
    /// The document state the preview belongs to; any edit ends it.
    revision: (u64, u64),
    /// The document with the model at this step, when the step's geometry
    /// is known.
    preview: Option<Box<Document>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewPoint {
    Step(usize),
    ReachedEndpoint,
}

struct TsView {
    result: Vec<Weak<CalcResult>>,
    view: View,
    profile: Option<ts::irc::Profile>,
    step: Option<Step>,
}

struct Sizes {
    /// The results measured, by identity and "keep full" choice, without
    /// holding them, and the attachments (imported results share a size
    /// budget per molecule).
    results: Vec<(Weak<CalcResult>, bool)>,
    attachments: Vec<science::Attachment>,
    pins: HashMap<String, Vec<(Spin, u32)>>,
    /// Measure each visited row once while its storage policy is unchanged.
    bytes: Vec<Option<(usize, usize)>>,
}

/// Derived from immutable result and frame data, independent of selection and layout.
struct Metrics {
    result: Weak<CalcResult>,
    input: Weak<Frame>,
    output: Weak<Frame>,
    warning: Option<String>,
    grid: OnceCell<Vec<results::SummaryRow>>,
}

impl Palette {
    pub(in crate::app::xtb) fn clear_result(&mut self) {
        self.ts_views
            .retain(|view| view.result.iter().any(|weak| weak.strong_count() > 0));
        if self.is_showing_ts() {
            self.ts_views.push(TsView {
                result: std::mem::take(&mut self.result),
                view: if self.view == View::Reaction {
                    View::Path
                } else {
                    self.view
                },
                profile: self.profile,
                step: self.step.take().map(|step| Step {
                    preview: None,
                    ..step
                }),
            });
        }
        self.result.clear();
        self.profile = None;
        self.irc_playback = None;
        self.view = View::Summary;
        self.reaction_energy = None;
        self.step = None;
        self.confirm.clear();
        self.hovered_bond = None;
    }

    /// Whether the palette shows a reaction path: a search or a forming-bond scan.
    fn is_showing_ts(&self) -> bool {
        self.result
            .iter()
            .filter_map(Weak::upgrade)
            .any(|result| ts::is_ts(&result) || ts::wh::is_scan(&result))
    }

    fn follows(&self, result: &Arc<CalcResult>) -> bool {
        self.result.iter().any(|weak| is(weak, result))
    }

    /// Select `view` and keep it visible when the narrow tab strip pages.
    pub(super) fn set_view(&mut self, view: View) {
        self.view = view;
        self.tabs = None;
    }

    /// Open the result, restoring a reaction's last tab and path selection.
    pub(super) fn show(&mut self, result: &Arc<CalcResult>) -> bool {
        self.open = true;
        self.previous = false;
        self.live_ts = None;
        self.reaction_energy = None;
        self.tabs = None;
        let same = self.follows(result);
        if same && ts::is_ts(result) {
            return false;
        }
        if !same {
            self.clear_result();
            if let Some(index) = self
                .ts_views
                .iter()
                .position(|view| view.result.iter().any(|weak| is(weak, result)))
            {
                let saved = self.ts_views.swap_remove(index);
                self.result = saved.result;
                self.view = saved.view;
                self.profile = saved.profile;
                self.step = saved.step;
                return self.step.is_some();
            }
            self.result = vec![Arc::downgrade(result)];
        }
        self.view = if ts::is_ts(result) || ts::wh::is_scan(result) {
            View::Path
        } else if super::conformers::is_search(result) {
            View::Conformers
        } else {
            View::Summary
        };
        self.step = None;
        self.confirm.clear();
        false
    }
}

/// The result the palette shows and what goes with it.
pub(super) struct Shown<'a> {
    metrics: &'a RefCell<Option<Metrics>>,
    pub index: usize,
    pub stored: &'a Stored,
    pub input: &'a Arc<Frame>,
    pub frame: &'a Arc<Frame>,
    pub atoms: &'a [Option<u64>],
    pub stale: bool,
    pub arrow: Option<u64>,
    pub info: Option<&'a RunInfo>,
    pub ts: Option<&'a ts::Session>,
    pub ts_reference: Option<&'static str>,
}

impl Shown<'_> {
    fn metrics(&self) -> RefMut<'_, Metrics> {
        let result = &self.stored.result;
        RefMut::map(self.metrics.borrow_mut(), |cache| {
            cache.take_if(|entry| {
                !is(&entry.result, result)
                    || entry.input.as_ptr() != Arc::as_ptr(self.input)
                    || entry.output.as_ptr() != Arc::as_ptr(self.frame)
            });
            cache.get_or_insert_with(|| Metrics {
                result: Arc::downgrade(result),
                input: Arc::downgrade(self.input),
                output: Arc::downgrade(self.frame),
                warning: results::structure_warning(result, self.input, self.frame),
                grid: OnceCell::new(),
            })
        })
    }

    fn grid(&self) -> Vec<results::SummaryRow> {
        let metrics = self.metrics();
        metrics
            .grid
            .get_or_init(|| {
                results::grid_with_warning(
                    &self.stored.result,
                    self.input,
                    self.frame,
                    metrics.warning.clone(),
                )
            })
            .clone()
    }

    pub(super) fn method(&self) -> String {
        results::method_line(&self.stored.result, self.frame)
    }

    /// A transition-state search that found no reliable saddle, whose path
    /// is no energy profile to place.
    pub(super) fn unverified_path(&self) -> bool {
        ts::is_ts(&self.stored.result)
            && !ts::view::presentation(&self.stored.result, self.ts).reliable()
    }

    pub(super) fn rows(&self, unit: Option<super::EnergyUnit>) -> Vec<(String, String)> {
        let result = &self.stored.result;
        let mut rows = results::summary_rows(result, self.input, self.frame, self.info);
        if let Some(unit) = unit {
            rows.extend(ts::view::path_rows(
                result,
                self.ts,
                unit,
                self.ts_reference,
            ));
        }
        rows
    }

    pub(super) fn step_positions(&self, step: usize) -> Option<Vec<[f64; 3]>> {
        if ts::is_ts(&self.stored.result) {
            return self.ts?.image(step);
        }
        results::step_positions(&self.stored.result, step, self.input, self.frame)
    }

    pub(super) fn repeatable(&self) -> bool {
        results::config(&self.stored.result, self.frame, self.atoms, 1)
            .is_some_and(|config| super::browser::refusal(config.task, config.method).is_none())
    }

    /// Only atoms present in the drawing can carry a preview or placed charge.
    fn charge_labels(&self, doc: &Document, places: usize) -> Vec<(u64, String)> {
        self.stored
            .result
            .charges
            .first()
            .map(|charges| charge_labels(doc, self.atoms, charges, places))
            .unwrap_or_default()
    }
}

fn charge_labels(
    doc: &Document,
    atoms: &[Option<u64>],
    charges: &AtomicCharges,
    places: usize,
) -> Vec<(u64, String)> {
    atoms
        .iter()
        .zip(&charges.values)
        .filter_map(|(atom, q)| {
            let id = (*atom)?;
            doc.atom_visible(id)
                .then(|| (id, results::signed_charge(*q, places)))
        })
        .collect()
}

/// The exact labels Place charges writes, including refreshes of earlier charges.
pub(super) fn placed_charge_labels(
    doc: &Document,
    atoms: &[Option<u64>],
    charges: &AtomicCharges,
) -> (Vec<(u64, Number)>, usize) {
    let labels = charge_labels(doc, atoms, charges, 2);
    let visible = labels.len();
    let style = shift_label_style(doc);
    let labels: Vec<_> = labels
        .into_iter()
        .filter(|(id, _)| {
            doc.atom(*id).is_some_and(|atom| {
                atom.display.number.as_ref().is_none_or(|label| {
                    label.style == style && label.offset.is_none() && is_charge_label(&label.text)
                })
            })
        })
        .map(|(id, mut text)| {
            // Rounded zero stays identifiable as a placed charge.
            if text.starts_with('0') {
                text.insert(0, '+');
            }
            (
                id,
                Number {
                    text,
                    style: style.clone(),
                    offset: None,
                },
            )
        })
        .collect();
    let kept = visible - labels.len();
    (labels, kept)
}

/// Placed charges are decimals signed with "+" or a real minus sign (U+2212).
/// NMR shift labels are unsigned or use an ASCII hyphen ("-0.25"), and user
/// text is anything else, so those are preserved.
fn is_charge_label(text: &str) -> bool {
    let Some(digits) = text.strip_prefix(['+', '−']) else {
        return false;
    };
    let Some((whole, part)) = digits.split_once('.') else {
        return false;
    };
    [whole, part]
        .iter()
        .all(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

impl App {
    /// A running search occupies the dock only when that reaction chose it.
    pub(super) fn xtb_palette_live_ts(&self) -> Option<&ts::Live> {
        self.xtb_live_ts()
            .filter(|live| self.xtb_palette_follows_live_ts(live.request.arrow))
    }

    pub(in crate::app) fn xtb_live_path_controls_visible(&self) -> bool {
        self.xtb_palette_live_ts().is_some() && self.xtb_palette_body_visible()
    }

    pub(super) fn xtb_palette_follows_live_ts(&self, arrow: u64) -> bool {
        self.tab.xtb.palette.open
            && self.tab.xtb.palette.live_ts == Some(arrow)
            && self.xtb_selected_reaction() == Some(arrow)
    }

    pub(super) fn xtb_show_live_path(&mut self, arrow: u64) -> bool {
        if !self
            .xtb_live_ts()
            .is_some_and(|live| live.request.arrow == arrow)
        {
            return false;
        }
        self.xtb_end_preview();
        let palette = &mut self.tab.xtb.palette;
        palette.live_ts = Some(arrow);
        palette.open = true;
        palette.collapsed = false;
        palette.previous = false;
        palette.view = View::Path;
        self.xtb_reveal_results_dock();
        true
    }

    /// Keep an unrelated open result until the user chooses the live path.
    pub(super) fn xtb_ts_palette_started(&mut self) {
        let Some(arrow) = self.xtb_live_ts().map(|live| live.request.arrow) else {
            return;
        };
        self.tab.xtb.palette.live_ts = None;
        if !self.tab.xtb.palette.open
            || self
                .xtb_shown()
                .is_none_or(|shown| shown.arrow == Some(arrow))
        {
            self.xtb_show_live_path(arrow);
        }
    }

    /// The result the palette follows, while the document holds it.
    fn xtb_palette_result(&self) -> Option<(usize, &Stored)> {
        self.tab
            .doc
            .science
            .results
            .iter()
            .enumerate()
            .find(|(_, s)| {
                let shown = &self.tab.xtb.palette.result;
                shown.iter().any(|weak| is(weak, &s.result))
            })
    }

    pub(super) fn xtb_palette_path_energy(&self, arrow: u64) -> Option<(Shown<'_>, f64)> {
        let shown = self.xtb_result(self.xtb_palette_result()?)?;
        let result = &shown.stored.result;
        if shown.arrow != Some(arrow) || !ts::is_ts(result) {
            return None;
        }
        let energy = self.xtb_path_endpoint_energy(result)?;
        Some((shown, energy))
    }

    /// The reaction ΔE and ΔG the results panel shows from a search while no
    /// species summary does, with the line that names them. A 2→2 search
    /// gives them from the separated species, as its card does, not from
    /// the encounter complexes at the path's ends.
    pub(super) fn xtb_palette_path_reaction(
        &self,
        arrow: u64,
    ) -> Option<(Shown<'_>, f64, Option<f64>, String)> {
        let (shown, energy) = self.xtb_palette_path_energy(arrow)?;
        let result = &shown.stored.result;
        let (energy, gibbs, line) = match self.xtb_separated_reaction(arrow) {
            Some(totals) => (
                totals.energy,
                totals.gibbs,
                format!("{} · separated species", totals.level.label()),
            ),
            // Named as on the card, which gives a reaction between
            // complexes as from the optimized complex.
            None => {
                let mut line = format!(
                    "{} · {}",
                    ts::view::method_name(result),
                    results::solvent(result)
                );
                if let Some(reference) = self.xtb_ts_reference(result, Some(arrow)) {
                    line = format!("{line} · {reference}");
                }
                (energy, ts::view::reaction_gibbs_kcal(result), line)
            }
        };
        Some((shown, energy, gibbs, line))
    }

    fn xtb_path_endpoint_energy(&self, result: &Arc<CalcResult>) -> Option<f64> {
        let presentation = ts::view::presentation(result, self.xtb_ts_refinement_session(result));
        ts::view::path_endpoint_energy(result, &presentation)
    }

    /// The identity of the result an open dock shows, for noticing that it changed:
    /// closing the dock counts as a change.
    pub(in crate::app) fn xtb_dock_result(&self) -> Option<*const CalcResult> {
        self.tab
            .xtb
            .palette
            .open
            .then(|| self.xtb_shown_entry())
            .flatten()
            .map(|(_, stored)| Arc::as_ptr(&stored.result))
    }

    pub(super) fn xtb_shown(&self) -> Option<Shown<'_>> {
        self.xtb_result(self.xtb_shown_entry()?)
    }

    pub(super) fn xtb_shown_entry(&self) -> Option<(usize, &Stored)> {
        if self.xtb_palette_live_ts().is_some() || self.tab.xtb.palette.view == View::Reaction {
            return None;
        }
        let palette = &self.tab.xtb.palette;
        if palette.result.is_empty() {
            return palette.open.then(|| self.xtb_newest()).flatten();
        }
        let Some(entry) = self.xtb_palette_result() else {
            return self.xtb_newest();
        };
        // Reaction selection follows its own result through xtb_sync_reaction_palette.
        if self.xtb_selected_reaction().is_some() {
            return Some(entry);
        }
        let science = &self.tab.doc.science;
        let link = science.attachment(entry.1.attachment)?;
        if link
            .atoms
            .iter()
            .flatten()
            .any(|id| self.tab.selected.contains(id))
        {
            return Some(entry);
        }
        let Some(target) = self.xtb_target() else {
            return Some(entry);
        };
        let target: HashSet<_> = target.into_iter().collect();
        if link.atoms.iter().flatten().any(|id| target.contains(id)) {
            Some(entry)
        } else {
            self.xtb_newest_for(&target)
        }
    }

    /// Whether a stored result still describes the drawing, as the Path tab judges it:
    /// its molecule and, for a reaction path, its arrow and participants.
    pub(in crate::app::xtb) fn xtb_stored_current(&self, entry: (usize, &Stored)) -> bool {
        self.xtb_result(entry).is_some_and(|shown| !shown.stale)
    }

    pub(super) fn xtb_result<'a>(
        &'a self,
        (index, stored): (usize, &'a Stored),
    ) -> Option<Shown<'a>> {
        let doc = &self.tab.doc;
        let science = &doc.science;
        let link = science.attachment(stored.attachment)?;
        let ts = self
            .tab
            .xtb
            .ts_sessions
            .get(&stored.result)
            .map(|ts| ts.as_ref());
        // A scan is judged like a path: its arrow, reactants, product and map.
        let is_ts = ts::is_ts(&stored.result) || ts::wh::is_scan(&stored.result);
        let arrow = if is_ts {
            match ts::saved_search(&stored.result) {
                Some(search) => search
                    .arrow
                    .and_then(|arrow| ts::bound_arrow(doc, arrow, &link.atoms)),
                None => match ts {
                    Some(session) => ts::bound_arrow(doc, session.arrow, &link.atoms),
                    None => ts::unique_matching_plan(doc, &link.atoms).map(|(arrow, _)| arrow),
                },
            }
        } else {
            None
        };
        let freshness = {
            let mut checks = self.tab.xtb.palette.attachments.borrow_mut();
            let drawing = (self.tab.id, self.tab.file_epoch, self.tab.revision);
            if checks.drawing != Some(drawing) {
                checks.drawing = Some(drawing);
                checks.freshness.clear();
            }
            *checks.freshness.entry(link.id).or_insert_with(|| {
                #[cfg(test)]
                FRESHNESS_CHECKS.set(FRESHNESS_CHECKS.get() + 1);
                link.freshness(doc)
            })
        };
        Some(Shown {
            metrics: &self.tab.xtb.palette.metrics,
            index,
            stored,
            input: science.frame(&link.frame)?,
            frame: science.frame(&stored.result.frame)?,
            atoms: &link.atoms,
            stale: freshness == Freshness::Stale
                || is_ts && (arrow.is_none() || self.xtb_ts_search_stale(&stored.result)),
            arrow,
            info: self.tab.xtb.info(&stored.result),
            ts,
            ts_reference: self.xtb_ts_reference(&stored.result, arrow),
        })
    }

    /// Open the palette on this result, restoring a reaction's path preview.
    pub(in crate::app) fn xtb_show_result(&mut self, result: &Arc<CalcResult>) {
        self.xtb_follow_result(result);
        self.xtb_palette_opened();
        self.xtb_reveal_results_dock();
    }

    /// Show `result` on its `view` tab, unfolded.
    pub(in crate::app) fn xtb_open_view(&mut self, result: &Arc<CalcResult>, view: View) {
        self.xtb_end_preview();
        self.xtb_show_result(result);
        self.tab.xtb.palette.set_view(view);
        self.tab.xtb.palette.collapsed = false;
        if self.xtb.dock.inspector {
            let old_width = self.inspector_docked_width();
            self.inspector_open = true;
            self.inspector_tab = crate::app::InspectorTab::Predict;
            self.xtb.page = super::Page::Xtb;
            self.expect_inspector_width_change(old_width);
        }
    }

    /// The inspector shows a result tab: a figure placed from it takes the
    /// selection away to Properties. Its result and tab.
    pub(in crate::app) fn xtb_placing_from(&self) -> Option<(Weak<CalcResult>, View)> {
        let view = self.tab.xtb.palette.view;
        if !self.xtb.dock.inspector || !self.xtb_view_visible(view) {
            return None;
        }
        Some((Arc::downgrade(&self.xtb_shown()?.stored.result), view))
    }

    /// After a placed figure took the selection: Properties offers the way
    /// back while it stays selected.
    pub(in crate::app) fn xtb_placed_from(&mut self, from: Option<(Weak<CalcResult>, View)>) {
        let selected = &self.tab.selected;
        let placed = match self
            .tab
            .doc
            .groups
            .iter()
            .find(|g| same(&g.members, selected))
        {
            Some(group) => Placed::Group(group.id),
            None => Placed::Objects(selected.clone()),
        };
        self.tab.xtb.palette.placed_from = from
            .filter(|_| self.inspector_tab == crate::app::InspectorTab::Properties)
            .map(|(result, view)| (placed, result, view));
    }

    /// The result to go back to from the selected placed figure, while the
    /// drawing still holds it.
    pub(in crate::app) fn xtb_back_target(&self) -> Option<(Arc<CalcResult>, View)> {
        let (placed, result, view) = self.tab.xtb.palette.placed_from.as_ref()?;
        let selected = &self.tab.selected;
        let held = match placed {
            Placed::Group(id) => (self.tab.doc.groups.iter())
                .any(|group| group.id == *id && same(&group.members, selected)),
            Placed::Objects(ids) => ids == selected,
        };
        let result = result.upgrade()?;
        (held && (self.tab.doc.science.results.iter()).any(|s| Arc::ptr_eq(&s.result, &result)))
            .then_some((result, *view))
    }

    /// "← Back to results", atop the placed figure's Properties.
    pub(in crate::app) fn xtb_back_to_results(&self) -> Option<iced::Element<'_, Message>> {
        self.xtb_back_target()?;
        Some(
            crate::app::widgets::back_link("xtb-back-to-results", "Back to results")
                .on_press(Action::BackToResults.into())
                .into(),
        )
    }

    pub(in crate::app) fn xtb_reveal_results_dock(&mut self) {
        if self.xtb.dock.inspector && self.tabs.temporary_depth == 0 {
            let old_width = self.inspector_docked_width();
            self.xtb.page = super::Page::Xtb;
            self.inspector_open = true;
            self.inspector_tab = crate::app::InspectorTab::Predict;
            self.expect_inspector_width_change(old_width);
        }
    }

    pub(in crate::app::xtb) fn xtb_show_reaction_energy(&mut self, arrow: u64, level: Level) {
        self.xtb_end_preview();
        let palette = &mut self.tab.xtb.palette;
        palette.clear_result();
        palette.reaction_energy = Some((arrow, Some(level)));
        palette.set_view(View::Reaction);
        palette.open = true;
        palette.previous = false;
        palette.collapsed = false;
        self.xtb_palette_opened();
        self.xtb_reveal_results_dock();
    }

    /// Every change of the dock's shown result passes here, and so does its headline.
    fn xtb_follow_result(&mut self, result: &Arc<CalcResult>) {
        self.tab.xtb.editing_setup = None;
        self.xtb_follow_result_inner(result);
        self.xtb_path_headline(false);
    }

    fn xtb_follow_result_inner(&mut self, result: &Arc<CalcResult>) {
        self.xtb_restore_single_path(result);
        self.xtb_clear_palette_status(Some(StatusKind::Mode));
        let previous_energy = self.tab.xtb.palette.reaction_energy;
        let restore_step = self.tab.xtb.palette.show(result);
        if (ts::is_ts(result) || ts::wh::is_scan(result))
            && let Some(arrow) = self
                .xtb_palette_result()
                .and_then(|stored| self.xtb_result(stored))
                .and_then(|shown| shown.arrow)
        {
            let preferred = previous_energy
                .filter(|&(previous, _)| previous == arrow)
                .and_then(|(_, level)| level);
            let level = self.xtb_available_reaction_energy_level(arrow, preferred, None);
            self.tab.xtb.palette.reaction_energy = (level.is_some()
                || self.xtb_palette_path_energy(arrow).is_some())
            .then_some((arrow, level));
        }
        if restore_step && let Some(point) = self.xtb_current_step().map(|step| step.point) {
            let status = std::mem::take(&mut self.status);
            let error = self.error;
            let palette_status = self.tab.xtb.palette.status.take();
            self.xtb_preview_point(point);
            self.status = status;
            self.error = error;
            self.tab.xtb.palette.status = palette_status;
        }
    }

    pub(in crate::app) fn xtb_sync_reaction_palette(&mut self, selection_changed: bool) -> bool {
        // A shown result that left the drawing (Undo, delete) is no choice of the user's:
        // its replacement opens through the normal path, as for a new selection.
        let selection_changed = selection_changed
            || !self.tab.xtb.palette.result.is_empty() && self.xtb_palette_result().is_none();
        let palette = &self.tab.xtb.palette;
        let Some(arrow) = self.xtb_selected_reaction().filter(|&arrow| {
            palette.open
                && self
                    .xtb_live_ts()
                    .is_none_or(|live| live.request.arrow != arrow)
        }) else {
            return false;
        };
        let showing_ts = palette.is_showing_ts();
        let failed = self
            .xtb_palette_failure(Some(arrow))
            .is_some_and(|failed| failed.ts().is_some());
        if !selection_changed
            && !failed
            && (!showing_ts
                || self
                    .xtb_palette_result()
                    .and_then(|(_, stored)| ts::saved_search(&stored.result)?.arrow)
                    .is_some_and(|shown| {
                        !reshiki::reactions::Previews::new(&self.tab.doc).same_step(shown, arrow)
                    }))
        {
            return false;
        }
        if !selection_changed
            && let ts::card::ArrowResult::Found(result) = self.xtb_ts_card_result(arrow)
            && self
                .xtb_ts_linked_pair(result)
                .is_some_and(|pair| pair.into_iter().any(|saved| palette.follows(saved)))
        {
            return false;
        }
        // Without a new selection, the scan or search of this arrow the user chose stays.
        if !selection_changed
            && self.xtb_shown().is_some_and(|shown| {
                shown.arrow == Some(arrow)
                    && (ts::is_ts(&shown.stored.result) || ts::wh::is_scan(&shown.stored.result))
            })
        {
            return false;
        }
        if let Some(result) = self.xtb_arrow_result(arrow) {
            if palette.follows(&result) {
                return false;
            }
            self.xtb_follow_result(&result);
        } else if showing_ts || failed {
            if palette.result.is_empty() {
                return false;
            }
            self.tab.xtb.palette.clear_result();
            self.xtb_path_headline(false);
        } else {
            return false;
        }
        self.xtb_vibrations_leave();
        true
    }

    pub(in crate::app::xtb) fn xtb_palette_failure(
        &self,
        arrow: Option<u64>,
    ) -> Option<&super::Failed> {
        let Some(super::Outcome::Failed(failed)) = &self.tab.xtb.outcome else {
            return None;
        };
        match failed.ts() {
            Some(ts) => (arrow == Some(ts.arrow)).then_some(failed),
            None if arrow.is_some()
                && failed.request.as_ref().and_then(|request| request.reaction) == arrow =>
            {
                Some(failed)
            }
            None => self.xtb_failed(),
        }
    }

    fn xtb_palette_arrow(&self, shown: Option<&Shown<'_>>) -> Option<u64> {
        // Follow the displayed reaction, then the selection, then a failed
        // first search whose reaction has no result on display.
        shown
            .and_then(|shown| shown.arrow)
            .or_else(|| self.xtb_selected_reaction())
            .or_else(|| match (shown, &self.tab.xtb.outcome) {
                (None, Some(super::Outcome::Failed(failed))) => failed.ts().map(|ts| ts.arrow),
                _ => None,
            })
    }

    pub(super) fn xtb_palette_has_failure(&self) -> bool {
        let shown = self.xtb_shown();
        self.xtb_palette_failure(self.xtb_palette_arrow(shown.as_ref()))
            .is_some()
    }

    fn xtb_reopen_reaction_energy_level(&self, arrow: u64) -> Option<Level> {
        let palette = &self.tab.xtb.palette;
        let known = palette
            .reaction_energy
            .filter(|&(reaction, _)| reaction == arrow);
        if palette.open && known.is_some()
            || known.is_none() && self.xtb_arrow_result(arrow).is_some()
        {
            return None;
        }
        // A search can finish without taking over the dock. Use the card's
        // path before restoring standalone totals from the closed dock.
        let newer_ts = match self.xtb_ts_card_display_result(arrow) {
            ts::card::ArrowResult::Found(result)
                if self.xtb_path_endpoint_energy(result).is_some() =>
            {
                Some(result)
            }
            _ => None,
        };
        let preferred = known.and_then(|(_, level)| level);
        self.xtb_available_reaction_energy_level(arrow, preferred, newer_ts)
    }

    /// Whether Show results would show something new: the card's molecule
    /// has a newer result than the one on display, or the palette is closed
    /// on results.
    pub(super) fn xtb_can_show(&self) -> bool {
        let open = self.tab.xtb.palette.open;
        if self
            .xtb_live_ts()
            .is_some_and(|live| self.xtb_selected_reaction() == Some(live.request.arrow))
        {
            return !open || self.xtb_palette_live_ts().is_none();
        }
        let reaction = self.xtb_selected_reaction();
        if self.xtb_palette_failure(reaction).is_some() {
            return !open;
        }
        if open
            && self
                .tab
                .xtb
                .palette
                .reaction_energy
                .is_some_and(|(arrow, _)| Some(arrow) == reaction)
        {
            return false;
        }
        if reaction
            .and_then(|arrow| self.xtb_reopen_reaction_energy_level(arrow))
            .is_some()
        {
            return true;
        }
        let shown = self.xtb_shown_entry().map(|(index, _)| index);
        match self.xtb_newest() {
            Some((newest, _)) => !open || shown != Some(newest),
            None => reaction.is_none() && !open && shown.is_some(),
        }
    }

    /// The newest result stored for the card's molecule; cheap enough for
    /// every frame (no freshness or frame hashing).
    fn xtb_newest(&self) -> Option<(usize, &Stored)> {
        if let Some(arrow) = self.xtb_selected_reaction() {
            let wanted = self.xtb_arrow_result(arrow)?;
            return self
                .tab
                .doc
                .science
                .results
                .iter()
                .enumerate()
                .rfind(|(_, stored)| Arc::ptr_eq(&stored.result, &wanted));
        }
        self.xtb_newest_for(&self.xtb_target()?.into_iter().collect())
    }

    /// The shown result's headline: a scan's verdict in its shown configuration, a
    /// search's barrier line. None for any other result.
    fn xtb_headline_of(&self, result: &Arc<CalcResult>) -> Option<String> {
        if ts::wh::is_scan(result) {
            self.xtb_scan_status(result)
        } else if ts::is_ts(result) {
            let presentation =
                ts::view::presentation(result, self.xtb_ts_refinement_session(result));
            let line = presentation.status_line(self.appearance.energy_unit);
            // A search without a barrier keeps the separated-species
            // reaction energy beside its outcome, omitting its method only
            // when it matches the search's own method.
            let energy = match self.tab.xtb.palette.reaction_energy {
                Some((arrow, _)) if !presentation.reliable() => {
                    self.xtb_energy_status_beside(arrow, Some(&presentation.method))
                }
                _ => None,
            };
            Some(match energy {
                Some(energy) => format!("{line} · {energy}"),
                None => line,
            })
        } else {
            None
        }
    }

    /// The status line's path headline, tagged so only it is ever replaced: it follows
    /// the result an open dock shows, or clears when the dock closes or shows none. Any other status (an
    /// error, job progress, a save) stays, unless `claim`, an explicit action on the
    /// shown path such as the switch, Light or a finished scan.
    pub(in crate::app) fn xtb_path_headline(&mut self, claim: bool) {
        let wanted = self
            .tab
            .xtb
            .palette
            .open
            .then(|| self.xtb_shown())
            .flatten()
            .and_then(|shown| self.xtb_headline_of(&shown.stored.result));
        let palette = &mut self.tab.xtb.palette;
        let ours = !self.error && palette.headline.as_deref() == Some(self.status.as_str());
        if !(claim || ours) {
            return;
        }
        match wanted {
            Some(text) => {
                self.status.clone_from(&text);
                self.error = false;
                palette.headline = Some(text);
            }
            None if ours => {
                self.status.clear();
                palette.headline = None;
            }
            None => {}
        }
    }

    /// What an arrow opens on: of its searches and scans, the newest current one;
    /// an outdated result wins only when none is current. A search shows through
    /// the card's preferred source within its refinement pair.
    pub(in crate::app::xtb) fn xtb_arrow_result(&self, arrow: u64) -> Option<Arc<CalcResult>> {
        let chosen = self.xtb_arrow_pick(arrow, PathKind::Any)?;
        Some(if ts::is_ts(&chosen) {
            self.xtb_ts_preferred(&chosen)
        } else {
            chosen
        })
    }

    /// The newest current result of this kind on the arrow, else the newest outdated
    /// one. Results belong to an arrow as the results palette judges them. Cached
    /// for one drawing revision: freshness reads both endpoints.
    pub(in crate::app::xtb) fn xtb_arrow_pick(
        &self,
        arrow: u64,
        kind: PathKind,
    ) -> Option<Arc<CalcResult>> {
        let results = &self.tab.doc.science.results;
        let key = (
            self.tab.file_epoch,
            self.tab.revision,
            results.len(),
            arrow,
            kind,
        );
        let mut cache = self.tab.xtb.palette.picks.borrow_mut();
        cache.retain(|(k, _)| k.0 == key.0 && k.1 == key.1 && k.2 == key.2);
        let index = match cache.iter().find(|(k, _)| *k == key) {
            Some(&(_, index)) => index,
            None => {
                let index = results
                    .iter()
                    .enumerate()
                    .filter(|(_, stored)| kind.admits(&stored.result))
                    .filter_map(|entry| {
                        let shown = self.xtb_result(entry)?;
                        (shown.arrow == Some(arrow)).then_some((entry.0, !shown.stale))
                    })
                    .max_by_key(|&(index, current)| (current, index))
                    .map(|(index, _)| index);
                cache.push((key, index));
                index
            }
        };
        Some(Arc::clone(&results.get(index?)?.result))
    }

    fn xtb_newest_for(&self, target: &HashSet<u64>) -> Option<(usize, &Stored)> {
        self.tab
            .doc
            .science
            .results
            .iter()
            .enumerate()
            .rev()
            .find(|(_, stored)| self.xtb_result_belongs(stored, target))
    }

    fn xtb_result_belongs(&self, stored: &Stored, target: &HashSet<u64>) -> bool {
        self.tab
            .doc
            .science
            .attachment(stored.attachment)
            .is_some_and(|link| link.atoms.iter().flatten().any(|id| target.contains(id)))
    }

    /// Whether the card can repeat this molecule's newest calculation.
    pub(in crate::app) fn xtb_can_recalculate_molecule(&self) -> bool {
        super::can_calculate()
            && self
                .xtb_newest()
                .and_then(|entry| self.xtb_result(entry))
                .is_some_and(|shown| shown.repeatable())
    }

    pub(super) fn xtb_palette_body_visible(&self) -> bool {
        self.tab.xtb.palette.open
            && if self.xtb.dock.inspector {
                self.inspector_open
                    && self.inspector_tab == crate::app::InspectorTab::Predict
                    && self.xtb.page == super::Page::Xtb
            } else {
                !self.tab.xtb.palette.collapsed
            }
    }

    /// Whether the visible palette shows a stale result it can run again.
    pub(in crate::app) fn xtb_palette_can_repeat_stale(&self, atoms: &[u64]) -> bool {
        self.xtb_palette_body_visible()
            && self.tab.xtb.run.is_none()
            && self.xtb_failed().is_none()
            && self.xtb_shown().is_some_and(|shown| {
                shown.stale
                    && shown.atoms.iter().flatten().any(|id| atoms.contains(id))
                    && shown.repeatable()
            })
    }

    /// The palette is showing a result.
    pub(super) fn xtb_palette_visible(&self) -> bool {
        self.tab.xtb.palette.open
            && (self.xtb_scheme_palette_visible()
                || self.xtb_palette_live_ts().is_some()
                || self.tab.xtb.palette.view == View::Reaction
                    && self.tab.xtb.palette.reaction_energy.is_some()
                || self.xtb_shown_entry().is_some())
    }

    /// The step preview, while the document has not changed since.
    pub(super) fn xtb_step_preview(&self) -> Option<&Document> {
        self.xtb_current_step()?.preview.as_deref()
    }

    /// The selected step, while it is current.
    pub(super) fn xtb_step(&self) -> Option<usize> {
        match self.xtb_current_step()?.point {
            PreviewPoint::Step(index) => Some(index),
            PreviewPoint::ReachedEndpoint => None,
        }
    }

    pub(super) fn xtb_reached_endpoint_selected(&self) -> bool {
        self.xtb_current_step()
            .is_some_and(|step| step.point == PreviewPoint::ReachedEndpoint)
    }

    fn xtb_current_step(&self) -> Option<&Step> {
        let step = self.tab.xtb.palette.step.as_ref()?;
        if step.revision != (self.tab.file_epoch, self.tab.revision) || self.xtb_failed().is_some()
        {
            return None;
        }
        let (_, shown) = self.xtb_shown_entry()?;
        (step.attachment == shown.attachment && is(&step.result, &shown.result)).then_some(step)
    }

    /// Esc ends a step preview first.
    pub(in crate::app) fn xtb_end_preview(&mut self) -> bool {
        let playing = self.tab.xtb.palette.irc_playback.take().is_some();
        let previewing = playing || self.xtb_current_step().is_some();
        self.tab.xtb.palette.step = None;
        self.tab.xtb.palette.confirm.clear();
        // The overlay belongs to the preview that drew it.
        self.tab.xtb.palette.ensemble.overlay = false;
        previewing
    }

    /// The step whose geometry the 3D model shows, if any: the last one
    /// unless another step was used.
    pub(super) fn xtb_model_step(&self, shown: &Shown<'_>) -> Option<usize> {
        let result = &shown.stored.result;
        let count = results::energies(result).len();
        let atom = shown.atoms.iter().flatten().next()?;
        let model = self
            .tab
            .doc
            .models
            .iter()
            .find(|m| m.linked_atoms.contains(atom))?;
        let now = model.frame_positions();
        if now.is_empty() {
            return None;
        }
        let at = |xyz: &[f64]| {
            xyz.len() == now.len() * 3
                && xyz
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .zip(&now)
                    .all(|(p, q)| p.map(|x| x as f32) == *q)
        };
        let path = result
            .trajectory
            .as_ref()
            .map_or(&[][..], |path| path.positions_angstrom.as_slice());
        if path.len() == count * now.len() * 3 {
            return path.chunks_exact(now.len() * 3).rposition(at);
        }
        [(count.checked_sub(1)?, shown.frame), (0, shown.input)]
            .into_iter()
            .find(|(_, frame)| at(frame.positions_angstrom.as_flattened()))
            .map(|(step, _)| step)
    }

    /// "Saved in file" and the data Keep full adds for the shown result,
    /// measured again when the calculation data or pins change.
    fn xtb_sizes(&self, shown: &Shown<'_>) -> (usize, usize) {
        let doc = &self.tab.doc;
        let science = &doc.science;
        let pins = doc.orbital_pins();
        let same = |sizes: &Sizes| {
            sizes.attachments == science.attachments
                && sizes.pins == pins
                && sizes.results.len() == science.results.len()
                && sizes
                    .results
                    .iter()
                    .zip(&science.results)
                    .all(|((weak, keep), s)| is(weak, &s.result) && *keep == s.keep_full)
        };
        let mut cache = self.tab.xtb.palette.sizes.borrow_mut();
        let sizes = match cache.take() {
            Some(sizes) if same(&sizes) => cache.insert(sizes),
            _ => cache.insert(Sizes {
                results: science
                    .results
                    .iter()
                    .map(|s| (Arc::downgrade(&s.result), s.keep_full))
                    .collect(),
                attachments: science.attachments.clone(),
                bytes: vec![None; science.results.len()],
                pins,
            }),
        };
        let Some(row) = sizes.bytes.get_mut(shown.index) else {
            return (0, 0);
        };
        *row.get_or_insert_with(|| {
            science
                .saved_result_size(shown.index, &sizes.pins)
                .unwrap_or_default()
        })
    }

    /// The on-screen charges and energy for the current result.
    pub(in crate::app) fn xtb_label(&self) -> Option<crate::canvas::ResultLabel> {
        if !self.tab.xtb.palette.labels || !self.tab.xtb.palette.open || self.xtb_failed().is_some()
        {
            return None;
        }
        let shown = self.xtb_shown().filter(|shown| !shown.stale)?;
        let text = shown
            .stored
            .result
            .energy_hartree
            .map_or_else(String::new, |energy| {
                format!("E {} Eh", state::signed(energy, 6))
            });
        // Partial charges beside the drawn atoms (implicit hydrogens have none).
        let atom_labels = shown.charge_labels(&self.tab.doc, 3);
        (!text.is_empty() || !atom_labels.is_empty()).then(|| crate::canvas::ResultLabel {
            atoms: shown.atoms.iter().flatten().copied().collect(),
            text,
            atom_labels,
        })
    }

    fn xtb_place_charges(&mut self) {
        let Some(shown) = self.xtb_shown().filter(|shown| !shown.stale) else {
            return;
        };
        let Some(charges) = shown.stored.result.charges.first() else {
            return;
        };
        let scheme = match &charges.scheme {
            ChargeScheme::Mulliken => "Mulliken",
            ChargeScheme::Eeq => "EEQ",
            ChargeScheme::Cm5 => "CM5",
            ChargeScheme::Hirshfeld => "Hirshfeld",
            ChargeScheme::Loewdin => "Löwdin",
            ChargeScheme::Other(name) => name,
        };
        let (labels, kept) = placed_charge_labels(&self.tab.doc, shown.atoms, charges);
        let n = labels.len();
        let mut status = format!(
            "Placed {n} {scheme} charges as atom labels · {} undoes",
            undo_key()
        );
        if kept > 0 {
            status.push_str(&if kept == 1 {
                " · 1 atom kept its own label".to_owned()
            } else {
                format!(" · {kept} atoms kept their own labels")
            });
        }
        let before = self.tab.doc.clone();
        for (id, label) in labels {
            if let Some(atom) = self.tab.doc.atom_mut(id) {
                atom.display.number = Some(label);
            }
        }
        let revision = self.tab.revision;
        self.changed(before);
        if self.tab.revision != revision {
            self.tab.history.set_last_operation("Place charges");
        }
        self.status = status;
        self.error = false;
    }

    pub(super) fn xtb_palette(&mut self, action: Action) -> Task<Message> {
        if !matches!(action, Action::HoverBond(..)) {
            self.tab.xtb.palette.hovered_bond = None;
        }
        if !matches!(action, Action::Details(_) | Action::HoverBond(..)) {
            self.tab.xtb.palette.details = None;
        }
        match action {
            Action::HoverBond(bond, entered) => self.xtb_hover_result_bond(bond, entered),
            Action::Show
                if self.xtb_live_ts().is_some_and(|live| {
                    self.xtb_selected_reaction() == Some(live.request.arrow)
                }) =>
            {
                if let Some(arrow) = self.xtb_selected_reaction() {
                    self.xtb_show_live_path(arrow);
                }
            }
            Action::View(_) if self.xtb_palette_live_ts().is_some() => {}
            Action::View(View::Reaction) => {
                if self.tab.xtb.palette.reaction_energy.is_some() {
                    self.xtb_end_preview();
                    self.tab.xtb.palette.view = View::Reaction;
                    self.tab.xtb.palette.collapsed = false;
                }
            }
            Action::ReactionSpecies(arrow, index) => {
                if let Some((reaction, Some(level))) = self.tab.xtb.palette.reaction_energy
                    && reaction == arrow
                    && let Some(result) = self.xtb_reaction_species_result(arrow, level, index)
                {
                    self.xtb_show_result(&result);
                    self.tab.xtb.palette.reaction_energy = Some((arrow, Some(level)));
                    self.tab.xtb.palette.collapsed = false;
                }
            }
            Action::Show if self.xtb_scheme_result_selected() => {
                self.tab.xtb.palette.open = true;
                self.tab.xtb.palette.collapsed = false;
                self.tab.xtb.palette.view = View::Path;
            }
            Action::Path(result) => {
                if self
                    .tab
                    .doc
                    .science
                    .results
                    .iter()
                    .any(|s| Arc::ptr_eq(&s.result, &result))
                {
                    self.xtb_show_result(&result);
                    self.tab.xtb.palette.view = View::Path;
                    self.tab.xtb.palette.collapsed = false;
                    self.xtb_path_headline(true);
                }
            }
            Action::Show => {
                self.tab.xtb.palette.previous = false;
                let reaction = self.xtb_selected_reaction();
                if self.xtb_palette_failure(reaction).is_some() {
                    self.tab.xtb.palette.open = true;
                    self.tab.xtb.palette.collapsed = false;
                    if self.tab.xtb.palette.view == View::Reaction {
                        self.tab.xtb.palette.view = View::Summary;
                    }
                    self.xtb_reveal_results_dock();
                    return Task::none();
                } else if let Some(arrow) = reaction
                    && let Some(level) = self.xtb_reopen_reaction_energy_level(arrow)
                {
                    self.xtb_show_reaction_energy(arrow, level);
                    return Task::none();
                }
                let result = self
                    .xtb_newest()
                    .or_else(|| reaction.is_none().then(|| self.xtb_shown_entry()).flatten())
                    .map(|(_, stored)| Arc::clone(&stored.result));
                if let Some(result) = result {
                    self.xtb_show_result(&result);
                }
            }
            Action::Close => {
                self.tab.xtb.palette.open = false;
                // Its boxes' frames and pixels go; reopening builds them.
                self.tab.xtb.palette.irc_viewer.leave();
                self.xtb_clear_palette_status(None);
                self.xtb_end_preview();
                return super::super::focus_drawing();
            }
            Action::Collapse => {
                self.tab.xtb.palette.collapsed = !self.tab.xtb.palette.collapsed;
                self.tab.xtb.palette.irc_playback = None;
            }
            Action::Previous => self.tab.xtb.palette.previous = !self.tab.xtb.palette.previous,
            Action::Dock => {
                self.xtb.dock.inspector = !self.xtb.dock.inspector;
                if self.xtb.dock.inspector {
                    self.xtb_reveal_results_dock();
                } else {
                    if self.compact_inspector()
                        && self.inspector_tab == crate::app::InspectorTab::Predict
                    {
                        self.inspector_open = false;
                    }
                    self.xtb_palette_opened();
                }
            }
            Action::View(view) => {
                if let Some((_, shown)) = self.xtb_shown_entry()
                    && !self.tab.xtb.palette.follows(&shown.result)
                {
                    let result = Arc::clone(&shown.result);
                    self.xtb_follow_result(&result);
                }
                if view != View::Vibrations {
                    self.xtb_clear_palette_status(Some(StatusKind::Mode));
                }
                self.tab.xtb.palette.set_view(view);
                if view != View::Path {
                    self.tab.xtb.palette.irc_playback = None;
                }
                if !matches!(view, View::Steps | View::Conformers | View::Path) {
                    self.xtb_end_preview();
                }
            }
            Action::Step(index) => self.xtb_preview_step(index),
            Action::StepBack => {
                // A Path point on a saved TS shows no geometry to leave.
                let showing_ts = self.tab.xtb.palette.is_showing_ts();
                if self.xtb_end_preview() && !showing_ts {
                    self.status = "Showing the 3D model".into();
                    self.error = false;
                }
            }
            Action::UseStep => self.xtb_use_step(false),
            Action::UseStepAnyway => self.xtb_use_step(true),
            Action::KeepModel => {
                self.xtb_end_preview();
                self.xtb_set_result_status("Step geometry not used", false);
            }
            Action::CopyMethods | Action::CopyTable | Action::Export | Action::CopyLog => {
                if self.xtb_failed().is_some() {
                    return Task::none();
                }
                let Some(shown) = self.xtb_shown() else {
                    return Task::none();
                };
                if matches!(action, Action::CopyMethods) {
                    let text = results::methods_text(&shown.stored.result, shown.frame);
                    self.xtb_set_palette_status(
                        StatusKind::Palette,
                        "Copied the methods text (BibTeX keys from ReShiki's xtb.bib)",
                        false,
                    );
                    return iced::clipboard::write(text);
                }
                let method = shown.method();
                let kind_label = match &shown.stored.result.settings {
                    reshiki::qcdata::Settings::Xtb(s)
                        if s.method == reshiki::qcdata::XtbMethod::Mlip =>
                    {
                        "ML potential"
                    }
                    _ => "xTB",
                };
                if matches!(action, Action::CopyLog) {
                    let log = results::log_with_ts(
                        &shown.stored.result,
                        shown.metrics().warning.clone(),
                        shown.frame,
                        shown.info,
                        &method,
                        shown.ts,
                        self.appearance.energy_unit,
                    );
                    self.xtb_set_palette_status(
                        StatusKind::Palette,
                        format!("Copied the {kind_label} log"),
                        false,
                    );
                    return iced::clipboard::write(log);
                }
                let unit = ts::is_ts(&shown.stored.result).then_some(self.appearance.energy_unit);
                let rows = shown.rows(unit);
                let table = results::tsv(&method, &rows);
                if matches!(action, Action::CopyTable) {
                    self.xtb_set_palette_status(
                        StatusKind::Palette,
                        format!("Copied {} rows of {kind_label} results", rows.len()),
                        false,
                    );
                    return iced::clipboard::write(table);
                }
                let stem = std::path::Path::new(&self.document_name())
                    .file_stem()
                    .map(|stem| format!("{} {kind_label} results", stem.to_string_lossy()));
                return self.export_ready(
                    crate::app::figure_export::Prepared::new(
                        table.into_bytes(),
                        "tsv",
                        stem,
                        vec![],
                        crate::app::figure_export::Kind::Xtb,
                    ),
                    cfg!(target_arch = "wasm32"),
                );
            }
            Action::Exported(result) => {
                let details = match &result {
                    Ok(Some(saved)) => saved.details.clone(),
                    _ => vec![],
                };
                self.xtb_palette_exported(result.map(|saved| saved.map(|s| s.path)), &details, None)
            }
            Action::IrcExported(result) => {
                self.xtb_palette_exported(result.map(|saved| saved.map(|s| s.path)), &[], None);
                return crate::app::focus_drawing();
            }
            Action::IrExported(result) => {
                self.xtb_palette_exported(result, &[], Some("IR spectrum"))
            }
            Action::UvExported(result) => {
                // A capped picture's note travels with the export's details.
                let details = match &result {
                    Ok(Some(saved)) => saved.details.clone(),
                    _ => vec![],
                };
                self.xtb_palette_exported(
                    result.map(|saved| saved.map(|s| s.path)),
                    &details,
                    Some("UV-Vis spectrum"),
                )
            }
            Action::Labels(on) => self.tab.xtb.palette.labels = on,
            Action::PlaceCharges => {
                if self.xtb_failed().is_none() {
                    self.xtb_place_charges();
                }
            }
            Action::Recalculate => return self.xtb_recalculate(),
            Action::RecalculateMolecule => {
                let result = self
                    .xtb_newest()
                    .map(|(_, stored)| Arc::clone(&stored.result));
                if let Some(result) = result {
                    self.xtb_show_result(&result);
                    self.tab.xtb.palette.collapsed = false;
                    return self.xtb_recalculate();
                }
            }
            Action::Details(open) => self.tab.xtb.palette.details = open,
            Action::EspControls(open) => self.tab.xtb.palette.esp_folded = !open,
            Action::TabsPage(first) => self.tab.xtb.palette.tabs = Some(first),
            Action::BackToResults => {
                if let Some((result, view)) = self.xtb_back_target() {
                    self.xtb_open_view(&result, view);
                }
            }
            Action::KeepFull(keep) => {
                let Some(index) = self.xtb_shown().map(|shown| shown.index) else {
                    return Task::none();
                };
                let mut doc = self.tab.doc.clone();
                if science::set_keep_full(&mut doc, index, keep) {
                    let before = std::mem::replace(&mut self.tab.doc, doc);
                    self.changed(before);
                    let text = if keep {
                        "Full results will be saved in this file"
                    } else {
                        "Only the light results will be saved in this file"
                    };
                    self.xtb_set_palette_status(StatusKind::Palette, text, false);
                }
            }
            Action::SaveNamed(name) => return self.save_drawing_named(name),
            Action::SaveLighterCopy(destination, name) => {
                use crate::app::files;
                let mut copy = self.tab.xtb.orbitals.save_snapshot(self.tab.doc.clone());
                let view = reshiki::document::View {
                    center: self.tab.camera.center,
                    zoom: self.tab.camera.zoom,
                };
                #[cfg(not(target_arch = "wasm32"))]
                let open = self.open_file_paths();
                #[cfg(not(any(target_arch = "wasm32", feature = "desktop-lite")))]
                let github_root = self.github.root.clone();
                return Task::perform(
                    async move {
                        let path = if let Some(path) = destination {
                            path
                        } else {
                            let Some(path) = files::save_path(
                                "Save lighter copy",
                                &name,
                                reshiki::compatibility::NATIVE_EXTENSION,
                            )
                            .await
                            else {
                                return Action::LighterCopySaved(Ok(None));
                            };
                            path
                        };
                        if !path
                            .extension()
                            .and_then(|suffix| suffix.to_str())
                            .is_some_and(reshiki::compatibility::is_native_extension)
                        {
                            return Action::LighterCopySaved(Err(
                                "Choose a ReShiki drawing file name (.rsk).".into(),
                            ));
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some((owner, _)) = open
                            .into_iter()
                            .find(|(_, other)| crate::session::same_file(other, &path))
                        {
                            return Action::LighterCopyConflict(owner);
                        }
                        // Only change the snapshot's storage policy. The native
                        // file writer applies it while preserving rows used by figures.
                        for stored in &mut copy.science.results {
                            if stored.can_make_lighter() {
                                stored.keep_full = false;
                            }
                        }
                        #[cfg(target_arch = "wasm32")]
                        let result = {
                            let cancel = reshiki::browser_worker::Cancel::default();
                            reshiki::browser_render::native::save(&copy, Some(view), &cancel)
                                .await
                                .and_then(|bytes| files::write(&path, &bytes))
                                .map(|()| Some(path))
                        };
                        #[cfg(not(target_arch = "wasm32"))]
                        let result = reshiki::task::spawn_blocking(move || {
                            #[cfg(any(windows, target_os = "linux"))]
                            let _target_owner = crate::desktop::write_target(&path)?;
                            #[cfg(not(feature = "desktop-lite"))]
                            let github = github_root.as_deref().is_some_and(|root| {
                                reshiki::github::workcopy::locate(root, &path).is_some()
                            });
                            #[cfg(feature = "desktop-lite")]
                            let github = false;
                            files::write(
                                &path,
                                &copy.file_json_with_view((!github).then_some(view))?,
                            )?;
                            Ok(Some(path))
                        })
                        .await
                        .unwrap_or_else(|error| Err(error.to_string()));
                        Action::LighterCopySaved(result)
                    },
                    Message::from,
                );
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::LighterCopyConflict(owner) => {
                self.status = "Choose a different file for the lighter copy".into();
                self.error = true;
                if owner != self.tab.id {
                    self.save_conflict(owner);
                }
            }
            Action::LighterCopySaved(result) => match result {
                Ok(Some(path)) => {
                    let action = if cfg!(target_arch = "wasm32") {
                        "Started downloading lighter copy"
                    } else {
                        "Saved lighter copy"
                    };
                    self.status = format!(
                        "{action} · {}\nThe original stays open and unchanged.",
                        path.display()
                    );
                    self.error = false;
                }
                Err(error) => {
                    self.status = format!("Could not save a lighter copy\n{error}");
                    self.error = true;
                }
                Ok(None) => {}
            },
        }
        Task::none()
    }

    pub(super) fn xtb_preview_step(&mut self, index: usize) {
        self.xtb_preview_point(PreviewPoint::Step(index));
    }

    pub(super) fn xtb_preview_reached_endpoint(&mut self) {
        self.xtb_preview_point(PreviewPoint::ReachedEndpoint);
    }

    fn xtb_preview_point(&mut self, point: PreviewPoint) {
        self.tab.xtb.palette.irc_playback = None;
        let Some(shown) = self.xtb_shown() else {
            return;
        };
        let result = &shown.stored.result;
        let path = ts::is_ts(result);
        let previewable = !shown.stale && !self.xtb_running();
        if !previewable && !path {
            return;
        }
        let count = if path {
            ts::path_energies(result)
        } else {
            results::energies(result)
        }
        .len();
        let (index, positions) = match point {
            PreviewPoint::Step(index) if index < count => (
                index,
                previewable.then(|| shown.step_positions(index)).flatten(),
            ),
            PreviewPoint::ReachedEndpoint if path && previewable => {
                let Some(search) = ts::saved_search(result)
                    .filter(|search| !search.reached_positions_angstrom.is_empty())
                else {
                    return;
                };
                (0, Some(search.reached_positions_angstrom.clone()))
            }
            _ => return,
        };
        let table = super::conformers::is_search(result).then(|| self.xtb_conformer_table(&shown));
        let (rank, displayed_count) = table
            .as_ref()
            .and_then(|table| Some((table.rank(index)?, table.rows.len())))
            .unwrap_or((index, count));
        let mut failure = None;
        let preview = positions.and_then(|positions| {
            let mut doc = self.tab.doc.clone();
            let frame = Frame {
                positions_angstrom: positions,
                ..(**shown.frame).clone()
            };
            let moved = if path {
                if point == PreviewPoint::ReachedEndpoint {
                    ts::preview_endpoint_image(&mut doc, shown.atoms, shown.input, &frame)
                } else {
                    ts::preview_image(&mut doc, shown.atoms, shown.input, &frame)
                }
            } else {
                science::move_model(&mut doc, shown.atoms, &frame)
            };
            if let Err(error) = moved {
                failure = Some(error.to_string());
                return None;
            }
            let atom = shown.atoms.iter().flatten().next()?;
            if let Some((index, model)) = doc
                .models
                .iter()
                .enumerate()
                .find(|(_, m)| m.linked_atoms.contains(atom))
            {
                if let Some(arrow) = shown.arrow {
                    ts::show_path_model(&self.tab.doc, &mut doc, index, arrow);
                } else if model.display == reshiki::models3d::Display::TwoD {
                    reshiki::models3d::set_display(
                        &mut doc,
                        index,
                        reshiki::models3d::Display::Both,
                    );
                }
            }
            if self.tab.xtb.palette.ensemble.overlay
                && let Some(table) = &table
            {
                super::conformers::overlay(&mut doc, &shown, index, &table.rows);
            }
            Some(doc)
        });
        drop(table);
        let reached = point == PreviewPoint::ReachedEndpoint;
        let name = if reached {
            "Reached endpoint".into()
        } else if path {
            "Path point".into()
        } else {
            super::conformers::step_name(result, rank)
        };
        let attachment = shown.stored.attachment;
        let result_id = Arc::downgrade(result);
        let text = if let Some(error) = failure {
            format!("{name} cannot be shown: {error}")
        } else if preview.is_some() {
            if reached {
                "Previewing the reached endpoint · Esc returns".into()
            } else if path {
                "Previewing the reaction path · Esc returns".into()
            } else {
                super::conformers::previewing(
                    result,
                    rank,
                    displayed_count,
                    self.tab.xtb.palette.ensemble.overlay,
                )
            }
        } else if path {
            "Selected a point on the reaction path".into()
        } else {
            format!("{name} is not saved in this file")
        };
        self.xtb_set_result_status(text, false);
        self.tab.xtb.palette.confirm.clear();
        self.tab.xtb.palette.step = Some(Step {
            point,
            attachment,
            result: result_id,
            revision: (self.tab.file_epoch, self.tab.revision),
            preview: preview.map(Box::new),
        });
    }

    /// Move the 3D model to the previewed step as one Undo step, after the
    /// same stereo check as an optimization unless `forced`.
    fn xtb_use_step(&mut self, forced: bool) {
        let Some(index) = self.xtb_step() else {
            return;
        };
        if self.tab.drawing_edit_active() || self.xtb_running() {
            self.xtb_set_result_status("Finish the current operation, then use the step", false);
            return;
        }
        let Some(shown) = self
            .xtb_shown()
            .filter(|shown| !shown.stale && !ts::is_ts(&shown.stored.result))
        else {
            return;
        };
        let Some(positions) = shown.step_positions(index) else {
            return;
        };
        let rank = if super::conformers::is_search(&shown.stored.result) {
            self.xtb_conformer_table(&shown)
                .rank(index)
                .unwrap_or(index)
        } else {
            index
        };
        let atoms = shown.atoms.to_vec();
        // Step 0 of an optimization is its input: the level of the newest
        // other optimization of these same atoms that produced those
        // coordinates, if any.
        let science = &self.tab.doc.science;
        let settings = if index > 0 || super::conformers::is_search(&shown.stored.result) {
            Some(shown.stored.result.settings.clone())
        } else {
            science
                .results
                .iter()
                .rev()
                .find(|stored| {
                    stored.result.task == reshiki::qcdata::Task::Optimize
                        && !Arc::ptr_eq(&stored.result, &shown.stored.result)
                        && science
                            .attachment(stored.attachment)
                            .is_some_and(|link| link.atoms == atoms)
                        && science.frame(&stored.result.frame).is_some_and(|end| {
                            end.positions_angstrom.len() == positions.len()
                                && end.positions_angstrom.iter().zip(&positions).all(|(a, b)| {
                                    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
                                })
                        })
                })
                .map(|stored| stored.result.settings.clone())
        };
        let frame = Frame {
            positions_angstrom: positions,
            ..(**shown.frame).clone()
        };
        if !forced {
            let reasons = match science::stereo_changes(&self.tab.doc, &atoms, &frame) {
                Ok(changes) => changes
                    .iter()
                    .map(|change| {
                        state::describe(change, |id| self.xtb_atom_name(&atoms, id)).replacen(
                            "Optimization changed",
                            &format!(
                                "{} changes",
                                super::conformers::step_name(&shown.stored.result, rank)
                            ),
                            1,
                        )
                    })
                    .collect(),
                Err(error) => vec![format!("The stereo check could not run: {error}.")],
            };
            if let Some(first) = reasons.first() {
                self.xtb_set_result_status(
                    format!("{} · nothing applied", first.trim_end_matches('.')),
                    false,
                );
                self.tab.xtb.palette.confirm = reasons;
                return;
            }
        }
        let mut doc = self.tab.doc.clone();
        if let Err(error) = science::move_model(&mut doc, &atoms, &frame) {
            self.xtb_set_result_status(format!("{error}; nothing applied"), true);
            return;
        }
        ts::retag(&mut doc, &atoms, settings.as_ref());
        let before = std::mem::replace(&mut self.tab.doc, doc);
        self.changed(before);
        if !self.error {
            let text = match self.xtb_shown() {
                Some(shown) if super::conformers::is_search(&shown.stored.result) => {
                    format!(
                        "Applied conformer {} to the 3D model · {} undoes",
                        rank + 1,
                        undo_key()
                    )
                }
                Some(shown)
                    if matches!(
                        &shown.stored.result.settings,
                        reshiki::qcdata::Settings::Xtb(s)
                            if s.method == reshiki::qcdata::XtbMethod::Mlip
                    ) =>
                {
                    format!(
                        "Applied ML potential geometry of step {index} · {} undoes",
                        undo_key()
                    )
                }
                _ => format!(
                    "Applied xTB geometry of step {index} · {} undoes",
                    undo_key()
                ),
            };
            self.xtb_set_molecule_status(text, &atoms);
        }
        self.tab.xtb.palette.step = None;
        self.tab.xtb.palette.confirm.clear();
        self.tab.xtb.palette.ensemble.overlay = false;
    }

    /// Run the shown result's calculation again on the molecule as it is now.
    /// Builds without the engine show no Recalculate, as they show no Run.
    fn xtb_recalculate(&mut self) -> Task<Message> {
        if !self.xtb_can_start() {
            return Task::none();
        }
        let Some(shown) = self.xtb_shown() else {
            return Task::none();
        };
        let result = &shown.stored.result;
        let Some(first) = shown
            .atoms
            .iter()
            .flatten()
            .copied()
            .find(|id| self.tab.doc.atom(*id).is_some())
        else {
            self.xtb_set_result_status("The molecule was deleted", true);
            return Task::none();
        };
        let Some(mut config) = results::config(
            result,
            shown.frame,
            shown.atoms,
            self.xtb.settings.threads(),
        ) else {
            self.xtb_set_result_status("The Calculate card cannot repeat this calculation", true);
            return Task::none();
        };
        config.fixed.retain(|id| self.tab.doc.atom(*id).is_some());
        let atoms = if config.task == super::CalcTask::Conformers
            && self.xtb.conformers.sampler == super::conformers::Sampler::Metadynamics
        {
            reshiki::models3d::selected_molecule(&self.tab.doc, &[first]).unwrap_or_default()
        } else {
            reshiki::molecule_names::component(&self.tab.doc, first)
        };
        // A search runs again with the card's Conformers fields.
        let search = match config.task {
            super::CalcTask::Conformers => {
                match super::conformers::recalculation(&mut config, &self.xtb.conformers) {
                    Ok(mut search) => {
                        search.invert_undefined_stereo &= self.xtb_inverts_for(&atoms);
                        Some(search)
                    }
                    Err(reason) => {
                        self.status = reason;
                        self.error = true;
                        return Task::none();
                    }
                }
            }
            _ => None,
        };
        let request = Request {
            atoms,
            search,
            config,
            spin_typed: true,
            keep_full: shown.stored.keep_full,
            start: None,
            ts: None,
            reaction: None,
        };
        self.xtb_end_preview();
        self.xtb_begin(request)
    }

    /// Save asks once per document when its results exceed [`science::LIGHTER_BYTES`]
    /// and can get smaller. `then` is the save that goes on after.
    pub(in crate::app) fn xtb_size_question(&mut self, then: Message) -> bool {
        // Measuring the saved sizes compresses all imported calculation data.
        // Skip it unless there is a choice the user could actually make.
        if self.tab.xtb.palette.size_checked
            || !self
                .tab
                .doc
                .science
                .results
                .iter()
                .any(Stored::can_make_lighter)
        {
            return false;
        }
        let pins = self.tab.doc.orbital_pins();
        let bytes = self.tab.doc.science.file_bytes_with_pins(&pins);
        if bytes <= science::LIGHTER_BYTES {
            return false;
        }
        self.tab.xtb.palette.size_checked = true;
        let mut lighter = self.tab.doc.science.clone();
        let results = lighter.make_lighter_with_pins(&pins);
        let after = lighter.file_bytes_with_pins(&pins);
        if after >= bytes {
            return false;
        }
        self.prompt = Some(crate::app::prompt::Prompt::LargeResults {
            tab: self.tab.id,
            epoch: self.tab.file_epoch,
            bytes,
            lighter: Some((results, after)),
            then: Box::new(then),
        });
        true
    }
}

impl App {
    /// Only a full save may replace the source or complete a pending close.
    /// With a different document in front nothing happens.
    pub(in crate::app) fn xtb_size_answer(
        &mut self,
        prompt: crate::app::prompt::Prompt,
        answer: crate::app::prompt::Answer,
    ) -> Option<Message> {
        use crate::app::prompt::{Answer, Prompt};
        let Prompt::LargeResults {
            tab,
            epoch,
            lighter,
            then,
            ..
        } = &prompt
        else {
            return Some(prompt.answer(answer));
        };
        // Asked about another document: drop the question, and end only a
        // close that was waiting for that document's save.
        if (*tab, *epoch) != (self.tab.id, self.tab.file_epoch) {
            let ours = matches!(
                self.pending,
                Some(crate::app::Pending::CloseTab(id) | crate::app::Pending::CloseWindow(_, id, _))
                    if id == *tab
            );
            return ours.then_some(Message::Cancel);
        }
        if answer != Answer::Save {
            self.tab.xtb.palette.size_checked = false;
        }
        if answer == Answer::DontSave && lighter.is_some() {
            self.pending = None;
            self.cancel_close();
            self.office.closing.retain(|id| *id != self.tab.id);
            let destination = match then.as_ref() {
                #[cfg(not(target_arch = "wasm32"))]
                Message::SaveAsPath(path) => Some(path.clone()),
                _ => None,
            };
            let name = match then.as_ref() {
                Message::Xtb(super::Action::Palette(Action::SaveNamed(name))) => name.clone(),
                _ => self.document_name(),
            };
            let stem = std::path::Path::new(&name).file_stem().unwrap_or_default();
            return Some(
                Action::SaveLighterCopy(
                    destination,
                    format!("{} - light.rsk", stem.to_string_lossy()),
                )
                .into(),
            );
        }
        Some(prompt.answer(answer))
    }

    /// Before `doc` replaces the drawing: results it replaced by lighter or
    /// pinned copies keep their run details and the palette's place.
    pub(super) fn xtb_follow_results(&mut self, doc: &Document) {
        for (old, new) in self
            .tab
            .doc
            .science
            .results
            .iter()
            .zip(&doc.science.results)
        {
            if Arc::ptr_eq(&old.result, &new.result) {
                continue;
            }
            if let Some(info) = self.tab.xtb.info(&old.result).cloned() {
                self.tab.xtb.remember(&new.result, Arc::new(info));
            }
            if let Some(ts) = self.tab.xtb.ts_sessions.get(&old.result).cloned() {
                self.tab.xtb.ts_sessions.remember(&new.result, ts);
            }
            self.tab.xtb.energy_state.follow_result(old, new);
            let shown = &mut self.tab.xtb.palette.result;
            if shown.iter().any(|weak| is(weak, &old.result)) {
                shown.push(Arc::downgrade(&new.result));
            }
            for view in &mut self.tab.xtb.palette.ts_views {
                if view.result.iter().any(|weak| is(weak, &old.result)) {
                    view.result.push(Arc::downgrade(&new.result));
                }
            }
        }
    }
}

mod hover;
pub(crate) use hover::BondHover;
mod sizing;
pub(in crate::app) use sizing::{dock_height, path_dock_height};
mod status;
mod view;

pub(super) use status::StatusKind;
pub(super) use view::alert;

#[cfg(test)]
pub(in crate::app) mod tests;
