//! ReShiki-only analysis fields derived from the independent reference drawing.
use reshiki::{
    chemistry::document,
    engine::{Response, native_response::SMILES_AXIAL_NOTICE},
};
use reshiki_model::{atom_labels::Carbons, joining::coordination_metal, molecule_names, scene};
use serde_json::Value;

/// Add only ReShiki's import presentation to the pinned reference chemistry.
/// Export, cleanup and styled source formats keep their original appearances.
#[allow(dead_code)] // Other integration targets only compare non-import responses.
pub fn for_request(
    mut response: Response,
    operation: &str,
    format: Option<&str>,
) -> anyhow::Result<Value> {
    if operation == "import"
        && matches!(format, Some("smiles" | "mol" | "rsmi" | "rxn"))
        && let Some(doc) = &mut response.document
    {
        // Depth marks are projected from the reference's ordered ligands
        // and reference coordinates, never from the drawing being checked.
        if let Some(warning) = document::project_coordination(doc) {
            // Import notices precede projection, then identifier notices.
            let index = response
                .warnings
                .iter()
                .position(|s| s.starts_with("InChI and InChIKey cannot preserve coordination"))
                .unwrap_or(response.warnings.len());
            response.warnings.insert(index, warning.into());
        }
        // Only unstyled, individual dative bonds default to a solid line.
        if doc.bonds.iter().any(|b| b.is_dative()) {
            let grouped = scene::contact_starts(doc);
            for (index, bond) in doc.bonds.iter_mut().enumerate() {
                if bond.is_dative()
                    && bond.display == "plain"
                    && !grouped.contains_key(&index)
                    && !doc.atoms.iter().any(|atom| {
                        atom.attachment.is_some() && (atom.id == bond.a || atom.id == bond.b)
                    })
                {
                    bond.display = "solid".into();
                }
            }
        }
        if !matches!(format, Some("smiles" | "rsmi")) {
            return expected(response);
        }
        // A metal-bound cumulene such as Co–N=C=S needs a visible central
        // carbon. Only the reference graph determines which labels to add.
        let metals = doc
            .atoms
            .iter()
            .filter(|a| coordination_metal(a))
            .map(|a| a.id);
        for id in molecule_names::components(doc, metals)
            .into_iter()
            .flatten()
        {
            let orders = doc
                .bonds
                .iter()
                .filter(|b| b.a == id || b.b == id)
                .map(|b| b.order);
            if orders.eq([2, 2])
                && let Some(atom) = doc.atom_mut(id)
                && atom.element == "C"
            {
                atom.display.carbons = Some(Carbons::All);
            }
        }
    }
    expected(response)
}

pub fn expected(mut response: Response) -> anyhow::Result<Value> {
    if let Some(analysis) = &mut response.analysis {
        // Match native_response::complete_analysis: an axis in the prepared
        // molecule loses information only when plain SMILES is available.
        // A drawing that cannot be prepared has no axis to lose.
        let axial = response
            .document
            .as_ref()
            .and_then(|document| document::prepare(document).ok())
            .is_some_and(|molecule| {
                molecule
                    .state
                    .metadata
                    .bonds
                    .iter()
                    .any(|bond| matches!(bond.stereo, 6 | 7))
            });
        analysis.smiles_notice =
            (axial && !analysis.smiles.is_empty()).then(|| SMILES_AXIAL_NOTICE.into());
    }
    Ok(serde_json::to_value(response)?)
}
