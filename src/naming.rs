//! Local deterministic name/structure conversion with native identity checks.
use crate::{
    chemistry,
    document::Document,
    editing,
    molecule_names::{self, IdentityRejection, MAX_NAMING_ATOMS},
};
pub use nazuchem_ir::{AlternativeName, IsotopeStyle, NameReason, NameStatus};
use std::collections::{HashMap, HashSet};

/// English element name for `symbol`, read from OPSIN's element token list
/// (which names every element except hydrogen).
pub fn element_name(symbol: &str) -> Option<String> {
    if symbol == "H" {
        return Some("Hydrogen".into());
    }
    let tag = format!("value=\"[{symbol}]\"");
    include_str!("../resources/naming/opsin/elementaryAtoms.xml")
        .lines()
        .find(|line| line.contains(&tag))
        .and_then(|line| line.split('>').nth(1)?.split(['|', '<']).next())
        .map(|name| {
            let mut chars = name.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
}

/// Preserve ReShiki's operational limits and shared reservation accounting.
pub(crate) fn kernel_budget() -> nazuchem_kernel::budget::Budget {
    let budget = reshiki_process_heap::policy::Capabilities::detect().resolve();
    nazuchem_kernel::budget::Budget::new(
        budget.heap_bytes(),
        budget.work_units(),
        Some(budget.analysis_timeout()),
        budget.reservation_ceiling(),
        move |bytes| {
            budget
                .try_reserve(bytes)
                .map(|guard| Box::new(guard) as Box<dyn Send + Sync>)
        },
    )
}

mod catalog;
pub use catalog::VERSION as ALIAS_CATALOG_VERSION;
pub use catalog::{Alias, AliasSource, aliases_for_smiles};

#[cfg(not(target_arch = "wasm32"))]
mod agent;
#[cfg(not(target_arch = "wasm32"))]
pub use agent::{AgentNaming, named};
// The parsers run in bounded worker processes on the desktop, and in a
// dedicated Web Worker with its own bounded memory in the browser.
#[cfg(not(target_arch = "wasm32"))]
mod client;
mod local;
mod online;
pub use nazuchem_s2n as openclatura;
pub use online::resolve_name_online;
mod reverse;
mod symbols;
/// Translate explicit one-letter peptide input into its three-letter title.
pub fn peptide_sequence(name: &str) -> Result<String, Error> {
    symbols::peptide_sequence(name)
}
#[cfg(test)]
use molecule_names::is_tetrahedral;
#[cfg(test)]
mod s2n_harness;
#[cfg(test)]
mod s2n_integration_tests;
pub mod worker;
#[cfg(not(target_arch = "wasm32"))]
pub use {
    local::{Cancel, resolve_name},
    reverse::{generate_name, generate_name_with_options},
};
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(target_arch = "wasm32")]
pub use browser::{
    Cancel, generate_name, generate_name_with_options, resolve_name, set_worker, worker_loading,
};

/// Desktop workers do not download a naming module.
#[cfg(not(target_arch = "wasm32"))]
pub fn worker_loading() -> bool {
    false
}

/// Why a local name request produced no result. Display prints the message
/// unchanged; the variant tells callers how to summarize it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The name or structure is outside what local naming supports.
    Rejected(String),
    /// The name describes several disconnected pieces, such as a salt or a
    /// mixture returned by a source requiring a connected molecule.
    Disconnected(String),
    /// The bounded worker could not be started, supervised or understood.
    Worker(String),
    /// The request was cancelled before it finished.
    Cancelled(String),
}
impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected(message)
            | Self::Disconnected(message)
            | Self::Worker(message)
            | Self::Cancelled(message) => formatter.write_str(message),
        }
    }
}
impl std::error::Error for Error {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Provenance {
    OpsinRust,
    OpsinRustSymbols { name: String },
    OpsinRustRetainedName { source: &'static str },
    Openclatura,
    PubChem { cid: u64 },
}
impl Provenance {
    pub fn source_url(&self) -> Option<String> {
        match self {
            Self::PubChem { cid } => {
                Some(format!("https://pubchem.ncbi.nlm.nih.gov/compound/{cid}"))
            }
            _ => None,
        }
    }
    pub fn label(&self) -> String {
        match self {
            Self::OpsinRust => "OPSIN Rust port · local deterministic parser".into(),
            Self::OpsinRustSymbols { .. } => "OPSIN Rust port · expanded symbol notation".into(),
            Self::OpsinRustRetainedName { source } => {
                format!("{source} retained name · parsed locally by OPSIN Rust port")
            }
            Self::PubChem { cid } => format!("PubChem database · CID {cid}"),
            Self::Openclatura => "openclatura 0.4.3 Rust port · verified by OPSIN Rust port".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Record {
    pub title: String,
    /// The source's systematic name. OPSIN parses the supplied name; it does
    /// not produce a new systematic name from a graph.
    pub systematic_name: Option<String>,
    /// Only generated names carry a rule-path preference assessment.
    pub name_status: Option<NameStatus>,
    pub alternatives: Vec<AlternativeName>,
    /// Parent locants whose unknown configuration the primary name omits.
    pub omitted_stereo: Vec<String>,
    /// Unknown stereo units the primary name omits, located or not.
    pub omitted_units: usize,
    pub smiles: String,
    pub canonical_smiles: String,
    /// Prepared name-import chemistry; depiction consumes this without reparsing text.
    pub prepared: Option<chemistry::smiles::Prepared>,
    pub locants: Option<Locants>,
    /// Curated offline aliases, separate from the generated systematic name.
    /// Every entry identifies its source and the exact matched chemical graph.
    pub synonyms: Vec<Alias>,
    pub warnings: Vec<String>,
    pub provenance: Provenance,
}
pub const RETAINED_NAME_DETAIL: &str =
    "This retained name reconstructs the exact structure. Its IUPAC preference is unaudited.";

impl Record {
    pub fn is_retained_name(&self) -> bool {
        matches!(self.provenance, Provenance::OpsinRustRetainedName { .. })
    }

    /// The expanded input read by OPSIN, separate from a generated name.
    pub fn interpreted_name(&self) -> Option<&str> {
        match &self.provenance {
            Provenance::OpsinRustSymbols { name } => Some(name),
            _ => None,
        }
    }
}

impl Record {
    /// What the primary name leaves out of a drawing with unknown configuration.
    pub fn omitted_stereo_note(&self) -> Option<String> {
        match self.omitted_units {
            0 => None,
            units if units == self.omitted_stereo.len() => Some(format!(
                "Configuration at {} {} not specified in name",
                if units == 1 { "position" } else { "positions" },
                self.omitted_stereo.join(", ")
            )),
            1 => Some("Configuration of 1 unit drawn as unknown not specified in name".into()),
            units => Some(format!(
                "Configuration of {units} units drawn as unknown not specified in name"
            )),
        }
    }
}

/// Principal-parent locants in the reconstruction's own SMILES atom order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locants {
    pub smiles: String,
    pub atoms: Vec<Option<String>>,
}

impl Locants {
    /// Map only the same constitution; drawing order, coordinates, stereo and
    /// drawn hydrogen atoms (such as those at ring fusions) may differ.
    pub fn for_document(&self, document: &Document) -> HashMap<u64, String> {
        let mapped = || {
            // Fold each plain drawn hydrogen into its one neighbour's count.
            let mut heavy = document.clone();
            let folded: Vec<_> = heavy
                .atoms
                .iter()
                .filter(|a| a.element == "H" && a.isotope == 0 && a.charge == 0)
                .filter_map(|a| {
                    let mut bonds = heavy.bonds.iter().filter(|b| b.a == a.id || b.b == a.id);
                    match (bonds.next(), bonds.next()) {
                        (Some(b), None) => Some((a.id, if b.a == a.id { b.b } else { b.a })),
                        _ => None,
                    }
                })
                .collect();
            for &(_, neighbour) in &folded {
                heavy.atom_mut(neighbour)?.explicit_h += 1;
            }
            heavy.delete(&folded.iter().map(|&(h, _)| h).collect::<Vec<_>>());
            let molecule = chemistry::document::prepare(&heavy).ok()?;
            // Reading may remove explicit hydrogens, which would shift indices.
            let source = chemistry::smiles::read(&self.smiles).ok()?.prepared.state;
            if source.graph.atoms.len() != self.atoms.len() {
                return None;
            }
            let write = |state| {
                let options = chemistry::smiles::write::Options {
                    ignore_maps: true,
                    symbols: chemistry::smiles::symbols::Options {
                        isomeric: false,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                chemistry::smiles::write::write(state, options).ok()
            };
            let (source, target) = (write(&source)?, write(&molecule.state)?);
            (source.text == target.text).then(|| {
                target
                    .atom_order
                    .iter()
                    .zip(&source.atom_order)
                    .filter_map(|(&target, &source)| {
                        let locant = self.atoms.get(source)?.as_ref()?;
                        Some((*molecule.ids.get(target)?, locant.clone()))
                    })
                    .collect()
            })
        };
        mapped().unwrap_or_default()
    }
}

/// Atom numbers use Unicode superscript digits for OPSIN's interior locants.
pub fn locant_text(locant: &str) -> String {
    let mut superscript = false;
    locant
        .chars()
        .filter_map(|c| {
            if c == '^' {
                superscript = true;
                None
            } else if superscript && c.is_ascii_digit() {
                "⁰¹²³⁴⁵⁶⁷⁸⁹".chars().nth(c as usize - '0' as usize)
            } else {
                superscript = false;
                Some(c)
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub smiles: String,
    /// Unknown-unit and axis markers for generation; ordinary atom maps are removed.
    pub naming_smiles: Option<String>,
    /// Unknown-unit markers including stereogenic units with no drawn configuration.
    /// Used only when explicit unknown descriptors are requested.
    pub unknown_stereo_smiles: Option<String>,
    /// Whether the UI requested explicit IUPAC Ξ/ξ descriptors.
    pub write_unknown_stereo: bool,
    pub warnings: Vec<String>,
}

impl Identity {
    fn generation_smiles<'a>(&'a self, expected: &'a str) -> &'a str {
        let explicit = if self.write_unknown_stereo {
            self.unknown_stereo_smiles.as_deref()
        } else {
            None
        };
        explicit
            .or(self.naming_smiles.as_deref())
            .unwrap_or(expected)
    }
}

// Intentionally mirrors nazuchem_s2n::identity::canonical_state on ReShiki's
// State type. The public canonical_smiles API reparses text and applies input
// admission checks, so it cannot replace this prepared-state adapter.
fn canonical_state(state: &chemistry::stereo::perception::State) -> Result<String, String> {
    if state.graph.atoms.is_empty() || state.graph.atoms.len() > MAX_NAMING_ATOMS {
        return Err("Naming supports molecular graphs with 1–512 atoms".into());
    }
    // molecule_names::identity keeps its component checks and one semantics
    // message; this adapter retains the naming-specific diagnostics and order.
    molecule_names::canonical_identity(state).map_err(|error| match error {
        IdentityRejection::EnhancedStereo => {
            "Plain molecular identity cannot discard enhanced stereo groups".into()
        }
        IdentityRejection::UnsupportedAtomsOrBonds => {
            "Naming does not support query atoms, radicals or exotic bonds".into()
        }
        IdentityRejection::NonclassicalStereo => {
            const MESSAGE: &str = "Naming supports tetrahedral, ordinary alkene and biaryl axis stereochemistry; other stereo classes cannot be discarded";
            MESSAGE.into()
        }
        IdentityRejection::Write(message) => message,
    })
}

/// The same group identity is stored on an attached molecule-name caption.
fn import_identity(state: &chemistry::stereo::perception::State) -> Result<String, String> {
    if state.metadata.groups.is_empty() {
        canonical_state(state)
    } else {
        molecule_names::grouped_identity(state)
    }
}

/// Canonical isomeric graph identity, including isotope, charge and specified
/// stereo. Reserved axis markers carry biaryl configuration; other maps and
/// atom order are not molecular identity.
pub fn canonical_smiles(text: &str) -> Result<String, String> {
    let canonical = nazuchem_s2n::canonical_smiles(text, &kernel_budget())?;
    check_cumulene_stereo(text)?;
    Ok(canonical)
}

// Nazuchem can name odd-cumulene E/Z, but our drawing import and naming IR
// cannot retain it. Check the original directions before import removes them.
fn check_cumulene_stereo(smiles: &str) -> Result<(), String> {
    if smiles.contains(['/', '\\'])
        && smiles.matches('=').nth(2).is_some()
        && chemistry::smiles::read(smiles)
            .map_err(|error| error.to_string())?
            .dropped_cumulene_ez
    {
        return Err("Naming does not support cumulene E/Z configuration yet; no less specific name was substituted".into());
    }
    Ok(())
}

/// Require complete molecules or salt ions. Abbreviation selection expands to
/// its complete underlying graph; display labels never replace chemical atoms.
pub fn selected_identity(document: &Document, selected: &[u64]) -> Result<Identity, String> {
    let ids: HashSet<_> = editing::analysis_atoms(document, selected)
        .into_iter()
        .collect();
    if ids.is_empty() {
        return Err("Select one complete molecule before generating its name".into());
    }
    if document
        .bonds
        .iter()
        .any(|b| ids.contains(&b.a) != ids.contains(&b.b))
    {
        return Err(
            "The selection cuts a bond. Select the complete molecule before generating a name"
                .into(),
        );
    }
    // A stereo group can correlate centres on disconnected molecules.
    let groups: HashSet<_> = document
        .atoms
        .iter()
        .filter(|atom| ids.contains(&atom.id))
        .filter_map(|atom| atom.stereo_group)
        .collect();
    if document.atoms.iter().any(|atom| {
        !ids.contains(&atom.id)
            && atom
                .stereo_group
                .is_some_and(|group| groups.contains(&group))
    }) {
        return Err("Select the complete stereo group before generating a name".into());
    }
    let part = editing::selection(document, &ids.iter().copied().collect::<Vec<_>>());
    drawing_identity(&part, document)
}

/// Canonical identity of a whole drawing, which may hold several components,
/// such as the ions of a parsed salt.
pub fn structure_smiles(document: &Document) -> Result<String, String> {
    if document.atoms.is_empty() || document.atoms.len() > MAX_NAMING_ATOMS {
        return Err("Naming supports molecular graphs with 1–512 atoms".into());
    }
    let molecule = chemistry::document::prepare(document).map_err(|e| e.to_string())?;
    import_identity(&molecule.state)
}

pub fn document_identity(document: &Document) -> Result<Identity, String> {
    drawing_identity(document, document)
}

fn drawing_identity(document: &Document, names: &Document) -> Result<Identity, String> {
    if document.atoms.is_empty() || document.atoms.len() > MAX_NAMING_ATOMS {
        return Err("Naming supports molecular graphs with 1–512 atoms".into());
    }
    let molecule = chemistry::document::prepare(document).map_err(|e| e.to_string())?;
    let smiles = reverse::drawing_smiles(&molecule.state)?;
    if smiles.contains('.') && !molecule_names::charge_balanced_salt(document) {
        return Err("Select one complete molecule or a charge-balanced salt; neutral components, mixtures, net-charged sets and zwitterions mixed with ions are unsupported".into());
    }
    let mut marked = molecule_names::unspecified_unknown_stereo(&molecule.state);
    let mut unknown = vec![0; marked.metadata.atoms.len()];
    for (idx, (is_unknown, marker)) in molecule_names::unknown_atom_units(&molecule.state)
        .into_iter()
        .zip(&mut unknown)
        .enumerate()
    {
        if !is_unknown {
            continue;
        }
        // A decorative wavy bond on an achiral atom has no stereolocant.
        let stereogenic = [1, 2].into_iter().all(|tag| {
            let mut trial = marked.clone();
            if let Some(atom) = trial.metadata.atoms.get_mut(idx) {
                atom.chiral_tag = tag;
            }
            chemistry::stereo::cip::label::assign(
                &trial,
                &chemistry::stereo::cip::label::Options {
                    atoms: Some(vec![idx]),
                    ..Default::default()
                },
            )
            .is_ok_and(|assignment| {
                assignment
                    .state
                    .properties
                    .atoms
                    .get(idx)
                    .is_some_and(|atom| atom.cip_code.is_some())
            })
        });
        if stereogenic {
            *marker |= 1;
        }
    }
    for (idx, (bond, metadata)) in molecule
        .state
        .graph
        .bonds
        .iter()
        .zip(&molecule.state.metadata.bonds)
        .enumerate()
    {
        if bond.order != 2 || !(metadata.unknown_stereo || metadata.stereo == 1) {
            continue;
        }
        // As for atoms, a crossed bond that cannot be E/Z has no stereolocant.
        let neighbour = |atom: usize, other: usize| {
            marked.graph.bonds.iter().find_map(|b| {
                (b.a == atom && b.b != other)
                    .then_some(b.b)
                    .or((b.b == atom && b.a != other).then_some(b.a))
            })
        };
        let (Some(first), Some(last)) = (neighbour(bond.a, bond.b), neighbour(bond.b, bond.a))
        else {
            continue;
        };
        let mut trial = marked.clone();
        if let Some(metadata) = trial.metadata.bonds.get_mut(idx) {
            metadata.stereo = 4;
            metadata.stereo_atoms = vec![first, last];
        }
        if chemistry::stereo::cip::label::assign(
            &trial,
            &chemistry::stereo::cip::label::Options {
                bonds: Some(vec![idx]),
                ..Default::default()
            },
        )
        .is_ok_and(|assignment| {
            assignment
                .state
                .properties
                .bond_codes
                .get(idx)
                .is_some_and(Option::is_some)
        }) {
            for endpoint in [bond.a, bond.b] {
                if let Some(marker) = unknown.get_mut(endpoint) {
                    *marker |= 2;
                }
            }
        }
    }
    marked = molecule_names::encode_axis_markers(&marked)
        .map_err(|_| "Naming could not retain the biaryl axis configuration".to_owned())?;
    // Unknown markers only grow between calls; atoms without one keep their
    // biaryl axis map.
    let mut marker_smiles = |unknown: &[i32]| -> Result<Option<String>, String> {
        for (metadata, marker) in marked.metadata.atoms.iter_mut().zip(unknown) {
            if *marker != 0 {
                metadata.map_number = 900_000 + marker;
                metadata.map_present = true;
            }
        }
        if unknown.iter().any(|&marker| marker != 0) {
            Ok(Some(
                chemistry::smiles::write::write(&marked, Default::default())
                    .map_err(|error| error.to_string())?
                    .text,
            ))
        } else {
            Ok(None)
        }
    };
    // Keep the original wavy-only input independent of the naming preference.
    let naming_smiles = marker_smiles(&unknown)?;
    let undefined = chemistry::stereo_lint::undefined(document);
    let unknown_stereo_smiles = if undefined.atoms.is_empty() && undefined.bonds.is_empty() {
        None
    } else {
        let indices: HashMap<_, _> = molecule
            .ids
            .iter()
            .enumerate()
            .map(|(index, &id)| (id, index))
            .collect();
        for id in &undefined.atoms {
            if let Some(marker) = indices.get(id).and_then(|&index| unknown.get_mut(index)) {
                *marker |= 1;
            }
        }
        for (a, b) in &undefined.bonds {
            for id in [a, b] {
                if let Some(marker) = indices.get(id).and_then(|&index| unknown.get_mut(index)) {
                    *marker |= 2;
                }
            }
        }
        marker_smiles(&unknown)?
    };
    let mut units = undefined
        .atoms
        .into_iter()
        .map(|id| chemistry::stereo_lint::atom_name(names, id))
        .chain(undefined.bonds.into_iter().map(|(a, b)| {
            format!(
                "the {}={} bond",
                chemistry::stereo_lint::atom_name(names, a),
                chemistry::stereo_lint::atom_name(names, b)
            )
        }))
        .collect::<Vec<_>>();
    let warnings = match units.pop() {
        None => vec![],
        Some(unit) if units.is_empty() => vec![format!(
            "{unit} has no configuration; the name leaves it unspecified"
        )],
        Some(last) => vec![format!(
            "{} and {last} have no configuration; the name leaves them unspecified",
            units.join(", ")
        )],
    };
    Ok(Identity {
        smiles,
        naming_smiles,
        unknown_stereo_smiles,
        write_unknown_stereo: false,
        warnings,
    })
}

/// An identity as editable SMILES. SMILES has no axis layer, so this leaves
/// out the private biaryl axis maps that `canonical_smiles` may carry.
pub fn plain_smiles(identity: &str) -> String {
    let stripped = [molecule_names::AXIS_M, molecule_names::AXIS_P]
        .iter()
        .fold(identity.to_owned(), |text, map| {
            text.replace(&format!(":{map}]"), "]")
        });
    canonical_smiles(&stripped).unwrap_or(stripped)
}

pub fn verify_identity(expected: &str, actual: &str) -> Result<(), String> {
    if expected.contains('|') || actual.contains('|') {
        let read = |s: &str| {
            if s.len() > molecule_names::MAX_SMILES_BYTES {
                return Err("The naming identity exceeds the SMILES length limit".into());
            }
            // Validate the raw member before CX import can fold hydrogens or
            // clean a winding that the naming kernel would reject.
            canonical_smiles(s.split_once('|').map_or(s, |(base, _)| base.trim_end()))?;
            chemistry::smiles::read(s).map_err(|e| e.to_string())
        };
        let left = read(expected)?.prepared.state;
        let right = read(actual)?.prepared.state;
        if !left.metadata.groups.is_empty() || !right.metadata.groups.is_empty() {
            return if import_identity(&left)? == import_identity(&right)? {
                Ok(())
            } else {
                Err("The drawing does not preserve the name's structure and stereo group".into())
            };
        }
    }
    nazuchem_s2n::verify_identity(expected, actual, &kernel_budget())
}

#[cfg(test)]
mod axial_tests;
#[cfg(test)]
mod tests;
