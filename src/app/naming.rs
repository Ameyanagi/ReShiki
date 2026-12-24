//! Per-document local name parsing, editable previews and rule-based name generation.
use super::workspace::{accessible_checkbox, accessible_command, hover_hint, muted_text, section};
use super::{App, InspectorTab, Message};
use crate::canvas::layered::canvas;
use crate::canvas::{Camera, Edit, MoleculeCanvas, PreviewStyles, Tool};
use iced::widget::{Space, column, container, row, scrollable, text};
mod aliases;
mod import_dock;
mod online;
pub use aliases::{AliasAction, AliasTarget};
mod locants;
mod molecule_label;
mod preview;
use iced::{Element, Length, Task};
pub use locants::LocantTarget;
use reshiki::accessibility::{button, text_input};
use reshiki::{
    chemistry::document::DrawingOptions,
    document::{Document, Point},
    editing,
    engine::{LocalEngine, Request},
    naming::{self, Record},
};
use std::collections::HashMap;

const PANEL_INTRO: &str = "Parse names locally, or confirm an online lookup.";
const NAME_HINT: &str = "Ambiguous names and unsupported stereo are rejected.";
const PREVIEW_HINT: &str = "Drag atoms to arrange the layout.";
const STRUCTURE_HINT: &str = "One complete molecule or a charge-balanced salt.";
const MULTICOMPONENT_HINT: &str =
    "Components are inserted separately. A name below is unavailable for this result.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ticket {
    epoch: u64,
    revision: u64,
    serial: u64,
}
impl Ticket {
    fn is_current(self, revision: u64, epoch: u64) -> bool {
        self.revision == revision && self.epoch == epoch
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Request(Ticket),
    Online(Ticket),
    Preview(Ticket),
    Generate(Ticket),
    Caption(Ticket),
    Import {
        ticket: Ticket,
        add_caption: bool,
        placement: super::engine_jobs::InsertPlacement,
    },
}
impl Pending {
    fn ticket(self) -> Ticket {
        match self {
            Self::Request(ticket)
            | Self::Online(ticket)
            | Self::Preview(ticket)
            | Self::Generate(ticket)
            | Self::Caption(ticket)
            | Self::Import { ticket, .. } => ticket,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Action {
    /// Repaint browser worker readiness while a local naming request runs.
    #[cfg(target_arch = "wasm32")]
    Refresh,
    Name(String),
    PeptideSequence(bool),
    ClearName,
    Cancel,
    Resolve,
    AskOnline,
    ConfirmOnline(u64),
    DismissOnline,
    OpenOnlineSource,
    Generate,
    WriteUnknownStereo(bool),
    ShowMoleculeName(Vec<u64>),
    HideMoleculeName(Vec<u64>),
    Smiles(String),
    UpdatePreview,
    RestorePreview,
    PreviewEdit(Edit),
    Acknowledge(bool),
    Insert,
    InsertName,
    AddNameBelow(bool),
    NumberByLocants(bool),
    HoverLocant {
        target: LocantTarget,
        token: usize,
        locant: String,
        hovered: bool,
    },
    PreviewOpen(bool),
    DetailsOpen(bool),
    CopyName,
    CopyFormattedName,
    Caption,
    Alias(AliasAction),
    /// Selects this molecule and opens the Chemical names inspector.
    OpenPanel(Vec<u64>),
    Finished(Ticket, Box<Result<Outcome, naming::Error>>),
    /// Generated names retain the exact input used by the bounded worker.
    Generated(
        Ticket,
        Box<Result<(naming::Identity, Record), naming::Error>>,
    ),
    /// The Molecular properties Name field of this molecule, before Return.
    NameDraft(Vec<u64>, String),
    /// Name this molecule in its property caption; empty is automatic.
    Rename(Vec<u64>, String),
    /// Show or hide this molecule's name row (Show chemical name).
    NameRow(Vec<u64>),
    /// The automatic name of a property caption's structure.
    CaptionNamed(String, Box<Result<Outcome, naming::Error>>),
}

#[derive(Debug, Clone)]
// Message::Finished already boxes each outcome once. Only 64-bit targets
// reach the lint's size threshold.
#[allow(clippy::large_enum_variant)]
pub enum Outcome {
    Names(Vec<Record>, Option<Box<Preview>>),
    Preview(Box<Preview>),
    Structure(Record),
}

#[derive(Debug, Clone)]
pub struct Preview {
    record: Record,
    document: Document,
    warnings: Vec<String>,
    selected: Vec<u64>,
    camera: Camera,
    /// The graph the preview is allowed to insert, separate from source text.
    identity: String,
    /// The identity as editable SMILES, without private biaryl axis maps.
    smiles: String,
    modified: bool,
    /// Each atom's displayed parent locant from the parsed name.
    locants: HashMap<u64, String>,
}
impl Preview {
    fn new(record: Record, document: Document, warnings: Vec<String>, identity: String) -> Self {
        let (lo, hi) = document.bounds();
        Self {
            modified: identity != record.canonical_smiles,
            smiles: naming::plain_smiles(&identity),
            locants: locants::display_locants(&record, &document),
            record,
            document,
            warnings,
            identity,
            selected: vec![],
            camera: Camera {
                center: Point::new((lo.x + hi.x) / 2., (lo.y + hi.y) / 2.),
                zoom: (260. / (hi.x - lo.x + 50.).max(100.))
                    .min(140. / (hi.y - lo.y + 50.).max(100.))
                    .min(1.5),
            },
        }
    }

    fn needs_acknowledgement(&self) -> bool {
        !self.record.warnings.is_empty() || !self.warnings.is_empty()
    }

    fn is_multicomponent(&self) -> bool {
        self.identity.contains('.')
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    Retry,
    Unsupported,
    Failed,
    Info,
}

#[derive(Debug, Clone)]
struct Notice {
    kind: NoticeKind,
    detail: String,
}
impl Notice {
    fn new(kind: NoticeKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }

    fn summary(&self) -> &str {
        match self.kind {
            NoticeKind::Retry | NoticeKind::Info => &self.detail,
            NoticeKind::Unsupported => {
                "Name not supported locally or ambiguous. Try a systematic name, or choose Look up online."
            }
            NoticeKind::Failed => "Could not import this name. See Details.",
        }
    }
}
impl From<naming::Error> for Notice {
    fn from(error: naming::Error) -> Self {
        match error {
            naming::Error::Rejected(detail) => Self::new(NoticeKind::Unsupported, detail),
            naming::Error::Disconnected(detail) => Self::new(NoticeKind::Failed, detail),
            naming::Error::Worker(detail) => Self::new(NoticeKind::Failed, detail),
            naming::Error::Cancelled(detail) => Self::new(NoticeKind::Retry, detail),
        }
    }
}

pub(super) struct State {
    name: String,
    peptide_sequence: bool,
    local_cancel: Option<naming::Cancel>,
    pending: Option<Pending>,
    serial: u64,
    candidates: Vec<Record>,
    preview: Option<Preview>,
    smiles: String,
    acknowledged: bool,
    pub(super) structure: Option<(Ticket, Record)>,
    /// The atoms Generate named, and their parent locants once named.
    structure_atoms: Vec<u64>,
    structure_identity: Option<naming::Identity>,
    structure_locants: HashMap<u64, String>,
    structure_error: Option<String>,
    notice: Option<Notice>,
    label_target: Option<Vec<u64>>,
    add_name_below: bool,
    number_by_locants: bool,
    locant_hover: Option<locants::Hover>,
    preview_open: bool,
    details_open: bool,
    import_alias: Option<usize>,
    online_confirmation: Option<(u64, String)>,
    /// The structure whose automatic caption name is being generated.
    pub(super) caption_pending: Option<String>,
    /// Structures the generator could not name, with the reason.
    pub(super) caption_failed: HashMap<String, String>,
    /// Generated names, so Undo and Redo do not ask again.
    pub(super) caption_names: HashMap<String, String>,
    pub(super) name_draft: Option<(Vec<u64>, String)>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            name: String::new(),
            peptide_sequence: false,
            local_cancel: None,
            pending: None,
            serial: 0,
            candidates: vec![],
            preview: None,
            smiles: String::new(),
            acknowledged: false,
            structure: None,
            structure_atoms: vec![],
            structure_identity: None,
            structure_locants: HashMap::new(),
            structure_error: None,
            notice: None,
            label_target: None,
            add_name_below: true,
            number_by_locants: false,
            locant_hover: None,
            preview_open: false,
            details_open: false,
            import_alias: None,
            online_confirmation: None,
            caption_pending: None,
            caption_failed: HashMap::new(),
            caption_names: HashMap::new(),
            name_draft: None,
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        if let Some(cancel) = &self.local_cancel {
            cancel.stop();
        }
    }
}
impl State {
    #[cfg(test)]
    pub(super) fn input_name(&self) -> &str {
        &self.name
    }

    pub(super) fn is_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Whether the pending request adds a structure or name to the drawing.
    #[cfg(any(target_arch = "wasm32", test))]
    pub(super) fn is_inserting(&self) -> bool {
        matches!(
            self.pending,
            Some(Pending::Import { .. } | Pending::Caption(_))
        )
    }

    fn stop_request(&mut self) {
        self.locant_hover = None;
        self.online_confirmation = None;
        if let Some(cancel) = self.local_cancel.take() {
            cancel.stop();
        }
        self.serial = self.serial.wrapping_add(1);
        self.pending = None;
        self.label_target = None;
    }

    pub(super) fn invalidate_name(&mut self) {
        self.stop_request();
        self.candidates.clear();
        self.preview = None;
        self.notice = None;
        self.acknowledged = false;
        self.import_alias = None;
    }
    fn set_preview(&mut self, preview: Preview) {
        self.locant_hover = None;
        self.smiles = preview.smiles.clone();
        self.acknowledged = false;
        self.import_alias = None;
        if preview.is_multicomponent() {
            self.notice = Some(Notice::new(NoticeKind::Info, MULTICOMPONENT_HINT));
        }
        self.preview = Some(preview);
    }

    fn name_to_resolve(&self) -> Result<String, naming::Error> {
        if self.peptide_sequence {
            naming::peptide_sequence(&self.name)
        } else {
            Ok(self.name.clone())
        }
    }
}

async fn prepare_preview(
    engine: LocalEngine,
    record: Record,
    smiles: String,
    options: DrawingOptions,
) -> Result<Preview, naming::Error> {
    let (identity, mut request) = match record.prepared.as_ref().filter(|_| smiles == record.smiles)
    {
        Some(prepared) => (
            record.canonical_smiles.clone(),
            Request::import_prepared(prepared.clone()),
        ),
        None => (
            naming::canonical_smiles(&smiles).map_err(naming::Error::Rejected)?,
            Request::import("naming_smiles", &smiles),
        ),
    };
    request.drawing_options = Some(options);
    let response = engine
        .request(request)
        .await
        .map_err(naming::Error::Worker)?;
    let mut document = response
        .document
        .ok_or_else(|| naming::Error::Worker("The parser returned no editable drawing".into()))?;
    if identity.contains('.') {
        arrange_name_components(&mut document);
    }
    let actual = naming::structure_smiles(&document).map_err(naming::Error::Rejected)?;
    naming::verify_identity(&identity, &actual).map_err(naming::Error::Rejected)?;
    Ok(Preview::new(record, document, response.warnings, identity))
}

/// Name imports put cations first, keeping the source order otherwise, with
/// enough horizontal space for labels. General depiction can stack fragments
/// vertically to make a compact drawing.
fn arrange_name_components(document: &mut Document) {
    let mut seen = std::collections::HashSet::new();
    let mut components = document
        .atoms
        .iter()
        .filter_map(|atom| {
            if seen.contains(&atom.id) {
                return None;
            }
            let atoms = reshiki::molecule_names::component(document, atom.id);
            seen.extend(atoms.iter().copied());
            Some(atoms)
        })
        .collect::<Vec<_>>();
    // Put cations first to match the conventional order used in salt names.
    components.sort_by_key(|atoms| {
        atoms
            .iter()
            .filter_map(|&id| document.atom(id))
            .map(|atom| atom.charge)
            .sum::<i32>()
            <= 0
    });
    let component_order: HashMap<_, _> = components
        .iter()
        .enumerate()
        .flat_map(|(index, atoms)| atoms.iter().map(move |&id| (id, index)))
        .collect();
    document
        .atoms
        .sort_by_key(|atom| component_order.get(&atom.id).copied().unwrap_or(usize::MAX));
    let mut previous = None;
    let gap = document.drawing_style.bond_length_world;
    for atoms in components {
        let Some((lo, hi)) = reshiki::scene::selection_bounds(document, &atoms) else {
            continue;
        };
        let center_y = (lo.y + hi.y) / 2.;
        if let Some((right, baseline)) = previous {
            let dx = right + gap - lo.x;
            document.translate(&atoms, dx, baseline - center_y);
            previous = Some((hi.x + dx, baseline));
        } else {
            previous = Some((hi.x, center_y));
        }
    }
}

async fn resolve_preview(
    engine: LocalEngine,
    name: String,
    cancel: naming::Cancel,
    options: DrawingOptions,
) -> Result<Outcome, naming::Error> {
    let record = naming::resolve_name(&name, cancel).await?;
    let preview = prepare_preview(engine, record.clone(), record.smiles.clone(), options).await?;
    Ok(Outcome::Names(vec![record], Some(Box::new(preview))))
}

pub(super) async fn generate_for_atoms(
    document: Document,
    atoms: Vec<u64>,
    cancel: naming::Cancel,
    write_unknown_stereo: bool,
) -> Result<Outcome, naming::Error> {
    generate_identity_for_atoms(document, atoms, cancel, write_unknown_stereo)
        .await
        .map(|(_, record)| Outcome::Structure(record))
}

async fn generate_identity_for_atoms(
    document: Document,
    atoms: Vec<u64>,
    cancel: naming::Cancel,
    write_unknown_stereo: bool,
) -> Result<(naming::Identity, Record), naming::Error> {
    let mut identity =
        reshiki::task::spawn_blocking(move || naming::selected_identity(&document, &atoms))
            .await
            .map_err(|error| naming::Error::Worker(error.to_string()))?
            .map_err(naming::Error::Rejected)?;
    identity.write_unknown_stereo = write_unknown_stereo;
    let record = naming::generate_name(&identity, cancel).await?;
    Ok((identity, record))
}

impl App {
    #[cfg(target_arch = "wasm32")]
    pub(super) fn naming_subscription(&self) -> iced::Subscription<Message> {
        if self.strip().any(|tab| tab.naming.local_cancel.is_some()) {
            iced::time::every(std::time::Duration::from_millis(100))
                .map(|_| Message::Naming(Action::Refresh))
        } else {
            iced::Subscription::none()
        }
    }

    fn naming_working_label(&self) -> &'static str {
        if matches!(self.tab.naming.pending, Some(Pending::Online(_))) {
            "Looking up on PubChem…"
        } else if self.tab.naming.local_cancel.is_some() && naming::worker_loading() {
            "Loading the naming engine…"
        } else {
            "Working…"
        }
    }

    fn name_preview_styles(&self) -> PreviewStyles<'_> {
        PreviewStyles {
            bond_drawing: self.tab.bond_drawing,
            chain_drawing: self.tab.chain_drawing,
            arrow_preset: self.tab.arrow_style,
            arrow_style: &self.tab.arrows.style,
            orbital_phase: self.tab.orbital_phase,
            graphic_style: &self.tab.graphic_style,
            bracket_sides: self.tab.bracket_sides,
        }
    }

    fn naming_ticket(&mut self) -> Ticket {
        self.tab.naming.locant_hover = None;
        self.tab.naming.online_confirmation = None;
        self.tab.naming.serial = self.tab.naming.serial.wrapping_add(1);
        let ticket = Ticket {
            epoch: self.tab.file_epoch,
            revision: self.tab.revision,
            serial: self.tab.naming.serial,
        };
        self.tab.naming.pending = Some(Pending::Request(ticket));
        self.tab.naming.label_target = None;
        ticket
    }

    fn naming_preview_ticket(&mut self) -> Ticket {
        let ticket = self.naming_ticket();
        self.tab.naming.pending = Some(Pending::Preview(ticket));
        self.tab.naming.notice = None;
        ticket
    }

    fn begin_naming(
        &mut self,
        pending: impl FnOnce(Ticket) -> Pending,
    ) -> (Ticket, naming::Cancel) {
        let ticket = self.naming_ticket();
        self.tab.naming.pending = Some(pending(ticket));
        if !matches!(
            self.tab.naming.pending,
            Some(Pending::Generate(_) | Pending::Caption(_))
        ) {
            self.tab.naming.notice = None;
        }
        let cancel = naming::Cancel::default();
        self.tab.naming.local_cancel = Some(cancel.clone());
        (ticket, cancel)
    }

    fn naming_finished(
        &mut self,
        ticket: Ticket,
        result: Result<Outcome, naming::Error>,
    ) -> Task<Message> {
        if self.tab.naming.pending.map(Pending::ticket) != Some(ticket)
            || ticket.epoch != self.tab.file_epoch
        {
            return Task::none();
        }
        let online = matches!(self.tab.naming.pending, Some(Pending::Online(_)));
        let generate = matches!(self.tab.naming.pending, Some(Pending::Generate(_)));
        let caption = matches!(self.tab.naming.pending, Some(Pending::Caption(_)));
        let import = match self.tab.naming.pending {
            Some(Pending::Import {
                add_caption,
                placement,
                ..
            }) => Some((add_caption, placement)),
            _ => None,
        };
        let target = self.tab.naming.label_target.take();
        self.tab.naming.pending = None;
        self.tab.naming.local_cancel = None;
        if ticket.revision != self.tab.revision {
            if caption {
                self.status = "The molecule changed while naming. Show its name again".into();
                self.error = true;
            } else if generate {
                self.tab.naming.structure_error = Some("The drawing changed. Try again.".into());
            } else {
                self.tab.naming.notice = Some(Notice::new(
                    NoticeKind::Retry,
                    "The drawing changed. Try again.",
                ));
            }
            return Task::none();
        }
        match result {
            Err(error) => {
                if caption {
                    self.status = error.to_string();
                    self.error = true;
                } else if generate {
                    self.tab.naming.structure_error = Some(error.to_string());
                } else {
                    self.tab.naming.notice = Some(if online {
                        Notice::new(NoticeKind::Retry, error.to_string())
                    } else {
                        Notice::from(error)
                    });
                }
            }
            Ok(Outcome::Names(records, preview)) => {
                self.tab.naming.candidates = records;
                if let Some(preview) = preview {
                    self.tab.naming.set_preview(*preview);
                    if let Some((caption, placement)) = import {
                        return self.insert_import_preview(caption, placement);
                    }
                } else if import.is_some() {
                    self.tab.naming.notice = Some(Notice::new(
                        NoticeKind::Failed,
                        "No supported structure was returned.",
                    ));
                }
            }
            Ok(Outcome::Preview(preview)) => self.tab.naming.set_preview(*preview),
            Ok(Outcome::Structure(record)) => {
                if caption {
                    if let Some(atoms) = target {
                        self.place_molecule_name(&atoms, record);
                    }
                } else {
                    let named =
                        editing::analysis_document(&self.tab.doc, &self.tab.naming.structure_atoms);
                    self.tab.naming.structure_locants = locants::display_locants(&record, &named);
                    self.tab.naming.structure = Some((ticket, record));
                }
            }
        }
        Task::none()
    }

    /// Share the existing bounded request with surfaces that have an explicit
    /// analyzed scope, including the whole drawing when nothing is selected.
    pub(super) fn generate_structure_name(&mut self, atoms: Vec<u64>) -> Task<Message> {
        if self.tab.naming.pending.is_some() {
            return Task::none();
        }
        let (ticket, cancel) = self.begin_naming(Pending::Generate);
        self.tab.naming.structure = None;
        self.tab.naming.structure_identity = None;
        self.tab.naming.structure_atoms = editing::analysis_atoms(&self.tab.doc, &atoms);
        self.tab.naming.structure_error = None;
        let document = self.tab.doc.clone();
        Task::perform(
            generate_identity_for_atoms(
                document,
                atoms,
                cancel,
                self.appearance.write_unknown_stereo,
            ),
            move |result| Message::Naming(Action::Generated(ticket, Box::new(result))),
        )
    }

    fn structure_generated(
        &mut self,
        ticket: Ticket,
        result: Result<(naming::Identity, Record), naming::Error>,
    ) -> Task<Message> {
        let current = matches!(self.tab.naming.pending, Some(Pending::Generate(pending)) if pending == ticket);
        let (identity, result) = match result {
            Ok((identity, record)) => (Some(identity), Ok(Outcome::Structure(record))),
            Err(error) => (None, Err(error)),
        };
        let completion = self.naming_finished(ticket, result);
        if current
            && self
                .tab
                .naming
                .structure
                .as_ref()
                .is_some_and(|(saved, _)| *saved == ticket)
        {
            self.tab.naming.structure_identity = identity;
        }
        completion
    }

    /// A generated name belongs to this exact analyzed scope and drawing.
    pub(super) fn named_identity(
        &self,
        atoms: &[u64],
        identity: &naming::Identity,
    ) -> Option<&Record> {
        let state = &self.tab.naming;
        let (ticket, record) = state.structure.as_ref()?;
        let requested = state.structure_identity.as_ref()?;
        (state.pending.is_none()
            && ticket.epoch == self.tab.file_epoch
            && state.structure_atoms == atoms
            && requested.smiles == identity.smiles
            && requested.naming_smiles == identity.naming_smiles
            && requested.unknown_stereo_smiles == identity.unknown_stereo_smiles
            && requested.write_unknown_stereo == identity.write_unknown_stereo
            && record.canonical_smiles == identity.smiles)
            .then_some(record)
    }

    /// Reuse Properties' automatic name, or the exact generated identity,
    /// without adding a caption to the drawing.
    pub(super) fn xtb_existing_molecule_name(&self, atoms: &[u64]) -> Option<&str> {
        self.xtb_existing_molecule_name_in(&self.tab.doc, atoms)
    }

    pub(super) fn xtb_existing_molecule_name_in(
        &self,
        doc: &Document,
        atoms: &[u64],
    ) -> Option<&str> {
        let state = &self.tab.naming;
        if state.caption_names.is_empty() && state.structure_atoms != atoms {
            return None;
        }
        let mut identity = naming::selected_identity(doc, atoms).ok()?;
        identity.write_unknown_stereo = self.appearance.write_unknown_stereo;
        self.named_identity(atoms, &identity)
            .and_then(|record| {
                record
                    .synonyms
                    .first()
                    .map(|alias| alias.name.as_str())
                    .or(record.systematic_name.as_deref())
            })
            .or_else(|| {
                state
                    .caption_names
                    .get(&identity.smiles)
                    .map(String::as_str)
            })
    }

    pub(super) fn named_identity_warnings(
        &self,
        atoms: &[u64],
        identity: &naming::Identity,
    ) -> Option<Vec<String>> {
        let record = self.named_identity(atoms, identity)?;
        let requested = self.tab.naming.structure_identity.as_ref()?;
        // The generator prepends the request's display-dependent warnings.
        // Refresh only that prefix; reconstruction/provenance notes stay intact.
        if let Some(provenance) = record.warnings.strip_prefix(requested.warnings.as_slice()) {
            return Some(
                identity
                    .warnings
                    .iter()
                    .chain(provenance)
                    .cloned()
                    .collect(),
            );
        }
        let marked = |warnings: &[String]| {
            warnings
                .iter()
                .map(|warning| {
                    if let Some(prefix) = warning.strip_suffix("; the name leaves it unspecified") {
                        format!("{prefix}; the name marks it as unknown")
                    } else if let Some(prefix) =
                        warning.strip_suffix("; the name leaves them unspecified")
                    {
                        format!("{prefix}; the name marks them as unknown")
                    } else {
                        warning.clone()
                    }
                })
                .collect::<Vec<_>>()
        };
        let marked_request = marked(&requested.warnings);
        if let Some(provenance) = record.warnings.strip_prefix(marked_request.as_slice()) {
            return Some(
                marked(&identity.warnings)
                    .into_iter()
                    .chain(provenance.iter().cloned())
                    .collect(),
            );
        }
        Some(record.warnings.clone())
    }

    pub(super) fn identity_naming_idle(&self) -> bool {
        self.tab.naming.pending.is_none() && self.tab.naming.caption_pending.is_none()
    }

    pub(super) fn identity_naming_error(&self, atoms: &[u64]) -> Option<&str> {
        (self.tab.naming.structure_atoms == atoms)
            .then_some(self.tab.naming.structure_error.as_deref())
            .flatten()
    }

    pub(super) fn naming_action(&mut self, action: Action) -> Task<Message> {
        match action {
            #[cfg(target_arch = "wasm32")]
            Action::Refresh => {}
            Action::Name(name) => {
                self.tab.naming.invalidate_name();
                self.tab.naming.name = name;
            }
            Action::PeptideSequence(value) => {
                if self.tab.naming.peptide_sequence != value {
                    self.tab.naming.invalidate_name();
                    self.tab.naming.peptide_sequence = value;
                }
            }
            Action::ClearName => {
                self.tab.naming.invalidate_name();
                self.tab.naming.name.clear();
                self.tab.naming.preview_open = false;
                return iced::widget::operation::focus("import-name");
            }
            Action::Cancel => {
                let pending = self.tab.naming.pending;
                self.tab.naming.stop_request();
                match pending {
                    Some(Pending::Generate(_)) => {
                        self.tab.naming.structure_error =
                            Some("Local name generation was canceled".into());
                    }
                    Some(Pending::Caption(_)) => {
                        self.status = "Local name generation was canceled".into();
                        self.error = true;
                    }
                    _ => {
                        self.tab.naming.notice = Some(Notice::new(
                            NoticeKind::Retry,
                            if matches!(pending, Some(Pending::Online(_))) {
                                "Online lookup was canceled"
                            } else {
                                "Local name parsing was canceled"
                            },
                        ));
                    }
                }
            }
            Action::AskOnline => self.ask_online_name(),
            Action::ConfirmOnline(serial) => return self.confirm_online_name(serial),
            Action::DismissOnline => self.tab.naming.online_confirmation = None,
            Action::OpenOnlineSource => self.open_online_name_source(),
            Action::Resolve => {
                if self.tab.naming.name.trim().is_empty() || self.tab.naming.pending.is_some() {
                    return Task::none();
                }
                let name = match self.tab.naming.name_to_resolve() {
                    Ok(name) => name,
                    Err(error) => {
                        self.tab.naming.notice =
                            Some(Notice::new(NoticeKind::Retry, error.to_string()));
                        return Task::none();
                    }
                };
                let (ticket, cancel) = self.begin_naming(Pending::Request);
                self.tab.naming.preview = None;
                self.tab.naming.candidates.clear();
                let engine = self.engine.clone();
                let options = (&self.tab.doc.drawing_style).into();
                return Task::perform(
                    resolve_preview(engine, name, cancel, options),
                    move |result| Message::Naming(Action::Finished(ticket, Box::new(result))),
                );
            }
            Action::WriteUnknownStereo(enabled) => {
                self.appearance.write_unknown_stereo = enabled;
                self.tab.naming.structure = None;
                self.save_preference(
                    super::settings_page::Section::Names,
                    "unknown configuration",
                );
            }
            Action::Generate => return self.generate_structure_name(self.tab.selected.clone()),
            Action::ShowMoleculeName(atoms) => return self.show_molecule_name(atoms),
            Action::HideMoleculeName(atoms) => self.hide_molecule_name(&atoms),
            Action::Smiles(smiles) => {
                let state = &mut self.tab.naming;
                state.locant_hover = None;
                if state.smiles != smiles && matches!(state.pending, Some(Pending::Preview(_))) {
                    // A local rebuild must never overwrite newer text or make
                    // its older chemical identity insertable after this edit.
                    state.serial = state.serial.wrapping_add(1);
                    state.pending = None;
                    state.notice = None;
                }
                state.smiles = smiles;
            }
            Action::UpdatePreview | Action::RestorePreview => {
                if self.tab.naming.pending.is_some() {
                    return Task::none();
                }
                let Some(preview) = &self.tab.naming.preview else {
                    return Task::none();
                };
                let record = preview.record.clone();
                let smiles = if matches!(action, Action::RestorePreview) {
                    record.smiles.clone()
                } else if self.tab.naming.smiles == preview.smiles {
                    // Unedited text keeps the identity's biaryl axes.
                    preview.identity.clone()
                } else {
                    self.tab.naming.smiles.clone()
                };
                let ticket = self.naming_preview_ticket();
                let engine = self.engine.clone();
                let options = (&self.tab.doc.drawing_style).into();
                return Task::perform(
                    async move {
                        prepare_preview(engine, record, smiles, options)
                            .await
                            .map(|p| Outcome::Preview(Box::new(p)))
                    },
                    move |result| Message::Naming(Action::Finished(ticket, Box::new(result))),
                );
            }
            Action::Finished(ticket, result) => return self.naming_finished(ticket, *result),
            Action::Generated(ticket, result) => return self.structure_generated(ticket, *result),
            Action::NameDraft(atoms, name) => self.tab.naming.name_draft = Some((atoms, name)),
            Action::Rename(atoms, name) => self.rename_molecule(&atoms, &name),
            Action::NameRow(atoms) => {
                self.toggle_property(&atoms, reshiki::linked_properties::Property::Name);
            }
            Action::CaptionNamed(smiles, result) => self.caption_named(&smiles, *result),
            Action::PreviewEdit(edit) => self.edit_name_preview(edit),
            Action::Acknowledge(value) => self.tab.naming.acknowledged = value,
            Action::Insert => self.insert_name_preview(),
            Action::InsertName => {
                return self.insert_name_import(super::engine_jobs::InsertPlacement::BesideDrawing);
            }
            Action::AddNameBelow(value) => self.tab.naming.add_name_below = value,
            Action::NumberByLocants(value) => self.tab.naming.number_by_locants = value,
            Action::HoverLocant {
                target,
                token,
                locant,
                hovered,
            } => self.hover_name_locant(target, token, locant, hovered),
            Action::PreviewOpen(value) => {
                self.tab.naming.locant_hover = None;
                self.tab.naming.preview_open = value;
                if value && self.tab.naming.preview.is_none() {
                    return self.naming_action(Action::Resolve);
                }
            }
            Action::DetailsOpen(value) => {
                self.tab.naming.details_open = value;
                if value
                    && self.tab.naming.preview.is_none()
                    && !self.tab.naming.name.trim().is_empty()
                {
                    return self.naming_action(Action::Resolve);
                }
            }
            action @ (Action::CopyName | Action::CopyFormattedName) => {
                if let Some((_, record)) = &self.tab.naming.structure
                    && let Some(name) = &record.systematic_name
                {
                    if matches!(action, Action::CopyFormattedName) {
                        let text = reshiki::typography::name_markup(name).unicode().text;
                        return iced::clipboard::write(text);
                    }
                    return self.copy_name(name.clone());
                }
            }
            Action::Caption => self.insert_name_caption(None),
            Action::Alias(action) => return self.naming_alias_action(action),
            Action::OpenPanel(atoms) => {
                // Structure → name works on the selection.
                let select = self.update(Message::Canvas(Edit::Select(atoms)));
                let open = self.update(Message::Inspector(InspectorTab::Names));
                return Task::batch([select, open]);
            }
        }
        Task::none()
    }

    fn edit_name_preview(&mut self, edit: Edit) {
        self.tab.naming.locant_hover = None;
        if self.tab.naming.pending.is_some() {
            return;
        }
        let Some(preview) = &mut self.tab.naming.preview else {
            return;
        };
        match edit {
            Edit::Select(ids) | Edit::SelectAt(ids, _) => preview.selected = ids,
            Edit::SelectBond(a, b, _) => preview.selected = vec![a, b],
            Edit::Move(ids, dx, dy) => preview.document.translate(&ids, dx, dy),
            Edit::Transform {
                ids,
                pivot,
                scale,
                rotation,
            } => crate::canvas::rotate(&mut preview.document, &ids, pivot, scale, rotation),
            Edit::ScaleAxes { ids, pivot, x, y } => {
                editing::scale_axes_about(&mut preview.document, &ids, pivot, x, y)
            }
            Edit::Pan(dx, dy) => preview.camera.center = preview.camera.center.offset(-dx, -dy),
            Edit::Navigate(navigation, offset) => {
                preview.camera.navigate(navigation, offset, 0.05);
            }
            Edit::Zoom(factor, at) => {
                let old = preview.camera.zoom;
                preview.camera.zoom = (old * factor).clamp(0.05, 5.);
                let ratio = old / preview.camera.zoom;
                preview.camera.center = Point::new(
                    at.x + (preview.camera.center.x - at.x) * ratio,
                    at.y + (preview.camera.center.y - at.y) * ratio,
                );
            }
            _ => {}
        }
    }

    pub(in crate::app) fn naming_can_edit(&self) -> bool {
        !self.tab.busy
            && self.pending.is_none()
            && self.tab.inline_text.is_none()
            && self.tab.atom_text.is_none()
            && self.tab.joining.is_none()
            && self.tab.optimization.is_none()
    }

    /// No naming request is running. A running one keeps the preferences it
    /// started with, so they wait for it.
    pub(super) fn naming_idle(&self) -> bool {
        self.tab.naming.pending.is_none()
    }

    pub(super) fn naming_can_show_molecule(&self) -> bool {
        self.naming_can_edit() && self.tab.naming.pending.is_none()
    }

    pub(super) fn context_name_target(&self) -> Option<Vec<u64>> {
        let hit = self
            .context_menu
            .as_ref()
            .and_then(|menu| menu.hit.as_deref());
        molecule_label::target(&self.tab.doc, hit.unwrap_or(&[]), &self.tab.selected)
    }

    fn insert_name_preview(&mut self) {
        if !self.naming_can_edit() || self.tab.naming.pending.is_some() {
            return;
        }
        let Some(preview) = &self.tab.naming.preview else {
            return;
        };
        if preview.needs_acknowledgement() && !self.tab.naming.acknowledged {
            return;
        }
        if self.tab.naming.smiles != preview.smiles {
            self.tab.naming.notice = Some(Notice::new(
                NoticeKind::Retry,
                "Apply the edited SMILES to the preview before insertion",
            ));
            return;
        }
        let actual = naming::structure_smiles(&preview.document)
            .and_then(|smiles| naming::verify_identity(&preview.identity, &smiles));
        if let Err(error) = actual {
            self.tab.naming.notice = Some(Notice::new(NoticeKind::Unsupported, error));
            return;
        }
        let multicomponent = preview.is_multicomponent();
        let document = locants::insertion_document(preview, self.tab.naming.number_by_locants);
        let title = preview.record.title.clone();
        let before = self.tab.doc.clone();
        let Some(selected) = self.insert_structure(
            &document,
            super::engine_jobs::InsertPlacement::BesideDrawing,
        ) else {
            self.tab.doc = before;
            self.error = true;
            self.status = format!("Could not insert {title}");
            return;
        };
        self.commit_structure_insert(
            before,
            selected,
            super::engine_jobs::InsertPlacement::BesideDrawing,
        );
        self.tool = Tool::Select;
        self.status = if multicomponent {
            "Name result inserted as separate components".into()
        } else {
            "Name result inserted".into()
        };
        self.error = false;
    }

    fn insert_name_caption(&mut self, choice: Option<aliases::CaptionName>) {
        if !self.naming_can_show_molecule() {
            return;
        }
        let Some((ticket, record)) = self.tab.naming.structure.clone() else {
            return;
        };
        if !ticket.is_current(self.tab.revision, self.tab.file_epoch) {
            const DETAIL: &str =
                "The drawing changed. Generate its name again before inserting a caption";
            self.tab.naming.structure_error = Some(DETAIL.into());
            return;
        }
        let current = naming::selected_identity(&self.tab.doc, &self.tab.selected);
        if !current.is_ok_and(|i| i.smiles == record.canonical_smiles) {
            const DETAIL: &str =
                "The selection changed. Select the named molecule before inserting a caption";
            self.tab.naming.structure_error = Some(DETAIL.into());
            return;
        }
        let atoms = editing::analysis_atoms(&self.tab.doc, &self.tab.selected);
        if let Some(choice) = choice {
            let name = match choice {
                aliases::CaptionName::Alias(index) => record.synonyms.get(index).map(|a| &a.name),
                aliases::CaptionName::Alternative(index) => {
                    record.alternatives.get(index).map(|a| &a.name)
                }
            };
            let Some(name) = name else { return };
            self.place_molecule_caption(&atoms, name.clone(), record.canonical_smiles);
        } else {
            self.place_molecule_name(&atoms, record);
        }
    }

    /// The Chemical names inspector keeps its fixed header above the scrolling panel.
    pub(super) fn naming_inspector(&self) -> Element<'_, Message> {
        let header = column![
            row![
                text("Chemical names").size(20),
                Space::new().width(Length::Fill),
                accessible_command("naming.import", "Open SMILES import", "Import")
                    .on_press(Message::Inspector(InspectorTab::Import)),
            ]
            .align_y(iced::Alignment::Center),
            text(PANEL_INTRO).size(11).style(muted_text),
        ]
        .spacing(8);
        column![
            container(header).padding([12, 16]),
            scrollable(container(self.naming_panel()).padding(iced::Padding {
                top: 0.,
                right: 16.,
                bottom: 16.,
                left: 16.,
            }))
            .id("inspector-content")
            .height(Length::Fill),
        ]
        .into()
    }

