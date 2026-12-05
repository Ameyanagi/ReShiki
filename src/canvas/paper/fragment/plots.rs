//! Inputs that a stationary scientific diagram reads from a moving molecule.
use super::*;
use reshiki::{models3d::surface::draw::figure_attachment, science::Freshness};

pub(super) struct SourcePlots {
    attachments: Vec<(u64, Freshness)>,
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
        // Several orbital slots can use the same calculation. The model XYZ,
        // elements and results are fixed, so only attachment freshness can flip.
        let mut seen = HashSet::new();
        let attachments = plots
            .flat_map(|g| g.mo_picture_models(doc))
            .filter_map(|m| figure_attachment(doc, &m))
            .filter(|a| seen.insert(a.id))
            .map(|a| (a.id, a.freshness(doc)))
            .collect();
        Some(Self { attachments })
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
            && self.attachments.iter().all(|&(id, freshness)| {
                draft
                    .science
                    .attachment(id)
                    .is_some_and(|a| a.freshness(draft) == freshness)
            })
    }
}

#[test]
fn pictures_from_one_attachment_share_the_freshness_check() {
    let doc = crate::canvas::performance::placed_figures();
    let ids: HashSet<_> = doc.models[0].linked_atoms.iter().copied().collect();
    let pictures = doc
        .graphics
        .iter()
        .filter(|g| plot_source_moves(&doc, g, |id| ids.contains(&id)))
        .flat_map(|g| g.mo_picture_models(&doc))
        .count();
    assert!(pictures > 1);
    let plan = SourcePlots::new(&doc, &ids).unwrap();
    assert_eq!(
        plan.attachments,
        [(doc.science.attachments[0].id, Freshness::Current)]
    );
}
