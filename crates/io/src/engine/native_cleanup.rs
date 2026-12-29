//! Atomic cleanup using the detached Rust layout and drawing pipeline.
//!
//! Each component is laid out and checked before the next component starts.
//! The original-precision final molecule is analyzed independently from its f32
//! drawing; selected-scope chemistry warnings never hide helper failures.
use super::{
    Request, Response,
    native_import::{chain_layout, template_retry},
    native_response,
};
use crate::chemistry::{self, cleanup, depict};
use crate::cleanup::Layout;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Unsupported protocol version")]
    Protocol,
    #[error("Unknown chemistry operation")]
    Operation,
    #[error("'document'")]
    MissingDocument,
    #[error("Draw or import a molecule first")]
    Empty,
    #[error("{0}")]
    Document(String),
    #[error("CoordGen could not lay out this molecule. Try Native or Automatic.")]
    CoordGen,
    #[error(
        "CoordGen supports up to {} atoms per molecule. Try Native or Automatic.",
        super::coordgen::MAX_ATOMS
    )]
    CoordGenLimit,
    #[error("Cleanup optional analysis lost its typed chemistry failure")]
    AnalysisPolicy,
    #[error("{}", .0.diagnostic())]
    Cleanup(#[from] cleanup::Error),
    #[error(transparent)]
    Layout(#[from] depict::Error),
    #[error(transparent)]
    Analysis(#[from] native_response::Error),
    #[error("Invalid cleanup response: {0}")]
    Response(#[from] serde_json::Error),
    #[error("Native cleanup task failed: {0}")]
    Task(#[from] tokio::task::JoinError),
}

/// Complete a cleanup without starting Python or changing the source snapshot.
/// Chemistry runs on the blocking executor. Dropping this future cancels an
/// active identifier helper and cannot publish a partially cleaned drawing.
/// Helper discovery is lazy when no explicit configuration is supplied.
pub async fn execute(
    request: impl Into<Arc<Request>> + Send,
    config: Option<native_response::Config>,
) -> Result<Response, Error> {
    let request = request.into();
    let mut cleaned = crate::task::spawn_blocking(move || prepare(&request)).await??;
    let analysis = match cleaned.molecule {
        Some(molecule) => {
            let projected = crate::chemistry::molfile::has_projected_coordinates(&cleaned.document);
            cleaned
                .warnings
                .extend(native_response::identifier_notices(&molecule, projected));
            Some(native_response::analyze_prepared(Arc::new(molecule), projected, config).await?)
        }
        None if cleaned.analysis_policy == cleanup::AnalysisPolicy::SelectedChemistry
            && cleaned.analysis_failure.is_some() =>
        {
            None
        }
        None if cleaned.analysis_policy == cleanup::AnalysisPolicy::RetainedAttachments
            && crate::attachments::present(&cleaned.document) =>
        {
            None
        }
        None => return Err(Error::AnalysisPolicy),
    };
    crate::task::spawn_blocking(move || {
        let response = Response {
            document: Some(cleaned.document),
            analysis,
            output: None,
            engine_version: chemistry::RDKIT_VERSION.into(),
            warnings: cleaned.warnings,
        };
        // The app parses worker JSON through f64 Value before Document's f32.
        // Preserve that response boundary instead of direct decimal-to-f32.
        let response: Response = serde_json::from_value(serde_json::to_value(response)?)?;
        if let Some(document) = &response.document {
            document.validate().map_err(Error::Document)?;
        }
        Ok(response)
    })
    .await?
}

/// Clean up the drawing without starting identifier helpers.
pub fn prepare(request: &Request) -> Result<cleanup::Cleaned, Error> {
    if request.protocol != crate::engine::PROTOCOL {
        return Err(Error::Protocol);
    }
    if request.operation != "clean" {
        return Err(Error::Operation);
    }
    let document = request.document.as_ref().ok_or(Error::MissingDocument)?;
    document.validate().map_err(Error::Document)?;
    if document.atoms.is_empty() {
        return Err(Error::Empty);
    }
    let options = request.cleanup.unwrap_or_default();
    let prepared = cleanup::prepare(
        document,
        options,
        request.selected_ids.as_deref().unwrap_or_default(),
    )?;
    let mut crowded = false;
    let mut pinned = false;
    let mut coordination = false;
    let mut cleaned = prepared.finish_with(|request| {
        let state = &request.molecule.state;
        let use_coordgen = match options.layout {
            Layout::Automatic => super::coordgen::use_automatically(state),
            Layout::Native => false,
            Layout::CoordGen
                if state
                    .metadata
                    .atoms
                    .iter()
                    .any(|a| matches!(a.chiral_tag, 6..=8)) =>
            {
                coordination = true;
                false
            }
            Layout::CoordGen => true,
        };
        if use_coordgen && chemistry::document::refine() && state.graph.atoms.len() > 1 {
            if request.fixed.is_empty() {
                if options.layout == Layout::CoordGen
                    && state.graph.atoms.len() > super::coordgen::MAX_ATOMS
                {
                    return Err(Error::CoordGenLimit);
                }
                let atoms: Vec<_> = (0..state.graph.atoms.len()).collect();
                if let Some(points) = super::coordgen::generate(state, &atoms, request.bond_length)
                {
                    return Ok(points);
                }
                if options.layout == Layout::CoordGen {
                    return Err(Error::CoordGen);
                }
            } else if options.layout == Layout::CoordGen {
                pinned = true;
            }
        }
        // from_document and cleanup's identity SMILES pass do not set the
        // native _chiralAtomRank property. The independent public-layout
        // observer checks its absence, including selected and stereo cases.
        let ranks = vec![None; request.molecule.state.graph.atoms.len()];
        let mut positions = depict::compute(
            &request.molecule.state,
            &ranks,
            Some(request.fixed),
            depict::Options {
                bond_length: request.bond_length,
                canonical_orientation: request.canonical_orientation,
                use_ring_templates: request.use_ring_templates,
                path_angle_expansion_extra_trials: chemistry::document::refine(),
                preserve_spiro_rings: chemistry::document::refine(),
                regular_large_rings: chemistry::document::refine(),
                ..Default::default()
            },
        )?
        .positions;
        if !chemistry::document::refine() {
            return Ok(positions);
        }
        if request.fixed.is_empty() {
            positions = template_retry::improve(
                &request.molecule.state,
                &vec![depict::ranks::AtomProperties::default(); ranks.len()],
                positions,
                request.bond_length,
                &[],
            );
        }
        let layout = chain_layout::for_cleanup(
            &request.molecule.state,
            positions,
            request.bond_length,
            !request.fixed.is_empty(),
        );
        crowded |= !layout.warnings.is_empty();
        Ok::<_, Error>(layout.positions)
    })?;
    if pinned {
        cleaned.warnings.push(
            "Used Native to keep unselected atoms fixed. Choose Whole molecules to use CoordGen."
                .into(),
        );
    }
    if coordination {
        cleaned.warnings.push(
            "Used Native to retain coordination stereochemistry that CoordGen cannot depict."
                .into(),
        );
    }
    if crowded {
        cleaned.warnings.push(chain_layout::NOTICE.into());
    }
    Ok(cleaned)
}
