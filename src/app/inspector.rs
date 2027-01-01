//! Selection-focused properties and task-based export controls.
use super::widgets::{Fit, Segment, segmented};
use super::workspace::{
    accessible_command, control, hover_hint, keyed_command, muted_text, panel_action, section,
};
use super::xtb::{
    self,
    orbitals::{self, DiagramEdit},
    ts::profile,
};
use super::{App, InspectorTab, Message};
use crate::appearance::ChemDrawFormat;
use crate::canvas::Tool;
use iced::widget::{Space, button, checkbox, column, container, row, text, tooltip};
use iced::{Alignment, Border, Color, Element, Length, Subscription, Task};
#[cfg(test)]
use reshiki::engine::{ChemistryEngine, Request};
use reshiki::{
    bonds::{BondPreset, DoublePosition},
    document::Document,
    engine::{Analysis, DrawnProperties, PropertyAnalysis},
};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
};

#[cfg(test)]
thread_local! {
    /// How often [`App::opened_section`] ran.
    static OPENED_SECTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
struct ClassCache {
    key: Option<PropertyKey>,
    matches: Vec<&'static reshiki::chemistry::classes::Class>,
    #[cfg(test)]
    calculations: usize,
}

/// What Molecular properties shows for a drawing with attachment points:
/// the formula, the mass and the number of defined atoms, if they can be
/// counted. Without it every view checks and analyzes the drawing again.
#[derive(Default)]
struct CompositionCache {
    /// Revision, file epoch and the whole selection: a selected bracket
    /// changes the result as much as a selected atom.
    key: Option<(u64, u64, Vec<u64>)>,
    shown: Option<(String, f64, usize)>,
    #[cfg(test)]
    calculations: usize,
}

type PropertyReceipt = (
    PropertyKey,
    Result<Analysis, String>,
    Option<DrawnProperties>,
);

/// The pin beside a property row.
const PIN: f32 = 20.;

mod context;
mod identity;
pub(super) mod isotope_envelope;
pub use identity::{IdentityCopyKey, IdentityField};

/// Decimal places, shown as the pattern they write, such as 0.0000.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Places(u8);
impl std::fmt::Display for Places {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => f.write_str("0"),
            n => write!(f, "0.{}", "0".repeat(n.into())),
        }
    }
}

pub(super) fn molecular_weight(mass: f64, two_decimal_weight: bool) -> String {
    let precision = if two_decimal_weight { 2 } else { 3 };
    format!("{mass:.precision$}")
}

fn property_rows(
    a: &Analysis,
    two_decimal_weight: bool,
    unpaired: u32,
) -> [(&'static str, Option<String>, String); 8] {
    [
        (
            "Weight (g/mol)",
            Some(format!(
                "Average molecular weight from RDKit {} standard atomic weights; IUPAC 2023 longest-lived mass numbers for elements with no standard atomic weight (e.g. Tc [97]). Labelled atoms use their nuclide mass.",
                reshiki::chemistry::RDKIT_VERSION
            )),
            molecular_weight(a.mass, two_decimal_weight),
        ),
        (
            "Exact mass (Da)",
            Some("Monoisotopic mass: most abundant nuclide of each element, or the labelled nuclide, with electron mass adjusted for charge.".into()),
            format!("{:.5}", a.exact_mass),
        ),
        (
            "cLogP",
            Some("Calculated octanol/water log P (Wildman–Crippen method, RDKit)".into()),
            format!("{:.2}", a.logp),
        ),
        (
            "TPSA (Å²)",
            Some("Topological polar surface area from N and O contributions (Ertl method)".into()),
            format!("{:.2}", a.tpsa),
        ),
        (
            "H-bond donors",
            Some("Hydrogen-bond donor count from RDKit's Lipinski-style rules".into()),
            a.donors.to_string(),
        ),
        (
            "H-bond acceptors",
            Some("Hydrogen-bond acceptor count from RDKit's Lipinski-style rules".into()),
            a.acceptors.to_string(),
        ),
        ("Rings", None, a.rings.to_string()),
        (
            "Unpaired electrons",
            Some("Radical electrons in the analyzed structure, from radical marks or atoms with fewer hydrogens than their valence; a singlet's electron pair is not counted".into()),
            unpaired.to_string(),
        ),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Structure,
    Model3d,
    AtomsAndBonds,
    Bonds,
    BondDirection,
    Atoms,
    Transform,
    Groups,
    Molecule,
    /// An explicitly requested fragment/whole analysis; cleared with selection.
    RequestedMolecule,
    Descriptors,
    NameOptions,
    Chemistry,
    DrawingStyle,
    ProjectionAppearance,
    ArrowGeometry,
    RepeatingUnit,
    GenericStructure,
    AtomMaps,
    StereoGroups,
    Xtb,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FigureFormat {
    #[default]
    Pdf,
    Svg,
    SvgOffice,
    Png,
    #[cfg(windows)]
    Emf,
}
impl FigureFormat {
    /// Menu order: vector formats, then raster.
    pub(super) const ALL: &'static [Self] = &[
        Self::Svg,
        Self::SvgOffice,
        Self::Pdf,
        #[cfg(windows)]
        Self::Emf,
        Self::Png,
    ];
    fn kind(self) -> &'static str {
        match self {
            Self::Png => "Raster",
            _ => "Vector",
        }
    }
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Svg => "svg",
            Self::SvgOffice => "svg-office",
            Self::Png => "png",
            #[cfg(windows)]
            Self::Emf => "emf",
        }
    }
    fn description(self) -> &'static str {
        match self {
            Self::Pdf => "Vector figure at its physical publication size.",
            Self::Svg => {
                "Vector artwork for layout and illustration. Text becomes outlines unless you keep it editable."
            }
            Self::SvgOffice => "Physical-size picture for Microsoft Office. Text becomes outlines.",
            Self::Png => "",
            #[cfg(windows)]
            Self::Emf => {
                "Vector picture for Microsoft Office at its physical size. Text becomes outlines."
            }
        }
    }
}
impl std::fmt::Display for FigureFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Pdf => "PDF",
            Self::Svg => "SVG",
            Self::SvgOffice => "SVG for Office",
            Self::Png => "PNG",
            #[cfg(windows)]
            Self::Emf => "EMF for Office",
        })
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChemicalFormat {
    #[default]
    Mol,
    Smiles,
    Smarts,
    Inchi,
    Cdxml,
    Cdx,
}
impl ChemicalFormat {
    pub(super) const ALL: [Self; 6] = [
        Self::Mol,
        Self::Smiles,
        Self::Smarts,
        Self::Inchi,
        Self::Cdxml,
        Self::Cdx,
    ];
    /// The formats in menu order: the Settings ChemDraw format before the other one.
    pub(super) fn ordered(chemdraw: ChemDrawFormat) -> [Self; 6] {
        let [mol, smiles, smarts, inchi, ..] = Self::ALL;
        [
            mol,
            smiles,
            smarts,
            inchi,
            chemdraw.into(),
            chemdraw.other().into(),
        ]
    }
    pub(super) fn chemdraw(self) -> bool {
        matches!(self, Self::Cdxml | Self::Cdx)
    }
    pub(super) fn code(self) -> &'static str {
        match self {
            Self::Mol => "mol",
            Self::Smiles => "smiles",
            Self::Smarts => "smarts",
            Self::Inchi => "inchi",
            Self::Cdxml => "cdxml",
            Self::Cdx => "cdx",
        }
    }
    fn copy_format(self) -> reshiki::clipboard::CopyFormat {
        use reshiki::clipboard::CopyFormat;
        match self {
            Self::Mol => CopyFormat::Mol,
            Self::Smiles => CopyFormat::Smiles,
            Self::Smarts => CopyFormat::Smarts,
            Self::Inchi => CopyFormat::Inchi,
            Self::Cdxml => CopyFormat::Cdxml,
            Self::Cdx => CopyFormat::Cdx,
        }
    }
    fn description(self) -> &'static str {
        match self {
            Self::Mol => "Molecular structure and coordinates for chemistry software.",
            Self::Smiles => "A text representation of the molecular structure.",
            Self::Smarts => "A substructure query that keeps SMARTS predicates.",
            Self::Inchi => "A standardized molecular identifier.",
            Self::Cdxml => "An editable ChemDraw drawing, as text.",
            Self::Cdx => "An editable ChemDraw drawing, as a binary file.",
        }
    }
}
impl From<ChemDrawFormat> for ChemicalFormat {
    fn from(format: ChemDrawFormat) -> Self {
        match format {
            ChemDrawFormat::Cdxml => Self::Cdxml,
            ChemDrawFormat::Cdx => Self::Cdx,
        }
    }
}
impl std::fmt::Display for ChemicalFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Mol => "MOL structure",
            Self::Smiles => "SMILES text",
            Self::Smarts => "SMARTS query",
            Self::Inchi => "InChI identifier",
            Self::Cdxml => "CDXML drawing",
            Self::Cdx => "CDX drawing",
        })
    }
}
#[derive(Debug, Clone)]
pub enum Action {
    CopyIdentity(IdentityField),
    Isotope(isotope_envelope::IsotopeAction),
    IdentityCopied(IdentityCopyKey, Result<(), String>),
    NameIdentity,
    AddIdentityName,
    Section(Section, bool),
    ModelControls(bool),
    Figure(FigureFormat),
    /// Open or close the figure format menu.
    FigureMenu(bool),
    /// Open or close the PNG resolution menu.
    ResolutionMenu(bool),
    /// Include the editable drawing in exports from the Export tab; `None`
    /// follows the Settings default.
    ExportEditable(Option<bool>),
    PublicationCopy,
    /// A panel-only choice shared by Office and picture file output.
    ExportBackground(Option<crate::appearance::Background>),
    ExportModel(reshiki::model_export::Format),
    StlOptions(bool),
    StlSize(String),
    Chemical(ChemicalFormat),
    ChemicalMenu(bool),
    BackPage,
    DismissMolecule,
    RefreshProperties,
    RefreshPropertiesFor(PropertyKey),
    Centroid,
    Attachment(reshiki::attachments::Kind),
    DepthBonds,
    RingArc,
    ImplicitSmartsBond,
    StereoGroup(GroupChoice),
    RenumberStereoGroups,
    PropertiesCalculated(PropertyKey, Box<Result<Analysis, String>>),
    /// Descriptor or valence preparation failed: only the drawn atoms' formula
    /// and masses are known, never a validated analysis.
    DrawnPropertiesCalculated(PropertyKey, Box<DrawnProperties>),
}

/// A stereo group menu entry for the selected stereocentres.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupChoice {
    Absolute,
    Group(reshiki::stereo_groups::StereoGroup),
    New(reshiki::stereo_groups::StereoGroup),
}
impl std::fmt::Display for GroupChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use reshiki::stereo_groups::Kind;
        match self {
            Self::Absolute => f.write_str("abs · absolute, as drawn"),
            Self::Group(group) => match group.kind {
                Kind::And => write!(f, "{group} · racemic"),
                Kind::Or => write!(f, "{group} · relative"),
            },
            Self::New(group) => match group.kind {
                Kind::And => write!(f, "New AND group ({group}) · racemic"),
                Kind::Or => write!(f, "New OR group ({group}) · relative"),
            },
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PropertyKey {
    revision: u64,
    epoch: u64,
    pub(super) atoms: Vec<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SpinState {
    Singlet,
    Triplet,
}

impl SpinState {
    fn selection(atoms: &[&reshiki::document::Atom]) -> Option<Self> {
        let first = atoms.first()?;
        atoms
            .iter()
            .all(|atom| atom.singlet == first.singlet)
            .then_some(if first.singlet {
                Self::Singlet
            } else {
                Self::Triplet
            })
    }
}

impl std::fmt::Display for SpinState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Singlet => "Singlet",
            Self::Triplet => "Triplet",
        })
    }
}

/// The chemistry graph retains two radical electrons for a singlet carbene;
/// its electron pair contributes no unpaired electrons to the displayed scope.
fn unpaired_electrons(doc: &Document, analysis: &Analysis, selected: Option<&HashSet<u64>>) -> u32 {
    let singlets = doc
        .atoms
        .iter()
        .filter(|atom| {
            atom.singlet
                && selected.map_or(atom.purpose.is_chemical(), |ids| ids.contains(&atom.id))
        })
        .count() as u32;
    analysis.unpaired_electrons - 2 * singlets
}

#[derive(Default)]
pub(super) struct State {
    expected_viewport: Option<iced::Size>,
    expanded: HashMap<Section, bool>,
    requested_molecule: Option<context::MolecularTarget>,
    pub(super) model_controls: bool,
    pub(super) figure: FigureFormat,
    figure_menu: bool,
    resolution_menu: bool,
    pub(super) chemical: ChemicalFormat,
    pub(super) stl_size: Option<String>,
    pub(super) stl_options: bool,
    chemical_menu: bool,
    pending: Option<PropertyKey>,
    pending_revision: u64,
    /// A drawn-only receipt stores its reason as the error and the drawn
    /// formula and masses beside it.
    properties: Option<PropertyReceipt>,
    whole_properties: Option<PropertyReceipt>,
    classes: RefCell<ClassCache>,
    alignment: RefCell<Option<(PropertyKey, usize)>>,
    composition: RefCell<CompositionCache>,
    identity_scope: RefCell<identity::ScopeCache>,
    isotope_envelope: RefCell<Option<isotope_envelope::Cache>>,
    ms_measurement: Option<isotope_envelope::Measurement>,
    isotope_format: isotope_envelope::InsertKind,
    pub(super) isotope_ion: reshiki_chemistry::isotopes::Ion,
    arrow_hints: Option<(u64, u64, Vec<reshiki::reactions::ArrowSemanticsHint>)>,
}
impl State {
    pub(super) fn advance_revision(&mut self, epoch: u64, before: u64, after: u64) {
        for (key, ..) in [&mut self.properties, &mut self.whole_properties]
            .into_iter()
            .flatten()
        {
            if key.epoch == epoch && key.revision == before {
                key.revision = after;
            }
        }
        if let Some(key) = &mut self.classes.get_mut().key
            && key.epoch == epoch
            && key.revision == before
        {
            key.revision = after;
        }
        if let Some(cut) = &mut self.ms_measurement
            && cut.epoch == epoch
            && cut.revision == before
        {
            cut.revision = after;
        }
        // Keep the original receipt key while carrying its chemistry forward.
        if self.pending.as_ref().is_some_and(|key| key.epoch == epoch)
            && self.pending_revision == before
        {
            self.pending_revision = after;
        }
    }

    pub(super) fn clear_ms_measurement(&mut self) {
        self.ms_measurement = None;
    }

