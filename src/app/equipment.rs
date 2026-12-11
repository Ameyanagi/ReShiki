//! The Equipment browser: lab apparatus to place on the drawing. Choosing a
//! size arms one placement; Keep placing leaves it armed for more copies.
use super::piece_libraries::{Entry, Libraries, Shelf, Source};
use super::workspace::{
    accessible_command, command, control, horizontal_line, hover_hint, muted_text, section,
    segment, segment_track,
};
use super::{App, InspectorTab, Message};
use crate::canvas::Tool;
use crate::canvas::layered::canvas;
use iced::widget::{checkbox, column, container, row, slider, text, tooltip};
use iced::{Alignment, Element, Length, Task};
use reshiki::document::{Document, Point};
use reshiki::equipment::{
    eval::{Value, resolve},
    format::{Category, Definition, Gender, HoldKind, Joint, Param, PlugFamily, Unit},
    placed,
    solve::{self, JointRef, Offer, Port, Seat, Snap, adjust},
};
use reshiki::graphics::Graphic;
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

pub(super) const INSERT: &str = "Insert equipment…";

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Filter(pub Option<Category>);
impl std::fmt::Display for Filter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Some(category) = self.0 else {
            return f.write_str("All equipment");
        };
        f.write_str(match category {
            Category::Flask => "Flasks",
            Category::Schlenk => "Schlenk ware",
            Category::Condenser => "Condensers",
            Category::Distillation => "Distillation",
            Category::Adapter => "Adapters",
            Category::Addition => "Stoppers and addition",
            Category::Filtration => "Filtration",
            Category::Nmr => "NMR tubes",
            Category::Chromatography => "Chromatography",
            Category::Vessel => "Vessels",
            Category::Heating => "Heating",
            Category::Holding => "Clamps and stands",
            Category::Other => "Other",
        })
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    Bend(bend::Action),
    Search(String),
    Category(Filter),
    /// Browse the gas-line parts (true) or the glassware (false).
    GasLine(bool),
    /// Arm the piece with this key (`id@revision#hash`).
    Arm(String),
    Repeat(bool),
    Close,
    /// Keyboard Connect: list joints the selected pieces fit …
    Connect,
    /// … move through them …
    Step(i32),
    /// … seat the shown one, or stop.
    Seat,
    /// Accept the current, prevalidated compression reducer suggestion.
    InsertReducer,
    Cancel,
    /// Release the seat at this joint and pull the pieces apart.
    Detach(JointRef),
    /// Put a joint clip on every ground-glass seat of the selection.
    AddClips,
    PartsList,
    CopyPartsList,
    PartsListCopied {
        tab: super::document_tab::TabId,
        epoch: u64,
        result: Result<(), String>,
    },
    CutLengthInput(CutLengthTarget, String),
    ApplyCutLength(CutLengthTarget),
    /// Show one library, or all.
    Shelf(Shelf),
    Import,
    Imported(Result<Vec<Definition>, String>),
    ExportMine,
    /// Export the piece with this key as a file.
    ExportPiece(String),
    Exported(Result<Option<PathBuf>, String>),
    /// Add the drawing's piece with this key to My pieces.
    Keep(String),
    Remove(String),
    UndoLibrary,
    Link,
    Linked(Option<PathBuf>),
    Unlink(usize),
    Reload,
    LibrariesLoaded(
        super::piece_libraries::loading::Job,
        Result<Option<reshiki::piece_library::Folder>, String>,
    ),
    /// Set a parameter of the piece `id`: a valve, a tilt, a liquid level.
    Param {
        id: u64,
        param: String,
        value: Value,
    },
    /// A slider moved: like `Param`, but a drag is one Undo step until
    /// [`Action::SlideEnd`].
    Slide {
        id: u64,
        param: String,
        value: f64,
    },
    SlideEnd,
    /// Move these pieces to the definition with this key.
    Update {
        ids: Vec<u64>,
        key: String,
    },
}

/// Keyboard Connect in progress: the pieces, and each target joint with
/// the selected piece's joint that goes into it.
pub struct Connect {
    pub ids: Vec<u64>,
    pub options: Vec<(JointRef, JointRef)>,
    pub index: usize,
    /// The drawing the options were found in; any other edit ends Connect.
    pub base: Document,
}

impl Action {
    /// A file, library or clipboard task finished without changing the
    /// drawing or its text drafts. `results` assigns its completion owner.
    pub fn completes(&self) -> bool {
        matches!(
            self,
            Self::Imported(_)
                | Self::Exported(_)
                | Self::Linked(_)
                | Self::LibrariesLoaded(..)
                | Self::PartsListCopied { .. }
        )
    }
}

impl Connect {
    /// The target joint shown now, and the selected piece's joint for it.
    pub fn shown(&self) -> Option<&(JointRef, JointRef)> {
        self.options.get(self.index)
    }
}

pub struct State {
    pub query: String,
    pub category: Filter,
    /// The Gas line shelf is shown instead of the glassware.
    pub gas_line: bool,
    pub armed: Option<Arc<Definition>>,
    pub repeat: bool,
    /// The library shown; all when none.
    pub shelf: Option<Source>,
    pub libraries: Libraries,
    reducer: Option<ReducerSuggestion>,
}

struct ReducerSuggestion {
    /// Document epochs are unique across tabs and change when a tab is reopened.
    epoch: u64,
    base: Document,
    /// Selection that made the offer, including non-equipment companions.
    selected: Vec<u64>,
    candidate: Option<(Document, reshiki::transaction::Reconciled)>,
    snap: Snap,
}

impl ReducerSuggestion {
    fn applies(&self, tab: &super::document_tab::DocumentTab, tool: Tool) -> bool {
        self.epoch == tab.file_epoch
            && tool.selects()
            && self.base == tab.doc
            && (self.selected.len() <= 1
                || self.selected.iter().all(|id| tab.selected.contains(id)))
            && tab
                .selected
                .iter()
                .any(|id| *id == self.snap.moving.at.piece || *id == self.snap.target.at.piece)
    }
}
impl Default for State {
    fn default() -> Self {
        Self {
            query: String::new(),
            category: Filter::default(),
            gas_line: false,
            armed: None,
            repeat: false,
            shelf: None,
            libraries: Libraries::load(),
            reducer: None,
        }
    }
}

/// The piece's name. The interface is in English; search also reads the
/// other languages.
pub fn name(d: &Definition) -> &str {
    d.names.get("en").map_or(&d.id, String::as_str)
}

/// The name without its size: "Round-bottom flask".
fn title(d: &Definition) -> &str {
    let name = name(d);
    name.split_once(',').map_or(name, |(title, _)| title)
}

/// What a click places, as in "Click to place the flask".
pub(crate) fn noun(d: &Definition) -> String {
    let title = title(d);
    title.rsplit(' ').next().unwrap_or(title).to_lowercase()
}

/// "flask neck": the piece and one of its joints, as snapping names them.
/// A hold is named by what it is: "stand rod", "clamp", "flask".
pub(crate) fn joint_name(doc: &Document, j: &JointRef) -> String {
    let g = doc.graphics.iter().find(|g| g.id == j.piece);
    let piece = g
        .and_then(|g| g.piece.as_ref()?.linked.as_ref())
        .map_or_else(|| "piece".to_owned(), |d| noun(d));
    let hold = g.and_then(|g| solve::ports(g).into_iter().find(|p| p.at == *j)?.hold());
    match hold {
        Some(HoldKind::Rail) => format!("{piece} rod"),
        Some(_) => piece,
        None => format!("{piece} {}", j.joint.replace('-', " ")),
    }
}

fn xy(p: Point) -> [f64; 2] {
    [f64::from(p.x), f64::from(p.y)]
}

/// "Hose on the condenser water in", or that its end hangs free.
fn hose_text(doc: &Document, barbs: &[solve::Port]) -> String {
    let names: Vec<String> = barbs.iter().map(|b| joint_name(doc, &b.at)).collect();
    if names.is_empty() {
        "Hose end free · drag it onto a hose barb".into()
    } else {
        format!("Hose on the {}", names.join(" and the "))
    }
}

