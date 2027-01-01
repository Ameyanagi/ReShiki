//! Stage, align and apply a model produced for a calculation.

use crate::document::Document;
use crate::models3d::{self, Display, align_conformer};

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[doc(hidden)]
pub mod refine;

#[doc(hidden)]
pub mod stages;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[doc(hidden)]
mod start;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub use start::{Progress, Start, StartError, start};

/// Lowercase element name used in model build notes and failures.
pub fn element_name(symbol: &str) -> String {
    crate::naming::element_name(symbol)
        .unwrap_or_else(|| if symbol == "*" { "wildcard" } else { symbol }.into())
        .to_lowercase()
}

/// A build note as a saved model note may be: one line of at most 512 bytes.
pub fn model_note(note: &str) -> String {
    let mut note: String = note
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if note.len() > 512 {
        let mut end = 509;
        while !note.is_char_boundary(end) {
            end -= 1;
        }
        note.truncate(end);
        note.push('…');
    }
    note
}

/// Whether `atom` is in a 2→2 search's encounter complex, a model a
/// reaction species never runs in.
pub fn in_encounter_complex(doc: &Document, atom: u64) -> bool {
    doc.models
        .iter()
        .any(|model| model.encounter.is_some() && model.linked_atoms.contains(&atom))
}

/// A generated model and the models it can replace when its result is stored.
pub struct CalculationModel {
    model: models3d::Model3d,
    previous: Vec<models3d::Model3d>,
    target: Option<usize>,
}

impl CalculationModel {
    pub fn notes(&self) -> &[String] {
        &self.model.notes
    }

    pub fn new(doc: &Document, mut model: models3d::Model3d, target: Option<usize>) -> Self {
        let mut previous = Vec::new();
        let mut position = None;
        for (index, old) in doc.models.iter().enumerate() {
            if models_overlap(&model, old) {
                if target == Some(index) {
                    position = Some(previous.len());
                }
                previous.push(old.clone());
            }
        }
        if let Some(index) = target {
            prepare_replacement(doc, index, &mut model);
        }
        Self {
            model,
            previous,
            target: position,
        }
    }

    pub fn model(&self) -> &models3d::Model3d {
        &self.model
    }

    /// Whether applying this model of one part of a 2→2 search's encounter
    /// complex, such as one reactant, would remove the complex.
    pub fn replaces_encounter(&self) -> bool {
        self.previous.iter().any(|old| {
            old.encounter.is_some() && old.linked_atoms.iter().any(|&id| !self.model.contains(id))
        })
    }

    pub fn apply(&self, doc: &mut Document) -> bool {
        let mut affected = doc
            .models
            .iter()
            .enumerate()
            .filter(|(_, old)| models_overlap(&self.model, old));
        if !affected.clone().map(|(_, old)| old).eq(&self.previous) {
            return false;
        }
        let index = self
            .target
            .and_then(|target| affected.nth(target).map(|(i, _)| i - target));
        doc.models.retain(|old| !models_overlap(&self.model, old));
        let index = index.unwrap_or(doc.models.len());
        doc.models.insert(index, self.model.clone());
        if self.previous.is_empty() && self.model.display == Display::Both {
            models3d::set_display(doc, index, Display::Both);
        }
        models3d::require_version(doc);
        true
    }
}

pub fn models_overlap(model: &models3d::Model3d, old: &models3d::Model3d) -> bool {
    model.linked_atoms.iter().any(|id| old.contains(*id))
}

pub fn prepare_replacement(doc: &Document, index: usize, model: &mut models3d::Model3d) -> bool {
    let Some(old) = doc.models.get(index) else {
        return false;
    };
    align_conformer(model, old, &old.linked_ids(doc));
    model.display = old.display;
    model.rotation = old.rotation;
    model.offset = old.offset;
    model.manual_frame = old.manual_frame;
    model.size = old.size;
    model.style = old.style;
    model.look = old.look;
    model.show_hydrogens = old.show_hydrogens;
    model.labels = old.labels;
    model.depth_fade = old.depth_fade;
    model.perspective = old.perspective;
    model.copy_opacity = old.copy_opacity;
    model.background = old.background;
    model.layout = old.layout;
    model.drawn = models3d::Drawn::combined(
        doc,
        model,
        std::iter::once(old).chain(
            doc.models
                .iter()
                .enumerate()
                .filter(|(i, other)| *i != index && models_overlap(model, other))
                .map(|(_, other)| other),
        ),
    );
    if old.linked_ids(doc) != model.linked_ids(doc)
        && let Some(origin) = models3d::frame_origin(doc, old)
        && let Some(now) = models3d::frame_origin(doc, model)
    {
        model.offset = model.offset.offset(origin.x - now.x, origin.y - now.y);
    }
    true
}

/// Whether the 3D model of the frame atoms `atoms` is at `positions` (Å).
pub fn model_shows(doc: &Document, atoms: &[Option<u64>], positions: &[[f64; 3]]) -> bool {
    let Some(atom) = atoms.iter().flatten().next() else {
        return false;
    };
    doc.models
        .iter()
        .find(|m| m.linked_atoms.contains(atom))
        .is_some_and(|model| model_matches(model, atoms, positions))
}

/// Whether this model has the given frame atom order and positions.
pub fn model_matches(
    model: &models3d::Model3d,
    atoms: &[Option<u64>],
    positions: &[[f64; 3]],
) -> bool {
    atoms.len() == positions.len()
        && model.frame_sources() == atoms
        && model
            .frame_positions()
            .into_iter()
            .eq(positions.iter().map(|p| p.map(|x| x as f32)))
}

#[cfg(test)]
mod tests;