    pub(super) fn clear_requested_molecule(&mut self) {
        self.requested_molecule = None;
        self.expanded.remove(&Section::RequestedMolecule);
    }

    pub(super) fn seed_molecular(&mut self, expanded: Option<bool>) {
        if let Some(expanded) = expanded {
            self.expanded.insert(Section::Molecule, expanded);
        }
    }

    pub(super) fn expect_viewport(&mut self, size: iced::Size) {
        self.expected_viewport = Some(size);
    }

    pub(super) fn take_expected_viewport(&mut self, size: iced::Size) -> bool {
        self.expected_viewport.take().is_some_and(|expected| {
            (size.width - expected.width).abs() < 1. && (size.height - expected.height).abs() < 1.
        })
    }

    pub(super) fn menu_open(&self) -> bool {
        self.figure_menu || self.resolution_menu || self.chemical_menu
    }
    pub(super) fn close_menu(&mut self) {
        self.figure_menu = false;
        self.resolution_menu = false;
        self.chemical_menu = false;
    }
    pub(super) fn expanded(&self, section: Section) -> Option<bool> {
        self.expanded.get(&section).copied()
    }
    pub(super) fn update(&mut self, action: Action) {
        match action {
            Action::Section(section, expanded) => {
                self.expanded.insert(section, expanded);
            }
            Action::ModelControls(open) => {
                self.model_controls = open;
                if open {
                    self.expanded.insert(Section::Model3d, true);
                }
            }
            Action::Figure(format) => {
                self.figure = format;
                self.figure_menu = false;
            }
            Action::FigureMenu(open) => {
                self.close_menu();
                self.figure_menu = open;
            }
            Action::ResolutionMenu(open) => {
                self.close_menu();
                self.resolution_menu = open;
            }
            Action::Chemical(format) => {
                self.chemical = format;
                self.chemical_menu = false;
            }
            Action::ChemicalMenu(open) => {
                self.close_menu();
                self.chemical_menu = open;
            }
            Action::StlOptions(open) => self.stl_options = open,
            Action::StlSize(value) => self.stl_size = Some(value),
            Action::BackPage
            | Action::DismissMolecule
            | Action::ExportBackground(_)
            | Action::ExportModel(_)
            | Action::RefreshProperties
            | Action::RefreshPropertiesFor(..)
            | Action::PropertiesCalculated(..)
            | Action::DrawnPropertiesCalculated(..)
            | Action::Centroid
            | Action::Attachment(_)
            | Action::RingArc
            | Action::ImplicitSmartsBond
            | Action::StereoGroup(_)
            | Action::RenumberStereoGroups
            | Action::DepthBonds
            | Action::ExportEditable(_)
            | Action::PublicationCopy
            | Action::CopyIdentity(_)
            | Action::Isotope(_)
            | Action::IdentityCopied(..)
            | Action::NameIdentity
            | Action::AddIdentityName => {}
        }
    }
}
const GENERIC_PROPERTIES: &str =
    "Generic structure · molecular properties are calculated after expansion.";

/// This is the engine's specific deferred-analysis result, not a generic
/// presence check: unrelated errors must retain their warning presentation.
pub(super) fn deferred_generic_properties(error: &str) -> Option<&'static str> {
    (error.strip_prefix("Invalid drawing: ") == Some(reshiki::generic::NOTICE))
        .then_some(GENERIC_PROPERTIES)
}

pub(super) fn card<'a, M: 'a>(body: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(body)
        .width(Length::Fill)
        .style(|theme| {
            let colors = crate::appearance::panel_colors(theme);
            container::Style {
                background: Some(colors.card.into()),
                text_color: Some(theme.palette().text),
                border: Border {
                    color: colors.border,
                    width: 1.,
                    radius: 8.into(),
                },
                ..Default::default()
            }
        })
        .into()
}
impl App {
    pub(super) fn show_molecular_properties(&mut self) -> Task<Message> {
        self.enter_inspector_page(InspectorTab::Properties);
        // A selected cycle folds the section away: unfold it.
        self.tab.cycle_inputs.purpose_open = true;
        self.inspector_open = true;
        self.inspector_tab = InspectorTab::Properties;
        self.tab.inspector_ui.model_controls = false;
        self.tool = Tool::Select;
        self.request_molecular_properties();

        let key = self.property_request_key();
        let properties = if key.atoms.is_empty() {
            Err("Select atoms or bonds to calculate their properties".into())
        } else {
            self.molecular_composition(&key.atoms, &self.tab.selected)
        };
        match properties {
            Ok((properties, drawn_only)) => {
                self.status = format!(
                    "Molecular properties · {} · {} g/mol{}",
                    self.shown_formula(&properties.display_formula),
                    molecular_weight(properties.mass, self.appearance.two_decimal_weight),
                    if drawn_only {
                        " · Drawn atoms only"
                    } else {
                        ""
                    }
                );
                self.error = false;
            }
            Err(error) => {
                self.status = error;
                self.error = true;
            }
        }
        iced::advanced::widget::operate(reshiki::accessibility::FocusControl::reveal(
            "inspector-section-RequestedMolecule",
        ))
        .discard()
    }

    pub(super) fn molecular_composition(
        &self,
        atoms: &[u64],
        selected: &[u64],
    ) -> Result<(reshiki::chemistry::Properties, bool), String> {
        let doc = &self.tab.doc;
        if reshiki::models3d::crystal::touches(doc, atoms) {
            reshiki::models3d::crystal::composition(doc, atoms).map(|p| (p, false))
        } else if self.attachments_in_scope(selected) {
            reshiki::attachments::composition(&self.attachment_scope(selected)).map(|p| (p, false))
        } else {
            reshiki::engine::property_composition(&self.property_fragment(atoms))
        }
    }

    /// Whether attachment points decide how `selected` is analyzed. An
    /// unrelated attachment elsewhere in the drawing does not, and one in an
    /// illustration does not when nothing is selected.
    pub(super) fn attachments_in_scope(&self, selected: &[u64]) -> bool {
        let doc = &self.tab.doc;
        if !reshiki::attachments::present(doc) {
            return false;
        }
        if selected.is_empty() {
            return doc
                .atoms
                .iter()
                .any(|atom| atom.attachment.is_some() && atom.purpose.is_chemical());
        }
        let ids: HashSet<_> = reshiki::editing::selection_ids(doc, selected)
            .into_iter()
            .collect();
        doc.atoms
            .iter()
            .any(|atom| atom.attachment.is_some() && ids.contains(&atom.id))
    }

