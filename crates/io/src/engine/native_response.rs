//! Complete immutable, already prepared Analyze and molecular export requests.
//!
//! No worker, Python environment or chemistry cache is created here. The caller
//! supplies the pinned standalone InChI helper and prepares both molecular and
//! drawing states from the same request snapshot. All chemical work and drawing
//! serialization run on blocking tasks; only the bounded helper exchange is async.
use super::{
    Analysis, DrawnProperties, PropertyAnalysis, Request, Response,
    export_notices::{self, Route},
};
use crate::{
    chemistry::{
        self, document as molecular,
        inchi::{generator, groups as inchi_groups, helper, input, kernel, key},
        molfile, rings, smiles,
    },
    document::Document,
    exchange,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{path::PathBuf, sync::Arc, time::Duration};

#[derive(Clone, Debug)]
pub struct Config {
    pub helper: PathBuf,
    pub limits: generator::Limits,
    /// Library embeddings may execute the Rust kernel without an application
    /// process. Helper time and heap limits apply only to the isolated mode.
    pub in_process: bool,
}
impl Config {
    pub fn new(helper: PathBuf) -> Self {
        Self {
            helper,
            limits: generator::Limits {
                timeout: Duration::from_secs(30),
                heap_bytes: generator::DEFAULT_HEAP_BYTES,
            },
            in_process: false,
        }
    }

    /// Explicit opt-in for headless library embeddings. Desktop callers keep
    /// the isolated helper by default, including in shared workspace builds.
    pub fn in_process() -> Self {
        Self {
            in_process: true,
            ..Self::new(PathBuf::new())
        }
    }

    pub(crate) async fn read(&self, text: &str) -> Result<kernel::Imported, generator::Error> {
        if self.in_process {
            let text = text.to_owned();
            crate::task::spawn_blocking(move || generator::read_in_process(&text))
                .await
                .map_err(|error| generator::Error::Rejected(error.to_string()))?
        } else {
            generator::read_with_limits(&self.helper, text, self.limits).await
        }
    }
}

/// Both states must have been prepared from the supplied request document.
/// The chemical state supplies analysis/identifiers; the drawing state supplies
/// display labels and appearance. Neither is changed by response construction.
#[derive(Debug)]
pub struct Prepared {
    pub molecule: molecular::Molecule,
    pub drawing: molecular::Drawing,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Unsupported protocol version")]
    Protocol,
    #[error("Unknown chemistry operation")]
    Operation,
    #[error("'document'")]
    MissingDocument,
    #[error("Missing prepared molecule and drawing")]
    MissingPrepared,
    #[error("Prepared molecule and drawing identities do not match the request")]
    Identity,
    #[error("Draw or import a molecule first")]
    Empty,
    #[error("Unsupported export format")]
    Export,
    #[error("'format'")]
    MissingFormat,
    #[error(
        "This export cannot preserve the hydrogen, partial, dative or quadruple bonds in this drawing; use native or CDXML"
    )]
    Exotic,
    #[error(transparent)]
    Drawing(#[from] molecular::Error),
    #[error(transparent)]
    Smiles(#[from] smiles::write::Error),
    #[error(transparent)]
    InchiInput(#[from] input::Error),
    #[error(transparent)]
    Helper(#[from] generator::Error),
    #[error(transparent)]
    Discovery(#[from] helper::Error),
    #[error("Invalid molecular InChI: {0}")]
    Key(#[from] key::Error),
    #[error(transparent)]
    Rings(#[from] rings::RingError),
    #[error(transparent)]
    Molfile(#[from] molfile::Error),
    #[error(transparent)]
    DrawingExport(#[from] exchange::drawing::Error),
    #[error("{0}")]
    Chemistry(String),
    #[error("Invalid chemistry response: {0}")]
    Response(#[from] serde_json::Error),
    #[error("Native response task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

struct Draft {
    document: Document,
    smiles: String,
    inchi: Option<kernel::Molecule>,
    figure_only: bool,
    warnings: Vec<String>,
}

pub(crate) const COORDINATION_INCHI_NOTICE: &str = "InChI and InChIKey cannot preserve coordination stereochemistry. Use stereochemical SMILES or native ReShiki.";
pub(crate) const ALLENE_INCHI_NOTICE: &str = "Allene InChI and InChIKey require an ordinary 2D depiction; use stereochemical SMILES or MOL export";
pub const SMILES_AXIAL_NOTICE: &str =
    "SMILES has no notation for atropisomer axes; the axial configuration was dropped.";

fn has_coordination_stereo(molecule: &molecular::Molecule) -> bool {
    molecule
        .state
        .metadata
        .atoms
        .iter()
        .any(|atom| matches!(atom.chiral_tag, 6..=8))
}

fn has_allene_stereo(molecule: &molecular::Molecule) -> bool {
    molecule
        .state
        .metadata
        .atoms
        .iter()
        .any(|atom| atom.chiral_tag == 5)
}

fn allene_inchi_unavailable(molecule: &molecular::Molecule, projected: bool) -> bool {
    has_allene_stereo(molecule)
        && (projected || molecule.positions.iter().any(|position| position.z != 0.))
}

pub(super) fn identifier_notices(molecule: &molecular::Molecule, projected: bool) -> Vec<String> {
    if has_coordination_stereo(molecule) {
        vec![COORDINATION_INCHI_NOTICE.into()]
    } else if allene_inchi_unavailable(molecule, projected) {
        vec![ALLENE_INCHI_NOTICE.into()]
    } else {
        Vec::new()
    }
}

/// A retained distance graph cannot acquire molecular meaning through an
/// alternate export route or a caller-supplied prepared molecule.
fn distance_route(request: &Request) -> bool {
    matches!(request.operation.as_str(), "analyze" | "export")
        && request
            .document
            .as_ref()
            .is_some_and(|doc| crate::models3d::crystal::touches(doc, &[]))
}

fn distance_response(request: &Request) -> Result<Response, Error> {
    if request.protocol != crate::engine::PROTOCOL {
        return Err(Error::Protocol);
    }
    let document = request.document.as_ref().ok_or(Error::MissingDocument)?;
    document.validate().map_err(Error::Chemistry)?;
    let (output, warnings) = match request.operation.as_str() {
        "analyze" if crate::models3d::crystal::touches(document, &[]) => (
            None,
            vec![crate::models3d::crystal::analysis_notice(document).into()],
        ),
        "analyze" => (None, vec![crate::attachments::ANALYSIS_NOTICE.into()]),
        "export" => {
            let format = request.format.as_deref().ok_or(Error::MissingFormat)?;
            match format {
                "cdxml" | "cdx" => (
                    Some(encode_drawing(document, request, true)?),
                    export_notices::notices(document, format, Route::DistanceDrawing),
                ),
                "mol" | "smiles" | "inchi" => return Err(molecular::Error::DistanceBonds.into()),
                _ => return Err(Error::Export),
            }
        }
        _ => return Err(Error::Operation),
    };
    Ok(Response {
        document: Some(document.clone()),
        analysis: None,
        output,
        engine_version: chemistry::RDKIT_VERSION.into(),
        warnings,
    })
}

/// Valid multi-center/variable attachments have no ordinary molecular
/// identity, so checking them reports the analysis limit, not an error.
fn attachment_analysis_route(request: &Request) -> bool {
    request.operation == "analyze"
        && request
            .document
            .as_ref()
            .is_some_and(crate::attachments::present)
}

/// Build an atomic response without changing either snapshot. `prepared` may
/// be absent for an atom-empty CDXML/CDX export or a distance-derived drawing.
/// Empty abbreviation results
/// still require preparation and receive the native empty-molecule analysis.
///
/// Dropping this future kills an active isolated helper. In-process work may
/// finish after cancellation and has no helper time or heap limit; it cannot
/// publish a response or mutate the caller's drawing after cancellation.
pub async fn build(
    request: Arc<Request>,
    prepared: Option<Arc<Prepared>>,
    config: Config,
) -> Result<Response, Error> {
    build_with_config(request, prepared, Some(config)).await
}

/// Analyze an original prepared molecule without constructing another drawing
/// or narrowing its conformer coordinates. Imports may call this after their
/// own drawing finish. `None` discovers the installed helper only if needed.
/// Empty molecules receive an empty analysis; an import's `analysis: None`
/// policy belongs to its caller. All chemistry remains on blocking tasks.
/// `projected` withholds XY from InChI when the drawing's coordinates must not
/// define stereo (see `molfile::has_projected_coordinates`).
pub async fn analyze_prepared(
    molecule: Arc<molecular::Molecule>,
    projected: bool,
    config: Option<Config>,
) -> Result<Analysis, Error> {
    let source = Arc::clone(&molecule);
    let (smiles, input) = crate::task::spawn_blocking(move || {
        molecular::validate_molecule(&source)?;
        prepare_identifiers(&source, projected)
    })
    .await??;
    let inchi = generate_inchi(input.as_ref(), config).await?;
    crate::task::spawn_blocking(move || complete_analysis(&molecule, smiles, inchi)).await?
}

/// Default-engine route. Preparation matches the retained bridge: only empty
/// non-abbreviation requests omit preparation. Discovery remains lazy so a
/// figure, exotic bond analysis or native early-empty result needs no helper.
pub(crate) async fn execute(request: Request) -> Result<Response, Error> {
    execute_with_config(request, None).await
}

fn permits_drawn_properties(error: &Error) -> bool {
    match error {
        // Only the sanitizer's strict graph.valences() step qualifies.
        Error::Drawing(molecular::Error::Sanitization(e)) => {
            e.stage == chemistry::sanitize::Stage::Properties
        }
        // Descriptor evaluation reports calculation limits as strings.
        // Invalid rules, topology and other chemistry errors must propagate.
        Error::Chemistry(message) => matches!(
            message.as_str(),
            "Descriptor work limit exceeded"
                | "Descriptor hydrogen expansion exceeds 500,000 atoms"
        ),
        _ => false,
    }
}

/// Count graph H atoms and explicitly attached H once each. Neither cached
/// drawing labels nor a provisional valence can supply an implicit count.
fn drawn_composition(
    document: &Document,
    uncapped_h: &[(usize, u32)],
) -> Result<chemistry::Properties, String> {
    crate::ms_scissors::validate_mass_elements(document)?;
    let graph = molecular::drawing_graph(document).map_err(|error| error.to_string())?;
    let mut facts = graph
        .atoms
        .iter()
        .map(|atom| chemistry::AtomFacts {
            atomic_number: atom.atomic_number,
            isotope: atom.isotope,
            charge: atom.charge,
            hydrogens: atom.explicit_hydrogens,
            radical_electrons: atom.radical_electrons,
        })
        .collect::<Vec<_>>();
    for &(index, count) in uncapped_h {
        let atom = facts.get_mut(index).ok_or("Missing atom at a cut bond")?;
        atom.hydrogens = u8::try_from(count).map_err(|_| "Invalid explicit hydrogen count")?;
    }
    chemistry::properties(&facts)
}

/// Composition for the inspector's immediate summary. Crystal and attachment
/// drawings continue to use their dedicated composition paths.
/// The flag indicates that the result counts only atoms explicitly drawn.
pub fn property_composition(
    fragment: &crate::editing::AnalysisFragment,
) -> Result<(chemistry::Properties, bool), String> {
    match molecular::prepare(&fragment.document).map_err(Error::from) {
        Ok(molecule) => Ok((
            chemistry::properties(&molecule.state.graph.atom_facts()?)?,
            false,
        )),
        Err(error) if permits_drawn_properties(&error) => Ok((
            drawn_composition(&fragment.document, &fragment.uncapped_h)?,
            true,
        )),
        Err(error) => Err(error.to_string()),
    }
}

pub(super) async fn analyze_properties(
    fragment: crate::editing::AnalysisFragment,
    config: Option<Config>,
) -> Result<PropertyAnalysis, String> {
    let crate::editing::AnalysisFragment {
        document,
        uncapped_h,
    } = fragment;
    let request = Arc::new(Request::molecule("analyze", document));
    let reason = match execute_molecular(Arc::clone(&request), config).await {
        Ok(response) => {
            return response
                .analysis
                .map(PropertyAnalysis::Complete)
                .ok_or_else(|| {
                    response
                        .warnings
                        .into_iter()
                        .next()
                        .unwrap_or_else(|| "No molecular properties were returned.".into())
                });
        }
        Err(error) if permits_drawn_properties(&error) => error.to_string(),
        Err(error) => return Err(error.to_string()),
    };
    let composition = crate::task::spawn_blocking(move || {
        drawn_composition(
            request
                .document
                .as_ref()
                .ok_or("Missing property drawing")?,
            &uncapped_h,
        )
    })
    .await
    .map_err(|error| error.to_string())??;
    Ok(PropertyAnalysis::Drawn(DrawnProperties {
        formula: composition.formula,
        display_formula: composition.display_formula,
        mass: composition.mass,
        exact_mass: composition.exact_mass,
        reason,
    }))
}

pub(crate) async fn execute_with_config(
    mut request: Request,
    config: Option<Config>,
) -> Result<Response, Error> {
    // Illustration molecules are pictures: molecular text formats leave them
    // out. Callers filter whole-drawing analysis; an explicit selection stays.
    if request.operation == "export"
        && matches!(request.format.as_deref(), Some("mol" | "smiles" | "inchi"))
        && let Some(document) = &mut request.document
        && crate::purpose::used(document)
    {
        *document =
            crate::purpose::only(document, crate::purpose::Purpose::is_chemical).into_owned();
    }
    execute_molecular(Arc::new(request), config).await
}

async fn execute_molecular(
    request: Arc<Request>,
    config: Option<Config>,
) -> Result<Response, Error> {
    if distance_route(&request) || attachment_analysis_route(&request) {
        // This precedes the attachment-only MOL route, which otherwise does
        // not need ordinary molecular preparation. Validation stays first
        // inside the blocking route, including the document's format version.
        return crate::task::spawn_blocking(move || distance_response(&request)).await?;
    }
    if request.protocol == crate::engine::PROTOCOL
        && request.operation == "export"
        && matches!(request.format.as_deref(), Some("cdxml" | "cdx" | "mol"))
        && request
            .document
            .as_ref()
            .is_some_and(crate::attachments::present)
    {
        return crate::task::spawn_blocking(move || {
            let document = request.document.as_ref().ok_or(Error::MissingDocument)?;
            let (output, stereo_fallback) = if request.format.as_deref() == Some("mol") {
                molfile::write_document_with_fallback(document)?
            } else {
                (encode_drawing(document, &request, true)?, false)
            };
            let mut warnings = export_notices::notices(
                document,
                request.format.as_deref().ok_or(Error::MissingFormat)?,
                Route::AttachmentEarlyExport,
            );
            if stereo_fallback {
                warnings.push(molfile::STEREO_FALLBACK_NOTICE.into());
            }
            Ok(Response {
                document: Some(document.clone()),
                analysis: None,
                output: Some(output),
                engine_version: chemistry::RDKIT_VERSION.into(),
                warnings,
            })
        })
        .await?;
    }
    let mol = request.format.as_deref() == Some("mol");
    if request.protocol == crate::engine::PROTOCOL
        && request.operation == "export"
        && matches!(request.format.as_deref(), Some("cdxml" | "cdx" | "mol"))
        && request.document.as_ref().is_some_and(|doc| {
            if mol {
                !doc.generic.links.is_empty()
                    && doc.generic.repeats.is_empty()
                    && doc.generic.alternatives.is_empty()
            } else {
                crate::generic::present(doc)
            }
        })
    {
        // Generic choices are validated drawing data, not a concrete molecule.
        // Keep their source geometry and definitions without preparing an
        // identity that would require choosing atoms or expanding repeats.
        return crate::task::spawn_blocking(move || {
            let document = request.document.as_ref().ok_or(Error::MissingDocument)?;
            let (output, stereo_fallback) = if mol {
                molfile::write_document_with_fallback(document)?
            } else {
                document.validate().map_err(Error::Chemistry)?;
                (encode_drawing(document, &request, true)?, false)
            };
            let mut warnings = vec![crate::generic::NOTICE.into()];
            warnings.extend(export_notices::notices(
                document,
                request.format.as_deref().ok_or(Error::MissingFormat)?,
                Route::Prepared {
                    source: document,
                    figure_only: false,
                },
            ));
            if stereo_fallback {
                warnings.push(molfile::STEREO_FALLBACK_NOTICE.into());
            }
            Ok(Response {
                document: Some(document.clone()),
                analysis: None,
                output: Some(output),
                engine_version: chemistry::RDKIT_VERSION.into(),
                warnings,
            })
        })
        .await?;
    }
    let source = Arc::clone(&request);
    let prepared = crate::task::spawn_blocking(move || {
        let Some(document) = source.document.as_ref().filter(|document| {
            !document.atoms.is_empty() || source.operation == "finish_abbreviation"
        }) else {
            return Ok::<_, Error>(None);
        };
        let molecule = match molecular::prepare(document) {
            Ok(molecule) => molecule,
            Err(molecular::Error::Sanitization(_))
                if source.protocol == crate::engine::PROTOCOL
                    && source.operation == "export"
                    && matches!(source.format.as_deref(), Some("cdxml" | "cdx")) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let drawing = if preserves_projection(&source) {
            molecule.projected_drawing(document)?
        } else {
            molecular::for_drawing(&molecule, document)?
        };
        Ok(Some(Arc::new(Prepared { molecule, drawing })))
    })
    .await??;
    if prepared.is_none()
        && request
            .document
            .as_ref()
            .is_some_and(|d| !d.atoms.is_empty())
        && request.operation == "export"
        && matches!(request.format.as_deref(), Some("cdxml" | "cdx"))
    {
        return crate::task::spawn_blocking(move || {
            let document = request.document.as_ref().ok_or(Error::MissingDocument)?;
            let output = encode_drawing(document, &request, true)?;
            Ok(Response {
                document: Some(document.clone()),
                analysis: None,
                output: Some(output),
                engine_version: chemistry::RDKIT_VERSION.into(),
                warnings: export_notices::notices(
                    document,
                    request.format.as_deref().ok_or(Error::MissingFormat)?,
                    Route::UnpreparedFallback,
                ),
            })
        })
        .await?;
    }
    build_with_config(request, prepared, config).await
}

async fn build_with_config(
    request: Arc<Request>,
    prepared: Option<Arc<Prepared>>,
    config: Option<Config>,
) -> Result<Response, Error> {
    if distance_route(&request) || attachment_analysis_route(&request) {
        return crate::task::spawn_blocking(move || distance_response(&request)).await?;
    }
    let source = Arc::clone(&request);
    let state = prepared.clone();
    let draft = crate::task::spawn_blocking(move || begin(&source, state.as_deref())).await??;
    let inchi = generate_inchi(draft.inchi.as_ref(), config).await?;
    crate::task::spawn_blocking(move || finish(&request, prepared.as_deref(), draft, inchi)).await?
}

async fn generate_inchi(
    input: Option<&kernel::Molecule>,
    config: Option<Config>,
) -> Result<String, Error> {
    if let Some(input) = input {
        let config = match config {
            Some(config) => config,
            None => Config::new(crate::task::spawn_blocking(helper::discover).await??),
        };
        // Native warning/error statuses are not transport failures. Like the
        // original MolToInchi wrapper, retain the returned identifier (possibly
        // empty); neither native log nor message becomes an application warning.
        if config.in_process {
            let input = input.clone();
            return Ok(crate::task::spawn_blocking(move || {
                generator::generate_in_process(&input).map(|output| output.inchi)
            })
            .await??);
        }
        Ok(
            generator::generate_with_limits(&config.helper, input, config.limits)
                .await?
                .inchi,
        )
    } else {
        Ok(String::new())
    }
}

fn begin(request: &Request, prepared: Option<&Prepared>) -> Result<Draft, Error> {
    if request.protocol != crate::engine::PROTOCOL {
        return Err(Error::Protocol);
    }
    if !matches!(
        request.operation.as_str(),
        "analyze" | "finish_abbreviation" | "export"
    ) {
        return Err(Error::Operation);
    }
    let document = request.document.as_ref().ok_or(Error::MissingDocument)?;
    if document.atoms.is_empty() && request.operation != "finish_abbreviation" {
        if request.operation == "export"
            && matches!(request.format.as_deref(), Some("cdxml" | "cdx"))
        {
            return Ok(Draft {
                document: document.clone(),
                smiles: String::new(),
                inchi: None,
                figure_only: true,
                warnings: Vec::new(),
            });
        }
        return Err(Error::Empty);
    }
    let prepared = prepared.ok_or(Error::MissingPrepared)?;
    molecular::validate_molecule(&prepared.molecule)?;
    molecular::validate_molecule(prepared.drawing.molecule())?;
    if prepared.molecule.ids != prepared.drawing.molecule().ids
        || !prepared
            .molecule
            .ids
            .iter()
            .copied()
            .eq(document.atoms.iter().map(|a| a.id))
        || prepared.molecule.state.graph.bonds.len() != document.bonds.len()
    {
        return Err(Error::Identity);
    }
    let projected = molfile::has_projected_coordinates(document);
    if request.operation == "export"
        && request.format.as_deref() == Some("inchi")
        && let Some(notice) = identifier_notices(&prepared.molecule, projected)
            .into_iter()
            .next()
    {
        return Err(Error::Chemistry(notice));
    }
    // The original to_document pass precedes Analyze. Full CIP operates on
    // the detached drawing, never on the molecule used for identifiers.
    let labels = prepared.drawing.labels()?;
    let mut warnings = identifier_notices(&prepared.molecule, projected);
    warnings.extend(labels.warning.map(str::to_owned));
    let document = if preserves_projection(request) {
        prepared
            .drawing
            .clone()
            .finish_preserving(labels, document)?
    } else {
        prepared.drawing.clone().finish(labels)?
    };
    let (smiles, inchi) = prepare_identifiers(&prepared.molecule, projected)?;
    Ok(Draft {
        document,
        smiles,
        inchi,
        figure_only: false,
        warnings,
    })
}

fn preserves_projection(request: &Request) -> bool {
    matches!(request.operation.as_str(), "analyze" | "export")
        && request
            .document
            .as_ref()
            .is_some_and(molfile::has_projected_coordinates)
}

fn prepare_identifiers(
    molecule: &molecular::Molecule,
    projected: bool,
) -> Result<(String, Option<kernel::Molecule>), Error> {
    let bonds = &molecule.state.graph.bonds;
    let identifiers = !bonds.iter().any(|b| matches!(b.order, 0 | 7));
    let smiles = if identifiers {
        let output = smiles::write::write(&molecule.state, Default::default())?;
        let groups = smiles::write::cx_groups(&molecule.state.metadata, &output.atom_order)?;
        output.text + &groups
    } else {
        String::new()
    };
    // Allene parity is passed through real planar coordinates and terminal
    // wedges. Projected drawings cannot use that route without inventing XY.
    let inchi = if identifiers
        && inchi_groups::for_state(&molecule.state).is_ok()
        && !bonds.iter().any(|b| matches!(b.order, 5 | 6))
        && !has_coordination_stereo(molecule)
        && !allene_inchi_unavailable(molecule, projected)
    {
        // A flattened view must not invent stereochemistry from its XY. The
        // prepared state already owns the tetrahedral and double-bond tags.
        let positions = (!projected).then_some(molecule.positions.as_slice());
        match kernel::Molecule::prepare(&molecule.state, positions) {
            Ok(input) => Some(input),
            // The pinned adapter returns an empty identifier before calling the
            // kernel when its one-sided adjacency exceeds native storage.
            Err(input::Error::NativeEmpty(_)) => None,
            Err(error) => return Err(error.into()),
        }
    } else {
        None
    };
    Ok((smiles, inchi))
}

fn complete_analysis(
    molecule: &molecular::Molecule,
    smiles: String,
    inchi: String,
) -> Result<Analysis, Error> {
    let graph = &molecule.state.graph;
    let inchikey = if inchi.is_empty() {
        String::new()
    } else {
        key::from_inchi(&inchi)?
    };
    let ring_atoms = rings::perceive(graph, rings::Options::default())?.atoms;
    let descriptors =
        chemistry::descriptors::calculate(graph, &ring_atoms).map_err(Error::Chemistry)?;
    let properties = chemistry::properties(&graph.atom_facts().map_err(Error::Chemistry)?)
        .map_err(Error::Chemistry)?;
    Ok(Analysis {
        smiles_notice: (!smiles.is_empty()
            && molecule
                .state
                .metadata
                .bonds
                .iter()
                .any(|bond| matches!(bond.stereo, 6 | 7)))
        .then(|| SMILES_AXIAL_NOTICE.into()),
        smiles,
        formula: properties.formula,
        display_formula: properties.display_formula,
        mass_percent: properties.mass_percent,
        mass: properties.mass,
        exact_mass: properties.exact_mass,
        logp: descriptors.logp,
        tpsa: descriptors.tpsa,
        donors: descriptors.donors,
        acceptors: descriptors.acceptors,
        rings: u32::try_from(ring_atoms.len())
            .map_err(|_| Error::Chemistry("Ring count exceeds supported range".into()))?,
        unpaired_electrons: properties.unpaired_electrons,
        inchi,
        inchikey,
    })
}

fn finish(
    request: &Request,
    prepared: Option<&Prepared>,
    draft: Draft,
    inchi: String,
) -> Result<Response, Error> {
    let analysis = if draft.figure_only {
        None
    } else {
        Some(complete_analysis(
            &prepared.ok_or(Error::MissingPrepared)?.molecule,
            draft.smiles,
            inchi,
        )?)
    };
    let mut response = Response {
        document: Some(draft.document),
        analysis,
        output: None,
        engine_version: chemistry::RDKIT_VERSION.into(),
        warnings: draft.warnings,
    };
    if request.operation == "export" {
        let format = request.format.as_deref().ok_or(Error::MissingFormat)?;
        let document = response.document.as_mut().ok_or(Error::MissingDocument)?;
        // The rebuilt drawing restores CIP labels only; editable exports also
        // write the optional steroid indicator text.
        if matches!(format, "cdxml" | "cdx") && document.atom_labels.steroid_alpha_beta {
            crate::atom_labels::refresh::refresh_optional_stereo(document);
        }
        response.warnings.extend(export_notices::notices(
            document,
            format,
            Route::Prepared {
                source: request.document.as_ref().ok_or(Error::MissingDocument)?,
                figure_only: draft.figure_only,
            },
        ));
        if document.bonds.iter().any(|bond| match format {
            "mol" => matches!(bond.order, 0 | 6 | 7),
            "smiles" => matches!(bond.order, 0 | 7),
            "inchi" => matches!(bond.order, 0 | 5 | 6 | 7),
            _ => false,
        }) {
            return Err(Error::Exotic);
        }
        response.output = Some(match format {
            "smiles" => {
                let analysis = response.analysis.as_ref().ok_or(Error::Empty)?;
                response.warnings.extend(analysis.smiles_notice.clone());
                analysis.smiles.clone()
            }
            "inchi" => {
                let inchi = &response.analysis.as_ref().ok_or(Error::Empty)?.inchi;
                if inchi.is_empty() {
                    let state = &prepared.ok_or(Error::MissingPrepared)?.molecule.state;
                    match inchi_groups::for_state(state) {
                        Err(reason) => return Err(Error::Chemistry(reason.into())),
                        Ok(Some(_)) => return Err(Error::Chemistry(inchi_groups::LOST.into())),
                        Ok(None) => {}
                    }
                }
                inchi.clone()
            }
            "mol" => {
                let molecule = &prepared.ok_or(Error::MissingPrepared)?.molecule;
                let (output, stereo_fallback) = molfile::write_drawing_absolute(
                    molecule,
                    request.document.as_ref().ok_or(Error::MissingDocument)?,
                    Default::default(),
                )?;
                if stereo_fallback {
                    response
                        .warnings
                        .push(molfile::STEREO_FALLBACK_NOTICE.into());
                }
                output
            }
            "cdxml" | "cdx" => encode_drawing(document, request, false)?,
            _ => return Err(Error::Export),
        });
    }
    // Match the real engine boundary: JSON values carry f64, then Response
    // decodes Document f32. Direct JSON-to-f32 decimal parsing is not equivalent.
    let response: Response = serde_json::from_value(serde_json::to_value(response)?)?;
    if let Some(document) = &response.document {
        document.validate().map_err(Error::Chemistry)?;
    }
    Ok(response)
}

fn encode_drawing(
    document: &Document,
    request: &Request,
    preserving: bool,
) -> Result<String, Error> {
    let xml = if preserving {
        exchange::drawing::write_preserving(document, request.into())?
    } else {
        exchange::drawing::write(document, request.into())?
    };
    if request.format.as_deref() == Some("cdx") {
        Ok(STANDARD.encode(exchange::to_cdx(&xml).map_err(Error::Chemistry)?))
    } else {
        Ok(xml)
    }
}

#[cfg(test)]
mod axial_tests;
#[cfg(test)]
mod distance_tests;
#[cfg(test)]
mod property_tests;
#[cfg(test)]
mod stereo_group_tests;
#[cfg(test)]
mod tests;