/// "Tilt: 25°", "Valve: Open", "Liquid level: 40 %": a parameter of the
/// piece `g` at `value`; its current value when `value` is `None`.
pub(crate) fn value_text(g: &Graphic, param: &str, value: Option<&Value>) -> String {
    if param == adjust::ROUTE_END_LENGTH_PARAM {
        return match value {
            Some(Value::Number(length)) => format!("Straight leg {length:.2} mm"),
            _ => "Straight leg".into(),
        };
    }
    let Some((piece, d)) = g.piece.as_ref().and_then(|p| Some((p, p.linked.as_ref()?))) else {
        return String::new();
    };
    let Some(p) = d.params.iter().find(|p| p.id() == param) else {
        return String::new();
    };
    let current = resolve(d, &piece.params)
        .ok()
        .and_then(|v| v.get(param).cloned());
    let Some(value) = value.or(current.as_ref()) else {
        return String::new();
    };
    let en = |names: &std::collections::BTreeMap<String, String>, or: &str| {
        names.get("en").cloned().unwrap_or_else(|| or.to_owned())
    };
    let shown = match (p, value) {
        (Param::States { states, .. }, Value::State(s)) => states
            .iter()
            .find(|x| x.id == *s)
            .map_or_else(|| s.clone(), |x| en(&x.names, s)),
        (
            Param::Fill { .. }
            | Param::Range {
                unit: Unit::Fraction,
                ..
            },
            Value::Number(n),
        ) => format!("{:.0} %", n * 100.),
        (
            Param::Range {
                unit: Unit::Deg, ..
            },
            Value::Number(n),
        ) => format!("{n:.0}°"),
        (Param::Range { unit: Unit::Mm, .. }, Value::Number(n)) => {
            format!("{} mm", cut_length::display_mm(*n))
        }
        _ => return en(p.names(), param),
    };
    format!("{}: {shown}", en(p.names(), param))
}

/// What setting a parameter let go of: " · releases the flask".
pub(crate) fn released_text(doc: &Document, id: u64, released: &[Seat]) -> String {
    released
        .iter()
        .map(|s| {
            let other = if s.a.piece == id { &s.b } else { &s.a };
            format!(" · releases the {}", joint_name(doc, other))
        })
        .collect()
}

/// What a seat at `port` with `partner` says: "Holds the clamp".
fn seat_state(doc: &Document, port: &Port, partner: &JointRef) -> String {
    let verb = match port.hold() {
        Some(HoldKind::Rail) => "Holds the",
        Some(HoldKind::Grip) => "Held by the",
        Some(HoldKind::Slider) => "On the",
        Some(HoldKind::Jaw) => "Grips the",
        Some(HoldKind::TubeSpan) => "Passes through the",
        Some(HoldKind::ThroughBore) => "Carries the",
        // A socket holds a cone; a cone sits in a socket.
        None if port.gender == Gender::F => "Holds the",
        None => "Seated in the",
    };
    let clip = if solve::clip_at(doc, &port.at).is_some() {
        " · clipped"
    } else {
        ""
    };
    // A rod holds several clamps: say where along it each one is.
    let at = (port.shared())
        .then(|| {
            let g = doc.graphics.iter().find(|g| g.id == partner.piece)?;
            let p = solve::ports(g).into_iter().find(|p| p.at == *partner)?;
            let c = [
                p.point[0] + p.dir[0] * p.length / 2. - port.point[0],
                p.point[1] + p.dir[1] * p.length / 2. - port.point[1],
            ];
            Some(format!(
                " at {:.0} mm",
                (c[0] * port.dir[0] + c[1] * port.dir[1]) / port.mm
            ))
        })
        .flatten()
        .unwrap_or_default();
    format!("{verb} {}{at}{clip}", joint_name(doc, partner))
}

/// A shared rod names the individual seat's other side when detaching.
fn detach_joint(port: &Port, partner: &JointRef) -> JointRef {
    if port.shared() {
        partner.clone()
    } else {
        port.at.clone()
    }
}

fn seat_detach(doc: &Document, seat: &solve::Seat) -> JointRef {
    (doc.graphics.iter())
        .find(|g| g.id == seat.a.piece)
        .and_then(|g| solve::ports(g).into_iter().find(|p| p.at == seat.a))
        .map_or_else(|| seat.a.clone(), |port| detach_joint(&port, &seat.b))
}

/// What a snap does, for the pill beside the joint and the status bar.
pub(crate) fn snap_text(doc: &Document, snap: &Snap) -> String {
    let target = joint_name(doc, &snap.target.at);
    let (held, holder) = if snap.target.gender == Gender::F {
        (&snap.target, &snap.moving)
    } else {
        (&snap.moving, &snap.target)
    };
    let mut text = match &snap.offer {
        Offer::Seat if held.hold() == Some(HoldKind::TubeSpan) => format!(
            "Pass the {} through the {} · {}",
            joint_name(doc, &held.at),
            joint_name(doc, &holder.at),
            held.size()
        ),
        Offer::Seat if held.hold() == Some(HoldKind::Rail) => format!(
            "Mount the {} on the {}",
            joint_name(doc, &holder.at),
            joint_name(doc, &held.at)
        ),
        Offer::Seat if held.hold().is_some() => {
            format!("Hold the {} · {}", joint_name(doc, &held.at), held.size())
        }
        Offer::Seat => format!("Seat on {target} · {}", snap.target.size()),
        Offer::Clip => format!("Clip the {target} · {}", snap.target.size()),
        Offer::Adapter(d) => format!("Insert {} on {target}", name(d).replace(" to ", " → ")),
        Offer::Reducer(d) => format!("Use {} · Choose in Properties", name(d)),
        Offer::Mismatch if snap.target.gender == snap.moving.gender => format!(
            "Two {} do not seat · no adapter fits",
            if snap.target.gender == Gender::F {
                "sockets"
            } else {
                "cones"
            }
        ),
        Offer::Mismatch => format!(
            "No adapter joins {} to {target} {}",
            snap.moving.size(),
            snap.target.size()
        ),
    };
    if snap.scaled {
        text.push_str(" · Scaled to match");
    }
    match snap.behind {
        Some(true) => text.push_str(" · Goes behind the structures"),
        Some(false) => text.push_str(" · Comes in front of the structures"),
        None => {}
    }
    text
}

/// Layout reconciliation must keep an accepted end plan's fixed apparatus
/// and the tube's opposite cut position, including for reflected frames.
fn end_placements_kept(before: &Document, after: &Document, tube: u64, end: &str) -> bool {
    let by_id: BTreeMap<_, _> = after.graphics.iter().map(|g| (g.id, g)).collect();
    let Some(old) = before.graphics.iter().find(|g| g.id == tube) else {
        return false;
    };
    let Some(new) = by_id.get(&tube) else {
        return false;
    };
    if old.axis_x != new.axis_x || old.axis_y != new.axis_y {
        return false;
    }
    let Some(pinned) = solve::ports(old).into_iter().find(|port| {
        port.at.joint != end
            && matches!(
                port.kind,
                solve::Kind::Plug(reshiki::equipment::format::PlugFamily::Compression, _)
            )
    }) else {
        return false;
    };
    let pinned_kept = solve::ports(new).iter().any(|port| {
        port.at == pinned.at
            && (port.point[0] - pinned.point[0]).hypot(port.point[1] - pinned.point[1])
                <= solve::TOLERANCE_MM * pinned.mm
    });
    pinned_kept
        && before.graphics.iter().filter(|g| g.id != tube).all(|old| {
            by_id.get(&old.id).is_some_and(|new| {
                old.origin == new.origin && old.axis_x == new.axis_x && old.axis_y == new.axis_y
            })
        })
}

/// The size fields, volume first: "100 mL · 15/25".
/// "Round-bottom flask · 100 mL · 15/25", or the title alone for a piece without sizes.
fn named(d: &Definition) -> String {
    let size = size(d);
    if size.is_empty() {
        title(d).to_owned()
    } else {
        format!("{} · {size}", title(d))
    }
}