    /// What a composition with attachment points counts: the selection, or the
    /// whole drawing without its illustrations, as [`Self::whole_property_key`].
    fn attachment_scope(&self, selected: &[u64]) -> std::borrow::Cow<'_, Document> {
        if selected.is_empty() {
            reshiki::purpose::only(&self.tab.doc, reshiki::purpose::Purpose::is_chemical)
        } else {
            std::borrow::Cow::Owned(reshiki::editing::selection(&self.tab.doc, selected))
        }
    }

    /// `[X]•⁺` reads `[X]⁺•` when the drawing style writes the charge first.
    pub(super) fn shown_formula(&self, formula: &str) -> String {
        match formula.split_once("]•") {
            Some((head, charge)) if self.tab.doc.drawing_style.charge_before_radical => {
                format!("{head}]{charge}•")
            }
            _ => formula.into(),
        }
    }

    pub(super) fn elemental_analysis(&self, a: &Analysis) -> Option<String> {
        let elements: Vec<_> = ["C", "H", "N", "S"]
            .into_iter()
            .filter_map(|symbol| {
                a.mass_percent
                    .iter()
                    .find(|(element, _)| element == symbol)
                    .map(|(_, percent)| format!("{symbol}, {percent:.2}"))
            })
            .collect();
        (!elements.is_empty()).then(|| {
            format!(
                "Anal. Calcd for {}: {}.",
                self.shown_formula(&a.display_formula),
                elements.join("; ")
            )
        })
    }

    fn property_key(&self) -> Option<PropertyKey> {
        if self.tab.selected.is_empty() {
            return None;
        }
        let selected = || reshiki::editing::analysis_atoms(&self.tab.doc, &self.tab.selected);
        let atoms = match self.tab.view_selection.borrow().as_ref() {
            Some(view) => view.selected_atoms.get_or_init(selected).clone(),
            None => selected(),
        };
        Some(PropertyKey {
            revision: self.tab.revision,
            epoch: self.tab.file_epoch,
            atoms,
        })
    }

    /// The molecule Properties describes. Atom maps belong to a reaction, so
    /// its SMILES (shown and copied there) leaves them out.
    pub(super) fn property_document(&self, key: &PropertyKey) -> Document {
        self.property_fragment(&key.atoms).document
    }

    fn property_fragment(&self, atoms: &[u64]) -> reshiki::editing::AnalysisFragment {
        let mut fragment = reshiki::editing::analysis_fragment(&self.tab.doc, atoms);
        for atom in &mut fragment.document.atoms {
            atom.map_num = 0;
        }
        fragment
    }

    pub(super) fn property_request_key(&self) -> PropertyKey {
        self.property_key()
            .unwrap_or_else(|| self.whole_property_key())
    }

    fn whole_property_key(&self) -> PropertyKey {
        // Illustration molecules are pictures, not part of the chemistry.
        let chemical = || {
            self.tab
                .doc
                .atoms
                .iter()
                .filter(|a| a.purpose.is_chemical())
                .map(|a| a.id)
                .collect()
        };
        let atoms = match self.tab.view_selection.borrow().as_ref() {
            Some(view) => view.chemical_atoms.get_or_init(chemical).clone(),
            None => chemical(),
        };
        PropertyKey {
            revision: self.tab.revision,
            epoch: self.tab.file_epoch,
            atoms,
        }
    }

    fn property_result(&self, key: &PropertyKey) -> Option<&Result<Analysis, String>> {
        [
            &self.tab.inspector_ui.whole_properties,
            &self.tab.inspector_ui.properties,
        ]
        .into_iter()
        .flatten()
        .find(|(saved, ..)| saved == key)
        .map(|(_, result, _)| result)
    }

    /// Formula and masses of the drawn atoms when the validated analysis
    /// failed; `None` once a full analysis exists.
    fn drawn_properties(&self, key: &PropertyKey) -> Option<&DrawnProperties> {
        if *key == self.whole_property_key() && self.tab.analysis.is_some() {
            return None;
        }
        [
            &self.tab.inspector_ui.whole_properties,
            &self.tab.inspector_ui.properties,
        ]
        .into_iter()
        .flatten()
        .find(|(saved, ..)| saved == key)
        .and_then(|(.., drawn)| drawn.as_ref())
    }

    fn whole_property_analysis(&self) -> Option<&Analysis> {
        self.tab.analysis.as_ref().or_else(|| {
            self.property_result(&self.whole_property_key())
                .and_then(|result| result.as_ref().ok())
        })
    }

    pub(super) fn property_analysis(&self) -> Option<&Analysis> {
        let key = self.property_request_key();
        if key == self.whole_property_key() {
            return self.whole_property_analysis();
        }
        self.property_result(&key)
            .and_then(|result| result.as_ref().ok())
    }

    fn property_classes(&self) -> Vec<&'static reshiki::chemistry::classes::Class> {
        if self.property_analysis().is_none() {
            return vec![];
        }
        let key = self.property_request_key();
        let mut cache = self.tab.inspector_ui.classes.borrow_mut();
        if cache.key.as_ref() != Some(&key) {
            cache.matches = reshiki::chemistry::document::prepare(&self.property_document(&key))
                .ok()
                .and_then(|molecule| {
                    reshiki::chemistry::classes::classify(&molecule.state.graph).ok()
                })
                .unwrap_or_default();
            cache.key = Some(key);
            #[cfg(test)]
            {
                cache.calculations += 1;
            }
        }
        cache.matches.clone()
    }

    fn checked_arrow_hints(&self) -> &[reshiki::reactions::ArrowSemanticsHint] {
        self.tab
            .inspector_ui
            .arrow_hints
            .as_ref()
            .filter(|(revision, epoch, _)| {
                *revision == self.tab.revision && *epoch == self.tab.file_epoch
            })
            .map_or(&[], |(_, _, hints)| hints.as_slice())
    }

    /// Normally keep whole-drawing work stable across selection changes. In
    /// drawing focus only schedule the scope shown by the molecular card.
    fn next_property_request(&self) -> Option<PropertyKey> {
        if !self.inspector_open
            || self.inspector_tab != InspectorTab::Properties
            || self.tab.busy
            || self.tab.erase_stroke
            || self.tab.optimization.is_some()
            || self.tab.inspector_ui.pending.is_some()
        {
            return None;
        }
        let focused = self.drawing_focus();
        if focused {
            if self.tab.joining.is_some()
                || self.tab.equipment_authoring.is_some()
                || self.tube_bend_active()
                || (self.tab.inspector_ui.model_controls && self.selected_visible_model())
            {
                return None;
            }
            let visible = if self.tab.selected.is_empty() {
                self.requested_molecular_properties()
            } else if self.selected_cycle().is_some() {
                self.tab.cycle_inputs.purpose_open
            } else {
                self.properties_molecular_selection(
                    &self.tab.selected.iter().copied().collect(),
                    self.selected_existing_model().is_some(),
                )
            };
            if !visible {
                return None;
            }
        }
        if self.attachments_in_scope(&self.tab.selected) {
            return None;
        }
        let whole = self.whole_property_key();
        (!focused && !self.attachments_in_scope(&[]))
            .then(|| whole.clone())
            .into_iter()
            .chain(std::iter::once_with(|| self.property_request_key()))
            .find(|key| {
                !key.atoms.is_empty()
                    && !reshiki::models3d::crystal::touches(&self.tab.doc, &key.atoms)
                    && !(key == &whole && self.tab.analysis.is_some())
                    && self.property_result(key).is_none()
            })
    }

    pub(super) fn properties_subscription(&self) -> Subscription<Message> {
        let Some(key) = self.next_property_request() else {
            return Subscription::none();
        };
        // Changing a fragment restarts its delay, so dragging does not queue chemistry jobs.
        iced::time::every(std::time::Duration::from_millis(350))
            .with(key)
            .map(|(key, _)| Message::InspectorAction(Action::RefreshPropertiesFor(key)))
    }

    pub(super) fn inspector_action(&mut self, action: Action) -> Task<Message> {
        if matches!(
            action,
            Action::Centroid
                | Action::Attachment(_)
                | Action::DepthBonds
                | Action::RingArc
                | Action::ImplicitSmartsBond
                | Action::StereoGroup(_)
                | Action::RenumberStereoGroups
        ) && self.refuse_model_view_geometry()
        {
            return Task::none();
        }
        match action {
            Action::BackPage => self.close_inspector_page(),
            Action::DismissMolecule => self.dismiss_molecular_properties(),
            Action::CopyIdentity(field) => self.copy_identity(field),
            Action::Isotope(action) => self.isotope_action(action),
            Action::IdentityCopied(key, result) => {
                self.identity_copied(key, result);
                Task::none()
            }
            Action::NameIdentity => self.name_identity(),
            Action::AddIdentityName => self.add_identity_name(),
            Action::ModelControls(open) => {
                if open && !self.selected_visible_model() {
                    return Task::none();
                }
                self.tab.inspector_ui.update(Action::ModelControls(open));
                iced::widget::operation::snap_to(
                    "inspector-content",
                    iced::widget::operation::RelativeOffset { x: 0., y: 0. },
                )
            }
            Action::ImplicitSmartsBond => {
                let before = self.tab.doc.clone();
                for bond in &mut self.tab.doc.bonds {
                    if self.tab.selected.contains(&bond.a)
                        && self.tab.selected.contains(&bond.b)
                        && bond.smarts.is_some()
                    {
                        BondPreset::Single.apply(bond);
                        bond.smarts = Some(String::new());
                    }
                }
                self.changed(before);
                Task::none()
            }
            Action::RingArc => {
                let before = self.tab.doc.clone();
                match reshiki::ring_arcs::toggle(&mut self.tab.doc, &self.tab.selected) {
                    Ok(on) => {
                        self.changed(before);
                        self.status = if on {
                            "Inner ring curve added · Bond orders retained"
                        } else {
                            "Inner ring curve removed"
                        }
                        .into();
                        self.error = false;
                    }
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                    }
                }
                Task::none()
            }
            Action::Centroid => {
                let before = self.tab.doc.clone();
                match reshiki::projection::add_centroid(&mut self.tab.doc, &self.tab.selected) {
                    Ok(id) => {
                        self.tab.selected = vec![id];
                        self.changed(before);
                        self.tab
                            .key_object
                            .refresh(&self.tab.doc, &self.tab.selected);
                        self.status =
                            "Centroid added · Draw a dashed contact from this point".into();
                    }
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                    }
                }
                Task::none()
            }
            Action::Attachment(kind) => {
                let before = self.tab.doc.clone();
                match reshiki::attachments::add(&mut self.tab.doc, &self.tab.selected, kind) {
                    Ok(id) => {
                        self.tab.selected = vec![id];
                        self.changed(before);
                        self.tab
                            .key_object
                            .refresh(&self.tab.doc, &self.tab.selected);
                        self.status =
                            "Attachment point added · Bond * to the metal or substituent".into();
                        self.error = false;
                    }
                    Err(error) => {
                        self.status = error;
                        self.error = true;
                    }
                }
                Task::none()
            }
            Action::StereoGroup(choice) => {
                let group = match choice {
                    GroupChoice::Absolute => None,
                    GroupChoice::Group(group) | GroupChoice::New(group) => Some(group),
                };
                let before = self.tab.doc.clone();
                for atom in self
                    .tab
                    .doc
                    .atoms
                    .iter_mut()
                    .filter(|a| a.cip_label.is_some() && self.tab.selected.contains(&a.id))
                {
                    atom.stereo_group = group;
                }
                if self.tab.doc != before {
                    self.changed(before);
                }
                Task::none()
            }
            Action::RenumberStereoGroups => {
                let before = self.tab.doc.clone();
                if reshiki::stereo_groups::renumber(&mut self.tab.doc) {
                    self.changed(before);
                }
                Task::none()
            }
            Action::DepthBonds => {
                let before = self.tab.doc.clone();
                reshiki::projection::depth_bonds(&mut self.tab.doc, &self.tab.selected);
                self.changed(before);
                Task::none()
            }
            // A timer can already be queued when the user hides the card or
            // switches into drawing focus. Explicit recalculation stays available.
            Action::RefreshPropertiesFor(key)
                if self.drawing_focus() && self.next_property_request().as_ref() != Some(&key) =>
            {
                Task::none()
            }
            Action::RefreshProperties | Action::RefreshPropertiesFor(_) => {
                if matches!(action, Action::RefreshProperties) {
                    self.tab.inspector_ui.arrow_hints = Some((
                        self.tab.revision,
                        self.tab.file_epoch,
                        reshiki::reactions::arrow_semantics_hints(&self.tab.doc),
                    ));
                }
                let key = match &action {
                    Action::RefreshPropertiesFor(key) => key.clone(),
                    _ => self.property_request_key(),
                };
                if key != self.whole_property_key() && key != self.property_request_key() {
                    return Task::none();
                }
                if key.atoms.is_empty() || self.tab.inspector_ui.pending.is_some() {
                    return Task::none();
                }
                if matches!(action, Action::RefreshPropertiesFor(_))
                    && ((key == self.whole_property_key() && self.tab.analysis.is_some())
                        || self.property_result(&key).is_some())
                {
                    return Task::none();
                }
                let fragment = self.property_fragment(&key.atoms);
                self.tab.inspector_ui.pending_revision = key.revision;
                self.tab.inspector_ui.pending = Some(key.clone());
                if key == self.whole_property_key() {
                    self.tab.inspector_ui.whole_properties = None;
                }
                if key == self.property_request_key() {
                    self.tab.inspector_ui.properties = None;
                }
                let engine = self.engine.clone();
                Task::perform(
                    async move { engine.analyze_properties(fragment).await },
                    move |result| {
                        let key = key.clone();
                        Message::InspectorAction(match result {
                            Ok(PropertyAnalysis::Complete(analysis)) => {
                                Action::PropertiesCalculated(key, Box::new(Ok(analysis)))
                            }
                            Ok(PropertyAnalysis::Drawn(drawn)) => {
                                Action::DrawnPropertiesCalculated(key, Box::new(drawn))
                            }
                            Err(error) => Action::PropertiesCalculated(key, Box::new(Err(error))),
                        })
                    },
                )
            }
            Action::PropertiesCalculated(key, result) => {
                self.store_properties(key, *result, None);
                Task::none()
            }
            Action::DrawnPropertiesCalculated(key, drawn) => {
                self.store_properties(key, Err(drawn.reason.clone()), Some(*drawn));
                Task::none()
            }
            Action::ExportBackground(background) => {
                self.export_tab_background = background;
                Task::none()
            }
            Action::PublicationCopy => self.publication_copy(),
            Action::ExportEditable(editable) => {
                self.export_tab_editable = editable;
                Task::none()
            }
            Action::ExportModel(format) => {
                self.tab.inspector_ui.stl_options = false;
                self.export_3d_model(format)
            }
            other => {
                if let Action::Section(Section::Molecule, expanded) = &other {
                    self.tabs.molecular_expanded = Some(*expanded);
                }
                self.tab.inspector_ui.update(other);
                Task::none()
            }
        }
    }

    fn store_properties(
        &mut self,
        mut key: PropertyKey,
        result: Result<Analysis, String>,
        drawn: Option<DrawnProperties>,
    ) {
        if self.tab.inspector_ui.pending.as_ref() != Some(&key) {
            return;
        }
        self.tab.inspector_ui.pending = None;
        key.revision = self.tab.inspector_ui.pending_revision;
        // Never apply fragment labels or hydrogen counts to the original drawing.
        // A selection change may keep a whole-drawing receipt useful, but a new
        // chemistry revision or file epoch makes both kinds of receipt stale.
        if self.whole_property_key() == key {
            self.tab.inspector_ui.whole_properties =
                Some((key.clone(), result.clone(), drawn.clone()));
        }
        if self.property_request_key() == key {
            self.tab.inspector_ui.properties = Some((key, result, drawn));
        }
    }

    fn property_summary(&self) -> String {
        let summary = |scope: &str, key: &PropertyKey, analysis: Option<&Analysis>| {
            let properties = if !key.atoms.is_empty()
                && reshiki::models3d::crystal::touches(&self.tab.doc, &key.atoms)
            {
                reshiki::models3d::crystal::composition(&self.tab.doc, &key.atoms)
                    .ok()
                    .map(|p| (self.shown_formula(&p.display_formula), p.mass, ""))
            } else if let Some(a) = analysis {
                Some((self.shown_formula(&a.display_formula), a.mass, ""))
            } else {
                self.drawn_properties(key).map(|d| {
                    (
                        self.shown_formula(&d.display_formula),
                        d.mass,
                        " · Drawn atoms only",
                    )
                })
            };
            properties.map_or_else(
                || scope.into(),
                |(formula, mass, note)| {
                    format!(
                        "{scope} · {formula} · {}\u{a0}g/\u{2060}mol{note}",
                        molecular_weight(mass, self.appearance.two_decimal_weight)
                    )
                },
            )
        };
        let whole_key = self.whole_property_key();
        let whole = if !reshiki::models3d::crystal::touches(&self.tab.doc, &whole_key.atoms)
            && self.whole_property_analysis().is_none()
            && self.drawn_properties(&whole_key).is_none()
            && self
                .property_result(&self.whole_property_key())
                .is_some_and(Result::is_err)
        {
            "Whole drawing · Unavailable".into()
        } else {
            summary("Whole drawing", &whole_key, self.whole_property_analysis())
        };
        let Some(key) = self.property_key() else {
            return whole;
        };
        let selection = if key.atoms.is_empty() {
            "No atoms selected".into()
        } else {
            summary("Selection", &key, self.property_analysis())
        };
        format!("{whole}\n{selection}")
    }

    pub(super) fn inspector_section<'a>(
        &'a self,
        section: Section,
        title: &'static str,
        summary: impl Into<String>,
        expanded: bool,
        content: impl Into<Element<'a, Message>>,
    ) -> Element<'a, Message> {
        self.inspector_section_lazy(section, title, summary, expanded, || content)
    }

    pub(super) fn inspector_section_lazy<'a, Content: Into<Element<'a, Message>>>(
        &'a self,
        section: Section,
        title: &'static str,
        summary: impl Into<String>,
        expanded: bool,
        content: impl FnOnce() -> Content,
    ) -> Element<'a, Message> {
        let expanded = self.tab.inspector_ui.expanded(section).unwrap_or(expanded);
        let summary = summary.into();
        let summary = if expanded && title == "Identity" {
            String::new()
        } else {
            summary
        };
        let mut heading = column![super::workspace::disclosure_heading(title, expanded)].spacing(3);
        if !summary.is_empty() {
            heading = heading.push(text(summary).size(11).style(muted_text));
        }
        let mut body = column![
            super::workspace::disclosure_control(
                format!("inspector-section-{section:?}"),
                format!(
                    "{title}: {}",
                    if expanded { "expanded" } else { "collapsed" }
                ),
                heading,
                expanded,
            )
            .padding(10)
            .on_press(Message::InspectorAction(Action::Section(
                section, !expanded
            )))
        ];
        if expanded {
            body = body.push(container(content()).padding(iced::Padding {
                top: 2.,
                right: 10.,
                bottom: 12.,
                left: 10.,
            }));
        }
        card(body)
    }

    pub(super) fn properties_panel(&self) -> Element<'_, Message> {
        if self.tab.optimization.is_some() {
            return column![
                card(container(self.optimization_panel()).padding(12)),
                text("Apply or cancel the preview to edit other properties.")
                    .size(11)
                    .style(muted_text),
            ]
            .spacing(10)
            .into();
        }
        if self.tab.inspector_ui.model_controls && self.selected_visible_model() {
            let mut body = column![
                super::workspace::command(
                    "‹ All properties",
                    Message::InspectorAction(Action::ModelControls(false)),
                ),
                text("3D model controls").size(14),
            ]
            .spacing(10);
            if let Some(section) = self.model_section() {
                body = body.push(section);
            }
            if let Some(section) = self.structure_section() {
                body = body.push(section);
            }
            return body.into();
        }
        let panel = self.ordinary_properties_panel();
        match self.xtb_back_to_results() {
            Some(back) => column![back, panel].spacing(10).into(),
            None => panel,
        }
    }

    fn selected_visible_model(&self) -> bool {
        self.selected_existing_model()
            .is_some_and(|model| model.display != reshiki::models3d::Display::TwoD)
    }

    fn ordinary_properties_panel(&self) -> Element<'_, Message> {
        let selected: HashSet<_> = self.tab.selected.iter().copied().collect();
        let opened = self.opened_section();
        if selected.is_empty() {
            return self.unselected_properties_panel();
        }
        let model = self.selected_existing_model();
        let molecular = self.properties_molecular_selection(&selected, model.is_some());
        if self.selected_model_view().is_some() {
            let mut body = column![text("3D view").size(14)].spacing(10);
            if let Some(section) = self.model_section() {
                body = body.push(section);
            }
            if let Some(section) = self.structure_section() {
                body = body.push(section);
            }
            if molecular {
                body = body.push(self.molecular_section(opened));
            }
            return body
                .push(
                    (self.tool != Tool::MsScissors)
                        .then(|| panel_action("Hide 3D view", Message::Delete)),
                )
                .into();
        }
        let mut body = column![text(self.properties_selection_summary()).size(14)].spacing(10);
        if self.can_define_equipment() {
            body = body.push(super::workspace::command(
                super::equipment_authoring::DEFINE,
                Message::EquipmentAuthoring(super::equipment_authoring::Action::Begin),
            ));
        }
        let cycle = self.cycle_card();
        let show_cycle = cycle.is_some();
        let selected_atoms = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|atom| selected.contains(&atom.id))
            .count();
        if (self.tool == Tool::MsScissors || (self.tool.selects() && selected_atoms > 0))
            && let Some(controls) = self.ms_fragment_controls()
        {
            body = body.push(controls);
        }
        let mixed_selection = !show_cycle && selected_atoms > 0 && selected_atoms < selected.len();
        let selection_cards =
            || {
                column![
                    (molecular && !show_cycle).then(
                        || self.molecular_section(if mixed_selection { None } else { opened })
                    ),
                    self.selection_panel(&selected, opened),
                ]
                .spacing(10)
            };
        let styled_graphics = self.selected_styled_graphics().next().is_some();
        if let Some(table) = self.table_card() {
            body = body.push(card(container(table).padding(12)));
        }
        if self
            .tab
            .doc
            .graphics
            .iter()
            .any(|g| selected.contains(&g.id) && g.tlc.is_some())
        {
            body = body.push(card(container(self.tlc_panel()).padding(12)));
        }
        if let Some(ir) = self.ir_figure_card() {
            body = body.push(card(container(ir).padding(12)));
        }
        if let Some(uv) = self.uv_figure_card() {
            body = body.push(card(container(uv).padding(12)));
        }
        if let Some(mo) = self.mo_diagram_card() {
            body = body.push(card(container(mo).padding(12)));
        }
        if let Some(energy) = self.energy_profile_card() {
            body = body.push(card(container(energy).padding(12)));
        }
        if let Some(path) = self.path_animation_card() {
            body = body.push(card(container(path).padding(12)));
        }
        // A selected panel's title and appearance precede what it holds.
        let panel_card = self.figure_panel_card().filter(|_| styled_graphics);
        let panel_first = panel_card.is_some();
        if let Some(panel) = panel_card {
            body = body.push(card(container(panel).padding(12)));
            if !show_cycle {
                body = body.push(card(container(self.graphic_panel()).padding(12)));
            }
        }
        if mixed_selection {
            body = body
                .push(self.purpose_row(&selected))
                .push(selection_cards());
        }
        if !show_cycle
            && !mixed_selection
            && let Some(row) = self.purpose_row(&selected)
        {
            body = body.push(row);
        }
        if let Some(review) = self.cycle_proposal_card() {
            body = body.push(card(container(review).padding(12)));
        }
        if let Some(review) = self.step_review_card() {
            body = body.push(card(container(review).padding(12)));
        }
        if let Some(cycle) = cycle {
            use super::cycles::{Action, disclosure};
            let open = self.tab.cycle_inputs.purpose_open;
            let mut properties = column![disclosure(
                "cycle-purpose-properties",
                "Purpose and properties",
                open,
                Action::TogglePurpose,
            )]
            .spacing(10);
            if open {
                properties = properties
                    .push(self.purpose_row(&selected))
                    .push(self.molecular_section(opened));
            }
            body = body
                .push(card(container(cycle).padding(12)))
                .push(properties);
        } else if let Some(cycle) = self.cycle_part_card() {
            body = body.push(card(container(cycle).padding(12)));
        }
        let crystal_first = model.is_some_and(|model| {
            model.cell.is_some() && model.display == reshiki::models3d::Display::TwoD
        });
        if crystal_first && let Some(section) = self.structure_section() {
            body = body.push(section);
        }
        if let Some(piece) = self.piece_card() {
            body = body.push(piece);
        }
        // Pieces, tables and TLC plates own their paint; a cycle's host style still
        // styles its arrows, including when it is held by a figure panel.
        if styled_graphics && (!panel_first || show_cycle) {
            body = body.push(card(container(self.graphic_panel()).padding(12)));
        }
        if let Some(layout) = self.layout_card() {
            body = body.push(card(container(layout).padding(12)));
        }
        if let Some(section) = self.repeating_unit_section() {
            body = body.push(section);
        }
        if self
            .tab
            .doc
            .graphics
            .iter()
            .any(|g| selected.contains(&g.id) && g.picture.is_some())
        {
            body = body.push(card(container(self.picture_panel()).padding(12)));
        }
        if self.tab.doc.arrows.iter().any(|a| selected.contains(&a.id)) {
            body = body.push(card(container(self.arrow_panel()).padding(12)));
        }
        if let Some(panel) = self.arrow_label_gap_panel() {
            body = body.push(panel);
        }
        if self.tab.selected.len() == 1
            && self
                .tab
                .caption_target
                .is_some_and(|id| selected.contains(&id))
        {
            body = body.push(card(container(self.text_panel()).padding(12)));
        }
        if !mixed_selection {
            body = body.push(selection_cards());
        }
        if self.properties_generic_selection()
            && let Some(section) = self.generic_structure_section()
        {
            body = body.push(section);
        }
        // A 2D crystal keeps Repeat and Look along first; other selected model
        // controls follow the selection's chemistry and appearance.
        if molecular
            && !crystal_first
            && let Some(section) = self.structure_section()
        {
            body = body.push(section);
        }
        if model.is_some_and(|model| model.display == reshiki::models3d::Display::ThreeD) {
            body = body.push(
                super::workspace::accessible_command(
                    "model-controls-open",
                    "Open the selected 3D model's controls",
                    "3D model controls…",
                )
                .width(Length::Fill)
                .style(crate::appearance::secondary)
                .on_press(Message::InspectorAction(Action::ModelControls(true))),
            );
        }
        if let Some(section) = self.model_section() {
            body = body.push(section);
        }
        if let Some(section) = self.rear_opacity_section() {
            body = body.push(section);
        }
        if let Some(notice) = self.properties_contrast_notice(Some(&selected)) {
            body = body.push(notice);
        }
        // Keep this the final control for every ordinary selection context.
        let delete_label = if self.selected_bond().is_some() {
            "Delete bond"
        } else {
            "Delete selection"
        };
        body.push(
            reshiki::accessibility::button(
                "selection-delete",
                delete_label,
                text(delete_label).size(12).width(Length::Fill).center(),
            )
            .padding([6, 8])
            .width(Length::Fill)
            .style(crate::appearance::secondary)
            .on_press_maybe((self.tool != Tool::MsScissors).then_some(Message::Delete)),
        )
        .into()
    }

    fn molecular_section(&self, opened: Option<Section>) -> Element<'_, Message> {
        let special = self.special_molecular_scope();
        let section = if self.requested_molecular_properties() {
            Section::RequestedMolecule
        } else {
            Section::Molecule
        };
        let summary = self.property_summary();
        let summary = if self.tab.selected.is_empty() {
            summary
        } else {
            summary.rsplit('\n').next().unwrap_or("").to_owned()
        };
        column![
            self.inspector_section_lazy(
                section,
                if special {
                    "Molecular properties"
                } else {
                    "Identity"
                },
                summary,
                opened == Some(section) || section == Section::RequestedMolecule,
                || self.molecular_properties(),
            ),
            (!special && self.property_analysis().is_some()).then(|| {
                self.inspector_section_lazy(Section::Descriptors, "Descriptors", "", false, || {
                    self.descriptor_properties()
                })
            }),
            (section == Section::RequestedMolecule).then(|| {
                super::workspace::accessible_command(
                    "properties-close-analysis",
                    "Close analysis and return to the drawing",
                    "Close analysis",
                )
                .on_press(Message::InspectorAction(Action::DismissMolecule))
            }),
        ]
        .spacing(10)
        .into()
    }

    /// Show this property under the selected molecule, or hide it.
    fn property_pin(&self, property: reshiki::linked_properties::Property) -> Element<'_, Message> {
        self.property_pin_enabled(property, true)
    }

    fn property_pin_enabled(
        &self,
        property: reshiki::linked_properties::Property,
        allowed: bool,
    ) -> Element<'_, Message> {
        use super::icons::{Glyph, Icon};
        let target = self.property_target(&[]);
        let available = target.is_some();
        let shown = target
            .as_ref()
            .is_some_and(|atoms| reshiki::linked_properties::shown(&self.tab.doc, atoms, property));
        hover_hint(
            reshiki::accessibility::button(
                format!("property-pin-{property:?}"),
                format!("Show {} under the molecule", property.name()),
                iced::widget::canvas(Glyph(Icon::Pin, shown))
                    .width(PIN)
                    .height(PIN),
            )
            .padding(0)
            .checked(shown)
            .style(control(shown))
            .on_press_maybe(
                target
                    .filter(|_| allowed)
                    .map(|atoms| Message::ToggleProperty(atoms, property)),
            ),
            if !allowed {
                "Select a complete molecule for automatic names"
            } else if shown {
                "Hide from the molecule"
            } else if available {
                "Show under the molecule"
            } else {
                "Select one molecule to show this under it"
            },
            tooltip::Position::Left,
        )
        .into()
    }

    /// The decimal places of a Mol. Wt. or Exact Mass line shown under the
    /// selected molecule.
    fn property_places(
        &self,
        property: reshiki::linked_properties::Property,
    ) -> Option<Element<'_, Message>> {
        use reshiki::linked_properties::{Property, PropertyCaption, caption};
        if !matches!(property, Property::Weight | Property::ExactMass) {
            return None;
        }
        let atoms = self.property_target(&[])?;
        let places = caption(&self.tab.doc, &atoms)
            .filter(|link| link.properties.contains(&property))?
            .places(property);
        let choices: Vec<_> = (0..=PropertyCaption::MAX_PLACES).map(Places).collect();
        Some(
            hover_hint(
                crate::appearance::pick_list(choices, Some(Places(places)), move |Places(n)| {
                    Message::PropertyPlaces(atoms.clone(), property, n)
                })
                .text_size(11)
                .padding([2, 4]),
                "Decimal places under the molecule",
                tooltip::Position::Left,
            )
            .into(),
        )
    }

    /// The molecule's name at the top of Molecular properties: empty shows
    /// the automatic name, typing and Return sets a custom one, ↺ goes back.
    fn molecule_name(&self, atoms: Vec<u64>, automatic_allowed: bool) -> Element<'_, Message> {
        use super::naming::Action;
        use reshiki::linked_properties::{Property, caption};
        let link = caption(&self.tab.doc, &atoms);
        let custom = link.map_or("", |link| link.custom_name.as_str());
        let automatic = link.map_or("", |link| link.name.as_str());
        let state = &self.tab.naming;
        let value = match &state.name_draft {
            Some((draft, name)) if *draft == atoms => name.as_str(),
            _ => custom,
        };
        let failed = link.and_then(|link| state.caption_failed.get(&link.smiles));
        let placeholder = if !automatic.is_empty() {
            automatic
        } else if link.is_some_and(|link| link.needs_name()) && failed.is_none() {
            "Naming…"
        } else {
            "Automatic name"
        };
        let source = if !custom.is_empty() {
            format!(
                "Custom name · automatic: {}",
                if automatic.is_empty() {
                    "–"
                } else {
                    automatic
                }
            )
        } else if let Some(error) = failed {
            format!("No automatic name: {error}")
        } else {
            "Automatic (IUPAC) · type a name, then Return".into()
        };
        let mut field = column![
            text("Name").size(11).style(muted_text),
            row![
                reshiki::accessibility::text_input(
                    "molecule-name",
                    "Molecule name",
                    placeholder,
                    value
                )
                .on_input({
                    let atoms = atoms.clone();
                    move |name| Message::Naming(Action::NameDraft(atoms.clone(), name))
                })
                .on_submit_maybe((automatic_allowed || !value.trim().is_empty()).then_some(
                    Message::Naming(Action::Rename(atoms.clone(), value.to_owned()))
                ))
                .size(12)
                .padding(6)
                .style(crate::appearance::input_style),
                hover_hint(
                    reshiki::accessibility::button(
                        "molecule-name-automatic",
                        "Use the automatic name",
                        text("↺").size(13),
                    )
                    .padding([3, 6])
                    .style(control(false))
                    .on_press_maybe(
                        (automatic_allowed && !custom.is_empty()).then(|| {
                            Message::Naming(Action::Rename(atoms.clone(), String::new()))
                        })
                    ),
                    "Use the automatic name",
                    tooltip::Position::Left,
                ),
                self.property_pin_enabled(Property::Name, automatic_allowed),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(source)
                .size(11)
                .style(muted_text)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(4);
        if link.is_some_and(|link| link.renamed_structure_changed()) {
            field = field.push(
                text("Structure changed since you named it.")
                    .size(11)
                    .color(self.theme().palette().warning),
            );
        }
        field.into()
    }

    fn molecular_properties(&self) -> Element<'_, Message> {
        // Let the crystal subsystem decide which drawings need a constrained
        // analysis scope, including distance provenance retained without a cell.
        let whole = self.tab.selected.is_empty();
        let crystal_ids = reshiki::models3d::crystal::touches(&self.tab.doc, &[]).then(|| {
            if whole {
                return self.whole_property_key().atoms;
            }
            let selected: HashSet<_> = self.tab.selected.iter().copied().collect();
            self.tab
                .doc
                .atoms
                .iter()
                .filter(|a| selected.contains(&a.id))
                .map(|a| a.id)
                .collect::<Vec<_>>()
        });
        // Ordinary molecules beside a crystal keep their chemistry analysis, and
        // so does a whole drawing whose only crystal is an illustration.
        if let Some(ids) = crystal_ids.filter(|ids| {
            !(whole && ids.is_empty()) && reshiki::models3d::crystal::touches(&self.tab.doc, ids)
        }) {
            let mut body = column![
                text(reshiki::models3d::crystal::analysis_notice(&self.tab.doc))
                    .size(11)
                    .style(muted_text)
            ]
            .spacing(8);
            for note in reshiki::models3d::crystal::import_notes_with(&self.tab.doc, &ids, |i| {
                self.model_stale(i)
            }) {
                body = body.push(text(note).size(11).style(muted_text));
            }
            return container(body).padding(10).into();
        }
        if self.attachments_in_scope(&self.tab.selected) {
            let (revision, epoch) = (self.tab.revision, self.tab.file_epoch);
            let mut cache = self.tab.inspector_ui.composition.borrow_mut();
            if !cache.key.as_ref().is_some_and(|(cached, file, ids)| {
                (*cached, *file) == (revision, epoch) && *ids == self.tab.selected
            }) {
                let doc = self.attachment_scope(&self.tab.selected);
                cache.shown = reshiki::attachments::composition(&doc)
                    .ok()
                    .map(|composition| {
                        (
                            composition.display_formula,
                            composition.mass,
                            doc.atoms.iter().filter(|a| a.element != "*").count(),
                        )
                    });
                cache.key = Some((revision, epoch, self.tab.selected.clone()));
                #[cfg(test)]
                {
                    cache.calculations += 1;
                }
            }
            let mut body = column![
                text(reshiki::attachments::ANALYSIS_NOTICE)
                    .size(11)
                    .style(muted_text)
            ]
            .spacing(8);
            if let Some((formula, mass, atoms)) = &cache.shown {
                body = body
                    .push(
                        text(format!(
                            "{} · {}\u{a0}g/\u{2060}mol",
                            self.shown_formula(formula),
                            molecular_weight(*mass, self.appearance.two_decimal_weight)
                        ))
                        .size(14),
                    )
                    .push(
                        text(format!(
                            "{atoms} defined atoms · Attachment points excluded"
                        ))
                        .size(11)
                        .style(muted_text),
                    );
            }
            return container(body).padding(10).into();
        }
        let key = self.property_key();
        let ids: HashSet<_> = key
            .as_ref()
            .map(|key| key.atoms.iter().copied().collect())
            .unwrap_or_default();
        let (atoms, bonds) = if key.is_some() {
            (
                ids.len(),
                self.tab
                    .doc
                    .bonds
                    .iter()
                    .filter(|b| ids.contains(&b.a) && ids.contains(&b.b))
                    .count(),
            )
        } else {
            (self.tab.doc.atoms.len(), self.tab.doc.bonds.len())
        };
        // A selection's counts are already the panel's summary.
        let mut body = column![key.is_none().then(|| {
            text(super::workspace::atom_bond_counts(atoms, bonds))
                .size(11)
                .style(muted_text)
        })]
        .spacing(8);
        for hint in self
            .checked_arrow_hints()
            .iter()
            .filter(|hint| self.tab.selected.is_empty() || self.tab.selected.contains(&hint.arrow))
        {
            body = body.push(text(hint.kind.message()).size(11).style(muted_text));
        }
        let scope = self.property_request_key().atoms;
        if !(whole && scope.is_empty()) {
            for note in reshiki::models3d::crystal::import_notes_with(&self.tab.doc, &scope, |i| {
                self.model_stale(i)
            }) {
                body = body.push(text(note).size(11).style(muted_text));
            }
        }
        if key
            .as_ref()
            .is_some_and(|key| self.drawn_properties(key).is_none())
            && self
                .tab
                .doc
                .bonds
                .iter()
                .any(|b| ids.contains(&b.a) != ids.contains(&b.b))
        {
            body = body.push(
                text("Implicit H recalculated at cut bonds")
                    .size(11)
                    .style(muted_text),
            );
        }
        if let Some(a) = self.property_analysis() {
            body = body.push(self.identity_content(a));
        } else if atoms == 0 {
            return body
                .push(
                    text(if key.is_some() {
                        "Clear the selection for the whole drawing"
                    } else {
                        "Draw or import a molecule"
                    })
                    .size(12)
                    .style(muted_text),
                )
                .into();
        } else if key.is_none() && self.whole_property_key().atoms.is_empty() {
            // Only pictures: nothing is calculated, so say so.
            return body
                .push(
                    text("Illustrations have no molecular properties")
                        .size(12)
                        .style(muted_text),
                )
                .into();
        } else if let Some(drawn) = self.drawn_properties(&self.property_request_key()) {
            body = body.push(self.drawn_properties_panel(drawn));
        } else if let Some(Err(error)) = self.property_result(&self.property_request_key()) {
            body = body.push(if let Some(notice) = deferred_generic_properties(error) {
                text(notice).size(12).style(muted_text)
            } else {
                text(error)
                    .size(12)
                    .style(crate::appearance::text_color(Color::from_rgb8(182, 66, 61)))
            });
        } else {
            body = body.push(
                text(if key.is_some() {
                    "Calculating selection…"
                } else {
                    "Calculating molecular properties…"
                })
                .size(12)
                .style(muted_text),
            );
        }
        if self.property_analysis().is_some() {
            return body.into();
        }
        body.push(self.identity_name_options())
            .push(self.molecular_actions())
            .into()
    }

    /// Drawn formula and masses with why descriptors are missing, so a
    /// failed validation never reads as zeros.
    fn drawn_properties_panel(&self, drawn: &DrawnProperties) -> Element<'_, Message> {
        let line = |label: &'static str, value: String| {
            row![
                text(label).size(11).style(muted_text).width(Length::Fill),
                text(value).size(12)
            ]
            .spacing(6)
            .align_y(Alignment::Center)
        };
        column![
            text(self.shown_formula(&drawn.display_formula)).size(14).wrapping(text::Wrapping::WordOrGlyph),
            line(
                "Weight (g/mol)",
                molecular_weight(drawn.mass, self.appearance.two_decimal_weight)
            ),
            line("Exact mass (Da)", format!("{:.5}", drawn.exact_mass)),
            text(format!("Drawn atoms only · {}", drawn.reason))
                .size(11)
                .wrapping(text::Wrapping::WordOrGlyph)
                .style(muted_text),
            text("Descriptors unavailable: cLogP, TPSA, H-bond donors and acceptors, rings, unpaired electrons, SMILES and InChI")
                .size(11)
                .style(muted_text),
        ]
        .spacing(6)
        .into()
    }

    fn molecular_actions(&self) -> Element<'_, Message> {
        let key = self.property_key();
        column![]
            .push(
                reshiki::accessibility::button(
                    "identity-isotope-envelope",
                    "Isotope envelope of the intact molecule",
                    text("Isotope envelope")
                        .size(12)
                        .width(Length::Fill)
                        .center(),
                )
                .padding([6, 8])
                .width(Length::Fill)
                .on_press(Message::Inspector(InspectorTab::IsotopeEnvelope))
                .style(crate::appearance::secondary),
            )
            .push((!self.drawing_focus()).then(|| {
                reshiki::accessibility::button(
                    "nmr.open",
                    "Predict NMR shifts for the selected molecule",
                    text("Predict NMR…").size(12).width(Length::Fill).center(),
                )
                .padding([6, 8])
                .width(Length::Fill)
                .on_press(Message::Nmr(super::nmr::Action::Open))
                .style(crate::appearance::secondary)
            }))
            .push(
                panel_action(
                    if key.is_some() {
                        "Recalculate selection"
                    } else {
                        "Recalculate"
                    },
                    Message::InspectorAction(Action::RefreshProperties),
                )
                .on_press_maybe(
                    (!self.tab.busy && self.tab.inspector_ui.pending.is_none())
                        .then_some(Message::InspectorAction(Action::RefreshProperties)),
                ),
            )
            .spacing(6)
            .into()
    }

    pub(super) fn alignment_count(&self) -> usize {
        if self.selected_model_view().is_some() {
            return 1;
        }
        if self.tab.selected.len() <= 1 {
            return self.tab.selected.len();
        }
        // Hover and zoom rebuild the toolbar without changing which selected
        // objects move together. Include non-atom IDs in the selection key.
        let mut cache = self.tab.inspector_ui.alignment.borrow_mut();
        if let Some((key, count)) = cache.as_ref()
            && key.epoch == self.tab.file_epoch
            && key.revision == self.tab.revision
            && key.atoms == self.tab.selected
        {
            return *count;
        }
        let count = reshiki::editing::groups(&self.tab.doc, &self.tab.selected).len();
        *cache = Some((
            PropertyKey {
                epoch: self.tab.file_epoch,
                revision: self.tab.revision,
                atoms: self.tab.selected.clone(),
            },
            count,
        ));
        count
    }

    fn has_selected_ring(&self) -> bool {
        if self.tab.selected.len() < 3 {
            return false;
        }
        // Ring detection does linear atom lookups for each selected ID. Reject
        // large chemical selections before doing that work, while retaining
        // selections that include extra nonchemical objects or dummy points.
        let selected: HashSet<_> = self.tab.selected.iter().copied().collect();
        let ring_atoms = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| selected.contains(&a.id) && a.centroid.is_empty() && a.element != "*")
            .take(9)
            .count();
        (3..=8).contains(&ring_atoms)
            && reshiki::rings::selected_cycle(&self.tab.doc, &self.tab.selected).is_some()
    }

    /// The one section a selection opens. Sections the user opened or
    /// closed keep that state.
    fn opened_section(&self) -> Option<Section> {
        #[cfg(test)]
        OPENED_SECTIONS.with(|count| count.set(count.get() + 1));
        if self.tab.selected.is_empty() {
            return (!self.tab.doc.atoms.is_empty()).then_some(Section::Molecule);
        }
        if self.selected_existing_model().is_some_and(|model| {
            model.cell.is_some() && model.display == reshiki::models3d::Display::TwoD
        }) {
            return Some(Section::Structure);
        }
        let selected: HashSet<_> = self.tab.selected.iter().copied().collect();
        if self
            .tab
            .doc
            .bonds
            .iter()
            .any(|b| selected.contains(&b.a) && selected.contains(&b.b))
        {
            // Whole molecules, as a double-click or Select all gives, keep their properties open.
            return Some(
                if reshiki::reactions::whole_molecules(&self.tab.doc, &selected) {
                    Section::Molecule
                } else {
                    Section::Bonds
                },
            );
        }
        let atoms: Vec<_> = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| selected.contains(&a.id))
            .collect();
        (atoms.len() == 1
            || atoms
                .iter()
                .any(|a| !a.marks.is_empty() || a.radical_electrons != 0))
        .then_some(Section::Atoms)
    }

    /// Centroids, dummy atoms and semantic attachment points for the
    /// selected atoms; the rules match the right-click menu.
    fn attachment_points(&self, selected: &[&reshiki::document::Atom]) -> Element<'_, Message> {
        let atoms = selected
            .iter()
            .filter(|a| a.element != "*" && a.centroid.is_empty())
            .count();
        let centroid = (2..=300).contains(&atoms);
        let attachment = centroid && atoms == self.tab.selected.len();
        let item = |label, message: Message, enabled: bool, hint: &'static str, reason| {
            hover_hint(
                panel_action(label, message.clone())
                    .on_press_maybe(enabled.then_some(message))
                    .width(Length::Fill),
                if enabled { hint } else { reason },
                tooltip::Position::Top,
            )
        };
        let kind = |kind| Message::InspectorAction(Action::Attachment(kind));
        column![
            text("Attachment points").size(11).style(muted_text),
            row![
                item(
                    "Add centroid",
                    Message::InspectorAction(Action::Centroid),
                    centroid,
                    "A point at the center of the selected atoms · Draw a dashed contact from it",
                    "Select at least two atoms",
                ),
                hover_hint(
                    panel_action("Dummy atom (*)", Message::Element("*".into())).width(Length::Fill),
                    "Draw * wildcard atoms with the Atom tool",
                    tooltip::Position::Top,
                ),
            ]
            .spacing(4),
            row![
                item(
                    "Multi-center",
                    kind(reshiki::attachments::Kind::MultiCenter),
                    attachment,
                    "Attaches to all selected atoms · Then draw a bond from * to the metal or substituent",
                    "Select only the target atoms (2–300)",
                ),
                item(
                    "Variable",
                    kind(reshiki::attachments::Kind::Variable),
                    attachment,
                    "Attaches to one of the selected positions · Then draw a bond from * to the substituent",
                    "Select only the target atoms (2–300)",
                ),
            ]
            .spacing(4),
        ]
        .spacing(3)
        .padding(iced::Padding::ZERO.top(6))
        .into()
    }

    fn transform_section(&self) -> Element<'_, Message> {
        self.inspector_section_lazy(Section::Transform, "Transform", "", false, || {
            self.numeric_transform_panel()
        })
    }

    /// Chemistry, Reference or Illustration for the selected molecules and
    /// arrows; none is marked when they differ.
    fn purpose_row(&self, selected: &HashSet<u64>) -> Option<Element<'_, Message>> {
        use reshiki::purpose::Purpose;
        let doc = &self.tab.doc;
        let purposes: Vec<_> = doc
            .atoms
            .iter()
            .filter(|a| selected.contains(&a.id))
            .map(|a| a.purpose)
            .chain(
                doc.arrows
                    .iter()
                    .filter(|a| selected.contains(&a.id))
                    .map(|a| a.purpose),
            )
            .collect();
        let first = *purposes.first()?;
        let current = purposes.iter().all(|p| *p == first).then_some(first);
        let choices = segmented(
            Purpose::ALL.map(|purpose| {
                Segment::new(
                    format!("purpose-{}", purpose.label().to_lowercase()),
                    purpose.label(),
                    current == Some(purpose),
                    Some(Message::Purpose(purpose)),
                )
            }),
            Fit::Fill,
        );
        Some(
            column![
                row![
                    text("Purpose").size(12).width(Length::Fill),
                    text(match current {
                        Some(Purpose::Chemistry) => "Takes part in reactions",
                        Some(Purpose::Reference) => "Shown for context",
                        Some(Purpose::Illustration) => "Picture only",
                        None => "Mixed",
                    })
                    .size(11)
                    .style(muted_text),
                ]
                .align_y(iced::Alignment::Center),
                choices,
            ]
            .spacing(5)
            .into(),
        )
    }

    fn selection_panel(
        &self,
        selected: &HashSet<u64>,
        opened: Option<Section>,
    ) -> Element<'_, Message> {
        let atoms: Vec<_> = self
            .tab
            .doc
            .atoms
            .iter()
            .filter(|a| selected.contains(&a.id))
            .collect();
        let bonds: Vec<_> = self
            .tab
            .doc
            .bonds
            .iter()
            .filter(|b| selected.contains(&b.a) && selected.contains(&b.b))
            .collect();
        let mut body = column![].spacing(10);
        if self.atom_text_target().is_some() {
            let message = Message::AtomText(super::atom_text::Action::Begin(None));
            body = body.push(
                reshiki::accessibility::button(
                    "properties-edit-atom-label",
                    "Edit atom label",
                    super::workspace::keyed_text(
                        "Edit atom label…",
                        super::shortcuts::label(&message),
                        "",
                    ),
                )
                .padding([7, 9])
                .width(Length::Fill)
                .style(crate::appearance::secondary)
                .on_press(message),
            );
        }
        let atom_and_bond_details = || {
            let mut details = column![].spacing(8);
            if let Some(first) = bonds.first() {
                if selected.len() == 2 && first.can_set_dative() {
                    let checked = first.is_dative();
                    let (donor, acceptor) = if checked {
                        (first.a, first.b)
                    } else {
                        self.tab.doc.donor_first(first.a, first.b)
                    };
                    let element = |id| self.tab.doc.atom(id).map_or("?", |a| a.element.as_str());
                    let label = format!("Dative · {} → {}", element(donor), element(acceptor));
                    details =
                        details.push(
                            reshiki::accessibility::button(
                                "properties-bond-dative",
                                label.clone(),
                                checkbox(checked)
                                    .label(label)
                                    .size(15)
                                    .text_size(12)
                                    .on_toggle(Message::SetBondDative),
                            )
                            .checked(checked)
                            .on_press(Message::SetBondDative(!checked))
                            .padding([4, 2])
                            .style(|theme: &iced::Theme, _| iced::widget::button::Style {
                                text_color: theme.palette().text,
                                ..Default::default()
                            }),
                        );
                }
                details = details.push(self.inspector_section_lazy(
                    Section::Bonds,
                    "Bond appearance",
                    "",
                    opened == Some(Section::Bonds),
                    || self.bond_appearance_controls(first, &atoms, &bonds),
                ));
                details = details.push(
                    self.inspector_section(
                        Section::BondDirection,
                        "Crossings & direction",
                        "",
                        false,
                        column![
                            row![
                                panel_action("In front", Message::BondDepth(true))
                                    .width(Length::Fill),
                                panel_action("Behind", Message::BondDepth(false))
                                    .width(Length::Fill)
                            ]
                            .spacing(6),
                            panel_action(
                                if bonds.iter().all(|b| b.is_projected_dative()) {
                                    "Reverse projection tip"
                                } else {
                                    "Reverse bonds"
                                },
                                Message::ReverseBonds
                            )
                        ]
                        .spacing(6),
                    ),
                );
            }
            if let Some(first) = atoms.first() {
                details = details.push(self.inspector_section_lazy(
                    Section::Atoms,
                    "Atom details",
                    "Charge, isotope & electron marks",
                    opened == Some(Section::Atoms),
                    || self.atom_detail_controls(first, &atoms),
                ));
            }
            if !atoms.is_empty() {
                details = details.push(card(container(self.attachment_points(&atoms)).padding(12)));
            }
            details
        };
        if !atoms.is_empty() {
            let fold_details = selected.len() > 1
                && self.selected_bond().is_none()
                && (selected.len() > atoms.len()
                    || reshiki::reactions::whole_molecules(&self.tab.doc, selected));
            body = if fold_details {
                body.push(self.inspector_section_lazy(
                    Section::AtomsAndBonds,
                    "Atoms & bonds",
                    "",
                    false,
                    atom_and_bond_details,
                ))
            } else {
                body.push(atom_and_bond_details())
            };
        }
        if let Some(section) = self.stereo_group_section(&atoms) {
            body = body.push(section);
        }
        body = body.push(self.transform_section());
        body = body.push(self.inspector_section_lazy(
            Section::Groups,
            "Grouping & frames",
            "",
            false,
            || self.grouping_controls(),
        ));
        body.into()
    }

    /// Assign the selected stereocentres to ABS, an AND group or an OR group.
    fn stereo_group_section(
        &self,
        atoms: &[&reshiki::document::Atom],
    ) -> Option<Element<'_, Message>> {
        use reshiki::stereo_groups::{self, Kind};
        let centres: Vec<_> = atoms.iter().filter(|a| a.cip_label.is_some()).collect();
        let first = centres.first()?;
        let doc = &self.tab.doc;
        let current = centres
            .iter()
            .all(|a| a.stereo_group == first.stereo_group)
            .then(|| {
                first
                    .stereo_group
                    .map_or(GroupChoice::Absolute, GroupChoice::Group)
            });
        let ids: Vec<_> = centres.iter().map(|a| a.id).collect();
        let used = stereo_groups::used(doc, &ids);
        let groups: BTreeSet<_> = doc.atoms.iter().filter_map(|a| a.stereo_group).collect();
        let mut counts = HashMap::new();
        let gaps = groups.iter().any(|group| {
            let count = counts.entry(group.kind).or_insert(0);
            *count += 1;
            group.number != *count
        });
        let choices: Vec<_> = std::iter::once(GroupChoice::Absolute)
            .chain(used.into_iter().map(GroupChoice::Group))
            .chain(
                [Kind::And, Kind::Or].map(|kind| GroupChoice::New(stereo_groups::next(doc, kind))),
            )
            .collect();
        let summary = match current {
            Some(GroupChoice::Group(group)) => group.to_string(),
            Some(_) => "abs".into(),
            None => "Mixed".into(),
        };
        let mut body = column![
            text(match centres.len() {
                1 => "Group of the selected stereocenter".into(),
                n => format!("Group of the {n} selected stereocenters"),
            })
            .size(11)
            .style(muted_text),
            hover_hint(
                crate::appearance::pick_list(choices, current, |choice| {
                    Message::InspectorAction(Action::StereoGroup(choice))
                })
                .placeholder("Mixed groups")
                .text_size(12)
                .padding(7)
                .width(Length::Fill),
                "abs: exactly as drawn · AND: racemic, 1:1 with the mirror image · OR: one of the two, unknown which · Centers in one group flip together",
                tooltip::Position::Top,
            ),
        ]
        .spacing(7);
        if gaps {
            body = body.push(hover_hint(
                panel_action(
                    "Renumber groups",
                    Message::InspectorAction(Action::RenumberStereoGroups),
                )
                .width(Length::Fill),
                "Number the AND and the OR groups of the whole drawing 1, 2, 3… in order",
                tooltip::Position::Top,
            ));
        }
        Some(self.inspector_section(Section::StereoGroups, "Stereo groups", summary, false, body))
    }

    fn bond_appearance_controls(
        &self,
        first: &reshiki::document::Bond,
        atoms: &[&reshiki::document::Atom],
        bonds: &[&reshiki::document::Bond],
    ) -> iced::widget::Column<'_, Message> {
        let preset =
            BondPreset::of(first).filter(|p| bonds.iter().all(|b| BondPreset::of(b) == Some(*p)));
        let mut controls = if bonds.iter().all(|b| b.smarts.is_some()) {
            let implicit = bonds.iter().all(|b| b.smarts.as_deref() == Some(""));
            let explicit = bonds.iter().all(|b| b.smarts.as_deref() != Some(""));
            column![
                text("SMARTS bond").size(11).style(muted_text),
                crate::appearance::pick_list(
                    [BondPreset::Single, BondPreset::Double, BondPreset::Triple],
                    preset.filter(|_| explicit),
                    Message::ApplyBondPreset,
                )
                .placeholder(if implicit {
                    "Single or aromatic"
                } else {
                    "Mixed bonds"
                })
                .text_size(12)
                .padding(7)
                .width(Length::Fill),
                panel_action(
                    "Use single or aromatic",
                    Message::InspectorAction(Action::ImplicitSmartsBond)
                )
                .width(Length::Fill),
            ]
        } else {
            column![
                text("Style").size(11).style(muted_text),
                crate::appearance::pick_list(BondPreset::ALL, preset, Message::ApplyBondPreset)
                    .placeholder("Mixed bond styles")
                    .text_size(12)
                    .padding(7)
                    .width(Length::Fill),
            ]
        }
        .spacing(7);
        if bonds.iter().any(|b| [2, 7].contains(&b.order)) {
            let position = bonds
                .iter()
                .find(|b| [2, 7].contains(&b.order))
                .map(|b| b.double_position)
                .filter(|p| {
                    bonds
                        .iter()
                        .filter(|b| [2, 7].contains(&b.order))
                        .all(|b| b.double_position == *p)
                });
            controls = controls
                .push(text("Second line placement").size(11).style(muted_text))
                .push(
                    crate::appearance::pick_list(
                        DoublePosition::ALL,
                        position,
                        Message::BondPosition,
                    )
                    .placeholder("Mixed positions")
                    .text_size(12)
                    .padding(7)
                    .width(Length::Fill),
                );
        }
        controls = controls
            .push(text("Color").size(11).style(muted_text))
            .push(
                row![
                    crate::appearance::text_input("#000000", &self.tab.bond_color_input)
                        .on_input(Message::BondColor)
                        .on_submit(Message::ApplyBondColor)
                        .size(12)
                        .padding(7),
                    panel_action("Apply", Message::ApplyBondColor),
                    self.color_well(super::color_popover::Entry::Bond),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        if atoms.len() >= 3 {
            controls = controls.push(
                row![
                    hover_hint(
                        panel_action("Aromatic circle", Message::AromaticDisplay)
                            .on_press_maybe((!self.tab.busy).then_some(Message::AromaticDisplay))
                            .width(Length::Fill),
                        "Toggle the aromatic circle",
                        tooltip::Position::Top,
                    ),
                    hover_hint(
                        panel_action("Inner ring curve", Message::InspectorAction(Action::RingArc))
                            .width(Length::Fill),
                        "Toggle the inner ring curve · Select consecutive ring atoms for a partial curve, or the whole ring for a circle. Bond orders stay unchanged.",
                        tooltip::Position::Top,
                    ),
                ]
                .spacing(6),
            );
        }
        if let Some(ring) = reshiki::aromatic::charge_circle(&self.tab.doc, &self.tab.selected) {
            let centered = ring.atoms.iter().all(|id| {
                self.tab
                    .doc
                    .atom(*id)
                    .is_some_and(|atom| atom.display.center_charge_in_ring)
            });
            controls = controls.push(
                checkbox(centered)
                    .label("Center charge in ring")
                    .on_toggle(|_| Message::CenterRingCharge)
                    .text_size(12),
            );
        }
        if self.has_selected_ring() {
            controls = controls.push(
                keyed_command("Saturated ↔ Aromatic", Message::ToggleSelectedRing)
                    .width(Length::Fill),
            );
        }
        controls
    }

    fn atom_detail_controls(
        &self,
        first: &reshiki::document::Atom,
        atoms: &[&reshiki::document::Atom],
    ) -> iced::widget::Column<'_, Message> {
        use reshiki::chemistry::isotopes::{common_mass_numbers, nuclide_symbol, nuclide_warning};
        let count = first.radical_electrons;
        let count = atoms
            .iter()
            .all(|a| a.radical_electrons == count)
            .then_some(count);
        let mut controls = column![
            row![
                text("Charge").size(12).width(Length::Fill),
                panel_action("−", Message::Charge(-1)),
                panel_action("+", Message::Charge(1))
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text("Mass number").size(11),
            row![
                crate::appearance::text_input("13 or ¹³C (0 clears)", &self.tab.isotope)
                    .on_input(Message::Isotope)
                    .on_submit(Message::ApplyIsotope)
                    .size(12)
                    .padding(7),
                panel_action("Set", Message::ApplyIsotope)
            ]
            .spacing(6),
        ]
        .spacing(8);
        let common = common_mass_numbers(&first.element);
        if !common.is_empty() && atoms.iter().all(|a| a.element == first.element) {
            let mut picks = row![].spacing(6);
            for &value in common {
                picks = picks.push(
                    button(text(nuclide_symbol(&first.element, value)).size(12))
                        .padding([5, 9])
                        .on_press(Message::SetIsotope(value))
                        .style(control(atoms.iter().all(|a| a.isotope == value))),
                );
            }
            controls = controls.push(picks);
        }
        // Warn about what is stored; a draft is checked when it is applied.
        let warnings: std::collections::BTreeSet<_> = atoms
            .iter()
            .filter_map(|a| nuclide_warning(&a.element, a.isotope))
            .collect();
        for warning in warnings {
            controls = controls.push(text(warning).size(11).style(muted_text));
        }
        controls = controls.push(
            row![
                text("Radical electrons").size(11).width(Length::Fill),
                // Three or four come only from imports, such as SMILES [C];
                // they are offered while the selection has them.
                crate::appearance::pick_list(
                    (0..=count.unwrap_or(0).max(2)).collect::<Vec<u8>>(),
                    count,
                    Message::AtomRadical
                )
                .placeholder("Mixed")
                .text_size(12)
                .padding(6)
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
        if count == Some(2) {
            controls = controls.push(
                row![
                    text("Spin state").size(11).width(Length::Fill),
                    crate::appearance::pick_list(
                        [SpinState::Singlet, SpinState::Triplet],
                        SpinState::selection(atoms),
                        |spin| Message::AtomSinglet(spin == SpinState::Singlet),
                    )
                    .placeholder("Mixed")
                    .text_size(12)
                    .padding(6)
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        for a in atoms.iter().filter(|a| !a.marks.is_empty()) {
            controls = controls.push(text(format!("{} · positioned marks", a.element)).size(12));
            for (index, mark) in a.marks.iter().enumerate() {
                controls = controls.push(
                    row![
                        text(match mark.kind {
                            reshiki::scientific::MarkKind::Charge => "Charge",
                            reshiki::scientific::MarkKind::CircledCharge => "Circled charge",
                            reshiki::scientific::MarkKind::Radical => "Radical",
                            reshiki::scientific::MarkKind::RadicalIon => "Radical ion",
                            reshiki::scientific::MarkKind::LonePair => "Lone pair",
                            reshiki::scientific::MarkKind::LonePairBar => "Lone pair bar",
                            reshiki::scientific::MarkKind::PartialPositive => "Partial positive",
                            reshiki::scientific::MarkKind::PartialNegative => "Partial negative",
                        })
                        .size(11)
                        .width(Length::Fill),
                        panel_action("Rotate", Message::RotateMark(a.id, index)),
                        panel_action("Remove", Message::RemoveMark(a.id, index))
                    ]
                    .spacing(4),
                );
            }
            controls = controls.push(panel_action(
                if self.tool == Tool::EditPoints {
                    "Finish positioning marks"
                } else {
                    "Position atom marks"
                },
                Message::Tool(if self.tool == Tool::EditPoints {
                    Tool::Select
                } else {
                    Tool::EditPoints
                }),
            ));
        }
        controls
    }

    fn grouping_controls(&self) -> iced::widget::Column<'_, Message> {
        let groups = self.tab.doc.outer_selected_groups(&self.tab.selected);
        let mut grouping = column![
            row![
                panel_action("Group", Message::Group)
                    .on_press_maybe(self.can_group().then_some(Message::Group))
                    .width(Length::Fill),
                panel_action("Ungroup", Message::Ungroup)
                    .on_press_maybe((!groups.is_empty()).then_some(Message::Ungroup))
                    .width(Length::Fill)
            ]
            .spacing(6),
            row![
                panel_action("Invert selection", Message::InvertSelection),
                panel_action("Bracket ion", Message::BracketIon),
            ]
            .spacing(6),
            row![
                panel_action(
                    "Wrap in panel",
                    Message::Figure(super::figure_panels::Action::Wrap)
                ),
                crate::appearance::pick_list(
                    super::figure_panels::LASTING_LAYOUTS,
                    None::<reshiki::layouts::Flow>,
                    |flow| Message::Figure(super::figure_panels::Action::Arrange(flow)),
                )
                .placeholder("Lasting layout…")
                .text_size(12)
                .padding(6)
                .width(Length::Fill),
            ]
            .spacing(6),
            crate::appearance::pick_list(
                [
                    reshiki::graphics::GraphicKind::Brackets,
                    reshiki::graphics::GraphicKind::Parentheses,
                    reshiki::graphics::GraphicKind::Braces,
                    reshiki::graphics::GraphicKind::Rectangle,
                    reshiki::graphics::GraphicKind::RoundedRectangle
                ],
                None::<reshiki::graphics::GraphicKind>,
                Message::AddFrame
            )
            .placeholder("Add frame…")
            .text_size(12)
            .padding(7)
            .width(Length::Fill),
        ]
        .spacing(6);
        if !groups.is_empty() {
            let integral = self
                .tab
                .doc
                .groups
                .iter()
                .filter(|g| groups.contains(&g.id))
                .all(|g| g.integral);
            grouping = grouping.push(hover_hint(
                checkbox(integral)
                    .label("Integral group")
                    .size(14)
                    .text_size(12)
                    .on_toggle(Message::IntegralGroup),
                format!(
                    "Integral groups stay whole with {}-click. Ungroup releases them.",
                    crate::platform::alt_key()
                ),
                tooltip::Position::Top,
            ));
        }
        grouping
    }

    /// The figure format, chosen from a menu grouped into vector and raster.
    fn figure_menu(&self, figure: FigureFormat) -> Element<'_, Message> {
        let open = self.tab.inspector_ui.figure_menu;
        let anchor = reshiki::accessibility::button(
            "export-figure-format",
            format!("Figure format: {figure}"),
            row![
                text(figure.to_string()).size(12).width(Length::Fill),
                super::workspace::caret(9.)
            ]
            .align_y(Alignment::Center),
        )
        .padding(8)
        .width(Length::Fill)
        .style(crate::appearance::secondary)
        .expanded(open)
        .on_press(Message::InspectorAction(Action::FigureMenu(!open)));
        let popup = open.then(|| {
            let mut items = column![].spacing(1);
            for kind in ["Vector", "Raster"] {
                items =
                    items.push(container(text(kind).size(11).style(muted_text)).padding([5, 10]));
                for &format in FigureFormat::ALL.iter().filter(|f| f.kind() == kind) {
                    items = items.push(
                        reshiki::accessibility::button(
                            format!("figure-format-{}", format.code()),
                            format.to_string(),
                            text(format.to_string()).size(12),
                        )
                        .checked(format == figure)
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(super::workspace::control(format == figure))
                        .on_press(Message::InspectorAction(Action::Figure(format))),
                    );
                }
            }
            container(items)
                .width(Length::Fill)
                .padding(5)
                .style(super::color_popover::surface)
                .into()
        });
        Element::new(
            super::popover::popover(
                anchor,
                popup,
                Message::InspectorAction(Action::FigureMenu(false)),
            )
            .fit_anchor(),
        )
    }

    /// The PNG resolution of exported files, with the drawing's size at each.
    fn resolution_menu(&self) -> Element<'_, Message> {
        use crate::appearance::Dpi;
        let open = self.tab.inspector_ui.resolution_menu;
        let preview = self
            .current_preview()
            .and_then(|(_, preview)| preview.as_ref().ok());
        let label =
            |dpi: Dpi| preview.map_or_else(|| format!("{} dpi", dpi.get()), |p| p.describe(dpi));
        let chosen = self.appearance.export_dpi;
        // The size in centimeters goes under the resolution: the whole line
        // does not fit the panel.
        let anchor = reshiki::accessibility::button(
            "export-resolution",
            format!("PNG resolution: {}", label(chosen)),
            row![
                column![
                    text(format!("{} dpi", chosen.get())).size(12),
                    preview.map(|p| {
                        text(format!("{} · {}", p.centimeters(), p.pixels(chosen)))
                            .size(11)
                            .style(muted_text)
                    }),
                    preview.and_then(|p| p.limited_dpi(chosen)).map(|dpi| {
                        text(format!("Large drawing: {dpi} dpi used"))
                            .size(11)
                            .style(muted_text)
                    }),
                ]
                .spacing(2)
                .width(Length::Fill),
                super::workspace::caret(9.)
            ]
            .align_y(Alignment::Center),
        )
        .padding(8)
        .width(Length::Fill)
        .style(crate::appearance::secondary)
        .expanded(open)
        .on_press(Message::InspectorAction(Action::ResolutionMenu(!open)));
        let popup = open.then(|| {
            let items = Dpi::ALL.into_iter().map(|dpi| {
                reshiki::accessibility::button(
                    format!("export-resolution-{}", dpi.get()),
                    label(dpi),
                    row![
                        text(format!("{} dpi", dpi.get()))
                            .size(12)
                            .width(Length::Fill),
                        preview.map(|p| text(p.pixels(dpi)).size(11).style(muted_text)),
                    ]
                    .align_y(Alignment::Center),
                )
                .checked(dpi == chosen)
                .width(Length::Fill)
                .padding([6, 10])
                .style(super::workspace::control(dpi == chosen))
                .on_press(Message::Settings(super::settings_page::Action::ExportDpi(
                    dpi,
                )))
                .into()
            });
            container(column(items))
                .width(Length::Fill)
                .padding(5)
                .style(super::color_popover::surface)
                .into()
        });
        column![
            text("Resolution").size(12),
            Element::new(
                super::popover::popover(
                    anchor,
                    popup,
                    Message::InspectorAction(Action::ResolutionMenu(false)),
                )
                .fit_anchor(),
            ),
        ]
        .spacing(6)
        .into()
    }

    fn chemical_menu(&self, chemical: ChemicalFormat) -> Element<'_, Message> {
        let open = self.tab.inspector_ui.chemical_menu;
        let anchor = super::popover::choice_anchor(
            "export-chemical-format",
            format!("Structure format: {chemical}"),
            chemical.copy_format().label().to_owned(),
            12.,
            8,
            open,
            Message::InspectorAction(Action::ChemicalMenu(!open)),
        );
        let popup = open.then(|| {
            let items = ChemicalFormat::ordered(self.appearance.chemdraw_format)
                .into_iter()
                .map(|format| {
                    reshiki::accessibility::button(
                        format!("chemical-format-{}", format.code()),
                        format.to_string(),
                        text(format.copy_format().label()).size(12),
                    )
                    .checked(format == chemical)
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(super::workspace::control(format == chemical))
                    .on_press(Message::InspectorAction(Action::Chemical(format)))
                    .into()
                });
            container(column(items))
                .width(Length::Fill)
                .padding(5)
                .style(super::color_popover::surface)
                .into()
        });
        Element::new(
            super::popover::popover(
                anchor,
                popup,
                Message::InspectorAction(Action::ChemicalMenu(false)),
            )
            .fit_anchor(),
        )
    }

    /// What Export writes: the picture on its background, with its size.
    fn export_picture(&self, figure: FigureFormat) -> Element<'_, Message> {
        let preview = self
            .current_preview()
            .and_then(|(_, preview)| preview.as_ref().ok());
        let size = preview.map(|p| match figure {
            FigureFormat::Png => format!(
                "{} · {}",
                p.centimeters(),
                p.pixels(self.appearance.export_dpi)
            ),
            _ => p.centimeters(),
        });
        let sample = preview
            .is_some_and(|p| p.sample)
            .then_some("A sample structure, as the drawing is empty.");
        column![
            container(self.picture("export-picture", true)).center_x(Length::Fill),
            size.map(|size| text(size).size(11).style(muted_text)),
            sample.map(|sample| text(sample).size(11).style(muted_text)),
        ]
        .spacing(4)
        .into()
    }

    /// The Export tab's Include editable drawing: its own choice, or the
    /// Settings default.
    /// Every tab whose Structure choice is a ChemDraw format takes the
    /// Settings one.
    pub(super) fn follow_chemdraw_format(&mut self) {
        let format = self.appearance.chemdraw_format.into();
        for tab in std::iter::once(&mut self.tab).chain(&mut self.tabs.background) {
            if tab.inspector_ui.chemical.chemdraw() {
                tab.inspector_ui.chemical = format;
            }
        }
    }

    pub(super) fn export_editable(&self) -> bool {
        self.export_tab_editable
            .unwrap_or(self.appearance.export_editable_drawing)
    }

    /// A file picture keeps its Settings default until a panel swatch is chosen.
    pub(super) fn export_picture_background(&self) -> crate::appearance::Background {
        self.export_tab_background
            .unwrap_or(self.appearance.export_background)
    }

    fn export_findings_summary(&self) -> Option<String> {
        use reshiki::chemistry::stereo_lint::Kind;
        let notes = &self.tab.stereo_notes;
        if notes.is_empty() {
            return None;
        }
        if notes
            .iter()
            .all(|n| n.kind == Kind::Undefined && n.bonds.is_empty())
        {
            let centers: usize = notes.iter().map(|n| n.atoms.len()).sum();
            if centers > 0 {
                return Some(format!(
                    "{centers} undefined stereocenter{}",
                    if centers == 1 { "" } else { "s" }
                ));
            }
        }
        Some(format!(
            "{} Check drawing finding{}",
            notes.len(),
            if notes.len() == 1 { "" } else { "s" }
        ))
    }

    pub(super) fn export_panel(&self) -> Element<'_, Message> {
        let figure = self.tab.inspector_ui.figure;
        let editable = self.export_editable();
        let reaction = self.tab.doc.arrows.iter().any(|a| a.purpose.is_chemistry());
        column![text("Export").size(18)]
            .extend(self.export_notices())
            .push(self.export_destinations(figure, editable))
            .push(
                text("Export… saves the full drawing.")
                    .size(11)
                    .style(muted_text),
            )
            .extend(self.model_export_controls())
            .extend(self.export_calculation())
            .push(
                column![
                    section("Chemistry input"),
                    // Content-width, like the Calculation & animation commands.
                    row![
                        accessible_command(
                            "export-calc-input",
                            "Calculation input…",
                            "Calculation input…"
                        )
                        .on_press(Message::QcExport(super::qc_export::Action::Open))
                    ]
                    .push(reaction.then(|| {
                        accessible_command(
                            "export-reaction-roles",
                            "Reaction roles…",
                            "Reaction roles…",
                        )
                        .on_press(Message::Reaction(super::reactions::Action::Open))
                    }))
                    .spacing(6)
                    .wrap()
                    .vertical_spacing(6),
                ]
                .spacing(6),
            )
            .push(self.export_options(figure, editable))
            .extend(
                (figure != FigureFormat::Png)
                    .then(|| text(figure.description()).size(11).style(muted_text).into()),
            )
            .push(self.export_picture(figure))
            .push(
                reshiki::accessibility::button(
                    "export-background-settings",
                    "Open Settings at Copy & export",
                    text("Settings → Copy & export").size(11),
                )
                .padding([4, 8])
                .style(crate::appearance::secondary)
                .on_press(Message::Settings(super::settings_page::Action::Open(Some(
                    super::settings_page::Section::CopyExport,
                )))),
            )
            .spacing(12)
            .into()
    }

    /// Check drawing findings and an outdated 3D model, each with its fix.
    fn export_notices(&self) -> Vec<Element<'_, Message>> {
        let mut notices = Vec::new();
        if let Some(summary) = self.export_findings_summary() {
            notices.push(
                row![
                    text(summary)
                        .size(11)
                        .width(Length::Fill)
                        .style(crate::appearance::text_color(Color::from_rgb8(161, 98, 7))),
                    reshiki::accessibility::button(
                        "export-review-findings",
                        "Review Check drawing findings",
                        text("Review").size(11)
                    )
                    .padding([3, 5])
                    .style(crate::appearance::secondary)
                    .on_press(Message::Stereo(super::stereo::Action::Results(true))),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
                .into(),
            );
        }
        if let Some(model) = self
            .tab
            .doc
            .models
            .iter()
            .enumerate()
            .find(|(index, model)| {
                model.display != reshiki::models3d::Display::TwoD && self.model_stale(*index)
            })
            .map(|(_, model)| model)
        {
            notices.push(
                row![
                    text("The 3D model does not match the drawing.")
                        .size(11)
                        .width(Length::Fill)
                        .style(crate::appearance::text_color(Color::from_rgb8(161, 98, 7))),
                    reshiki::accessibility::button(
                        "export-outdated-show",
                        "Show the outdated 3D model",
                        text("Show").size(11),
                    )
                    .padding([3, 5])
                    .style(crate::appearance::secondary)
                    .on_press(Message::Canvas(crate::canvas::Edit::Select(
                        model.linked_ids(&self.tab.doc),
                    ))),
                ]
                .spacing(4)
                .align_y(Alignment::Center)
                .into(),
            );
        }
        notices
    }

    /// Copy for Office, picture, selection and structure files, then pages.
    fn export_destinations(&self, figure: FigureFormat, editable: bool) -> Element<'_, Message> {
        use super::figure_export::Origin;

        let chemical = self.tab.inspector_ui.chemical;
        let clipboard = reshiki::clipboard::available() && !self.clipboard_working();
        // Keep the format and Export controls in place when Again appears.
        const AGAIN_WIDTH: f32 = 66.;
        let again: Element<'_, Message> = self.repeat_export().map_or_else(
            || Space::new().width(AGAIN_WIDTH).into(),
            |recent| {
                let label = recent.label();
                hover_hint(
                    reshiki::accessibility::button(
                        "export-again",
                        label.clone(),
                        text("↻ Again").size(12).wrapping(text::Wrapping::None),
                    )
                    .width(AGAIN_WIDTH)
                    .padding([7, 8])
                    .style(crate::appearance::secondary)
                    .on_press_maybe(
                        self.picture_export_enabled()
                            .then_some(Message::ExportAgain),
                    ),
                    label,
                    tooltip::Position::Bottom,
                )
                .into()
            },
        );
        let no_selection = self.tab.selected.is_empty();
        let can_copy = clipboard && self.tab.doc.object_ids().next().is_some();
        let scope = self.copy_scope();
        let state = if editable { "on" } else { "off" };
        let selection_hint = "Select objects to export a part";
        let selection_label = match (self.figure_exporting, no_selection) {
            (Some(Origin::Selection), _) => "Exporting selection".into(),
            (_, true) => format!("Export selection as {figure}. {selection_hint}"),
            _ => format!("Export selection as {figure}"),
        };
        column![
            row![
                text("Copy for Word & PowerPoint")
                    .size(12)
                    .width(Length::Fill),
                reshiki::accessibility::button(
                    "export-copy-office",
                    format!(
                        "Copy {scope} for Word & PowerPoint, editable drawing in pictures {state}"
                    ),
                    text(super::workspace::keyed("Copy", &Message::Copy(false))).size(12)
                )
                .padding([7, 9])
                .style(crate::appearance::primary)
                .on_press_maybe(can_copy.then_some(Message::CopyForOffice)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            text(format!("Copy {scope} · Embed drawing {state}"))
                .size(11)
                .style(muted_text),
            row![
                reshiki::accessibility::button(
                    "export-publication-copy",
                    format!("Publication copy of {scope}, pictures only, no editable drawing"),
                    text("Publication copy").size(12)
                )
                .padding([7, 9])
                .style(crate::appearance::secondary)
                .on_press_maybe(
                    can_copy.then_some(Message::InspectorAction(Action::PublicationCopy))
                ),
                text(format!("{scope} · Pictures only"))
                    .size(11)
                    .width(Length::Fill)
                    .style(muted_text),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            row![
                text("Picture").size(12),
                self.figure_menu(figure),
                reshiki::accessibility::button(
                    "export-figure",
                    if self.figure_exporting == Some(Origin::Drawing) {
                        "Exporting full drawing".into()
                    } else {
                        format!("Export {figure} figure")
                    },
                    text(if self.figure_exporting == Some(Origin::Drawing) {
                        "Exporting…"
                    } else {
                        "Export…"
                    })
                    .size(12)
                )
                .padding([7, 9])
                .style(crate::appearance::secondary)
                .on_press_maybe(
                    self.picture_export_enabled()
                        .then_some(Message::ExportFigure(figure.code(), editable))
                ),
                again,
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            row![
                reshiki::accessibility::button(
                    "export-selection-figure",
                    selection_label,
                    text(if self.figure_exporting == Some(Origin::Selection) {
                        "Exporting…"
                    } else {
                        "Export selection…"
                    })
                    .size(12),
                )
                .padding([7, 9])
                .style(crate::appearance::secondary)
                .on_press_maybe(
                    (!no_selection && self.picture_export_enabled())
                        .then(|| self.selection_picture_message()),
                ),
                no_selection.then(|| text(selection_hint).size(11).style(muted_text)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            row![
                text("Structure").size(12),
                hover_hint(
                    self.chemical_menu(chemical),
                    chemical.description(),
                    tooltip::Position::Bottom
                ),
                reshiki::accessibility::button(
                    "export-copy-chemical",
                    format!("Copy {} structure", chemical.copy_format().label()),
                    text("Copy").size(12)
                )
                .padding([7, 8])
                .style(crate::appearance::secondary)
                .on_press_maybe(
                    (!self.clipboard_working() && chemical.copy_format().available())
                        .then_some(Message::CopyAs(chemical.copy_format()))
                ),
                reshiki::accessibility::button(
                    "export-chemical",
                    format!("Export {} structure", chemical.copy_format().label()),
                    text("Export…").size(12)
                )
                .padding([7, 9])
                .style(crate::appearance::secondary)
                .on_press_maybe((!self.tab.busy).then_some(Message::Export(chemical.code()))),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
            chemical.chemdraw().then(|| {
                text("Electronic lab notebooks usually need CDX.")
                    .size(11)
                    .style(muted_text)
            }),
            reshiki::accessibility::button(
                "export-pages",
                "Pages & printing",
                row![
                    text("Pages & printing").size(12).width(Length::Fill),
                    text("›").size(16),
                ]
                .align_y(Alignment::Center)
            )
            .padding([7, 8])
            .width(Length::Fill)
            .style(crate::appearance::secondary)
            .on_press(Message::Pages(super::pages::Action::Show)),
        ]
        .spacing(9)
        .into()
    }

    /// The animation in view and the current result's data, exported with
    /// the same dialogs as Results. Hidden without a calculation.
    fn export_calculation(&self) -> Option<Element<'_, Message>> {
        let (animation, data) = self.xtb_export_shortcuts();
        if animation.is_none() && data.is_none() {
            return None;
        }
        let idle = !self.tab.busy;
        let command = |id, (label, message): (String, Message)| {
            accessible_command(id, label.clone(), label).on_press_maybe(idle.then_some(message))
        };
        Some(
            column![
                section("Calculation & animation"),
                row![]
                    .push(animation.map(|message| command(
                        "export-calc-animation",
                        ("Export animation…".into(), message)
                    )))
                    .push(data.map(|data| command("export-calc-data", data)))
                    .spacing(6)
                    .wrap()
                    .vertical_spacing(6),
            ]
            .spacing(6)
            .into(),
        )
    }

    /// Background, resolution and editable-drawing options for pictures.
    fn export_options(&self, figure: FigureFormat, editable: bool) -> Element<'_, Message> {
        let background = self.export_tab_background;
        let default = self.appearance.export_editable_drawing;
        let mut options = column![
            super::workspace::horizontal_line(),
            row![
                container(section("Background")).width(Length::Fill),
                // A quiet reset, never shown as a chosen background.
                super::settings_page::text_button(
                    "export-background-default",
                    "Use Settings background defaults",
                    "Restore default",
                    background
                        .is_some()
                        .then_some(Message::InspectorAction(Action::ExportBackground(None))),
                ),
            ]
            .align_y(Alignment::Center),
            text(
                match (
                    background,
                    self.appearance.copy_background.label(),
                    self.appearance.export_background.label()
                ) {
                    (Some(chosen), _, _) => format!("{} · Copy and picture files", chosen.label()),
                    (None, copy, file) if copy == file => format!("{copy} · Settings default"),
                    (None, copy, file) => {
                        format!("Settings default (Copy: {copy} · Export: {file})")
                    }
                }
            )
            .size(11)
            .style(muted_text),
            // Only the document's own choice is ringed: picking the files'
            // default would set Copy's background too.
            super::settings_page::background_choices(
                "export-background",
                background,
                self.appearance.custom_background,
                |background| Message::InspectorAction(Action::ExportBackground(Some(background))),
                true
            ),
            (figure == FigureFormat::Png).then(|| self.resolution_menu()),
            row![
                checkbox(editable)
                    .label("Include editable drawing")
                    .on_toggle(
                        |enabled| Message::InspectorAction(Action::ExportEditable(Some(enabled)))
                    )
                    .text_size(12)
                    .width(Length::Fill),
                (editable != default).then(|| super::settings_page::text_button(
                    "export-editable-restore",
                    "Restore the default for Include editable drawing",
                    "Restore default",
                    Some(Message::InspectorAction(Action::ExportEditable(None))),
                )),
            ]
            .align_y(Alignment::Center),
            text(format!(
                "Settings default: {}",
                if default { "on" } else { "off" }
            ))
            .size(11)
            .style(muted_text),
        ]
        .spacing(6);
        if editable {
            options = options.push(
                text("Editable pictures can include equipment authors and licenses. Use Publication copy for pictures only.")
                    .size(11)
                    .style(muted_text),
            );
        }
        if figure == FigureFormat::Svg {
            options = options.push(
                checkbox(self.appearance.export_svg_live_text)
                    .label("Keep text editable")
                    .on_toggle(|enabled| {
                        Message::View(super::view_settings::Action::ExportSvgLiveText(enabled))
                    })
                    .text_size(12),
            );
        }
        #[cfg(windows)]
        if figure == FigureFormat::Emf {
            options = options.push(
                text("Editable drawing applies to Copy; EMF files contain a picture only.")
                    .size(11)
                    .style(muted_text),
            );
        }
        options.into()
    }

    pub(super) fn reset_export_panel_options(&mut self) {
        self.export_tab_editable = None;
        self.export_tab_background = None;
        self.tab.inspector_ui.stl_options = false;
    }

    pub(super) fn toggle_inspector(&mut self) -> Task<Message> {
        self.inspector_open = !self.inspector_open;
        self.templates.add_menu_open = false;
        self.reset_export_panel_options();
        if self.inspector_open
            && !self.active_is_studio3d()
            && self.inspector_tab == InspectorTab::Assistant
        {
            return self.assistant_action(super::assistant::Action::Open);
        }
        Task::none()
    }
    fn energy_profile_card(&self) -> Option<Element<'_, Message>> {
        use reshiki::graphics::EnergyProfileModels::{AtLevels, Off, RowAbove};

        let &[id] = self.tab.selected.as_slice() else {
            return None;
        };
        let doc = &self.tab.doc;
        let figure = doc
            .graphics
            .iter()
            .find(|g| g.id == id)?
            .energy_profile
            .as_deref()?;
        let mut link = row![
            text(if !figure.linked {
                "Unlinked"
            } else if !figure.cycle_steps.is_empty() {
                if self.xtb_placed_profile_reactions(id, figure).is_some() {
                    "Linked to the catalytic cycle"
                } else {
                    "Source cycle changed or was removed"
                }
            } else if self.xtb_placed_profile_reactions(id, figure).is_some() {
                "Linked to the reaction"
            } else {
                "Source reaction changed or was removed"
            })
            .size(11)
            .width(Length::Fill)
        ]
        .spacing(4)
        .align_y(Alignment::Center);
        if figure.linked {
            link = link.push(
                accessible_command("energy-profile-unlink", "Unlink", "Unlink")
                    .on_press(profile::edit_message(id, profile::Edit::Unlink)),
            );
        }
        let models = segmented(
            [
                (AtLevels, "energy-profile-models-at-levels", "At each level"),
                (RowAbove, "energy-profile-models-row", "In a row above"),
                (Off, "energy-profile-models-off", "Off"),
            ]
            .map(|(mode, key, label)| {
                Segment::new(
                    key,
                    label,
                    figure.models == mode,
                    (figure.models != mode)
                        .then(|| profile::edit_message(id, profile::Edit::Models(mode))),
                )
                .name(format!("3D models · {label}"))
            }),
            Fit::Compact,
        );
        Some(
            column![
                section("Energy profile"),
                link,
                text("3D models").size(11),
                models,
                self.profile_animation_controls(id, figure),
                profile::zero_controls(figure, "placed-energy-profile", |index| {
                    profile::edit_message(id, profile::Edit::SetZero(index))
                })
            ]
            .spacing(8)
            .into(),
        )
    }

    fn mo_diagram_card(&self) -> Option<Element<'_, Message>> {
        let [id] = self.tab.selected.as_slice() else {
            return None;
        };
        let id = *id;
        let graphic = self.tab.doc.graphics.iter().find(|g| g.id == id)?;
        let mo = graphic.mo.as_deref()?;
        let send = move |edit| {
            Message::Xtb(xtb::Action::Orbitals(orbitals::Action::EditDiagram(
                id, edit,
            )))
        };
        let stepper = |label, ids: [&'static str; 2], value: u8, edit: fn(u8) -> DiagramEdit| {
            row![
                text(label).size(11).width(Length::Fill),
                accessible_command(ids[0], format!("Fewer {label}"), "−")
                    .padding([3, 8])
                    .on_press_maybe((value > 0).then(|| send(edit(value - 1)))),
                text(value.to_string()).size(12).width(20).center(),
                accessible_command(ids[1], format!("More {label}"), "+")
                    .padding([3, 8])
                    .on_press_maybe((value < 8).then(|| send(edit(value + 1)))),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
        };
        let link = if mo.linked {
            row![
                text("Linked to the calculation")
                    .size(11)
                    .width(Length::Fill),
                accessible_command("mo-diagram-unlink", "Unlink", "Unlink")
                    .on_press(send(DiagramEdit::Unlink)),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
        } else {
            row![text("Not linked: reruns leave it unchanged").size(11)]
        };
        let mut body = column![
            stepper(
                "Levels below HOMO",
                ["mo-diagram-below-less", "mo-diagram-below-more"],
                mo.below,
                DiagramEdit::Below
            ),
            stepper(
                "Levels above LUMO",
                ["mo-diagram-above-less", "mo-diagram-above-more"],
                mo.above,
                DiagramEdit::Above
            ),
            {
                use reshiki::palette::{Color as Paint, Hues, Palette, Row};
                let palette = Palette::of(&self.tab.doc);
                let hues = Hues::of(&self.tab.doc);
                let current = mo.label_color.unwrap_or(graphic.style.stroke);
                column![
                    text("Label color").size(11).style(muted_text),
                    super::color_popover::paper(
                        super::color_popover::palette_row(
                            &palette,
                            Row::Strong,
                            hues,
                            20.,
                            (
                                current == Paint::Ink,
                                Some(send(DiagramEdit::LabelColor(Paint::Ink)))
                            ),
                            |hue| {
                                let color = Paint::Palette(hue, Row::Strong);
                                (current == color, Some(send(DiagramEdit::LabelColor(color))))
                            },
                        ),
                        self.tab.doc.canvas_theme,
                    )
                    .padding([6, 6]),
                ]
                .spacing(4)
            },
            link,
            accessible_command(
                "mo-diagram-remove-pictures",
                "Remove pictures",
                "Remove pictures"
            )
            .on_press_maybe((!mo.pictures.is_empty()).then(|| send(DiagramEdit::RemovePictures))),
        ];
        if mo.rotation.is_some() && !mo.pictures.is_empty() {
            body = body.push(
                accessible_command(
                    "mo-diagram-reset-view",
                    "Reset orbital picture rotation to match the molecule",
                    "Reset orbital view",
                )
                .on_press(send(DiagramEdit::ResetView)),
            );
        }
        if mo.layout == reshiki::graphics::MoLayout::Legacy {
            body = body.push(
                accessible_command("mo-diagram-restyle", "Restyle MO diagram", "Restyle").on_press(
                    send(DiagramEdit::Restyle(reshiki::graphics::MoLayout::Aligned)),
                ),
            );
        } else {
            use reshiki::graphics::MoLayout;
            body = body.push(
                row![
                    text("Layout").size(12).width(Length::Fill),
                    crate::appearance::pick_list(
                        [MoLayout::Aligned, MoLayout::Grouped, MoLayout::Frontier],
                        Some(mo.layout),
                        move |layout| send(DiagramEdit::Restyle(layout)),
                    )
                    .text_size(12),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            );
        }
        if mo.layout == reshiki::graphics::MoLayout::Frontier {
            body = body.push(text("Orbital levels").size(11));
            for (column, index) in mo.visible_levels() {
                if let Some(description) = mo.level_description(column, index) {
                    body = body.push(
                        accessible_command(
                            format!("mo-diagram-level-{id}-{column}-{index}"),
                            description.clone(),
                            description,
                        )
                        .on_press(Message::Xtb(xtb::Action::Orbitals(
                            orbitals::Action::DescribeDiagramLevel(id, column, index),
                        ))),
                    );
                }
            }
        }
        Some(body.spacing(8).into())
    }

    /// Returns the Import tab's focus task. `None` lets update_inner's
    /// inspector reveal apply.
    pub(super) fn show_inspector_tab(&mut self, tab: InspectorTab) -> Option<Task<Message>> {
        if tab == InspectorTab::IsotopeEnvelope {
            self.inspect_intact_molecule();
            if !self.tool.selects() && self.tool != Tool::MsScissors {
                self.select_tool(Tool::Select);
            }
        }
        let opening_names =
            tab == InspectorTab::Names && (!self.inspector_open || self.inspector_tab != tab);
        self.enter_inspector_page(tab);
        if tab == InspectorTab::Labels {
            let atoms: Vec<_> = self
                .tab
                .doc
                .atoms
                .iter()
                .filter(|a| self.tab.selected.contains(&a.id))
                .collect();
            self.tab.labels.scope = if atoms.is_empty() {
                super::atom_labels::Scope::Drawing
            } else {
                super::atom_labels::Scope::Selection
            };
            self.tab.labels.number = if let [atom] = atoms.as_slice() {
                atom.display
                    .number
                    .as_ref()
                    .map(|n| n.text.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };
        }
        // The Export tab starts at the default each time it opens.
        self.reset_export_panel_options();
        self.templates.add_menu_open = false;
        self.inspector_tab = tab;
        self.inspector_open = true;
        if tab == InspectorTab::Import {
            self.help_open = false;
            return Some(self.focus_import_input());
        }
        if opening_names
            && !self.tab.selected.is_empty()
            && let Some(atoms) = self.context_name_target()
        {
            return Some(self.generate_structure_name(atoms));
        }
        None
    }
}

#[cfg(test)]
mod continuity_tests;
#[cfg(test)]
mod property_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod feedback_tests;
