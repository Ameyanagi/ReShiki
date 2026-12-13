//! World-space analysis shared by the viewport, its badges and the inspector.
use super::super::{
    Lattice, Preset, SYMMETRY_TOLERANCE_ANG, Structure, Studio, structure::Polyhedron,
};
use reshiki::materials3d::InterfaceMatchPreview;
use std::{cell::RefCell, sync::Arc};

type Cached<K, V> = RefCell<Option<(K, V)>>;

#[derive(Default)]
pub(in super::super) struct ViewCache {
    analysis: Cached<u64, Arc<Analysis>>,
    frame: Cached<(u64, u64, usize), Arc<[Polyhedron]>>,
    interface: Cached<(Option<Lattice>, usize, Preset), Option<InterfaceMatchPreview>>,
}

fn cached<K: PartialEq, V: Clone>(slot: &Cached<K, V>, key: K, build: impl FnOnce() -> V) -> V {
    if let Some((previous, value)) = &*slot.borrow()
        && *previous == key
    {
        return value.clone();
    }
    let value = build();
    *slot.borrow_mut() = Some((key, value.clone()));
    value
}

pub(super) struct Analysis {
    pub polyhedra: Arc<[Polyhedron]>,
    pub clashes: Arc<[(usize, usize, f64)]>,
    pub point_group: Option<String>,
    pub formula: String,
    pub is_slab: bool,
    pub has_hydrogens: bool,
    pub has_isotopes: bool,
}

impl Studio {
    // During a drag, use the starting geometry for unchanged metadata. Hide
    // position-dependent overlays until release instead of drawing stale ones.
    pub(super) fn analysis(&self) -> Arc<Analysis> {
        let (id, s) = match &self.dragging_snapshot {
            Some(start) => (start.geometry_state_id, &start.structure),
            None => (self.geometry_state_id, &self.structure),
        };
        cached(&self.view_cache.analysis, id, || {
            Arc::new(Analysis {
                polyhedra: s.coordination_polyhedra().into(),
                clashes: s.steric_clashes().into(),
                point_group: (s.cell.is_none() && s.atoms.len() > 1)
                    .then(|| s.detect_point_group(SYMMETRY_TOLERANCE_ANG)),
                formula: s.formula_unicode(),
                is_slab: s.is_slab(),
                has_hydrogens: s.atoms.iter().any(|a| a.element == "H"),
                has_isotopes: s.atoms.iter().any(|a| a.isotope.is_some()),
            })
        })
    }

    pub(super) fn frame_polyhedra(
        &self,
        frame: usize,
        structure: &Structure,
        coords: &[[f64; 3]],
        cell: Option<Lattice>,
    ) -> Arc<[Polyhedron]> {
        let key = (self.geometry_state_id, self.compute_result_rev, frame);
        cached(&self.view_cache.frame, key, || {
            let mut preview = structure.clone();
            for (atom, &xyz) in preview.atoms.iter_mut().zip(coords) {
                atom.xyz = xyz;
            }
            preview.cell = cell.or(preview.cell);
            preview.coordination_polyhedra().into()
        })
    }

    pub(super) fn interface_preview(&self) -> Option<InterfaceMatchPreview> {
        let key = (
            self.structure.cell,
            self.structure.atoms.len(),
            self.interface_top_preset,
        );
        cached(&self.view_cache.interface, key, || {
            self.structure
                .preview_interface_with(self.interface_top_preset)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::{Action, ViewportEvent, handle_studio_local_action, view};
    use reshiki::canvas_theme::{CanvasTheme, ColorTheme};

    #[test]
    fn analysis_survives_orbit_and_refreshes_after_atom_drag() {
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::CsPbI3Perovskite),
            None,
            None,
            [1; 3],
        );
        let original = studio.analysis();
        assert_eq!(original.polyhedra.len(), 1);
        let gesture =
            |s: &mut Studio, event| handle_studio_local_action(s, Action::Viewport(event));
        gesture(&mut studio, ViewportEvent::Orbit(4., 3., false));
        gesture(&mut studio, ViewportEvent::EndOrbit);
        assert!(Arc::ptr_eq(&original, &studio.analysis()));

        gesture(&mut studio, ViewportEvent::BeginAtomDrag { index: 0 });
        gesture(
            &mut studio,
            ViewportEvent::DragAtom {
                index: 0,
                delta_world: [0.1, 0., 0.],
            },
        );
        assert!(Arc::ptr_eq(&original, &studio.analysis()));
        let viewport = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        assert!(viewport.polyhedra.is_empty() && viewport.clashes.is_empty());
        gesture(&mut studio, ViewportEvent::EndAtomDrag);
        assert!(!Arc::ptr_eq(&original, &studio.analysis()));
        handle_studio_local_action(&mut studio, Action::Undo);
        assert_eq!(
            studio.analysis().polyhedra[0].faces,
            original.polyhedra[0].faces
        );
    }

    #[test]
    fn collapsed_sections_skip_content_and_leave_history_untouched() {
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let title = "Atoms Table";
        handle_studio_local_action(&mut studio, Action::ToggleSection(title));
        let _ = view::section_card_lazy(&studio, title, || panic!("built hidden rows"));
        handle_studio_local_action(&mut studio, Action::ToggleSection(title));
        assert!(!studio.collapsed_sections.contains(title));
        assert!(!studio.is_dirty() && !studio.can_undo());
    }
}