fn size(d: &Definition) -> String {
    variant_descriptions(&d.variant)
        .collect::<Vec<_>>()
        .join(" · ")
}

fn variant_descriptions(variant: &BTreeMap<String, String>) -> impl Iterator<Item = String> + '_ {
    let volume = variant.get("volume_ml").map(|v| format!("{v} mL"));
    let rest = variant
        .iter()
        .filter(|(key, _)| *key != "volume_ml")
        .map(|(_, value)| value.clone());
    volume.into_iter().chain(rest)
}

/// Every word of the query is in a name in any language, a keyword or a size.
pub fn matches(d: &Definition, query: &str) -> bool {
    let fields: Vec<String> = (d.names.values())
        .chain(&d.keywords)
        .chain(d.variant.values())
        .map(|s| s.to_lowercase())
        .collect();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| fields.iter().any(|field| field.contains(word)))
}

// Three portrait cards fit in the inspector with room for the scrollbar.
const CARD_WIDTH: f32 = 88.;
const CARD_INSET: f32 = 6.;
const CARD_PREVIEW: f32 = 92.;

/// Compression, NPT and work-tube parts, and through-bore holders (tube
/// furnaces and bored-through bulkhead unions): the Gas line shelf.
pub fn gas_line(d: &Definition) -> bool {
    d.joints.iter().any(|j| {
        matches!(
            j,
            Joint::Plug {
                family: PlugFamily::Compression | PlugFamily::Npt | PlugFamily::WorkTube,
                ..
            }
        )
    }) || d.holds.iter().any(|h| h.kind == HoldKind::ThroughBore)
}

impl Filter {
    /// The category's chip, short enough for a few chips a line.
    fn chip(&self) -> &'static str {
        match self.0 {
            None => "All",
            Some(Category::Flask) => "Flasks",
            Some(Category::Schlenk) => "Schlenk",
            Some(Category::Condenser) => "Condensers",
            Some(Category::Distillation) => "Distillation",
            Some(Category::Adapter) => "Adapters",
            Some(Category::Addition) => "Addition",
            Some(Category::Filtration) => "Filtration",
            Some(Category::Nmr) => "NMR",
            Some(Category::Chromatography) => "Chromatography",
            Some(Category::Vessel) => "Vessels",
            Some(Category::Heating) => "Heating",
            Some(Category::Holding) => "Clamps",
            Some(Category::Other) => "Other",
        }
    }
}

/// A family's choices, volume first: each variant field with more than one
/// value, its values in number order when they are numbers. A size without
/// the field offers "Standard".
fn options(sizes: &[&Entry]) -> Vec<(String, Vec<String>)> {
    let mut keys: Vec<&String> = (sizes.iter())
        .flat_map(|e| e.definition.variant.keys())
        .collect();
    keys.sort();
    keys.dedup();
    keys.sort_by_key(|k| *k != "volume_ml");
    keys.into_iter()
        .map(|key| {
            let mut values: Vec<String> = Vec::new();
            for e in sizes {
                let value = e.definition.variant.get(key).cloned().unwrap_or_default();
                if !values.contains(&value) {
                    values.push(value);
                }
            }
            let numbers: Option<Vec<f64>> = values.iter().map(|v| v.parse().ok()).collect();
            if let Some(numbers) = numbers {
                let mut paired: Vec<_> = numbers.into_iter().zip(values).collect();
                paired.sort_by(|a, b| a.0.total_cmp(&b.0));
                values = paired.into_iter().map(|(_, v)| v).collect();
            }
            (key.clone(), values)
        })
        .filter(|(_, values)| values.len() > 1)
        .collect()
}

/// "volume_ml" reads "Volume", "filter_diameter" "Filter diameter",
/// "tube_od" "Tube OD".
fn option_name(key: &str) -> String {
    if key == "volume_ml" {
        return "Volume".into();
    }
    key.split('_')
        .enumerate()
        .map(|(i, word)| match word {
            "od" | "id" => word.to_uppercase(),
            _ if i == 0 => {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().chain(chars).collect())
                    .unwrap_or_default()
            }
            _ => word.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn option_value(key: &str, value: &str) -> String {
    match (key, value) {
        (_, "") => "Standard".into(),
        ("volume_ml", _) => format!("{value} mL"),
        _ => value.into(),
    }
}

/// Variant fields of `d` that are not option rows, volume first, formatted
/// with [`option_value`] and joined with `" · "`.
fn fixed_specs(d: &Definition, choices: &[(String, Vec<String>)]) -> String {
    let is_fixed = |key: &str| !choices.iter().any(|(k, _)| k == key);
    let volume = d
        .variant
        .get("volume_ml")
        .filter(|_| is_fixed("volume_ml"))
        .map(|v| option_value("volume_ml", v));
    let rest = d
        .variant
        .iter()
        .filter(|(k, _)| *k != "volume_ml" && is_fixed(k))
        .map(|(k, v)| option_value(k, v));
    volume
        .into_iter()
        .chain(rest)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The family's heading: `title(d)`, qualified by the differing part of
/// its family ID when another family shares the same title.
fn family_title(d: &Definition, entries: &[Entry]) -> String {
    let base = title(d);
    let others: Vec<&str> = (entries.iter())
        .map(|e| e.definition.as_ref())
        .filter(|o| o.family != d.family && title(o) == base)
        .map(|o| o.family.as_str())
        .collect();
    if others.is_empty() {
        return base.to_owned();
    }
    fn words(s: &str) -> impl Iterator<Item = &str> {
        s.split(['-', '_', '/']).filter(|w| !w.is_empty())
    }
    let mine: Vec<&str> = words(&d.family).collect();
    let shared = others
        .into_iter()
        .map(|o| {
            mine.iter()
                .copied()
                .zip(words(o))
                .take_while(|(a, b)| a == b)
                .count()
        })
        .min()
        .unwrap_or(0);
    let Some(suffix) = mine.get(shared..).filter(|s| !s.is_empty()) else {
        return base.to_owned();
    };
    format!("{base} · {}", suffix.join(" "))
}

/// "3 pieces · 6 sizes" when families hold several sizes, "3 pieces" when equal.
fn browser_count(pieces: usize, sizes: usize) -> String {
    let head = if pieces == 1 {
        "1 piece".to_owned()
    } else {
        format!("{pieces} pieces")
    };
    if pieces == sizes {
        head
    } else if sizes == 1 {
        format!("{head} · 1 size")
    } else {
        format!("{head} · {sizes} sizes")
    }
}

fn show_library_menu(state: &State) -> bool {
    state.shelf.is_some()
        || !state.libraries.mine.pieces.is_empty()
        || !state.libraries.labs.is_empty()
}

fn shelf_checked(state: &State, gas: bool) -> bool {
    state.query.trim().is_empty() && state.gas_line == gas
}

/// The size with `key` set to `value` that keeps most of `current`.
fn with_value<'a>(
    sizes: &[&'a Entry],
    current: &BTreeMap<String, String>,
    key: &str,
    value: &str,
) -> Option<&'a Entry> {
    let fits: Vec<&Entry> = (sizes.iter().copied())
        .filter(|e| {
            e.definition
                .variant
                .get(key)
                .map_or(value.is_empty(), |v| v == value)
        })
        .collect();
    let mut wanted = current.clone();
    if value.is_empty() {
        wanted.remove(key);
    } else {
        wanted.insert(key.into(), value.into());
    }
    closest(&fits, &wanted)
}

/// The size keeping most of `wanted`, then with fewest fields beyond it (a
/// missing field reads Standard), the first on a tie.
fn closest<'a>(sizes: &[&'a Entry], wanted: &BTreeMap<String, String>) -> Option<&'a Entry> {
    let distance = |e: &Entry| {
        let variant = &e.definition.variant;
        (
            (wanted.iter())
                .filter(|(k, v)| variant.get(*k) != Some(*v))
                .count(),
            (variant.keys())
                .filter(|k| !wanted.contains_key(*k))
                .count(),
        )
    };
    sizes.iter().copied().min_by_key(|e| distance(e))
}