    /// Start with the result for a selection, or with name entry on an empty selection.
    pub(super) fn naming_panel(&self) -> Element<'_, Message> {
        let state = &self.tab.naming;
        let idle = state.pending.is_none();
        let mut name = column![
            section("Name → structure"),
            text_input(
                "naming.name",
                "Chemical name",
                "Chemical name, e.g. ethanol",
                &state.name
            )
            .on_input(|s| Message::Naming(Action::Name(s)))
            .on_submit(Message::Naming(Action::Resolve))
            .size(13)
            .padding(8),
            accessible_checkbox(
                "naming.peptide-sequence",
                "Peptide sequence",
                state.peptide_sequence,
                Some(Message::Naming(Action::PeptideSequence(
                    !state.peptide_sequence
                ))),
            ),
            text(NAME_HINT).size(11).style(muted_text),
            accessible_command("naming.resolve", "Parse name locally", "Parse name")
                .on_press_maybe(
                    (idle && !state.name.trim().is_empty())
                        .then_some(Message::Naming(Action::Resolve))
                ),
        ]
        .spacing(10);
        if let Some(notice) = &state.notice {
            let detail = text(&notice.detail).size(12);
            name = name.push(if notice.kind == NoticeKind::Info {
                detail.style(muted_text)
            } else {
                detail.color(self.theme().palette().danger)
            });
        }
        name = name.push(self.online_name_controls());
        let working = (!idle).then(|| {
            let mut working = row![text(self.naming_working_label()).size(12)]
                .spacing(10)
                .align_y(iced::Alignment::Center);
            if state.local_cancel.is_some() {
                working = working.push(
                    accessible_command("naming.cancel", "Cancel local naming", "Cancel")
                        .on_press(Message::Naming(Action::Cancel)),
                );
            }
            working
        });
        if let Some(preview) = &state.preview {
            name = name.push(self.naming_preview(preview));
        }
        let mut structure = column![section("Structure → name")].spacing(10);
        if let Some(working) = working {
            if matches!(state.pending, Some(Pending::Generate(_))) {
                structure = structure.push(working);
            } else {
                name = name.push(working);
            }
        }
        let structure = structure.push(self.generated_name_controls()).push(
            column![
                text(STRUCTURE_HINT).size(11).style(muted_text),
                accessible_checkbox(
                    "naming.write-unknown-stereo",
                    "Write Ξ/ξ for unknown configuration",
                    self.appearance.write_unknown_stereo,
                    idle.then_some(Message::Naming(Action::WriteUnknownStereo(
                        !self.appearance.write_unknown_stereo,
                    ))),
                ),
                accessible_command(
                    "naming.generate",
                    "Generate selected structure name locally",
                    "Generate selected name",
                )
                .on_press_maybe(idle.then_some(Message::Naming(Action::Generate))),
            ]
            .spacing(10),
        );
        if self.tab.selected.is_empty() {
            column![name, structure].spacing(24).into()
        } else {
            column![structure, name].spacing(24).into()
        }
    }

