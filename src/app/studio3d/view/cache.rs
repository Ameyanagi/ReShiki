//! World-space analysis shared by the viewport, its badges and the inspector.
use super::super::{
    BuildPalette, FragmentKind, Lattice, Preset, SYMMETRY_TOLERANCE_ANG, Structure, Studio,
    analyze::{
        self, BuriedVolumeResult, GeometrySeries, HBondSeries, MolecularDescriptors, MsdSeries,
        OverlayAlignment, RdfSeries, SterimolResult,
    },
    structure::{CopiedGroup, CopiedGroupPlan, Polyhedron},
};
use reshiki::materials3d::InterfaceMatchPreview;
use std::{cell::RefCell, sync::Arc};

type Cached<K, V> = RefCell<Option<(K, V)>>;
type AtomCacheKey = (u64, usize, Option<(FragmentKind, Option<usize>)>);

#[derive(Default)]
pub(in super::super) struct ViewCache {
    neb_geometry: Cached<(u64, u64), Result<(), String>>,
    analysis: Cached<u64, Arc<Analysis>>,
    engine_input: Cached<u64, super::super::compute::EngineInput>,
    group: Cached<(u64, [usize; 2]), Result<Arc<CopiedGroup>, String>>,
    atom: Cached<AtomCacheKey, Arc<AtomAnalysis>>,
    frame: Cached<(u64, u64, usize), Arc<[Polyhedron]>>,
    interface: Cached<(Option<Lattice>, usize, Preset), Option<InterfaceMatchPreview>>,
    descriptors: Cached<u64, Option<Arc<MolecularDescriptors>>>,
    sterimol: Cached<(u64, usize, usize), Option<Arc<SterimolResult>>>,
    buried_volume: Cached<(u64, usize, u64, bool), Option<Arc<BuriedVolumeResult>>>,
    overlay_alignment: Cached<(u64, u64, bool), Result<Arc<OverlayAlignment>, String>>,
    geometry_series: Cached<(u64, u64, Vec<usize>), Option<Arc<GeometrySeries>>>,
    rdf: Cached<(u64, u64, String), Option<Arc<RdfSeries>>>,
    msd: Cached<(u64, u64), Option<Arc<MsdSeries>>>,
    hbonds: Cached<(u64, u64, usize), Option<Arc<HBondSeries>>>,
    zmatrix_preview: Cached<u64, Arc<str>>,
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

/// Only the current copy owns a preview. Changing tabs, the target or
/// its geometry recomputes the placement. Camera changes only reproject it.
pub(in crate::app) struct GroupClipboard {
    pub(in super::super) formula: String,
    pub(in super::super) group: Arc<CopiedGroup>,
    preview: Cached<(u64, u64, usize), Result<Arc<CopiedGroupPlan>, String>>,
}

impl GroupClipboard {
    pub(in super::super) fn new(group: Arc<CopiedGroup>) -> Self {
        Self {
            formula: group.structure.formula_unicode(),
            group,
            preview: RefCell::default(),
        }
    }

    pub(in super::super) fn preview(
        &self,
        studio: &Studio,
        index: usize,
    ) -> Result<Arc<CopiedGroupPlan>, String> {
        let key = (studio.image_owner, studio.geometry_state_id, index);
        cached(&self.preview, key, || {
            studio
                .structure
                .copied_group_plan(&self.group, index)
                .map(Arc::new)
        })
    }
}

pub(super) struct Analysis {
    pub polyhedra: Arc<[Polyhedron]>,
    pub clashes: Arc<[(usize, usize, f64)]>,
    pub point_group: Option<String>,
    pub formula: String,
    pub is_slab: bool,
    /// Total clear height and gap below the atoms (absent for a split stack).
    pub slab_vacuum: Option<(f64, Option<f64>)>,
    pub has_hydrogens: bool,
    pub has_isotopes: bool,
}

pub(super) struct AtomAnalysis {
    pub coordination: Option<String>,
    pub stereocenter: bool,
    pub attachment_error: Option<&'static str>,
    pub replaces_methyl: bool,
}

impl Studio {
    pub(in super::super) fn neb_geometry_check(
        &self,
        r: &Structure,
        p: &Structure,
    ) -> Result<(), String> {
        cached(
            &self.view_cache.neb_geometry,
            (self.geometry_state_id, self.neb_revision),
            || super::super::ensemble::validate_neb_endpoints(&self.structure, r, p),
        )
    }

    pub(in super::super) fn selected_group(&self) -> Result<Arc<CopiedGroup>, String> {
        let Ok(pair) = <[usize; 2]>::try_from(self.selection.as_slice()) else {
            return Err("Select the scaffold atom, then the first atom of the group".into());
        };
        cached(&self.view_cache.group, (self.state_id, pair), || {
            self.structure.copy_group(pair).map(Arc::new)
        })
    }

