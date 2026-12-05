//! Inputs that a stationary scientific diagram reads from a moving molecule.
use super::*;
use reshiki::models3d::{Model3d, surface::draw::figure_ready};

pub(super) struct SourcePlots {
    pictures: Vec<(Model3d, bool)>,
}

impl SourcePlots {
    pub(super) fn new(doc: &Document, ids: &HashSet<u64>) -> Option<Self> {
        let mut plots = doc
            .graphics
            .iter()
            .filter(|g| plot_source_moves(doc, g, |id| ids.contains(&id)))
            .peekable();
        plots.peek()?;
        // Energy profiles paint their stored state geometries. MO pictures use
        // the model's XYZ in a fixed diagram slot, provided the result is current.
        let pictures = plots
            .flat_map(|g| g.mo_picture_models(doc))
            .map(|m| {
                let ready = figure_ready(doc, &m);
                (m, ready)
            })
            .collect();
        Some(Self { pictures })
    }

    pub(super) fn reusable(&self, base: &Document, draft: &Document) -> bool {
        base.science == draft.science
            && base.atoms.len() == draft.atoms.len()
            && base.atoms.iter().zip(&draft.atoms).all(|(before, after)| {
                if before == after {
                    return true;
                }
                let mut expected = before.clone();
                expected.position = after.position;
                after.position.is_finite() && expected == *after
            })
            && self
                .pictures
                .iter()
                .all(|(m, ready)| figure_ready(draft, m) == *ready)
    }
}