impl App {
    fn armed_piece(&self) -> Option<&Arc<Definition>> {
        self.equipment
            .armed
            .as_ref()
            .filter(|_| self.tool == Tool::Equipment)
    }

    fn reducer_suggestion(&self) -> Option<&ReducerSuggestion> {
        self.equipment
            .reducer
            .as_ref()
            .filter(|offer| offer.applies(&self.tab, self.tool))
    }

    pub(super) fn equipment_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Bend(action) => return self.tube_bend_action(action),
            Action::Search(query) => self.equipment.query = query,
            Action::Category(filter) => self.equipment.category = filter,
            Action::GasLine(on) => {
                self.equipment.gas_line = on;
                self.equipment.category = Filter::default();
                self.equipment.query.clear();
            }
            Action::Repeat(on) => self.equipment.repeat = on,
            Action::InsertReducer => {
                let Some(offer) = self
                    .equipment
                    .reducer
                    .take()
                    .filter(|offer| offer.applies(&self.tab, self.tool))
                else {
                    return Task::none();
                };
                let Some((candidate, reconciled)) = offer.candidate else {
                    if let Offer::Reducer(d) = offer.snap.offer {
                        return self.equipment_action(Action::Arm(placed::key(&d)));
                    }
                    return Task::none();
                };
                self.prepare_document_change(true);
                self.tab.erase_stroke = false;
                self.tab.doc = candidate;
                self.commit_changed(reconciled, false);
                if !self.error {
                    self.tab.selected = solve::closure(&self.tab.doc, &offer.selected);
                    self.snapped(&offer.snap);
                }
                return super::focus_drawing();
            }
            Action::Arm(k) => {
                let Some(definition) = (self.equipment.libraries.entries.iter())
                    .find(|e| e.key == k)
                    .map(|e| e.definition.clone())
                else {
                    return Task::none();
                };
                let how = if definition.tube.is_some() {
                    "Drag from one hose barb to another, or click a barb"
                } else {
                    "Click to place"
                };
                self.status = format!("{} · {how} · Esc cancels", named(&definition));
                self.error = false;
                self.tab.connect = None;
                // A new family's options sit above the cards: bring them into view.
                let new_family = self.inspector_tab == InspectorTab::Equipment
                    && (self.armed_piece()).is_none_or(|a| a.family != definition.family);
                self.equipment.armed = Some(definition);
                self.tool = Tool::Equipment;
                if new_family {
                    return Task::batch([
                        super::focus_drawing(),
                        iced::widget::operation::snap_to(
                            "inspector-content",
                            iced::widget::operation::RelativeOffset::START,
                        ),
                    ]);
                }
                return super::focus_drawing();
            }
            Action::Close => {
                self.select_tool(Tool::Select);
                self.inspector_tab = InspectorTab::Properties;
                return super::focus_drawing();
            }
            Action::Connect => {
                if self.tool != Tool::Select {
                    self.select_tool(Tool::Select);
                }
                let ids = self.tab.selected.clone();
                let options: Vec<_> = solve::options(&self.tab.doc, &ids)
                    .into_iter()
                    .map(|(s, m, _)| (s.at, m.at))
                    .collect();
                self.tab.connect = (!options.is_empty()).then(|| Connect {
                    ids,
                    options,
                    index: 0,
                    base: self.tab.doc.clone(),
                });
                self.connect_status();
                return super::focus_drawing();
            }
            Action::Step(by) => {
                if let Some(c) = &mut self.tab.connect {
                    let n = c.options.len() as i32;
                    c.index = (c.index as i32 + by).rem_euclid(n) as usize;
                }
                self.connect_status();
            }
            Action::Seat => {
                if self.connecting().is_none() {
                    return Task::none();
                }
                let Some(c) = self.tab.connect.take() else {
                    return Task::none();
                };
                let Some((s, m)) = c.shown() else {
                    return Task::none();
                };
                let before = self.tab.doc.clone();
                if let Some(snap) = solve::connect(&mut self.tab.doc, &c.ids, s, m) {
                    self.tab.selected = solve::closure(&self.tab.doc, &c.ids);
                    self.changed(before);
                    if !self.error {
                        self.snapped(&snap);
                    }
                }
            }
            Action::Cancel => {
                self.tab.connect = None;
                self.status = "Connect canceled".into();
                self.error = false;
            }
            Action::AddClips => {
                let before = self.tab.doc.clone();
                let ids = self.tab.selected.clone();
                let added = solve::add_clips(&mut self.tab.doc, &ids);
                self.tab.selected = solve::closure(&self.tab.doc, &ids);
                self.changed(before);
                if !self.error {
                    self.status = match added {
                        1 => "Added 1 joint clip".into(),
                        n => format!("Added {n} joint clips"),
                    };
                }
                return super::focus_drawing();
            }
            Action::PartsList => {
                self.insert_equipment_parts_list();
                return super::focus_drawing();
            }
            Action::CopyPartsList => return self.copy_equipment_parts_list(),
            Action::PartsListCopied { tab, epoch, result } => {
                self.copy_as_busy = false;
                if self.tab.id == tab && self.tab.file_epoch == epoch {
                    self.error = result.is_err();
                    self.status = result
                        .map_or_else(|error| error, |()| "Copied the equipment parts list".into());
                }
            }
            Action::CutLengthInput(target, value) => self.edit_cut_length(target, value),
            Action::ApplyCutLength(target) => {
                if self.apply_cut_length(target) {
                    return super::focus_drawing();
                }
            }
            Action::Detach(joint) => {
                let before = self.tab.doc.clone();
                let name = joint_name(&self.tab.doc, &joint);
                if solve::detach(&mut self.tab.doc, &joint) {
                    self.changed(before);
                    if !self.error {
                        self.status = format!("Detached the {name}");
                    }
                }
                return super::focus_drawing();
            }
            Action::Param { id, param, value } => {
                let before = self.tab.doc.clone();
                self.set_piece_param(id, &param, value, before);
                return super::focus_drawing();
            }
            Action::Slide { id, param, value } => {
                // A drag continues only on the same slider while nothing
                // else has been committed.
                let at = (self.tab.revision, id, param.clone());
                // What the drag has let go of so far stays in the status.
                let carried = (self.tab.piece_sliding.take())
                    .filter(|(r, i, p, _)| (*r, *i, p) == (at.0, at.1, &at.2))
                    .map(|(.., note)| note);
                let before = self.tab.doc.clone();
                let note = carried.clone().unwrap_or_default()
                    + &self.set_piece_param_continuing(
                        id,
                        (&param, None),
                        Value::Number(value),
                        before,
                        carried.is_some(),
                    );
                if let Some(g) = (self.tab.doc.graphics.iter()).find(|g| g.id == id)
                    && !self.error
                {
                    self.status = value_text(g, &param, None) + &note;
                }
                self.tab.piece_sliding = Some((self.tab.revision, id, param, note));
            }
            Action::SlideEnd => self.tab.piece_sliding = None,
            other => return self.library_action(other),
        }
        Task::none()
    }

    /// Set a parameter of the piece `id` as one Undo step, re-solving what is
    /// seated on its parts, and say what it is now and what it let go of.
    pub(super) fn set_piece_param(&mut self, id: u64, param: &str, value: Value, before: Document) {
        self.set_piece_param_continuing(id, (param, None), value, before, false);
    }

    pub(super) fn set_tube_end(
        &mut self,
        id: u64,
        param: &str,
        end: &str,
        value: Value,
        before: Document,
    ) {
        let reach = solve::REACH_PX / self.tab.camera.zoom;
        let result = adjust::snap_end(&mut self.tab.doc, id, param, end, value, reach);
        match result {
            Err(error) => {
                self.tab.doc = before;
                self.status = error;
                self.error = true;
            }
            Ok((_, snap)) => {
                let names = before.clone();
                self.changed_continuing_anchored(before, false, Some(id));
                if self.error {
                    return;
                }
                let released: Vec<_> = names
                    .seats
                    .iter()
                    .filter(|s| !self.tab.doc.seats.contains(s))
                    .cloned()
                    .collect();
                if let Some(g) = self.tab.doc.graphics.iter().find(|g| g.id == id) {
                    self.status =
                        value_text(g, param, None) + &released_text(&names, id, &released);
                }
                if let Some(snap) = snap {
                    self.snapped_with_end(&snap, Some((param, end)));
                }
            }
        }
    }

    /// [`App::set_piece_param`], merged into the last Undo step while `continuing`.
    /// Returns what it let go of, as [`released_text`] says it.
    fn set_piece_param_continuing(
        &mut self,
        id: u64,
        target: (&str, Option<&str>),
        value: Value,
        before: Document,
        continuing: bool,
    ) -> String {
        let (param, end) = target;
        let result = match end {
            Some(end) => adjust::set_end(&mut self.tab.doc, id, param, end, value),
            None => adjust::set(&mut self.tab.doc, id, param, value),
        };
        match result {
            Err(error) => {
                self.tab.doc = before;
                self.status = error;
                self.error = true;
                String::new()
            }
            Ok(_) => {
                let (seats, names) = (before.seats.clone(), before.clone());
                self.changed_continuing_anchored(before, continuing, end.map(|_| id));
                if self.error {
                    return String::new();
                }
                // Name what the commit let go of, a layout's reflow included.
                let released: Vec<Seat> = (seats.into_iter())
                    .filter(|s| !self.tab.doc.seats.contains(s))
                    .collect();
                let note = released_text(&names, id, &released);
                if let Some(g) = self.tab.doc.graphics.iter().find(|g| g.id == id) {
                    self.status = value_text(g, param, None) + &note;
                }
                note
            }
        }
    }

    /// Keyboard Connect, while it still applies: Select is the tool and the
    /// drawing is the one its joints were found in.
    pub(super) fn connecting(&self) -> Option<&Connect> {
        (self.tab.connect.as_ref()).filter(|c| self.tool == Tool::Select && c.base == self.tab.doc)
    }

    /// The selection holds an equipment piece.
    pub(super) fn pieces_selected(&self) -> bool {
        (self.tab.doc.graphics.iter())
            .any(|g| g.piece.is_some() && self.tab.selected.contains(&g.id))
    }

    /// The Properties card's Detach target, only when it is unambiguous.
    pub(super) fn selected_piece_detach(&self) -> Option<JointRef> {
        let doc = &self.tab.doc;
        // Properties needs at least one linked piece before showing its rows.
        if !doc.graphics.iter().any(|g| {
            self.tab.selected.contains(&g.id)
                && g.piece.as_ref().is_some_and(|p| p.linked.is_some())
        }) {
            return None;
        }
        let mut joints = vec![];
        if let [id] = self.tab.selected.as_slice() {
            let graphic = doc.graphics.iter().find(|g| g.id == *id)?;
            for port in solve::ports(graphic) {
                for partner in solve::partners(doc, &port.at) {
                    let joint = detach_joint(&port, &partner);
                    if !joints.contains(&joint) {
                        joints.push(joint);
                    }
                }
            }
        } else {
            for seat in &doc.seats {
                if self.tab.selected.contains(&seat.a.piece)
                    && self.tab.selected.contains(&seat.b.piece)
                {
                    let joint = seat_detach(doc, seat);
                    if !joints.contains(&joint) {
                        joints.push(joint);
                    }
                }
            }
        }
        (joints.len() == 1).then(|| joints.remove(0))
    }

    /// Keyboard Connect's status line: the joint shown and how to go on.
    fn connect_status(&mut self) {
        self.error = false;
        self.status = match &self.tab.connect {
            None => {
                self.error = true;
                "No free joint fits the selected pieces".into()
            }
            Some(c) => {
                let Some((s, _)) = c.shown() else {
                    return;
                };
                format!(
                    "Connect to the {} ({} of {}) · ↑↓ · Return · Esc",
                    joint_name(&self.tab.doc, s),
                    c.index + 1,
                    c.options.len()
                )
            }
        };
    }

    /// One click places one piece, centred on the pointer, as one Undo step.
    pub(super) fn place_piece(&mut self, at: Point, before: Document) {
        if self.tool != Tool::Equipment {
            return;
        }
        let Some(definition) = self.equipment.armed.clone() else {
            self.status = "Choose a piece in the Equipment panel".into();
            self.error = false;
            return;
        };
        let id = self.tab.doc.next_id();
        let scale = placed::world_per_mm(&self.tab.doc, placed::DEFAULT_PT_PER_MM);
        self.tab
            .doc
            .graphics
            .push(placed::graphic(id, definition, at, scale));
        self.tab.selected = vec![id];
        let reach = solve::REACH_PX / self.tab.camera.zoom;
        let snap = solve::snap(&mut self.tab.doc, &[id], reach, true);
        if snap
            .as_ref()
            .is_some_and(|s| !matches!(s.offer, Offer::Mismatch))
        {
            self.tab.selected = solve::closure(&self.tab.doc, &[id]);
        }
        self.changed(before);
        if self.error {
            return;
        }
        self.finish_equipment_placement(at);
        if let Some(snap) = snap {
            self.snapped(&snap);
        }
    }

    /// Lay the armed hose from `from` to `to` (one point for a click), its
    /// ends pushed onto barbs they reach, as one Undo step.
    pub(super) fn place_hose(&mut self, from: Point, to: Point, before: Document) {
        let Some(definition) = (self.equipment.armed.clone())
            .filter(|d| self.tool == Tool::Equipment && d.tube.is_some())
        else {
            return;
        };
        let reach = f64::from(solve::REACH_PX / self.tab.camera.zoom);
        let (id, barbs) =
            solve::hose::place_hose(&mut self.tab.doc, definition, xy(from), xy(to), reach);
        self.tab.selected = solve::closure(&self.tab.doc, &[id]);
        self.changed(before);
        if self.error {
            return;
        }
        self.finish_equipment_placement(to);
        self.status = hose_text(&self.tab.doc, &barbs);
    }

    /// Reveal the placed equipment without moving its anchor away from the
    /// pointer, unless the opening panel would cover that part of the canvas.
    fn finish_equipment_placement(&mut self, anchor: Point) {
        if self.equipment.repeat {
            return;
        }
        let was_open = self.inspector_open;
        let old_width = self.inspector_docked_width();
        let old_viewport = self.viewport;
        self.select_tool(Tool::Select);
        self.inspector_open = true;
        self.inspector_tab = InspectorTab::Properties;
        if !was_open {
            self.preserve_inspector_page_position(old_width, old_viewport);
            self.pan_inspector_covered_anchor(anchor);
        }
    }

    /// Drag a hose's end or middle, as one Undo step.
    pub(super) fn drag_hose(
        &mut self,
        id: u64,
        grip: solve::hose::Grip,
        to: Point,
        before: Document,
    ) {
        let reach = f64::from(solve::REACH_PX / self.tab.camera.zoom);
        let barb = solve::hose::drag(&mut self.tab.doc, id, grip, xy(to), reach);
        self.changed(before);
        if !self.error && grip != solve::hose::Grip::Middle {
            self.status = hose_text(&self.tab.doc, barb.as_slice());
        }
    }

    /// Say what a snap did once it is committed.
    pub(super) fn snapped(&mut self, snap: &Snap) {
        self.snapped_with_end(snap, None);
    }

    fn snapped_with_end(&mut self, snap: &Snap, end: Option<(&str, &str)>) {
        self.equipment.reducer = None;
        if matches!(snap.offer, Offer::Reducer(_)) {
            let base = self.tab.doc.clone();
            let selected = if end.is_some() {
                vec![snap.moving.at.piece]
            } else {
                self.tab.selected.clone()
            };
            self.equipment.reducer = Some(ReducerSuggestion {
                epoch: self.tab.file_epoch,
                base: base.clone(),
                selected: selected.clone(),
                candidate: None,
                snap: snap.clone(),
            });
            self.inspector_open = true;
            self.inspector_tab = InspectorTab::Properties;
            let mut candidate = base.clone();
            let inserted = match end {
                Some((param, end)) => adjust::connect_end(
                    &mut candidate,
                    snap.moving.at.piece,
                    param,
                    end,
                    &snap.target.at,
                ),
                None => solve::connect(
                    &mut candidate,
                    &snap.reducer_ids,
                    &snap.target.at,
                    &snap.moving.at,
                ),
            };
            if let Some(inserted) = inserted {
                let anchor = snap.moving.at.piece;
                let reconciled = match end {
                    Some(_) => reshiki::transaction::reconcile_with_layout_anchor(
                        &mut candidate,
                        base.clone(),
                        anchor,
                    ),
                    None => reshiki::transaction::reconcile(&mut candidate, base.clone()),
                };
                let kept = solve::partner(&candidate, &snap.moving.at).is_some()
                    && solve::partner(&candidate, &snap.target.at).is_some();
                let poses =
                    end.is_none_or(|(_, end)| end_placements_kept(&base, &candidate, anchor, end));
                if let Ok(reconciled) = reconciled
                    && kept
                    && poses
                    && base.seats.iter().all(|seat| candidate.seats.contains(seat))
                {
                    self.equipment.reducer = Some(ReducerSuggestion {
                        epoch: self.tab.file_epoch,
                        base,
                        selected,
                        candidate: Some((candidate, reconciled)),
                        snap: inserted,
                    });
                }
            }
        }
        let doc = &self.tab.doc;
        let moving = joint_name(doc, &snap.moving.at);
        let target = joint_name(doc, &snap.target.at);
        let kept = solve::partner(doc, &snap.moving.at).is_some();
        self.status = match &snap.offer {
            // A lasting layout can move a piece away again as it settles.
            Offer::Seat | Offer::Adapter(_) if !kept => {
                format!("The layout moved the {moving}, so it is not seated")
            }
            Offer::Seat if snap.target.hold().is_some() => {
                let (held, holder) = if snap.target.gender == Gender::F {
                    (&snap.target, &snap.moving)
                } else {
                    (&snap.moving, &snap.target)
                };
                let through = held.hold() == Some(HoldKind::TubeSpan);
                let (held, holder) = (joint_name(doc, &held.at), joint_name(doc, &holder.at));
                if through {
                    format!("The {held} passes through the {holder}")
                } else if snap.target.hold() == Some(HoldKind::Rail)
                    || snap.moving.hold() == Some(HoldKind::Rail)
                {
                    format!("Mounted the {holder} on the {held}")
                } else {
                    format!("The {holder} holds the {held}")
                }
            }
            Offer::Seat => format!("Seated the {moving} on the {target}"),
            Offer::Clip => format!("Clipped the {target}"),
            Offer::Adapter(d) => {
                format!("Inserted the {}", title(d).to_lowercase())
            }
            Offer::Reducer(_) => snap_text(doc, snap),
            Offer::Mismatch => snap_text(doc, snap),
        };
        self.error = false;
    }

    pub(super) fn equipment_panel(&self) -> Element<'_, Message> {
        let state = &self.equipment;
        let libraries = &state.libraries;
        let entries = &libraries.entries;
        let armed = self.armed_piece();
        let is_armed = |e: &Entry| armed.is_some_and(|a| Arc::ptr_eq(a, &e.definition));
        // A piece shown beside another revision names its revision; one
        // that shares its ID and revision with a different piece names its
        // library, and its content when the library is the same.
        let label = |e: &Entry| {
            let d = &e.definition;
            let mut out = family_title(d, entries);
            let same_id = || {
                entries
                    .iter()
                    .filter(|o| o.definition.id == d.id && o.key != e.key)
            };
            if same_id().any(|o| o.definition.revision != d.revision) {
                out.push_str(&format!(" · revision {}", d.revision));
            }
            if let Some(o) = same_id().find(|o| o.definition.revision == d.revision) {
                let library = libraries.name(e.source);
                out.push_str(&if o.source == e.source {
                    format!(" ({library} · {})", &e.key[e.key.len().saturating_sub(6)..])
                } else {
                    format!(" ({library})")
                });
            }
            out
        };
        let on_shelf: Vec<&Entry> = (entries.iter())
            .filter(|e| state.shelf.is_none_or(|s| e.in_library(s)))
            .collect();
        // Searching looks through both shelves; browsing shows one.
        let searching = !state.query.trim().is_empty();
        let in_scope = |e: &&Entry| searching || gas_line(&e.definition) == state.gas_line;
        let mut categories = vec![Filter(None)];
        for e in on_shelf.iter().filter(|e| in_scope(e)) {
            if !categories.contains(&Filter(Some(e.definition.category))) {
                categories.push(Filter(Some(e.definition.category)));
            }
        }
        // Chips keep the order of the category list, whatever comes first.
        categories.sort_by_key(|f| f.0.map(|c| c as u8));
        // A category the shelf, library or search no longer holds shows all.
        let category = if categories.contains(&state.category) {
            state.category
        } else {
            Filter(None)
        };
        let scope = |gas: bool, name: &'static str| {
            let on = shelf_checked(state, gas);
            reshiki::accessibility::button(
                format!(
                    "equipment-shelf-{}",
                    if gas { "gas-line" } else { "glassware" }
                ),
                name,
                text(name).size(12).width(Length::Fill).center(),
            )
            .checked(on)
            .width(Length::Fill)
            .padding([4, 6])
            .style(segment(on))
            .on_press(Message::Equipment(Action::GasLine(gas)))
        };
        let chips = row(categories.into_iter().map(|f| {
            let on = category == f;
            reshiki::accessibility::button(
                format!(
                    "equipment-category-{}",
                    f.chip().to_lowercase().replace(' ', "-")
                ),
                f.to_string(),
                text(f.chip()).size(11),
            )
            .checked(on)
            .padding([3, 8])
            .style(control(on))
            .on_press(Message::Equipment(Action::Category(f)))
            .into()
        }))
        .spacing(4);
        let mut body = column![
            row![
                section("Equipment").width(Length::Fill),
                command("Done", Message::Equipment(Action::Close)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            container(row![scope(false, "Glassware"), scope(true, "Gas line")].spacing(2))
                .padding(2)
                .width(Length::Fill)
                .style(segment_track),
            crate::appearance::text_input("Search names and keywords…", &state.query)
                .on_input(|s| Message::Equipment(Action::Search(s)))
                .size(12)
                .padding(8),
            chips.wrap().vertical_spacing(4),
        ]
        .spacing(8);
        // The library list matters once the user has pieces of their own or a
        // linked lab folder.
        if show_library_menu(state) {
            let shelves = libraries.shelves();
            let shelf = shelves.iter().find(|s| s.source == state.shelf).cloned();
            body = body.push(
                crate::appearance::pick_list(shelves, shelf, |s| {
                    Message::Equipment(Action::Shelf(s))
                })
                .text_size(12)
                .padding(6)
                .width(Length::Fill),
            );
        }
        if let Some(d) = armed {
            let armed_entry = (entries.iter()).find(|e| Arc::ptr_eq(&e.definition, d));
            let source = armed_entry.map_or(Source::BuiltIn, |e| e.source);
            // The options come from the whole family in the library shown,
            // whatever the search shows.
            let library = state.shelf.unwrap_or(source);
            let sizes: Vec<&Entry> = (entries.iter())
                .filter(|e| e.in_library(library) && e.definition.family == d.family)
                .collect();
            let choices = options(&sizes);
            let mut heading = column![text(family_title(d, entries)).size(14)].spacing(2);
            let fixed = fixed_specs(d, &choices);
            if !fixed.is_empty() {
                heading = heading.push(text(fixed).size(12).style(muted_text));
            }
            let mut card = column![heading].spacing(8);
            for (key, values) in choices {
                let current = d.variant.get(&key).cloned().unwrap_or_default();
                let choices = row(values.iter().filter_map(|value| {
                    let on = *value == current;
                    // The checked value keeps the armed piece, revision and all.
                    let target = if on {
                        armed_entry?
                    } else {
                        with_value(&sizes, &d.variant, &key, value)?
                    };
                    let shown = option_value(&key, value);
                    Some(
                        reshiki::accessibility::button(
                            format!("equipment-option-{key}-{}", target.key),
                            format!("{} {shown}", option_name(&key)),
                            text(shown).size(11),
                        )
                        .checked(on)
                        .padding([4, 7])
                        .style(segment(on))
                        .on_press(Message::Equipment(Action::Arm(target.key.clone())))
                        .into(),
                    )
                }))
                .spacing(2);
                card = card.push(
                    row![
                        text(option_name(&key)).size(12).width(64),
                        container(choices.width(Length::Fill).wrap().vertical_spacing(2))
                            .width(Length::Fill)
                            .padding(2)
                            .style(segment_track),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
            }
            // Copies with the same sizes differ by revision, then by content.
            let twins: Vec<&Entry> = (sizes.iter().copied())
                .filter(|e| e.definition.variant == d.variant)
                .collect();
            if twins.len() > 1 {
                let versions = row(twins.iter().map(|e| {
                    let mut name = format!("r{}", e.definition.revision);
                    if (twins.iter())
                        .any(|o| o.key != e.key && o.definition.revision == e.definition.revision)
                    {
                        let hash = e.key.rsplit('#').next().unwrap_or_default();
                        name.push_str(&format!(" · {}", hash.get(..6).unwrap_or(hash)));
                    }
                    reshiki::accessibility::button(
                        format!("equipment-version-{}", e.key),
                        format!("{} · {name}", label(e)),
                        text(name).size(11),
                    )
                    .checked(is_armed(e))
                    .padding([4, 7])
                    .style(segment(is_armed(e)))
                    .on_press(Message::Equipment(Action::Arm(e.key.clone())))
                    .into()
                }))
                .spacing(2);
                card = card.push(
                    row![
                        text("Version").size(12).width(64),
                        container(versions.width(Length::Fill).wrap().vertical_spacing(2))
                            .width(Length::Fill)
                            .padding(2)
                            .style(segment_track),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
            }
            card = card.push(
                column![
                    checkbox(state.repeat)
                        .label("Keep placing")
                        .text_size(12)
                        .size(14)
                        .on_toggle(|v| Message::Equipment(Action::Repeat(v))),
                    text(if state.repeat {
                        "Click again to add another copy. Esc stops."
                    } else {
                        "Click the drawing to place. Esc cancels."
                    })
                    .size(11)
                    .style(muted_text),
                ]
                .spacing(4),
            );
            if source != Source::BuiltIn {
                let mut line = row![
                    text(format!(
                        "{} · revision {}",
                        libraries.name(source),
                        d.revision
                    ))
                    .size(11)
                    .style(muted_text)
                    .width(Length::Fill)
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if source == Source::Mine {
                    line = line.push(command(
                        "Remove",
                        Message::Equipment(Action::Remove(placed::key(d))),
                    ));
                }
                card = card.push(line);
            }
            body = body.push(super::inspector::card(container(card).padding(12)));
        }
        // Each family of each library once, as a card; sizes are chosen above.
        let mut families: Vec<Vec<&Entry>> = Vec::new();
        for e in on_shelf.into_iter().filter(|e| {
            in_scope(e)
                && category.0.is_none_or(|c| c == e.definition.category)
                && matches(&e.definition, &state.query)
        }) {
            match families.iter_mut().find(|sizes| {
                // A library shown alone keeps its shared copies with its own sizes.
                sizes.first().is_some_and(|first| {
                    state.shelf.unwrap_or(first.source) == state.shelf.unwrap_or(e.source)
                        && first.definition.family == e.definition.family
                })
            }) {
                Some(sizes) => sizes.push(e),
                None => families.push(vec![e]),
            }
        }
        let sizes: usize = families.iter().map(Vec::len).sum();
        body = body.push(horizontal_line()).push(
            text(browser_count(families.len(), sizes))
                .size(11)
                .style(muted_text),
        );
        let theme = self.tab.doc.canvas_theme;
        let wanted = armed.map(|d| d.variant.clone()).unwrap_or_default();
        let cards = families.iter().filter_map(|sizes| {
            // The armed size, or the one closest to it, so a card shows the
            // joint size the user is working in.
            let shown = (sizes.iter().copied().find(|e| is_armed(e)))
                .or_else(|| closest(sizes, &wanted))?;
            let on = sizes.iter().any(|e| is_armed(e));
            let caption = label(shown);
            let preview: Element<'_, Message> =
                canvas(crate::canvas::EquipmentThumbnail(shown.thumbnail(theme)))
                    .width(CARD_WIDTH - 2. * CARD_INSET)
                    .height(CARD_PREVIEW)
                    .into();
            Some(
                hover_hint(
                    reshiki::accessibility::button(
                        format!("equipment-{}", shown.key),
                        caption.clone(),
                        column![
                            preview,
                            // Reserve three lines, but allow longer library names to wrap.
                            row![
                                iced::widget::Space::new().height(39),
                                text(caption)
                                    .size(11)
                                    .align_x(Alignment::Center)
                                    .line_height(1.15)
                                    .width(Length::Fill),
                            ],
                        ]
                        .spacing(6),
                    )
                    .checked(on)
                    .padding(CARD_INSET)
                    .width(CARD_WIDTH)
                    .style(move |theme, status| {
                        let mut style = control(on)(theme, status);
                        if !on {
                            let colors = crate::appearance::panel_colors(theme);
                            style.background.get_or_insert(colors.card.into());
                            style.border.color = colors.border;
                        }
                        style
                    })
                    .on_press(Message::Equipment(Action::Arm(shown.key.clone()))),
                    named(&shown.definition),
                    tooltip::Position::Bottom,
                )
                .into(),
            )
        });
        body = body.push(row(cards).spacing(8).wrap().vertical_spacing(8));
        if families.is_empty() {
            body = body.push(
                text("No matching equipment. Try another search, category or library.")
                    .size(12)
                    .style(muted_text),
            );
        }
        body.push(self.libraries_section()).into()
    }

    fn piece_param<'a>(
        &self,
        g: &'a Graphic,
        param: &'a Param,
        current: &Value,
    ) -> Option<Element<'a, Message>> {
        let id = g.id;
        let param_id = param.id();
        let label = param.names().get("en").map_or(param_id, String::as_str);
        if let Value::Number(value) = current
            && g.piece
                .as_ref()
                .and_then(|piece| piece.linked.as_ref())
                .and_then(|definition| definition.tube_spec.as_ref())
                .is_some_and(|spec| spec.length.params.iter().any(|p| p == param_id))
        {
            return Some(self.cut_length_input(g.id, param_id, label, *value));
        }
        let (range, step, value) = match (param, current) {
            (Param::States { states, .. }, Value::State(current)) => {
                let choices = row(states.iter().map(|state| {
                    let label = state.names.get("en").unwrap_or(&state.id);
                    let selected = &state.id == current;
                    reshiki::accessibility::button(
                        format!("equipment-param-{id}-{param_id}-{}", state.id),
                        label.as_str(),
                        text(label.as_str()).size(11),
                    )
                    .checked(selected)
                    .padding([4, 6])
                    .style(segment(selected))
                    .on_press(Message::Equipment(Action::Param {
                        id,
                        param: param_id.into(),
                        value: Value::State(state.id.clone()),
                    }))
                    .into()
                }))
                .spacing(2);
                return Some(
                    row![
                        text(label).size(12).width(Length::FillPortion(1)),
                        container(choices.wrap())
                            .width(Length::FillPortion(3))
                            .padding(2)
                            .style(segment_track),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .into(),
                );
            }
            (Param::Range { min, max, unit, .. }, Value::Number(value)) => {
                let step = match unit {
                    Unit::Deg => 1.,
                    Unit::Mm => 0.5,
                    Unit::Fraction => 0.01,
                };
                (*min..=*max, step, *value)
            }
            (Param::Fill { .. }, Value::Number(value)) => (0. ..=1., 0.01, *value),
            _ => return None,
        };
        let shown = value_text(g, param_id, Some(&Value::Number(value)));
        let shown = shown
            .rsplit_once(": ")
            .map_or(shown.as_str(), |(_, value)| value);
        let param_id = param_id.to_owned();
        let slider = slider(range, value, move |value| {
            Message::Equipment(Action::Slide {
                id,
                param: param_id.clone(),
                value,
            })
        })
        .step(step)
        .on_release(Message::Equipment(Action::SlideEnd));
        Some(
            column![
                row![
                    text(label).size(12).width(Length::Fill),
                    text(shown.to_owned()).size(11).style(muted_text),
                ]
                .align_y(Alignment::Center),
                slider,
            ]
            .spacing(4)
            .into(),
        )
    }

    /// The selected pieces' details and controls. Pieces are always illustration.
    pub(super) fn piece_card(&self) -> Option<Element<'_, Message>> {
        let pieces: Vec<_> = (self.tab.selected.iter())
            .filter_map(|id| {
                let g = self.tab.doc.graphics.iter().find(|g| g.id == *id)?;
                let piece = g.piece.as_ref()?;
                Some((g, piece, piece.linked.as_ref()?))
            })
            .collect();
        let (heading, detail) = match pieces.as_slice() {
            [] => return None,
            [(_, piece, d)] if piece.tube_route.is_some() => (
                title(d).to_owned(),
                d.variant.get("tube_od").map_or_else(
                    || "Custom bends".to_owned(),
                    |size| format!("Custom bends · {size}"),
                ),
            ),
            // A library piece names its revision, so the one exported or
            // updated is plain.
            [(_, _, d)] if d.id.starts_with("reshiki/") => (title(d).to_owned(), size(d)),
            [(_, _, d)] => (
                title(d).to_owned(),
                format!("{} · revision {}", size(d), d.revision),
            ),
            many => (format!("{} equipment pieces", many.len()), String::new()),
        };
        let mut body = column![
            section("Equipment"),
            text(heading).size(14),
            text(detail).size(12).style(muted_text),
            row![
                text("Purpose").size(12).width(Length::Fill),
                text("Illustration · Picture only")
                    .size(11)
                    .style(muted_text),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(6);
        if let Some(offer) = self.reducer_suggestion()
            && let Offer::Adapter(d) | Offer::Reducer(d) = &offer.snap.offer
        {
            let label = if offer.candidate.is_some() {
                "Insert reducer"
            } else {
                "Place reducer…"
            };
            body = body
                .push(text(format!("Different tube diameters · {}", name(d))).size(12))
                .push(
                    accessible_command("equipment-insert-reducer", label, label)
                        .on_press(Message::Equipment(Action::InsertReducer)),
                );
            if offer.candidate.is_none() {
                body = body.push(
                    text("Place the reducer manually to keep the existing apparatus in position.")
                        .size(11)
                        .style(muted_text),
                );
            }
        }
        let movable: Vec<_> = pieces
            .iter()
            .copied()
            .filter(|(_, _, d)| d.params.iter().any(|p| !matches!(p, Param::Color { .. })))
            .collect();
        if !movable.is_empty() {
            body = body.push(section("Movable parts"));
            for &(g, piece, d) in &movable {
                let Ok(values) = resolve(d, &piece.params) else {
                    continue;
                };
                if movable.len() > 1 {
                    body = body.push(text(name(d)).size(12));
                }
                for param in &d.params {
                    if piece.tube_route.is_some()
                        && d.tube_spec.as_ref().map_or_else(
                            || matches!(param, Param::Range { unit: Unit::Mm, .. }),
                            |spec| spec.length.params.iter().any(|id| id == param.id()),
                        )
                    {
                        continue;
                    }
                    if let Some(current) = values.get(param.id())
                        && let Some(control) = self.piece_param(g, param, current)
                    {
                        body = body.push(control);
                    }
                }
                let show_cut_length = piece.tube_route.is_some()
                    || d.tube_spec
                        .as_ref()
                        .is_some_and(|spec| spec.length.params.len() > 1);
                if show_cut_length
                    && let Ok(Some(length)) =
                        reshiki::equipment::parts_list::graphic_cut_length_mm(g)
                {
                    body = body.push(
                        text(format!("Cut length {length:.2} mm"))
                            .size(11)
                            .style(muted_text),
                    );
                }
            }
        }
        // One piece: each joint and hold, what is seated on it, and Detach.
        // A rod lists every clamp on it.
        if let [id] = self.tab.selected.as_slice()
            && let Some(g) = self.tab.doc.graphics.iter().find(|g| g.id == *id)
        {
            let doc = &self.tab.doc;
            for port in solve::ports(g) {
                let name = format!("{} · {}", port.at.joint.replace('-', " "), port.size());
                let partners = solve::partners(doc, &port.at);
                if partners.is_empty() {
                    body = body.push(column![
                        text(name).size(12),
                        text("Free").size(11).style(muted_text)
                    ]);
                    continue;
                }
                for (i, partner) in partners.iter().enumerate() {
                    // Detach names the side a rod's seat is one of many on.
                    let joint = detach_joint(&port, partner);
                    let mut lines = column![];
                    if i == 0 {
                        lines = lines.push(text(name.clone()).size(12));
                    }
                    body = body.push(
                        row![
                            lines
                                .push(
                                    text(seat_state(doc, &port, partner))
                                        .size(11)
                                        .style(muted_text)
                                )
                                .width(Length::Fill),
                            command("Detach", Message::Equipment(Action::Detach(joint))),
                        ]
                        .align_y(Alignment::Center),
                    );
                }
            }
        }
        // An assembly: each seat in it, with Detach.
        if self.tab.selected.len() > 1 {
            body = body.push(
                text("Click a piece again for its own joints and library actions.")
                    .size(11)
                    .style(muted_text),
            );
            let doc = &self.tab.doc;
            let seats: Vec<_> = (doc.seats.iter())
                .filter(|s| {
                    self.tab.selected.contains(&s.a.piece) && self.tab.selected.contains(&s.b.piece)
                })
                .collect();
            for seat in &seats {
                // A rod holds many: detach the other side.
                let joint = seat_detach(doc, seat);
                let clip = if seat.clip.is_some() {
                    " · clipped"
                } else {
                    ""
                };
                body = body.push(
                    row![
                        text(format!(
                            "{} · {}{clip}",
                            joint_name(doc, &seat.a),
                            joint_name(doc, &seat.b)
                        ))
                        .size(12)
                        .width(Length::Fill),
                        command("Detach", Message::Equipment(Action::Detach(joint))),
                    ]
                    .align_y(Alignment::Center),
                );
            }
            if solve::unclipped(doc, &self.tab.selected) > 0 {
                body = body.push(hover_hint(
                    command(
                        "Add clips to all joints",
                        Message::Equipment(Action::AddClips),
                    ),
                    "A joint clip of the right size on every ground-glass joint without one",
                    tooltip::Position::Left,
                ));
            }
        }
        // One kind of piece: keep it, export it, or update it.
        if let [(_, _, d), rest @ ..] = pieces.as_slice()
            && rest
                .iter()
                .all(|(_, _, o)| placed::key(o) == placed::key(d))
        {
            body = body.push(self.piece_library_rows(d));
        }
        if self.pieces_selected() {
            body = body.push(command(
                "Insert equipment parts list",
                Message::Equipment(Action::PartsList),
            ));
            body = body.push(hover_hint(
                command("Connect…", Message::Equipment(Action::Connect)),
                "Seat on a free joint nearby (J)",
                tooltip::Position::Left,
            ));
        }
        Some(super::inspector::card(container(body).padding(12)))
    }
}

pub(super) mod bend;
mod cut_length;
mod parts_list;
pub(super) use cut_length::Draft as CutLengthDraft;
pub use cut_length::Target as CutLengthTarget;

#[cfg(test)]
mod tests;
