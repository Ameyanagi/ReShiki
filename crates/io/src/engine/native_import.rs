//! Finish molecular, drawing and reaction imports without a Python worker.
//!
//! Retained file coordinates and drawing scenes keep their chemical state for
//! analysis. Fresh atropisomer layouts use the stereo their wedges show.
//! Reactions prepare their finished combined drawing, matching the original
//! reaction import path. Layout and drawing construction stay detached; parse,
//! chemistry and helper errors never request a fallback.
use super::{Request, Response, native_response};
use crate::{
    chemistry::{
        self, cdxml, depict, document as molecular,
        inchi::{helper, output},
        kekulize::Direction,
        layout_refinement::{self, ComponentRow},
        molfile, reaction, smiles,
        stereo::{Point3, perception::State},
    },
    document::Document,
    exchange::cycles,
    reactions::{self, Participant, Reaction},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
#[cfg(test)]
mod allene_tests;
#[cfg(test)]
mod atrop_tests;
#[cfg(test)]
mod cdxml_tests;
pub(super) mod chain_layout;
#[cfg(test)]
mod coordgen_tests;
#[cfg(test)]
mod coordination_tests;
#[cfg(test)]
mod cp_complex_tests;
#[cfg(test)]
mod molfile_atrop_tests;
#[cfg(test)]
mod partial_tests;
#[cfg(test)]
mod radical_tests;
pub(super) mod template_retry;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deferred {
    OtherOperation,
    MolecularLayout,
    DrawingLayout,
    ReactionLayout,
}

#[derive(Debug)]
pub enum Outcome {
    Complete(Box<Response>),
    Deferred(Deferred),
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Unsupported protocol version")]
    Protocol,
    #[error("Enter a structure first")]
    Empty,
    #[error("Could not parse this structure")]
    Parse,
    #[error("Invalid axial stereo identity markers")]
    AxisMarkers,
    #[error("Imported molecule exceeds the stable atom ID limit")]
    AtomIds,
    #[error("This bond type is not supported yet.")]
    BondType,
    #[error(transparent)]
    Smiles(#[from] smiles::Error),
    #[error(transparent)]
    Inchi(#[from] output::Error),
    #[error(transparent)]
    Layout(#[from] depict::Error),
    #[error("Unsupported import format")]
    Format,
    #[error("Drawing exceeds the 16 MB structure limit")]
    BinaryLimit,
    #[error("Invalid binary drawing base64: {0}")]
    Base64(#[from] base64::DecodeError),
    #[error("Drawing conversion failed: {0}")]
    Binary(String),
    #[error(transparent)]
    Molfile(#[from] molfile::ReadError),
    #[error(transparent)]
    Molecular(#[from] molecular::Error),
    // Keep the typed preparation stage for callers, while retaining the
    // original importer's public message at the application response boundary.
    #[error("{}", .0.cause)]
    CdxmlPreparation(#[from] cdxml::PreparationError),
    #[error(transparent)]
    CdxmlScene(#[from] cdxml::SceneError),
    #[error(transparent)]
    Reaction(#[from] reaction::Error),
    #[error(transparent)]
    ReactionSmiles(#[from] reaction::SmilesError),
    #[error(transparent)]
    Analysis(#[from] native_response::Error),
    #[error(transparent)]
    Crystal(#[from] crate::crystal::Error),
    #[error("Invalid imported drawing: {0}")]
    Document(String),
    #[error("Native import task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

const CUMULENE_EZ_NOTICE: &str = "Extended double-bond stereochemistry (e.g. C=C=C=C) ignored";
const CONFIGURATION_NOTICE_END: &str = "; it imported that atom without a configuration";
const ALLENE_NOTICE_END: &str = " is invalid; ReShiki imported that atom without a configuration";
const QUERY_NOTICE: &str = "The input's query constraints (such as CXSMILES u, rb or s) were ignored; ReShiki imported the plain structure";
const ANY_BOND_NOTICE_END: &str = " has any order (~); bond order assumed single";
const ZERO_BOND_NOTICE_END: &str =
    " has zero order (CXSMILES Z); ReShiki imported the atoms without that bond";

/// Recognize the feature-loss notices emitted by partial drawing import.
pub fn is_partial_import_warning(warning: &str) -> bool {
    (warning.starts_with("ReShiki cannot draw the ") && warning.ends_with(CONFIGURATION_NOTICE_END))
        || (warning.starts_with("The allene stereo tag (@AL) at ")
            && warning.ends_with(ALLENE_NOTICE_END))
        || warning == QUERY_NOTICE
        || (warning.starts_with("MOL query bond between atoms ")
            && (warning.ends_with(". ReShiki assumed a single bond.")
                || warning.ends_with(". ReShiki assumed a double bond.")))
        || (warning.starts_with("Ignored CXSMILES w")
            && warning.ends_with(". The bond was imported without a stereo mark."))
        || (warning.starts_with("Bond ")
            && (warning.ends_with(ANY_BOND_NOTICE_END) || warning.ends_with(ZERO_BOND_NOTICE_END)))
}

fn dropped_notices(dropped: impl IntoIterator<Item = smiles::Dropped>) -> Vec<String> {
    use smiles::{Configuration, Dropped};
    let name = |atom: smiles::InputAtom| format!("{}{}", atom.element, atom.position + 1);
    let mut queries = false;
    let mut notices = Vec::new();
    for item in dropped {
        let notice = match item {
            Dropped::Configuration { atom, class } => {
                let class = match class {
                    Configuration::SquarePlanar => "square-planar configuration (@SP)",
                    Configuration::TrigonalBipyramidal => {
                        "trigonal-bipyramidal configuration (@TB)"
                    }
                    Configuration::Octahedral => "octahedral configuration (@OH)",
                };
                format!(
                    "ReShiki cannot draw the {class} at {}{CONFIGURATION_NOTICE_END}",
                    name(atom)
                )
            }
            Dropped::Allene(atom) => format!(
                "The allene stereo tag (@AL) at {}{ALLENE_NOTICE_END}",
                name(atom)
            ),
            Dropped::Queries => {
                if queries {
                    continue;
                }
                queries = true;
                QUERY_NOTICE.into()
            }
            Dropped::AnyBond(a, b) => format!("Bond {}–{}{ANY_BOND_NOTICE_END}", name(a), name(b)),
            Dropped::ZeroBond(a, b) => {
                format!("Bond {}–{}{ZERO_BOND_NOTICE_END}", name(a), name(b))
            }
        };
        notices.push(notice);
    }
    notices
}

struct Prepared {
    molecule: molecular::Molecule,
    document: Document,
    warnings: Vec<String>,
    /// The molecule keeps a 3D MOL file's own XYZ, which state its stereo as
    /// RDKit reads them, even where the drawing is a projection of them.
    file_xyz: bool,
}

struct Layout {
    positions: Vec<Point3>,
    warnings: Vec<String>,
    row: ComponentRow,
}

enum Preparation {
    Complete(Box<Prepared>),
    Drawing(Box<Document>, Vec<String>),
    Inchi(String),
    Deferred(Deferred),
}

/// Complete an import using the supplied helper, or discover the installed
/// helper lazily when `config` is absent. Empty figures need no helper. Dropping
/// this future cancels an active helper and cannot publish a partial drawing.
pub async fn execute(
    request: impl Into<Arc<Request>> + Send,
    mut config: Option<native_response::Config>,
) -> Result<Outcome, Error> {
    let request = request.into();
    let drawing_options = request.drawing_options.unwrap_or_default();
    // Retain the caller snapshot. Large text/document clones and chemical work
    // belong on the blocking executor; only the bounded InChI exchange is async.
    let prepared =
        crate::task::spawn_blocking(move || prepare(Arc::unwrap_or_clone(request))).await??;
    let prepared = match prepared {
        Preparation::Complete(prepared) => prepared,
        Preparation::Drawing(document, warnings) => {
            return Ok(Outcome::Complete(Box::new(Response {
                document: Some(*document),
                analysis: None,
                output: None,
                engine_version: chemistry::RDKIT_VERSION.into(),
                warnings,
            })));
        }
        Preparation::Inchi(text) => {
            let reader = match config.clone() {
                Some(config) => config,
                None => native_response::Config::new(
                    crate::task::spawn_blocking(helper::discover)
                        .await?
                        .map_err(native_response::Error::Discovery)?,
                ),
            };
            let output = reader
                .read(&text)
                .await
                .map_err(native_response::Error::Helper)?;
            config = Some(reader);
            Box::new(
                crate::task::spawn_blocking(move || prepare_inchi(output, drawing_options))
                    .await??,
            )
        }
        Preparation::Deferred(reason) => return Ok(Outcome::Deferred(reason)),
    };
    let Prepared {
        molecule,
        document,
        mut warnings,
        file_xyz,
    } = *prepared;
    let attachments = crate::attachments::present(&document);
    let generic = crate::generic::present(&document);
    let analysis = if molecule.state.graph.atoms.is_empty() || attachments || generic {
        None
    } else {
        // Generated or projected XY must not define stereo the input left
        // open (#909); a file's own XYZ may.
        let projected = !file_xyz && molfile::has_projected_coordinates(&document);
        warnings.extend(native_response::identifier_notices(&molecule, projected));
        Some(native_response::analyze_prepared(Arc::new(molecule), projected, config).await?)
    };
    if generic {
        warnings.push(crate::generic::NOTICE.into());
    }
    if attachments {
        warnings.push(crate::attachments::ANALYSIS_NOTICE.into());
    }
    Ok(Outcome::Complete(Box::new(Response {
        document: Some(document),
        analysis,
        output: None,
        engine_version: chemistry::RDKIT_VERSION.into(),
        warnings,
    })))
}

fn prepare(request: Request) -> Result<Preparation, Error> {
    if request.protocol != crate::engine::PROTOCOL {
        return Err(Error::Protocol);
    }
    if let Some(document) = &request.document {
        document.validate().map_err(Error::Document)?;
    }
    if request.operation != "import" {
        return Ok(Preparation::Deferred(Deferred::OtherOperation));
    }
    let format = request.format.as_deref().unwrap_or("smiles");
    let drawing_options = request.drawing_options.unwrap_or_default();
    let text = request.text.unwrap_or_default();
    if !matches!(format, "rxn" | "rsmi" | "prepared") && text.trim().is_empty() {
        return Err(Error::Empty);
    }
    let mut prepared = match format {
        "prepared" => {
            let imported = request.prepared.ok_or(Error::Parse)?;
            let mut molecule = molecule(imported.state)?;
            let (warnings, row) = layout(&mut molecule, &[])?;
            let mut prepared =
                finish_molecule(molecule, &imported.dummy_labels, drawing_options, &row)?;
            prepared.warnings.extend(warnings);
            prepared
        }
        "inchi" => return Ok(Preparation::Inchi(text)),
        format if crate::crystal::is_crystal_format(format) => {
            let (document, warnings) = crate::crystal::read(format, &text)?;
            return Ok(Preparation::Drawing(Box::new(document), warnings));
        }
        "smiles" | "naming_smiles" => {
            let strict = prepare_smiles(&text, format == "naming_smiles", drawing_options, false);
            if format == "smiles" {
                strict.or_else(|error| {
                    prepare_smiles(&text, false, drawing_options, true).map_err(|_| error)
                })?
            } else {
                strict?
            }
        }
        "mol" => {
            let imported = molfile::read_for_drawing(&text)?;
            let expected = axes(&imported.molecule)?;
            // A 3D file is never Haworth-restored, so the molecule keeps its XYZ.
            let file_xyz = imported.annotations.is_3d;
            let (document, molecule, mut warnings) = imported.display_document()?;
            // Projection bonds cannot carry axis wedges; other file wedges
            // can lose or add axes in the finished drawing too (#1057).
            // If the drawing cannot be prepared, keep the existing import.
            if !expected.is_empty()
                && let Ok(drawn) = molecular::prepare(&document)
                && axes(&drawn)? != expected
            {
                warnings.push("The drawing cannot keep the imported atropisomer axis; editing, Clean Up or export of this drawing will not include it".into());
            }
            Prepared {
                molecule,
                document,
                warnings,
                file_xyz,
            }
        }
        "cdxml" | "cdx" => {
            let (xml, found) = if format == "cdx" {
                if text.len() > crate::exchange::LIMIT.div_ceil(3) * 4 {
                    return Err(Error::BinaryLimit);
                }
                let bytes = STANDARD.decode(&text)?;
                let (bytes, found) = cycles::take_cdx(&bytes);
                (
                    crate::exchange::from_cdx_tolerant(&bytes).map_err(Error::Binary)?,
                    found,
                )
            } else {
                let (xml, found) = cycles::take_cdxml(&text);
                (xml.into_owned(), found)
            };
            let source = cdxml::symbol_text_to_unicode(&xml);
            let (drawing, approximated) = cdxml::approximate(&source);
            let (xml, variables) =
                cdxml::drawing_variables(&drawing).map_err(|e| Error::Binary(e.to_string()))?;
            let mut warnings = Vec::from_iter(approximated);
            let fresh = match found {
                Some(cycles::Found::Fresh(payload)) => Some(payload),
                Some(cycles::Found::Edited) => {
                    warnings.push(cycles::EDITED_NOTICE.into());
                    None
                }
                None => None,
            };
            let schemes = cdxml::schemes::read(&xml).map_err(|e| Error::Binary(e.to_string()))?;
            let schemes = if drawing != source {
                // Approximation can remove objects from a step's lists.
                cdxml::schemes::read(&source).unwrap_or(schemes)
            } else {
                schemes
            };
            let steps: Vec<_> = ordinary_steps(&schemes, fresh.as_ref()).collect();
            let step_count = steps.len();
            // The objects each file object became, while the scene has them.
            let objects = |prepared: &cdxml::PreparedCdxml, scene: &cdxml::CdxmlScene| {
                (fresh.is_some() || !steps.is_empty())
                    .then(|| scene.file_objects(prepared))
                    .transpose()
                    .map(|objects| (objects, scene.map_origins.clone()))
            };
            let restore =
                |document: &mut Document, (objects, origins): (Option<_>, Vec<_>), scale: f64| {
                    let mut notices = Vec::new();
                    if let (Some(payload), Some(objects)) = (&fresh, &objects)
                        && cycles::restore(document, payload, objects, scale as f32)
                            < payload.cycles.len()
                    {
                        notices.push(cycles::EDITED_NOTICE.to_owned());
                    }
                    let restored = objects.filter(|_| !steps.is_empty()).map_or(0, |objects| {
                        restore_reactions(document, &objects, &steps).len()
                    });
                    for (id, origin) in origins {
                        if let Some(atom) = document.atom_mut(id).filter(|a| a.map_num != 0) {
                            atom.map_origin = origin;
                        }
                    }
                    if restored < step_count {
                        notices.push(cdxml::schemes::NOTICE.to_owned());
                    }
                    notices
                };
            if !variables.is_empty() {
                let prepared = cdxml::prepare_drawing(&xml)?;
                let scene = cdxml::assemble_cdxml(&prepared)?;
                warnings.extend(scene.notices.iter().cloned());
                let found = objects(&prepared, &scene)?;
                let mut document = scene.into_unchecked_drawing()?;
                variables
                    .restore(&prepared, &mut document)
                    .map_err(|e| Error::Binary(e.to_string()))?;
                warnings.extend(restore(&mut document, found, prepared.source_scale));
                warnings.push(variables.notice().into());
                return Ok(Preparation::Drawing(Box::new(document), warnings));
            }
            let prepared = match cdxml::prepare_chemical_drawing(&xml) {
                Ok(prepared) => prepared,
                Err(error) if matches!(error.cause, cdxml::PreparationCause::Sanitization(_)) => {
                    let prepared = cdxml::prepare_drawing(&xml)?;
                    let scene = cdxml::assemble_cdxml(&prepared)?;
                    warnings.extend(scene.notices.iter().cloned());
                    let found = objects(&prepared, &scene)?;
                    let mut document = scene.into_unchecked_drawing()?;
                    warnings.extend(restore(&mut document, found, prepared.source_scale));
                    warnings.push(format!(
                        "Drawing imported; chemical assignments need review: {}",
                        error.cause
                    ));
                    return Ok(Preparation::Drawing(Box::new(document), warnings));
                }
                Err(error) => return Err(error.into()),
            };
            if styled_coordination_changed(&prepared) {
                let prepared = cdxml::prepare_drawing(&xml)?;
                let scene = cdxml::assemble_cdxml(&prepared)?;
                warnings.extend(scene.notices.iter().cloned());
                warnings.push("Drawing imported; styled metal contacts retained as drawn. Coordination assignments need review; molecular properties are unavailable".into());
                let found = objects(&prepared, &scene)?;
                let mut document = scene.into_unchecked_drawing()?;
                warnings.extend(restore(&mut document, found, prepared.source_scale));
                return Ok(Preparation::Drawing(Box::new(document), warnings));
            }
            let mut scene = cdxml::assemble_cdxml(&prepared)?;
            if scene.conformer_3d.is_none() {
                warnings.extend(layout(&mut scene.molecule, &[])?.0);
                scene.conformer_3d = Some(false);
            }
            let found = objects(&prepared, &scene)?;
            let mut imported = scene.into_document()?;
            warnings.extend(restore(
                &mut imported.document,
                found,
                prepared.source_scale,
            ));
            warnings.extend(imported.notices);
            Prepared {
                molecule: imported.molecule,
                document: imported.document,
                warnings,
                file_xyz: false,
            }
        }
        "rxn" => finish_reaction(reaction::read_rxn(&text)?.drawing_for_import()?)?,
        "rsmi" => prepare_reaction_smiles(&text, false)
            .or_else(|error| prepare_reaction_smiles(&text, true).map_err(|_| error))?,
        _ => return Err(Error::Format),
    };
    // A numbered tag or a full 3D input can supply the assignment.
    // Check its projection only after the final drawing is assembled.
    prepared
        .warnings
        .extend(molecular::project_coordination(&mut prepared.document).map(str::to_owned));
    let smiles = matches!(format, "smiles" | "naming_smiles" | "prepared" | "rsmi");
    if smiles {
        if format == "smiles"
            && text.contains('.')
            && !prepared
                .warnings
                .iter()
                .any(|w| is_partial_import_warning(w))
            && separate_metal_fragments(&prepared.molecule.state)
        {
            prepared.warnings.push(
                "This SMILES places a metal and an organic fragment in separate components. No bonds were inferred between them. If they should be connected, specify the metal–ligand bonds in the SMILES.".into(),
            );
        }
        coordination_labels(&mut prepared.document);
    }
    // These formats store dative bonds without a line style.
    if !drawing_options.dative_arrows && (smiles || matches!(format, "mol" | "rxn")) {
        draw_dative_lines(&mut prepared.document);
    }
    prepared.document.validate().map_err(Error::Document)?;
    Ok(Preparation::Complete(Box::new(prepared)))
}

/// Some database SMILES split a complex into its metal and free ligands.
/// Check actual components, since matching ring closures can span a dot.
fn separate_metal_fragments(state: &State) -> bool {
    use super::coordination_layout::is_metal;
    if !(0..state.graph.atoms.len()).any(|i| is_metal(state, i)) {
        return false;
    }
    let Some(parts) = layout_refinement::molecule_components(state) else {
        return false;
    };
    let mut isolated = false;
    let mut organic = false;
    let mut donor = false;
    for part in parts {
        if part.iter().any(|&i| is_metal(state, i)) {
            isolated |= part.len() == 1;
        } else if part.iter().any(|&i| {
            state
                .graph
                .atoms
                .get(i)
                .is_some_and(|a| a.atomic_number == 6)
        }) {
            organic = true;
            donor |= part.iter().any(|&i| {
                state.graph.atoms.get(i).is_some_and(|a| {
                    // Free phosphines and cyclopentadienide/enolate
                    // carbons commonly indicate disconnected records.
                    // Do not flag phosphate, phosphine oxide or acetate salts.
                    (a.atomic_number == 15
                        && a.charge == 0
                        && state
                            .valences
                            .get(i)
                            .is_some_and(|v| v.explicit_valence == 3))
                        || (a.atomic_number == 6 && a.charge < 0)
                })
            });
        }
    }
    (isolated && organic) || (donor && !state.graph.bonds.iter().any(|b| b.order == 5))
}

/// Draw dative bonds as plain lines, once, on import. Grouped ring contacts
/// already share one line. MOL cannot store a styled multi-center attachment.
fn draw_dative_lines(doc: &mut Document) {
    if !doc.bonds.iter().any(|b| b.is_dative()) {
        return;
    }
    let grouped = crate::scene::contact_starts(doc);
    let attachments: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|a| a.attachment.is_some())
        .map(|a| a.id)
        .collect();
    for (index, bond) in doc.bonds.iter_mut().enumerate() {
        if bond.is_dative()
            && bond.display == "plain"
            && !grouped.contains_key(&index)
            && !attachments.contains(&bond.a)
            && !attachments.contains(&bond.b)
        {
            bond.display = "solid".into();
        }
    }
}

pub(super) fn coordination_labels(doc: &mut Document) {
    super::coordination::label_carbon_donors(doc);
    hide_neutral_complex_charges(doc);
}

// Set the existing label preference once, on import. A later cleanup must
// respect Show charge labels. Counterions never contribute to neutrality.
fn hide_neutral_complex_charges(doc: &mut Document) {
    // Remove all metals when finding the ligand fragments. A neutral
    // centre can share a bridge but must never connect two ligands.
    let metals: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a))
        .map(|a| a.id)
        .collect();
    let cations: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|a| a.charge > 0 && metals.contains(&a.id))
        .map(|a| a.id)
        .collect();
    let direct: HashSet<_> = doc
        .bonds
        .iter()
        .filter(|b| b.is_dative() && cations.contains(&b.b))
        .map(|b| b.a)
        .collect();
    if direct.is_empty() {
        return;
    }
    // A single ligand can bind several metals. Count the charge on
    // each donor atom once, even for a bridge or a three-metal face.
    let mut donors = chelate_donors(doc, &metals, &direct);
    for face in crate::scene::grouped_cp_rings(doc) {
        if cations.contains(&face.metal) {
            donors.extend(face.ring);
        }
    }
    for face in crate::scene::pi_contacts(doc) {
        if cations.contains(&face.metal) {
            donors.extend(face.donors);
        }
    }
    let mut bound = HashSet::new();
    let mut incoming = HashMap::<u64, usize>::new();
    let mut degree = HashMap::<u64, usize>::new();
    for b in &doc.bonds {
        *degree.entry(b.a).or_default() += 1;
        *degree.entry(b.b).or_default() += 1;
        if b.is_dative() && metals.contains(&b.b) {
            *incoming.entry(b.a).or_default() += 1;
            if cations.contains(&b.b) {
                bound.insert(b.b);
            }
        }
    }
    // Count each shared donor once. A bridging O or S can carry
    // one hydrogen or carbon substituent. Charges elsewhere
    // in that group stay independent.
    for a in &doc.atoms {
        let Some(&contacts) = incoming.get(&a.id) else {
            continue;
        };
        if !direct.contains(&a.id) {
            continue;
        }
        let bare = degree.get(&a.id) == Some(&contacts);
        if match (a.element.as_str(), a.charge) {
            ("H" | "F" | "Cl" | "Br" | "I", -1) => bare,
            ("S" | "O", -2) => bare && contacts >= 2,
            ("S" | "O", -1) if contacts >= 2 && a.radical_electrons == 0 => {
                (bare && a.label_h == 1)
                    || (degree.get(&a.id) == Some(&(contacts + 1))
                        && doc.bonds.iter().any(|b| {
                            b.order == 1
                                && (b.a == a.id || b.b == a.id)
                                && doc
                                    .atom(if b.a == a.id { b.b } else { b.a })
                                    .is_some_and(|x| matches!(x.element.as_str(), "C" | "H"))
                        }))
            }
            _ => false,
        } {
            donors.insert(a.id);
        }
    }

    let parts = crate::molecule_names::components(doc, cations.iter().copied());
    let mut atoms: HashMap<_, _> = doc.atoms.iter_mut().map(|a| (a.id, a)).collect();
    for part in parts {
        let members = part.iter().filter_map(|id| atoms.get(id));
        if members.clone().map(|a| a.charge).sum::<i32>() != 0
            || members.clone().any(|a| {
                a.charge != 0 && crate::joining::coordination_metal(a) && !bound.contains(&a.id)
            })
        {
            continue;
        }
        // Only recognized donors may balance the metals. A charged
        // substituent and its countercharge remain independently visible.
        let core =
            members.filter(|a| bound.contains(&a.id) || a.charge < 0 && donors.contains(&a.id));
        if core.clone().map(|a| a.charge).sum::<i32>() != 0 {
            continue;
        }
        let hidden: Vec<_> = core.map(|a| a.id).collect();
        for id in hidden {
            if let Some(atom) = atoms.get_mut(&id) {
                atom.display.hide_charge = true;
            }
        }
    }
}

/// A ligand needs at least two donor atoms, including a heteroatom.
/// Accept chelates and bridging ligands such as carboxylates. An
/// incomplete Cp ring or a lone thiocyanate does not qualify.
fn chelate_donors(doc: &Document, metals: &HashSet<u64>, direct: &HashSet<u64>) -> HashSet<u64> {
    let mut contacts = HashSet::new();
    let mut triple = HashSet::new();
    let elements: HashMap<_, _> = doc.atoms.iter().map(|a| (a.id, a)).collect();
    let mut neighbors = HashMap::<u64, Vec<(u64, u8)>>::new();
    for bond in &doc.bonds {
        if !metals.contains(&bond.a) && !metals.contains(&bond.b) {
            if bond.order == 3 {
                triple.extend([bond.a, bond.b]);
            }
            neighbors
                .entry(bond.a)
                .or_default()
                .push((bond.b, bond.order));
            neighbors
                .entry(bond.b)
                .or_default()
                .push((bond.a, bond.order));
        } else if bond.is_dative()
            && metals.contains(&bond.b)
            && elements.get(&bond.a).is_some_and(|a| {
                crate::joining::coordination_donor(a)
                    || a.element == "C" && a.charge == -1 && !a.display.hide_charge
            })
        {
            contacts.insert(bond.a);
        }
    }
    let mut chelates = HashSet::new();
    let mut seen = HashSet::new();
    for &start in &contacts {
        // Without the metals, all atoms reached from a donor belong
        // to the same ligand. Cyanide retains its explicit charge.
        let mut bound = Vec::new();
        let mut pending = vec![start];
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                if contacts.contains(&id) && !triple.contains(&id) {
                    bound.push(id);
                }
                pending.extend(neighbors.get(&id).into_iter().flatten().map(|v| v.0));
            }
        }
        let active: Vec<_> = bound
            .iter()
            .copied()
            .filter(|id| direct.contains(id))
            .collect();
        if active.len() >= 2
            && active
                .iter()
                .any(|id| elements.get(id).is_some_and(|a| a.element != "C"))
        {
            chelates.extend(&active);
        }
        if active.is_empty() || active.len() == bound.len() {
            continue;
        }
        // A neutral acceptor cannot create a chelate by itself. A bridge
        // can, however, put its charge on either equivalent end. Follow
        // alternating bonds from the anionic end through neutral carbons.
        // This covers both O–C=O and the Kekulé forms of an aromatic bridge.
        for &start in &bound {
            let Some(ion) = elements
                .get(&start)
                .filter(|a| a.charge == -1 && a.element != "C")
            else {
                continue;
            };
            let mut visited = HashSet::new();
            let mut path = vec![(start, 1)];
            while let Some((id, order)) = path.pop() {
                if !visited.insert((id, order)) {
                    continue;
                }
                if order == 1
                    && id != start
                    && bound.contains(&id)
                    && direct.contains(&id) != direct.contains(&start)
                    && elements
                        .get(&id)
                        .is_some_and(|a| a.element == ion.element && a.charge == 0)
                {
                    chelates.insert(start);
                    break;
                }
                if id != start
                    && !elements
                        .get(&id)
                        .is_some_and(|a| a.element == "C" && a.charge == 0)
                {
                    continue;
                }
                for &(next, n) in neighbors.get(&id).into_iter().flatten() {
                    // A pyrrolic N or a neutral aromatic O/S contributes a
                    // lone pair. It cannot accept the double bond in the
                    // alternative Kekulé form of an anionic ligand.
                    if n == 4
                        && order == 2
                        && elements.get(&next).is_some_and(|a| {
                            a.element != "C"
                                && !(a.element == "N"
                                    && a.label_h == 0
                                    && neighbors.get(&next).is_some_and(|v| v.len() == 2))
                        })
                    {
                        continue;
                    }
                    if n == order || n == 4 {
                        path.push((next, 3 - order));
                    }
                }
            }
        }
    }
    chelates
}

fn ordinary_steps<'a>(
    schemes: &'a [Vec<cdxml::schemes::Step>],
    fresh: Option<&cycles::Payload>,
) -> impl Iterator<Item = &'a cdxml::schemes::Step> {
    let owned: HashSet<_> = fresh
        .into_iter()
        .flat_map(|payload| &payload.cycles)
        .flat_map(|saved| saved.drawn.iter().copied())
        .collect();
    schemes
        .iter()
        .flatten()
        .filter(move |step| !step.arrows.iter().any(|id| owned.contains(id)))
}

/// Run role restoration on the drawing scene for save-loss accounting, without
/// chemical analysis or a new layout.
pub(crate) fn restored_chemdraw_steps(
    source: &str,
    fresh: Option<&cycles::Payload>,
) -> Result<HashSet<u64>, Error> {
    let source_schemes = cdxml::schemes::read(source);
    if source_schemes
        .as_ref()
        .is_ok_and(|schemes| ordinary_steps(schemes, fresh).next().is_none())
    {
        return Ok(HashSet::new());
    }
    let (drawing, _) = cdxml::approximate(source);
    let (xml, variables) =
        cdxml::drawing_variables(&drawing).map_err(|e| Error::Binary(e.to_string()))?;
    let schemes = cdxml::schemes::read(&xml).map_err(|e| Error::Binary(e.to_string()))?;
    let schemes = if drawing != source {
        source_schemes.unwrap_or(schemes)
    } else {
        schemes
    };
    let steps: Vec<_> = ordinary_steps(&schemes, fresh).collect();
    if steps.is_empty() {
        return Ok(HashSet::new());
    }
    let prepared = cdxml::prepare_drawing(&xml)?;
    let scene = cdxml::assemble_cdxml(&prepared)?;
    let objects = scene.file_objects(&prepared)?;
    let mut document = scene.into_unchecked_drawing()?;
    variables
        .restore(&prepared, &mut document)
        .map_err(|e| Error::Binary(e.to_string()))?;
    if let Some(payload) = fresh {
        cycles::restore(
            &mut document,
            payload,
            &objects,
            prepared.source_scale as f32,
        );
    }
    Ok(restore_reactions(&mut document, &objects, &steps))
}

fn restore_reactions(
    doc: &mut Document,
    objects: &HashMap<u64, Vec<u64>>,
    steps: &[&cdxml::schemes::Step],
) -> HashSet<u64> {
    let resolve = |files: &[u64]| {
        files
            .iter()
            .filter_map(|id| objects.get(id))
            .flatten()
            .copied()
            .collect::<Vec<_>>()
    };
    let chemistry: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|a| a.purpose.is_chemistry())
        .map(|a| a.id)
        .collect();
    let mut arrows: HashSet<_> = doc
        .arrows
        .iter()
        .filter(|a| a.purpose.is_chemistry())
        .map(|a| a.id)
        .collect();
    let captions: HashSet<_> = doc.annotations.iter().map(|a| a.id).collect();
    let before = doc.reactions.len();
    let mut restored = HashSet::new();
    let mut maps = Vec::new();
    for step in steps {
        if !step.representable {
            continue;
        }
        let resolved = resolve(&step.arrows);
        let [arrow] = resolved.as_slice() else {
            continue;
        };
        if !arrows.contains(arrow) {
            continue;
        }
        let participants = |mut atoms: Vec<u64>| {
            atoms.retain(|id| chemistry.contains(id));
            reactions::molecules(doc, &atoms)
                .into_iter()
                .filter(|atoms| atoms.iter().all(|id| chemistry.contains(id)))
                .map(|atoms| Participant {
                    atoms,
                    coefficient: 1,
                })
                .collect::<Vec<_>>()
        };
        let mut reaction = Reaction::new(*arrow);
        reaction.reactants = participants(resolve(&step.reactants));
        reaction.products = participants(resolve(&step.products));
        if reaction.reactants.is_empty() || reaction.products.is_empty() {
            continue;
        }
        let mut surroundings = resolve(&step.above);
        surroundings.extend(resolve(&step.below));
        reaction.agents = participants(surroundings.clone());
        reaction.annotations = surroundings
            .into_iter()
            .chain(resolve(&step.plusses))
            .filter(|id| captions.contains(id))
            .collect();
        reaction.annotations.sort_unstable();
        reaction.annotations.dedup();
        doc.reactions.push(reaction);
        if reactions::validate(doc).is_err() {
            doc.reactions.pop();
            continue;
        }
        arrows.remove(arrow);
        restored.insert(step.id);
        maps.push(step.atom_map.as_slice());
    }
    if maps.iter().any(|map| !map.is_empty()) {
        restore_reaction_maps(doc, objects, before, &maps);
    }
    restored
}

fn restore_reaction_maps(
    doc: &mut Document,
    objects: &HashMap<u64, Vec<u64>>,
    before: usize,
    maps: &[&[[u64; 2]]],
) {
    let indices: HashMap<_, _> = doc
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect();
    let index = |file| {
        let [id] = objects.get(&file)?.as_slice() else {
            return None;
        };
        indices.get(id).copied()
    };
    // Join every step's pairs before numbering, so a chain whose steps are
    // listed out of order (A→B, C→D, B→C) still shares one number per atom.
    // Path halving keeps lookups short along long chains.
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while let Some(&up) = parent.get(i)
            && up != i
        {
            let grand = parent.get(up).copied().unwrap_or(up);
            if let Some(slot) = parent.get_mut(i) {
                *slot = grand;
            }
            i = grand;
        }
        i
    }
    // Saving pairs atoms by equal numbers, so a chain keeps a pair on a step
    // side only while no other atom of the chain is on that side too.
    #[derive(Default)]
    struct Chain {
        // Atoms of the chain on each (step, product side).
        sides: HashMap<(usize, bool), usize>,
        // The step sides that hold one of the chain's pairs.
        paired: HashSet<(usize, bool)>,
    }
    let mut sides_of = HashMap::<u64, Vec<(usize, bool)>>::new();
    for (step, reaction) in doc.reactions.iter().skip(before).enumerate() {
        for (side, parts) in [(false, &reaction.reactants), (true, &reaction.products)] {
            for &id in parts.iter().flat_map(|part| &part.atoms) {
                sides_of.entry(id).or_default().push((step, side));
            }
        }
    }
    let mut parent: Vec<_> = (0..doc.atoms.len()).collect();
    let mut chains = HashMap::<usize, Chain>::new();
    let mut order = Vec::new();
    // Steps on arrows that take no reaction roles, such as resonance, are not
    // saved as steps, so the saved steps' pairs go first.
    let mut steps: Vec<_> = doc
        .reactions
        .iter()
        .skip(before)
        .zip(maps)
        .enumerate()
        .collect();
    steps.sort_by_key(|(_, (r, _))| reactions::preview(doc, r.arrow).is_err());
    for (step, (reaction, &pairs)) in steps {
        let side = |parts: &[Participant]| {
            parts
                .iter()
                .flat_map(|part| part.atoms.iter().copied())
                .collect::<HashSet<_>>()
        };
        let (reactants, products) = (side(&reaction.reactants), side(&reaction.products));
        let id = |i: usize| doc.atoms.get(i).map(|a| a.id);
        let take = |chains: &mut HashMap<usize, Chain>, root: usize| {
            chains.remove(&root).unwrap_or_else(|| Chain {
                sides: id(root)
                    .and_then(|id| sides_of.get(&id))
                    .into_iter()
                    .flatten()
                    .map(|&slot| (slot, 1))
                    .collect(),
                paired: HashSet::new(),
            })
        };
        let mut paired = HashSet::new();
        for &[a, b] in pairs {
            if let Some((a, b)) = index(a).zip(index(b))
                && id(a).is_some_and(|id| reactants.contains(&id))
                && id(b).is_some_and(|id| products.contains(&id))
                && !paired.contains(&a)
                && !paired.contains(&b)
            {
                paired.extend([a, b]);
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                let mut chain = take(&mut chains, ra);
                let other = if ra == rb {
                    Chain::default()
                } else {
                    take(&mut chains, rb)
                };
                let new = [(step, false), (step, true)];
                let count = |slot| {
                    chain.sides.get(slot).unwrap_or(&0) + other.sides.get(slot).unwrap_or(&0)
                };
                // A pair that would make a numbered step side ambiguous
                // conflicts with earlier pairs, which keep their numbers.
                if chain
                    .paired
                    .iter()
                    .chain(&other.paired)
                    .chain(&new)
                    .any(|slot| count(slot) > 1)
                {
                    chains.insert(ra, chain);
                    if ra != rb {
                        chains.insert(rb, other);
                    }
                    continue;
                }
                for (slot, n) in other.sides {
                    *chain.sides.entry(slot).or_default() += n;
                }
                chain.paired.extend(other.paired);
                chain.paired.extend(new);
                chains.insert(rb, chain);
                if let Some(slot) = parent.get_mut(ra) {
                    *slot = rb;
                }
                order.extend([a, b]);
            }
        }
    }
    // A chain keeps the first number any of its atoms already had; otherwise
    // it takes the next unused one. Atoms with their own number keep it.
    let mut numbers = HashMap::new();
    for &i in &order {
        let r = root(&mut parent, i);
        if let Some(map) = doc.atoms.get(i).map(|a| a.map_num).filter(|&m| m != 0) {
            numbers.entry(r).or_insert(map);
        }
    }
    let used: HashSet<_> = doc.atoms.iter().map(|a| a.map_num).collect();
    let mut next = 1;
    for &i in &order {
        let r = root(&mut parent, i);
        let number = *numbers.entry(r).or_insert_with(|| {
            while used.contains(&next) {
                next += 1;
            }
            next += 1;
            next - 1
        });
        if let Some(atom) = doc.atoms.get_mut(i)
            && atom.map_num == 0
        {
            atom.map_num = number;
            atom.map_origin = crate::document::MapOrigin::Imported;
        }
    }
}

fn prepare_smiles(
    text: &str,
    naming: bool,
    drawing_options: molecular::DrawingOptions,
    partial: bool,
) -> Result<Prepared, Error> {
    let mut imported = if partial {
        smiles::read_partial(text)?
    } else {
        smiles::read(text)?
    };
    if naming {
        imported.prepared.state =
            crate::molecule_names::apply_axis_markers(&imported.prepared.state)
                .map_err(|_| Error::AxisMarkers)?;
    }
    // Wedges were read at the 2D input coordinates, which the fresh
    // layout replaces (#1037). Without coordinates the @/@@ tags state
    // the configuration (#1044); smiles::read has already taken any
    // axial configuration from the flags. Either way, draw wedges again
    // from the stereo, keeping wavy bonds' unknown stereo (#1049).
    let directions = &mut imported.prepared.state.directions;
    // Parity keeps the wavy exclusion from #1044.
    let tag_wins = imported.conformers.is_empty()
        && (molecular::refine() || !directions.contains(&Direction::Unknown));
    if tag_wins || imported.conformers.iter().any(|c| !c.is_3d) {
        for direction in directions {
            if matches!(direction, Direction::Wedge | Direction::Hash) {
                *direction = Direction::None;
            }
        }
    }
    let mut molecule = molecule(imported.prepared.state)?;
    let (mut warnings, row) = layout(&mut molecule, &imported.reaction_properties)?;
    // Import perception does not keep cumulene E/Z; say so.
    if imported.dropped_cumulene_ez {
        warnings.push(CUMULENE_EZ_NOTICE.into());
    }
    warnings.extend(dropped_notices(imported.dropped));
    let mut prepared = finish_molecule(
        molecule,
        &imported.prepared.dummy_labels,
        drawing_options,
        &row,
    )?;
    prepared.warnings.extend(warnings);
    Ok(prepared)
}

fn prepare_reaction_smiles(text: &str, partial: bool) -> Result<Prepared, Error> {
    let mut reaction = if partial {
        reaction::read_smiles_partial(text)?
    } else {
        reaction::read_smiles(text)?
    };
    let wedge_notices = if partial {
        reaction.drop_undrawable_wedges()
    } else {
        Vec::new()
    };
    let dropped = dropped_notices(
        reaction
            .reactants
            .iter_mut()
            .chain(&mut reaction.agents)
            .chain(&mut reaction.products)
            .flat_map(|part| std::mem::take(&mut part.dropped)),
    );
    let layout = reaction.layout()?;
    let layouts = layout
        .requests()
        .map(|request| {
            molecular::validate_molecule(request.molecule())?;
            coordinates(&request.molecule().state, request.atom_properties())
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let (positions, warnings): (Vec<_>, Vec<_>) = layouts
        .into_iter()
        .map(|layout| (layout.positions, layout.warnings))
        .unzip();
    let mut prepared = finish_reaction(layout.finish(positions)?)?;
    prepared.warnings.extend(warnings.into_iter().flatten());
    prepared.warnings.extend(wedge_notices);
    prepared.warnings.extend(dropped);
    Ok(prepared)
}

// Sanitization can normalize an overvalent metal contact to a dative bond.
// A source single bond is different chemical input from an explicit dative
// projection, even when both can now retain wedge/hash paint.
// Preserve that drawing explicitly instead of either dropping its style or
// publishing properties for a different graph. Ordinary molecular parsing
// and supported plain/dashed coordinate bonds retain their strict behavior.
fn styled_coordination_changed(prepared: &cdxml::PreparedCdxml) -> bool {
    let ids = &prepared.molecule.ids;
    let changed: std::collections::HashSet<_> = prepared
        .molecule
        .state
        .graph
        .bonds
        .iter()
        .filter(|b| b.order == 5)
        .filter_map(|b| ids.get(b.a).zip(ids.get(b.b)))
        .map(|(&a, &b)| (a.min(b), a.max(b)))
        .collect();
    prepared.bonds.iter().any(|b| {
        b.order == 1
            && !matches!(b.display.as_str(), "plain" | "dashed")
            && changed.contains(&(b.a.min(b.b), b.a.max(b.b)))
    })
}

fn finish_reaction(drawing: reaction::Drawing) -> Result<Prepared, Error> {
    let labels = drawing.labels()?;
    let (document, warnings) = drawing.finish_with_notices(labels)?;
    let molecule = molecular::prepare(&document)?;
    Ok(Prepared {
        molecule,
        document,
        warnings,
        file_xyz: false,
    })
}

fn molecule(state: State) -> Result<molecular::Molecule, Error> {
    let count = state.graph.atoms.len();
    let last = u64::try_from(count).map_err(|_| Error::AtomIds)?;
    Ok(molecular::Molecule {
        rdkit_version: chemistry::RDKIT_VERSION,
        ids: (1..=last).collect(),
        positions: vec![Point3::default(); count],
        state,
    })
}

fn coordinates(state: &State, properties: &[Vec<(Vec<u8>, Vec<u8>)>]) -> Result<Layout, Error> {
    let mut layout = super::coordgen::on_import(state, |placed| {
        let ranks = if properties.is_empty() {
            vec![depict::ranks::AtomProperties::default(); state.graph.atoms.len()]
        } else {
            properties
                .iter()
                .map(|pairs| depict::ranks::AtomProperties::from_pairs(pairs))
                .collect()
        };
        let conformer = depict::compute_with_rank_properties(
            state,
            &ranks,
            None,
            depict::Options {
                // Native public Compute2DCoords defaults. Cleanup explicitly opts in
                // to templates, while original import calls supply no such option.
                use_ring_templates: false,
                // RDKit 2026.09.1 runs path angle expansion; the #632 extra trial is ReShiki's.
                path_angle_expansion_extra_trials: molecular::refine(),
                preserve_spiro_rings: molecular::refine(),
                ..depict::Options::default()
            },
        )?;
        let positions = template_retry::improve(state, &ranks, conformer.positions, 1.5, placed);
        Ok(chain_layout::improve(state, &ranks, positions))
    })?;
    let row = if molecular::refine() {
        chemistry::layout_refinement::straighten(state, &mut layout.positions, None);
        // Six-membered rings set their own orientation after straightening.
        chemistry::layout_refinement::upright_rings(state, &mut layout.positions);
        // Input wedge flags are read against these coordinates, so a reflection
        // would invert them (#1037). Rotation and translation keep their meaning.
        if !state
            .directions
            .iter()
            .any(|d| matches!(d, Direction::Wedge | Direction::Hash))
        {
            chemistry::layout_refinement::conventional_orientation(state, &mut layout.positions);
        }
        super::coordination_layout::refine(state, &mut layout.positions, &Default::default(), None);
        layout_refinement::arrange_components(state, &mut layout.positions)
    } else {
        ComponentRow::default()
    };
    Ok(Layout {
        positions: layout.positions,
        warnings: layout.warnings,
        row,
    })
}

fn layout(
    molecule: &mut molecular::Molecule,
    properties: &[Vec<(Vec<u8>, Vec<u8>)>],
) -> Result<(Vec<String>, ComponentRow), Error> {
    molecular::validate_molecule(molecule)?;
    let layout = coordinates(&molecule.state, properties)?;
    molecule.set_conformer(chemistry::stereo::wedging::Conformer {
        positions: layout.positions,
        is_3d: false,
    });
    Ok((layout.warnings, layout.row))
}

fn finish_molecule(
    mut molecule: molecular::Molecule,
    labels: &[Option<String>],
    options: molecular::DrawingOptions,
    row: &ComponentRow,
) -> Result<Prepared, Error> {
    let drawing = molecular::for_generated(&molecule, labels, options)?;
    let labels = drawing.labels()?;
    let cip_warning = labels.warning;
    let mut document = drawing.finish(labels)?;
    layout_refinement::space_component_labels(row, &mut molecule, &mut document);
    document.validate().map_err(Error::Document)?;
    let mut warnings = Vec::new();
    let expected = axes(&molecule)?;
    let mut readback = None;
    if !expected.is_empty() {
        let mut visible = document.clone();
        // Stored source windings must not conceal centres the wedges lost.
        for atom in &mut visible.atoms {
            if atom
                .stereo
                .as_ref()
                .and_then(|s| s.coordination())
                .is_none()
            {
                atom.stereo = None;
            }
        }
        // Named dummy atoms can prevent preparation; keep their import path.
        if let Ok(mut read) = molecular::prepare(&visible) {
            let source_centres = centres(&molecule);
            // A failed repair retains the reference wedges, which can reverse
            // an axis. Remove only its own carriers, not a neighbour's wedge.
            let mut changed = false;
            loop {
                let unwanted: Vec<_> = axes(&read)?
                    .into_iter()
                    .filter(|axis| !expected.contains(axis))
                    .flat_map(|(a, b, _)| [a, b])
                    .collect();
                let mut cleared = false;
                for bond in &mut visible.bonds {
                    if !bond.projection
                        && bond.order == 1
                        && unwanted.contains(&bond.a)
                        && matches!(
                            bond.display.as_str(),
                            "wedge" | "hollow_wedge" | "bold" | "hash" | "hashed"
                        )
                    {
                        bond.display = "plain".into();
                        cleared = true;
                    }
                }
                if !cleared {
                    break;
                }
                changed = true;
                read = molecular::prepare(&visible)?;
            }
            let actual = axes(&read)?;
            for (a, b, stereo) in expected {
                if !actual.contains(&(a, b, stereo)) {
                    let a = chemistry::stereo_lint::atom_name(&visible, a);
                    let b = chemistry::stereo_lint::atom_name(&visible, b);
                    warnings.push(format!(
                        "The wedges in this layout cannot show the atropisomer axis {a}–{b}; ReShiki drew the structure without that axis"
                    ));
                }
            }
            let read_centres = centres(&read);
            for &id in &source_centres {
                if !read_centres.contains(&id) {
                    let atom = chemistry::stereo_lint::atom_name(&visible, id);
                    warnings.push(format!(
                        "The wedges in this layout cannot show the stereocentre {atom}; ReShiki drew the structure without it"
                    ));
                }
            }
            // Labels and the first analysis must describe the same wedges as
            // later preparation/export. Preserve the finished drawing's paint.
            if changed || !warnings.is_empty() || read_centres != source_centres {
                let drawing = molecular::for_drawing(&read, &visible)?;
                let labels = drawing.labels()?;
                if let Some(warning) = labels.warning.filter(|w| Some(*w) != cip_warning) {
                    warnings.push(warning.into());
                }
                document = drawing.finish_preserving(labels, &visible)?;
                readback = Some(read);
            }
        }
    }
    warnings.extend(cip_warning.map(str::to_owned));
    warnings.extend(chemistry::drop_added_axis_wedges(&mut document, &molecule));
    if molecule
        .state
        .metadata
        .groups
        .iter()
        .any(|group| !group.bonds.is_empty())
    {
        warnings.push(chemistry::STEREO_GROUP_BONDS_NOTICE.into());
    }
    if let Some(read) = readback {
        molecule = read;
    }
    Ok(Prepared {
        molecule,
        document,
        warnings,
        file_xyz: false,
    })
}

/// Tetrahedral centres the molecule specifies, by stable atom IDs. Wedges
/// either show a generated centre's configuration or leave it unspecified.
fn centres(molecule: &molecular::Molecule) -> std::collections::BTreeSet<u64> {
    molecule
        .ids
        .iter()
        .zip(&molecule.state.metadata.atoms)
        .filter(|(_, atom)| matches!(atom.chiral_tag, 1 | 2))
        .map(|(&id, _)| id)
        .collect()
}

/// Atropisomer axes by stable atom IDs.
fn axes(molecule: &molecular::Molecule) -> Result<Vec<(u64, u64, u8)>, Error> {
    let id = |atom: usize| {
        molecule
            .ids
            .get(atom)
            .copied()
            .ok_or_else(|| Error::Document("Missing atom ID".into()))
    };
    let mut axes = Vec::new();
    for (bond, meta) in molecule
        .state
        .graph
        .bonds
        .iter()
        .zip(&molecule.state.metadata.bonds)
    {
        if matches!(meta.stereo, 6 | 7) {
            let (a, b) = (id(bond.a)?, id(bond.b)?);
            axes.push((a.min(b), a.max(b), meta.stereo));
        }
    }
    axes.sort_unstable();
    Ok(axes)
}

fn prepare_inchi(
    imported: crate::chemistry::inchi::kernel::Imported,
    options: molecular::DrawingOptions,
) -> Result<Prepared, Error> {
    let state = imported.state.ok_or(Error::Parse)?;
    if imported.unspecified_bonds.iter().any(|&value| value) {
        return Err(Error::BondType);
    }
    let mut molecule = molecule(state)?;
    let mut warnings = imported.diagnostics;
    let (layout_warnings, row) = layout(&mut molecule, &[])?;
    warnings.extend(layout_warnings);
    let labels = vec![None; molecule.ids.len()];
    let mut prepared = finish_molecule(molecule, &labels, options, &row)?;
    prepared.warnings.extend(warnings);
    Ok(prepared)
}
