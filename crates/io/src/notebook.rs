//! Recorded reaction steps from editable drawings. Extraction never assigns
//! roles from layout or merges two arrows around a transition state.
use crate::{
    arrow_labels::Side,
    chemistry::{document, smiles::write},
    document::Document,
    reactions,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

mod chemdraw;
mod native;
pub use chemdraw::read_chem_draw;
pub use native::{extract, read_rsk};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Notebook {
    pub version: u32,
    pub format: Format,
    pub steps: Vec<Step>,
    pub links: Vec<Link>,
    pub summary: Summary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Rsk,
    Cdx,
    Cdxml,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub ready: usize,
    pub partial: usize,
    pub unassigned_arrows: Vec<Source>,
    pub incomplete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Step {
    /// Source step ID, or the arrow ID in a native drawing.
    pub id: u64,
    pub page_id: Option<u64>,
    pub scheme_id: Option<u64>,
    pub arrows: Vec<Source>,
    pub reactants: Vec<Participant>,
    pub products: Vec<Participant>,
    pub agents: Vec<Participant>,
    pub conditions: Vec<Condition>,
    pub plusses: Vec<Source>,
    /// Alternating source and target references in file order.
    pub atom_map: Vec<Source>,
    pub status: Status,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ready,
    Partial,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    /// Field path relative to this step, using zero-based array indices.
    pub field: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    pub page_id: Option<u64>,
    /// The original reference, including an alias when present. Native
    /// participant sets have atom IDs but no object ID of their own.
    pub object_id: Option<u64>,
    /// IDs in the corresponding editor snapshot, for highlighting.
    pub drawing_ids: Vec<u64>,
    pub resolution: Resolution,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Resolved,
    Missing,
    Ambiguous,
    CrossPage,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Participant {
    pub source: Source,
    pub smiles: Option<String>,
    pub text: Option<String>,
    pub coefficient: Coefficient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", content = "value", rename_all = "lowercase")]
pub enum Coefficient {
    Recorded(u16),
    Defaulted(u16),
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Condition {
    pub source: Source,
    /// The original caption ID when the recorded reference is a group.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member_id: Option<u64>,
    pub side: Side,
    pub text: Option<String>,
    pub smiles: Option<String>,
}

/// A shared drawing connects two steps, irrespective of row order or SMILES.
/// Indices refer to the participant arrays of the indicated source steps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Link {
    pub from_step: u64,
    pub product_index: usize,
    pub to_step: u64,
    pub reactant_index: usize,
}

impl Step {
    fn new(id: u64) -> Self {
        Self {
            id,
            page_id: None,
            scheme_id: None,
            arrows: vec![],
            reactants: vec![],
            products: vec![],
            agents: vec![],
            conditions: vec![],
            plusses: vec![],
            atom_map: vec![],
            status: Status::Ready,
            diagnostics: vec![],
        }
    }

    fn problem(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic {
            field: field.into(),
            message: message.into(),
        });
    }

    /// The structures, captions and arrows evidenced by this record.
    pub fn drawing_ids(&self) -> Vec<u64> {
        let participants = self
            .reactants
            .iter()
            .chain(&self.products)
            .chain(&self.agents);
        let mut ids: Vec<_> = self
            .arrows
            .iter()
            .chain(&self.plusses)
            .chain(&self.atom_map)
            .chain(participants.map(|p| &p.source))
            .chain(self.conditions.iter().map(|c| &c.source))
            .flat_map(|source| source.drawing_ids.iter().copied())
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

fn finish(format: Format, mut steps: Vec<Step>, mut unassigned_arrows: Vec<Source>) -> Notebook {
    steps.sort_by_key(|s| (s.page_id, s.scheme_id, s.id));
    unassigned_arrows.sort_by_key(|s| (s.page_id, s.object_id));
    let mut partial = 0;
    for step in &mut steps {
        if step.reactants.is_empty() {
            step.problem("reactants", "No reactant was recorded.");
        }
        if step.products.is_empty() {
            step.problem("products", "No product was recorded.");
        }
        if !step.diagnostics.is_empty() {
            step.status = Status::Partial;
            partial += 1;
        }
    }
    let summary = Summary {
        ready: steps.len() - partial,
        partial,
        incomplete: steps.is_empty() || partial > 0 || !unassigned_arrows.is_empty(),
        unassigned_arrows,
    };
    Notebook {
        version: 1,
        format,
        links: links(&steps),
        steps,
        summary,
    }
}

fn links(steps: &[Step]) -> Vec<Link> {
    // A native salt is one participant. Require the entire ID set to match,
    // so sharing one ion or drawing the same molecule twice creates no link.
    let identity = |p: &Participant| {
        let source = &p.source;
        if source.resolution != Resolution::Resolved {
            return None;
        }
        let mut ids = source.drawing_ids.clone();
        ids.sort_unstable();
        ids.dedup();
        let object = if ids.is_empty() {
            Some(source.object_id?)
        } else {
            None
        };
        Some((source.page_id, object, ids))
    };
    let mut consumers = HashMap::new();
    for step in steps {
        for (index, participant) in step.reactants.iter().enumerate() {
            if let Some(key) = identity(participant) {
                consumers
                    .entry(key)
                    .or_insert_with(Vec::new)
                    .push((step.id, index));
            }
        }
    }
    let mut links = vec![];
    for step in steps {
        for (product_index, participant) in step.products.iter().enumerate() {
            if let Some(destinations) = identity(participant).and_then(|key| consumers.get(&key)) {
                for &(to_step, reactant_index) in destinations {
                    if step.id != to_step {
                        links.push(Link {
                            from_step: step.id,
                            product_index,
                            to_step,
                            reactant_index,
                        });
                    }
                }
            }
        }
    }
    links
}

/// Keep a participant's components together and use the original atom and
/// bond order when reading stereo. Collapsed labels already own real atoms.
fn smiles(doc: &Document, ids: &[u64]) -> Result<String, String> {
    let members: HashSet<_> = ids.iter().copied().collect();
    if members.is_empty() || !reactions::whole_molecules(doc, &members) {
        return Err("The reference does not contain complete molecules.".into());
    }
    if crate::generic::intersects(doc, ids) {
        return Err(crate::generic::NOTICE.into());
    }
    if crate::models3d::crystal::touches(doc, ids) {
        return Err(document::Error::DistanceBonds.to_string());
    }
    let mut part = Document {
        version: doc.version,
        atoms: doc
            .atoms
            .iter()
            .filter(|a| members.contains(&a.id))
            .cloned()
            .collect(),
        ..Document::default()
    };
    if part.atoms.len() != members.len() {
        return Err("A referenced atom is missing.".into());
    }
    if let Some(label) = part
        .atoms
        .iter()
        .find_map(|a| a.display.variable.as_deref())
    {
        return Err(format!(
            "SMILES cannot preserve the variable atom label {label}."
        ));
    }
    if part.atoms.iter().any(|a| a.element == "*") {
        return Err("A wildcard atom does not identify a specific molecule.".into());
    }
    if part.atoms.iter().any(|a| a.singlet) {
        return Err(
            "SMILES cannot preserve an atom's singlet spin state. See the original drawing.".into(),
        );
    }
    for bond in &doc.bonds {
        if members.contains(&bond.a) && members.contains(&bond.b) {
            if matches!(bond.order, 0 | 6 | 7) {
                return Err(
                    "Reaction SMILES cannot preserve hydrogen, quadruple or partial bonds.".into(),
                );
            }
            part.bonds.push(bond.clone());
        }
    }
    let molecule = document::prepare(&part).map_err(|error| error.to_string())?;
    if molecule
        .state
        .metadata
        .bonds
        .iter()
        .any(|b| matches!(b.stereo, 6 | 7))
    {
        return Err("SMILES cannot preserve the drawn axial stereochemistry.".into());
    }
    let output = write::write(&molecule.state, Default::default()).map_err(|e| e.to_string())?;
    let groups = write::cx_groups(&molecule.state.metadata, &output.atom_order)
        .map_err(|e| e.to_string())?;
    Ok(output.text + &groups)
}

#[cfg(test)]
mod tests;