    // Keep analysis stable during a drag. The inspector and overlays refresh on release.
    fn analysis_source(&self) -> (u64, &Structure) {
        match &self.dragging_snapshot {
            Some(start) => (start.geometry_state_id, &start.structure),
            None => (self.geometry_state_id, &self.structure),
        }
    }

    pub(super) fn atom_analysis(&self, index: usize) -> Arc<AtomAnalysis> {
        let (id, s) = self.analysis_source();
        let kind = (self.build_palette == BuildPalette::FunctionalGroup)
            .then_some((self.active_fragment, self.fragment_attach_site));
        cached(&self.view_cache.atom, (id, index, kind), || {
            Arc::new(AtomAnalysis {
                coordination: s.atom_coordination_summary(index),
                stereocenter: s.is_tetrahedral_stereocenter(index),
                attachment_error: kind
                    .and_then(|(k, site)| s.fragment_attachment_error_at(index, k, site)),
                replaces_methyl: kind
                    .is_some_and(|(k, site)| s.methyl_replacement_at(index, k, site)),
            })
        })
    }

    pub(super) fn analysis(&self) -> Arc<Analysis> {
        let (id, s) = self.analysis_source();
        cached(&self.view_cache.analysis, id, || {
            let slab_vacuum = s.slab_vacuum();
            Arc::new(Analysis {
                polyhedra: s.coordination_polyhedra().into(),
                clashes: s.steric_clashes().into(),
                point_group: (s.cell.is_none() && s.atoms.len() > 1)
                    .then(|| s.detect_point_group(SYMMETRY_TOLERANCE_ANG)),
                formula: s.formula_unicode(),
                is_slab: slab_vacuum.is_some(),
                slab_vacuum,
                has_hydrogens: s.atoms.iter().any(|a| a.element == "H"),
                has_isotopes: s.atoms.iter().any(|a| a.isotope.is_some()),
            })
        })
    }