    /// The parsed name's editable preview, its SMILES and the insertion.
    fn naming_preview<'a>(&'a self, preview: &'a Preview) -> Element<'a, Message> {
        let state = &self.tab.naming;
        let idle = state.pending.is_none();
        let needs_ack = preview.needs_acknowledgement();
        let mut content = column![
            hover_hint(
                text(
                    if matches!(
                        preview.record.provenance,
                        naming::Provenance::PubChem { .. }
                    ) {
                        "Name found on PubChem"
                    } else {
                        "Name parsed"
                    }
                )
                .size(11)
                .style(muted_text),
                preview.record.provenance.label(),
                iced::widget::tooltip::Position::Top,
            ),
            self.locant_name(&preview.record.title, LocantTarget::Preview, 14.),
            self.name_preview_canvas(preview, 180.),
            text(PREVIEW_HINT).size(11).style(muted_text),
            text_input(
                "naming.smiles",
                "Editable preview SMILES",
                "Preview SMILES",
                &state.smiles,
            )
            .on_input(|s| Message::Naming(Action::Smiles(s)))
            .size(12)
            .padding(7),
            row![
                accessible_command("naming.update-preview", "Update preview", "Update")
                    .on_press_maybe(idle.then_some(Message::Naming(Action::UpdatePreview))),
                accessible_command(
                    "naming.restore-preview",
                    "Restore parsed structure",
                    "Restore"
                )
                .on_press_maybe(idle.then_some(Message::Naming(Action::RestorePreview))),
            ]
            .spacing(4),
        ]
        .spacing(8);
        if let Some(name) = preview.record.interpreted_name() {
            content = content.push(text(format!("Read as {name}")).size(11).style(muted_text));
        }
        if preview.modified {
            content = content.push(
                text("Edited structure: the name may not match.")
                    .size(11)
                    .style(muted_text),
            );
        }
        content = content.push(
            text(crate::app::workspace::atom_bond_counts(
                preview.document.atoms.len(),
                preview.document.bonds.len(),
            ))
            .size(11)
            .style(muted_text),
        );
        for warning in preview.record.warnings.iter().chain(&preview.warnings) {
            content = content.push(text(warning).size(11));
        }
        if needs_ack {
            content = content.push(accessible_checkbox(
                "naming.acknowledge",
                "I reviewed these warnings and the structure",
                state.acknowledged,
                Some(Message::Naming(Action::Acknowledge(!state.acknowledged))),
            ));
        }
        content = content.push(self.name_locant_checkbox("naming.number-by-locants", idle));
        let ready = idle
            && self.naming_can_edit()
            && (!needs_ack || state.acknowledged)
            && state.smiles == preview.smiles;
        content
            .push(row![
                Space::new().width(Length::Fill),
                // Right-aligned, as Insert is in the Import dock.
                button(
                    "naming.insert",
                    "Insert editable structure",
                    text("Insert").size(12)
                )
                .value(preview.record.provenance.label())
                .padding([6, 12])
                .style(crate::appearance::primary)
                .on_press_maybe(ready.then_some(Message::Naming(Action::Insert))),
            ])
            .into()
    }

    /// The bordered, editable preview canvas shared by this panel and the
    /// Import dock, which differ only in its height.
    fn name_preview_canvas<'a>(
        &'a self,
        preview: &'a Preview,
        height: f32,
    ) -> Element<'a, Message> {
        let mut molecule = MoleculeCanvas::preview(
            &preview.document,
            &preview.selected,
            preview.camera,
            self.name_preview_styles(),
        );
        molecule.locant_highlight = self.name_preview_highlight();
        let drawing: Element<'a, Edit> = canvas(preview::Preview(molecule))
            .width(Length::Fill)
            .height(height)
            .into();
        container(drawing.map(|edit| Message::Naming(Action::PreviewEdit(edit))))
            .style(container::bordered_box)
            .into()
    }
}

#[cfg(test)]
pub(super) mod test_support;
#[cfg(test)]
mod tests;