    // Scrubbing and applying a trajectory change positions, not elements or
    // charge. The engine picker and separate orbital calculation share this scan.
    pub(in super::super) fn engine_input(&self) -> super::super::compute::EngineInput {
        let (id, s) = self.analysis_source();
        cached(&self.view_cache.engine_input, id, || s.engine_input())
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

    pub(super) fn molecular_descriptors(&self) -> Option<Arc<MolecularDescriptors>> {
        let (id, s) = self.analysis_source();
        cached(&self.view_cache.descriptors, id, || {
            analyze::compute_molecular_descriptors(s).map(Arc::new)
        })
    }

    pub(in super::super) fn sterimol_result(
        &self,
        a: usize,
        b: usize,
    ) -> Option<Arc<SterimolResult>> {
        let (id, s) = self.analysis_source();
        cached(&self.view_cache.sterimol, (id, a, b), || {
            analyze::compute_sterimol(s, a, b).map(Arc::new)
        })
    }

    pub(super) fn buried_volume_result(&self, center: usize) -> Option<Arc<BuriedVolumeResult>> {
        let (id, s) = self.analysis_source();
        let key = (
            id,
            center,
            self.buried_radius_a.to_bits(),
            self.buried_include_h,
        );
        cached(&self.view_cache.buried_volume, key, || {
            analyze::compute_buried_volume(
                s,
                center,
                self.buried_radius_a,
                1.17,
                self.buried_include_h,
            )
            .map(Arc::new)
        })
    }

    pub(in super::super) fn overlay_alignment_result(
        &self,
    ) -> Option<Result<Arc<OverlayAlignment>, String>> {
        let reference = self.reference_overlay.as_ref()?;
        let (id, s) = self.analysis_source();
        let key = (id, self.reference_overlay_rev, self.overlay_heavy_only);
        Some(cached(&self.view_cache.overlay_alignment, key, || {
            analyze::compute_overlay_alignment(s, &reference.structure, self.overlay_heavy_only)
                .map(Arc::new)
        }))
    }

    pub(super) fn geometry_series(&self) -> Option<Arc<GeometrySeries>> {
        let (id, s) = self.analysis_source();
        let frames = self
            .compute_result
            .as_ref()
            .map(|r| r.frames.as_slice())
            .unwrap_or(&[]);
        let key = (id, self.compute_result_rev, self.selection.clone());
        cached(&self.view_cache.geometry_series, key, || {
            analyze::compute_geometry_series(s, frames, &self.selection).map(Arc::new)
        })
    }

    pub(super) fn rdf_series(&self, pair: &str) -> Option<Arc<RdfSeries>> {
        let (id, s) = self.analysis_source();
        let frames = self
            .compute_result
            .as_ref()
            .map(|r| r.frames.as_slice())
            .unwrap_or(&[]);
        let key = (id, self.compute_result_rev, pair.to_owned());
        cached(&self.view_cache.rdf, key, || {
            analyze::compute_rdf(s, frames, pair, 8.0, 80).map(Arc::new)
        })
    }

    pub(super) fn msd_series(&self) -> Option<Arc<MsdSeries>> {
        let (id, s) = self.analysis_source();
        let frames = self
            .compute_result
            .as_ref()
            .map(|r| r.frames.as_slice())
            .unwrap_or(&[]);
        let key = (id, self.compute_result_rev);
        cached(&self.view_cache.msd, key, || {
            analyze::compute_msd(s, frames, None).map(Arc::new)
        })
    }

    pub(super) fn hbond_series(&self) -> Option<Arc<HBondSeries>> {
        let (id, s) = self.analysis_source();
        let frames = self
            .compute_result
            .as_ref()
            .map(|r| r.frames.as_slice())
            .unwrap_or(&[]);
        let active_frame = self.compute_result.as_ref().map_or(0, |r| r.active_frame);
        let key = (id, self.compute_result_rev, active_frame);
        cached(&self.view_cache.hbonds, key, || {
            analyze::compute_hbonds(s, frames, active_frame, 3.5, 120.0).map(Arc::new)
        })
    }

    pub(super) fn zmatrix_preview(&self) -> Arc<str> {
        let (id, s) = self.analysis_source();
        cached(&self.view_cache.zmatrix_preview, id, || {
            Arc::from(super::super::zmatrix::format_zmatrix(
                &super::super::zmatrix::structure_to_zmatrix(s),
            ))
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
        let atom = studio.atom_analysis(0);
        assert_eq!(original.polyhedra.len(), 1);
        let gesture =
            |s: &mut Studio, event| handle_studio_local_action(s, Action::Viewport(event));
        gesture(&mut studio, ViewportEvent::Orbit(4., 3., false));
        gesture(&mut studio, ViewportEvent::EndOrbit);
        assert!(Arc::ptr_eq(&original, &studio.analysis()));

        gesture(
            &mut studio,
            ViewportEvent::BeginAtomDrag {
                index: 0,
                frame: None,
            },
        );
        gesture(
            &mut studio,
            ViewportEvent::DragAtom {
                index: 0,
                delta_world: [0.1, 0., 0.],
            },
        );
        assert!(Arc::ptr_eq(&original, &studio.analysis()));
        assert!(Arc::ptr_eq(&atom, &studio.atom_analysis(0)));
        let viewport = view::viewport(&studio, CanvasTheme::Light, ColorTheme::default());
        assert!(viewport.polyhedra.is_empty() && viewport.clashes.is_empty());
        gesture(&mut studio, ViewportEvent::EndAtomDrag);
        assert!(!Arc::ptr_eq(&original, &studio.analysis()));
        let updated = studio.atom_analysis(0);
        assert!(!Arc::ptr_eq(&atom, &updated));
        assert_eq!(
            updated.coordination,
            studio.structure.atom_coordination_summary(0)
        );
        handle_studio_local_action(&mut studio, Action::Undo);
        assert_eq!(
            studio.analysis().polyhedra[0].faces,
            original.polyhedra[0].faces
        );
    }

    #[test]
    fn slab_clearances_are_cached_by_geometry_and_follow_undo() {
        use crate::app::studio3d::{SlabPosition, ViewDirection};
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Pt111Slab),
            None,
            None,
            [1; 3],
        );
        let before = studio.analysis();
        assert_eq!(before.slab_vacuum.unwrap().1, Some(2.));
        handle_studio_local_action(&mut studio, Action::LookAlong(ViewDirection::SlabSide));
        assert!(Arc::ptr_eq(&before, &studio.analysis()));
        handle_studio_local_action(&mut studio, Action::PositionSlab(SlabPosition::Bottom));
        assert_eq!(studio.analysis().slab_vacuum.unwrap().1, Some(0.));
        handle_studio_local_action(&mut studio, Action::Undo);
        assert_eq!(studio.analysis().slab_vacuum, before.slab_vacuum);
    }

    #[test]
    fn periodic_analysis_tracks_the_selected_site_and_fragment() {
        let mut s = Structure::empty();
        let c = s.add_atom("C", [0.; 3], None);
        let neighbor = s.add_atom("C", [5.25, 0., 0.], None);
        let fe = s.add_atom("Fe", [3., 3., 3.], None);
        s.cell = Lattice::from_parameters(6., 6., 6., 90., 90., 75.);
        let mut studio = Studio::new(None, s, None, None, [1; 3]);
        let analysis = studio.analysis();
        assert_eq!(analysis.clashes.len(), 1);
        let (a, b, distance) = analysis.clashes[0];
        assert_eq!((a, b), (c, neighbor));
        assert!((distance - 0.75).abs() < 1e-9);
        // The nearby copy lies along negative X.
        assert!((studio.structure.best_open_valence_dir(c)[0] - 1. / 3.).abs() < 1e-9);

        studio.build_palette = BuildPalette::FunctionalGroup;
        studio.active_fragment = FragmentKind::Cp;
        assert!(studio.atom_analysis(fe).attachment_error.is_none());
        assert!(studio.atom_analysis(c).attachment_error.is_some());
        studio.active_fragment = FragmentKind::Methyl;
        assert!(studio.atom_analysis(c).attachment_error.is_none());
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
