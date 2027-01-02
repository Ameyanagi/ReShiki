//! World-space analysis shared by the viewport, its badges and the inspector.
use super::super::{
    BuildPalette, FragmentKind, Lattice, Preset, SYMMETRY_TOLERANCE_ANG, Structure, Studio,
    analyze::{
        self, BuriedVolumeResult, GeometrySeries, HBondSeries, MolecularDescriptors, MsdSeries,
        OverlayAlignment, RdfSeries, SterimolResult,
    },
    compute::{ComputeResult, ComputeTask},
    input::{GeneratedFile, InputConfig},
    solid,
    structure::{CopiedGroup, CopiedGroupPlan, Polyhedron},
    tolman, zmatrix,
};
use reshiki::materials3d::InterfaceMatchPreview;
use std::{cell::RefCell, sync::Arc};

type Cached<K, V> = RefCell<Option<(K, V)>>;
type AtomCacheKey = (u64, usize, Option<(FragmentKind, Option<usize>)>);
type BuriedKey = (u64, usize, u64, bool, Option<super::super::Contributors>);
type SolidKey = (u64, usize, bool, Option<super::super::Contributors>);
type TolmanKey = (tolman::Target, bool);

#[derive(PartialEq)]
struct InputPreviewKey {
    geometry: u64,
    input: InputConfig,
    compute: (ComputeTask, usize, f64, f64),
    custom_md_protocol: bool,
    // Endpoint revision, result revision, TS frame, and requested image count.
    path: Option<(u64, u64, Option<usize>, String)>,
}

pub(super) const INPUT_PAGE_ROWS: usize = 100;

pub(super) struct InputPreview {
    pub file: GeneratedFile,
    pub pages: Vec<usize>,
}

impl InputPreview {
    fn new(file: GeneratedFile) -> Self {
        let mut pages = vec![0];
        for (i, (offset, _)) in file.text.match_indices('\n').enumerate() {
            if (i + 1).is_multiple_of(INPUT_PAGE_ROWS) && offset + 1 < file.text.len() {
                pages.push(offset + 1);
            }
        }
        Self { file, pages }
    }

    pub fn lines(&self, page: usize) -> impl Iterator<Item = (usize, &str)> {
        self.pages
            .get(page)
            .and_then(|&start| self.file.text.get(start..))
            .unwrap_or_default()
            .lines()
            .take(INPUT_PAGE_ROWS)
            .enumerate()
            .map(move |(i, line)| (page * INPUT_PAGE_ROWS + i + 1, line))
    }
}

pub(super) struct ModeLabel {
    pub number: String,
    pub frequency: String,
    pub intensity: String,
    pub name: String,
    pub imaginary: bool,
}

#[derive(Default)]
pub(in super::super) struct ViewCache {
    neb_geometry: Cached<(u64, u64), Result<(), String>>,
    analysis: Cached<u64, Arc<Analysis>>,
    engine_input: Cached<u64, super::super::compute::EngineInput>,
    group: Cached<(u64, [usize; 2]), Result<Arc<CopiedGroup>, String>>,
    atom: Cached<AtomCacheKey, Arc<AtomAnalysis>>,
    atom_matches: Cached<(u64, String), Arc<[usize]>>,
    frame: Cached<(u64, u64, usize), Arc<[Polyhedron]>>,
    frame_matches_working: Cached<(u64, u64, usize), bool>,
    displacement: Cached<(u64, usize), Option<(f64, f64)>>,
    mode_labels: Cached<u64, Arc<[ModeLabel]>>,
    interface: Cached<(Option<Lattice>, usize, Preset), Option<InterfaceMatchPreview>>,
    descriptors: Cached<u64, Option<Arc<MolecularDescriptors>>>,
    sterimol: Cached<(u64, usize, usize), Option<Arc<SterimolResult>>>,
    buried_center: Cached<u64, Option<usize>>,
    ligand_center: Cached<(u64, Vec<usize>), Result<usize, &'static str>>,
    buried_volume: Cached<BuriedKey, Option<Arc<BuriedVolumeResult>>>,
    solid_angle: Cached<SolidKey, Result<Arc<solid::SolidAngle>, String>>,
    tolman: Cached<TolmanKey, tolman::Outcome>,
    minimum_cone: Cached<TolmanKey, tolman::Outcome>,
    overlay_alignment: Cached<(u64, u64, bool), Result<Arc<OverlayAlignment>, String>>,
    conformer_overlay: Cached<(u64, usize), Result<Arc<OverlayAlignment>, String>>,
    geometry_series: Cached<(u64, u64, Vec<usize>), Option<Arc<GeometrySeries>>>,
    rdf_pairs: Cached<u64, Arc<[String]>>,
    rdf: Cached<(u64, u64, String), Option<Arc<RdfSeries>>>,
    msd: Cached<(u64, u64), Option<Arc<MsdSeries>>>,
    hbonds: Cached<(u64, u64, usize), Option<Arc<HBondSeries>>>,
    input_preview: Cached<InputPreviewKey, Result<Arc<[InputPreview]>, String>>,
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
        match self.geometry_gesture_start() {
            Some(start) => (start.geometry_state_id, &start.structure),
            None => (self.geometry_state_id, &self.structure),
        }
    }

    /// Unfiltered pages index the structure directly. Cache only indices,
    /// so coordinate edits and pick highlights always use the live atoms.
    pub(super) fn filtered_atom_indices(&self) -> Option<Arc<[usize]>> {
        use std::fmt::Write as _;
        let filter = self.atom_filter.trim();
        if filter.is_empty() {
            return None;
        }
        let key = (self.geometry_state_id, filter.to_ascii_lowercase());
        Some(cached(&self.view_cache.atom_matches, key, || {
            let numeric = filter.bytes().all(|b| b.is_ascii_digit());
            let mut number = String::new();
            self.structure
                .atoms
                .iter()
                .enumerate()
                .filter_map(|(i, atom)| {
                    let matches = if numeric {
                        number.clear();
                        let _ = write!(number, "{}", i + 1);
                        number.contains(filter)
                    } else {
                        atom.element
                            .as_bytes()
                            .windows(filter.len())
                            .any(|part| part.eq_ignore_ascii_case(filter.as_bytes()))
                    };
                    matches.then_some(i)
                })
                .collect()
        }))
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

    // These describe stored calculation frames, independent of the moving
    // preview, its camera and the selected atoms.
    pub(super) fn frame_displacement(&self, result: &ComputeResult) -> Option<(f64, f64)> {
        cached(
            &self.view_cache.displacement,
            (self.compute_result_rev, result.active_frame),
            || {
                result
                    .current_frame()?
                    .displacements_from(result.frames.first()?)
            },
        )
    }

    pub(super) fn mode_labels(&self, result: &ComputeResult) -> Arc<[ModeLabel]> {
        cached(
            &self.view_cache.mode_labels,
            self.compute_result_rev,
            || {
                result
                    .modes
                    .iter()
                    .enumerate()
                    .map(|(i, mode)| {
                        let number = (i + 1).to_string();
                        let imaginary = mode.freq_cm1 < -10.0;
                        let frequency = format!(
                            "{:>8.1} cm⁻¹{}",
                            mode.freq_cm1,
                            if imaginary { " · Imaginary" } else { "" }
                        );
                        let intensity = mode
                            .ir_intensity_km_mol
                            .map_or_else(|| "—".into(), |v| format!("{v:.1} km/mol"));
                        let name = format!("Mode {number} · {} · {intensity}", frequency.trim());
                        ModeLabel {
                            number,
                            frequency,
                            intensity,
                            name,
                            imaginary,
                        }
                    })
                    .collect()
            },
        )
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

    // The HUD's point group and space group describe the working structure.
    // Never infer a match from a frame number, task or trajectory length.
    pub(super) fn show_working_symmetry(&self) -> bool {
        if self.live_md().is_some()
            || self.geometry_gesture_start().is_some()
            || self.minimum_pose().is_some()
        {
            return false;
        }
        if self.show_working {
            return true;
        }
        let (super::InspectorPage::Compute, Some(result)) = (self.page, &self.compute_result)
        else {
            return true;
        };
        if self.mode_animating
            || (self.mode_phase != 0.
                && self.mode_amplitude != 0.
                && result
                    .modes
                    .get(self.active_mode)
                    .is_some_and(|m| !m.displacements.is_empty()))
        {
            return false;
        }
        self.frame_matches_working()
    }

    pub(in super::super) fn frame_matches_working(&self) -> bool {
        let Some(result) = &self.compute_result else {
            return true;
        };
        let Some(frame) = result.current_frame() else {
            return true;
        };
        // Like the viewport, retain the comparison across camera motion.
        let key = (
            self.geometry_state_id,
            self.compute_result_rev,
            result.active_frame,
        );
        cached(&self.view_cache.frame_matches_working, key, || {
            let source = self.pre_apply_structure.as_ref().unwrap_or(&self.structure);
            frame.cell.or(source.cell) == self.structure.cell
                && frame
                    .coords
                    .iter()
                    .copied()
                    .eq(self.structure.atoms.iter().map(|a| a.xyz))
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

    pub(in super::super) fn steric_center(&self) -> Option<usize> {
        let (id, s) = self.analysis_source();
        self.buried_contributors
            .as_ref()
            .map(|set| set.center)
            .or(self.buried_center_atom)
            .filter(|&i| i < s.atoms.len())
            .or_else(|| {
                self.selection
                    .first()
                    .copied()
                    .filter(|&i| i < s.atoms.len())
            })
            .or_else(|| {
                cached(&self.view_cache.buried_center, id, || {
                    analyze::default_buried_center(s)
                })
            })
    }

    /// Use selection consumes the selected sites as contributors. A ligand
    /// selection starts with the clicked donor or carbon, not its metal.
    pub(in super::super) fn buried_selection_center(&self) -> Result<usize, &'static str> {
        use super::super::structure::is_metal_element;

        let center = self.steric_center().ok_or("Choose a center.")?;
        if self.buried_contributors.is_some()
            || self.buried_center_atom.is_some()
            || self.selection.is_empty()
        {
            return Ok(center);
        }
        let (id, s) = self.analysis_source();
        let metal = |i: usize| s.atoms.get(i).is_some_and(|a| is_metal_element(&a.element));
        if metal(center) {
            return Ok(center);
        }
        let mut cache = self.view_cache.ligand_center.borrow_mut();
        if let Some(((rev, sites), result)) = cache.as_ref()
            && *rev == id
            && *sites == self.selection
        {
            return *result;
        }
        let result = if !s.has_metals() {
            Ok(center)
        } else {
            let mut metals = self.selection.iter().copied().filter(|&i| metal(i));
            if let Some(first) = metals.next() {
                if metals.next().is_none() {
                    Ok(first)
                } else {
                    Err("Pin a center first. Multiple metals selected.")
                }
            } else {
                let graph = s.with_displayed_bonds().adjacency();
                let mut neighbors = self
                    .selection
                    .iter()
                    .filter_map(|&i| graph.get(i))
                    .flatten()
                    .copied()
                    .filter(|&i| metal(i));
                match neighbors.next() {
                    Some(first) if neighbors.all(|i| i == first) => Ok(first),
                    Some(_) => {
                        Err("Pin a center first. The selected atoms contact multiple metals.")
                    }
                    None => Err("Pin a center first. No metal is bonded to the selected atoms."),
                }
            }
        };
        *cache = Some(((id, self.selection.clone()), result));
        result
    }

    pub(in super::super) fn solid_angle_result(&self) -> Result<Arc<solid::SolidAngle>, String> {
        let (id, s) = self.analysis_source();
        let center = self.steric_center().ok_or("Choose a center.")?;
        let key = (
            id,
            center,
            self.buried_include_h,
            self.active_contributors().cloned(),
        );
        cached(&self.view_cache.solid_angle, key, || {
            solid::measure(s, center, self.buried_include_h, self.active_contributors())
                .map(Arc::new)
        })
    }

    pub(in super::super) fn buried_volume_result(&self) -> Option<Arc<BuriedVolumeResult>> {
        let (id, s) = self.analysis_source();
        let center = self.steric_center()?;
        let key = (
            id,
            center,
            self.buried_radius_a.to_bits(),
            self.buried_include_h,
            self.active_contributors().cloned(),
        );
        cached(&self.view_cache.buried_volume, key, || {
            analyze::compute_buried_volume(
                s,
                center,
                self.buried_radius_a,
                1.17,
                self.buried_include_h,
                self.active_contributors(),
            )
            .map(Arc::new)
        })
    }

    pub(in super::super) fn tolman_target(&self) -> tolman::Target {
        let (geometry, s) = self.analysis_source();
        let contributors = self.active_contributors();
        if let Some(target) = &self.minimum_target
            && target.geometry == geometry
            && target.contributors.as_ref() == contributors
        {
            return target.clone();
        }
        let phosphorus = |i: usize| s.atoms.get(i).is_some_and(|a| a.element == "P");
        let metal = |i: usize| {
            s.atoms
                .get(i)
                .is_some_and(|a| super::super::structure::is_metal_element(&a.element))
        };
        let selected = match self.selection.as_slice() {
            &[m, p] | &[p, m] if phosphorus(p) && metal(m) => Some((p, Some(m))),
            &[.., p] if phosphorus(p) => Some((p, None)),
            _ => None,
        };
        tolman::Target {
            geometry,
            selected,
            contributors: contributors.cloned(),
        }
    }

    pub(in super::super) fn tolman_cone(&self) -> tolman::Outcome {
        let target = self.tolman_target();
        let selected = target.selected;
        let key = (target, self.tolman_observed);
        // Toggling the two modes for comparison must not repeat the search.
        let slot = match self.tolman_mode {
            tolman::Mode::Current => &self.view_cache.tolman,
            tolman::Mode::Minimum => &self.view_cache.minimum_cone,
        };
        cached(slot, key, || {
            tolman::for_selection(
                self.analysis_source().1,
                selected,
                self.active_contributors(),
                self.tolman_observed,
                self.tolman_mode,
            )
        })
    }

    pub(in super::super) fn visible_tolman(&self) -> Option<Arc<tolman::Cone>> {
        if self.page != super::InspectorPage::Analyze
            || !self.show_tolman_cone
            || self.geometry_gesture_start().is_some()
            || self.mode_animating
        {
            return None;
        }
        self.tolman_cone()?.ok()
    }

    pub(in super::super) fn minimum_pose(&self) -> Option<Arc<Structure>> {
        if self.tolman_mode != tolman::Mode::Minimum {
            return None;
        }
        self.visible_tolman()?.pose().cloned()
    }

    // Compute compares two result frames. Analyze retains its own reference
    // and always uses the working structure.
    pub(super) fn conformer_overlay(&self) -> Option<Result<Arc<OverlayAlignment>, String>> {
        if !self.compare_conformers || self.show_working || self.conformer_ensemble.is_none() {
            return None;
        }
        let result = self.compute_result.as_ref()?;
        let first = result.frames.first()?;
        let current = self.trajectory_structure()?;
        let key = (self.compute_result_rev, result.active_frame);
        Some(cached(&self.view_cache.conformer_overlay, key, || {
            let best = self.structure_for_frame(first);
            analyze::compute_overlay_alignment(current, &best, current.conformer_heavy_fit())
                .map(Arc::new)
        }))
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

    pub(super) fn rdf_pairs(&self) -> Arc<[String]> {
        let (id, s) = self.analysis_source();
        cached(&self.view_cache.rdf_pairs, id, || {
            analyze::rdf_pair_options(s).into()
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

    pub(super) fn input_preview(&self) -> Result<Arc<[InputPreview]>, String> {
        let key = InputPreviewKey {
            geometry: self.geometry_state_id,
            input: self.input.clone(),
            compute: (
                self.compute.task,
                self.compute.max_steps(),
                self.compute.fmax(),
                self.compute.temp_k(),
            ),
            custom_md_protocol: self.compute.custom_md_protocol(),
            path: self.input_endpoints().map(|_| {
                (
                    self.neb_revision,
                    self.compute_result_rev,
                    self.neb_summary
                        .as_ref()
                        .filter(|s| s.has_ts_guess())
                        .map(|s| s.ts_image),
                    self.neb_images_input.clone(),
                )
            }),
        };
        cached(&self.view_cache.input_preview, key, || {
            self.generated_input_files()
                .map(|files| files.into_iter().map(InputPreview::new).collect())
        })
    }

    pub(super) fn zmatrix_preview(&self) -> Arc<str> {
        let (id, s) = self.analysis_source();
        cached(&self.view_cache.zmatrix_preview, id, || {
            Arc::from(zmatrix::format_zmatrix(
                &zmatrix::structure_to_zmatrix_prefix(s, zmatrix::PREVIEW_ROWS),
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
    fn input_preview_reuses_files_and_refreshes_for_settings_geometry_and_paths() {
        use crate::app::studio3d::{InputFormat, NebEndpoint};
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let first = studio.input_preview().unwrap();
        studio.selection = vec![2];
        studio.select_input_file(0);
        assert!(Arc::ptr_eq(&first, &studio.input_preview().unwrap()));
        studio.input.memory_gb = 23;
        let edited = studio.input_preview().unwrap();
        assert!(edited[0].file.text.contains("%mem=23GB"));
        handle_studio_local_action(&mut studio, Action::LoadPreset(Preset::Caffeine));
        let replaced = studio.input_preview().unwrap();
        assert_ne!(edited[0].file.text, replaced[0].file.text);
        assert_eq!(
            studio.zmatrix_preview().lines().count(),
            zmatrix::PREVIEW_ROWS
        );
        studio.input.format = InputFormat::Vasp;
        studio.compute.task = ComputeTask::GeometryOpt;
        let old = studio.input_preview().unwrap();
        studio.compute.steps_input = "91".into();
        let new = studio.input_preview().unwrap();
        assert_ne!(old[1].file.text, new[1].file.text);
        studio.compute.task = ComputeTask::MolecularDynamics;
        assert!(studio.input_preview().is_ok());
        studio.compute.md_timestep_input = "0.5".into();
        assert!(studio.input_preview().is_err());
        studio.compute.md_timestep_input = "1".into();
        assert!(studio.input_preview().is_ok());
        studio.compute.task = ComputeTask::GeometryOpt;
        studio.capture_neb_endpoint(NebEndpoint::Reactant, studio.structure.clone());
        let mut product = studio.structure.clone();
        product.atoms[0].xyz[0] += 0.3;
        studio.capture_neb_endpoint(NebEndpoint::Product, product.clone());
        studio.neb_input_mode = true;
        studio.neb_images_input = "7".into();
        let path = studio.input_preview().unwrap();
        assert!(path[0].file.text.contains("IMAGES = 5"));
        studio.neb_images_input = "9".into();
        let more = studio.input_preview().unwrap();
        assert!(more[0].file.text.contains("IMAGES = 7"));
        product.atoms[0].xyz[0] += 0.1;
        studio.capture_neb_endpoint(NebEndpoint::Product, product);
        studio.neb_input_mode = true;
        assert!(!Arc::ptr_eq(&more, &studio.input_preview().unwrap()));
    }

    #[test]
    fn preview_pages_keep_all_export_lines_and_absolute_line_numbers() {
        for count in [1, INPUT_PAGE_ROWS, INPUT_PAGE_ROWS + 1, 2000] {
            let text = "C 0 0 0\n".repeat(count);
            let preview = InputPreview::new(GeneratedFile {
                name: "sample.xyz".into(),
                text: text.clone(),
                warnings: vec![],
            });
            assert_eq!(preview.pages.len(), count.div_ceil(INPUT_PAGE_ROWS));
            assert_eq!(preview.file.text, text);
            let lines = (0..preview.pages.len()).flat_map(|i| preview.lines(i));
            assert!(lines.eq(text.lines().enumerate().map(|(i, line)| (i + 1, line))));
        }
    }

    #[test]
    fn atom_table_reuses_matches_and_refreshes_after_replacement_and_undo() {
        let mut studio = Studio::new(None, Structure::preset(Preset::NaCl), None, None, [2, 1, 1]);
        assert!(studio.filtered_atom_indices().is_none());
        studio.atom_filter = " L ".into();
        let chlorine = studio.filtered_atom_indices().unwrap();
        assert_eq!(chlorine.len(), 4);
        studio.atom_filter = "l".into();
        studio.selection = vec![2, 0];
        assert!(Arc::ptr_eq(
            &chlorine,
            &studio.filtered_atom_indices().unwrap()
        ));
        handle_studio_local_action(&mut studio, Action::LoadPreset(Preset::Silicon));
        assert!(studio.filtered_atom_indices().unwrap().is_empty());
        handle_studio_local_action(&mut studio, Action::Undo);
        assert_eq!(studio.filtered_atom_indices().unwrap(), chlorine);
        handle_studio_local_action(&mut studio, Action::BakeSupercell);
        studio.atom_filter = "1".into();
        let rows = studio.filtered_atom_indices().unwrap();
        assert_eq!(rows.first(), Some(&0));
        assert!(rows.contains(&9));
    }

    #[test]
    fn coordinate_slider_reuses_analysis_until_release() {
        let mut studio = Studio::new(
            None,
            Structure::preset(Preset::Caffeine),
            None,
            None,
            [1; 3],
        );
        studio.selection = vec![0, 1];
        let before = studio.analysis();
        let identity = studio.accessibility_context();
        for value in [1.60, 1.73, 1.75] {
            handle_studio_local_action(&mut studio, Action::SlideBondLength(value));
            assert!(Arc::ptr_eq(&before, &studio.analysis()));
            assert_eq!(identity, studio.accessibility_context());
            assert!(!studio.show_working_symmetry());
            assert!(
                (studio.structure.measure_distance(0, 1).unwrap() - f64::from(value)).abs() < 1e-5
            );
        }
        handle_studio_local_action(&mut studio, Action::EndSliderDrag);
        assert!(!Arc::ptr_eq(&before, &studio.analysis()));
        assert_ne!(identity, studio.accessibility_context());
        assert_eq!(studio.undo_stack.len(), 1);
    }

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
        assert!(!studio.show_working_symmetry());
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

    fn symmetry_preview(preset: Preset) -> (Studio, crate::app::studio3d::compute::ComputeResult) {
        use crate::app::studio3d::{
            InspectorPage,
            compute::{ComputeConfig, ComputeTask, run_local_calculation},
        };
        let mut studio = Studio::new(None, Structure::preset(preset), None, None, [1; 3]);
        studio.page = InspectorPage::Compute;
        let config = ComputeConfig {
            task: ComputeTask::SinglePoint,
            ..Default::default()
        };
        let result = run_local_calculation(&studio.structure, &config);
        (studio, result)
    }

    #[test]
    fn playback_reuses_mode_labels_and_scrubbing_updates_frame_displacements() {
        use crate::app::studio3d::compute::VibrationalMode;
        let (mut studio, mut result) = symmetry_preview(Preset::Ethanol);
        result.task = ComputeTask::Frequencies;
        result.modes.push(VibrationalMode {
            freq_cm1: -75.,
            ir_intensity_km_mol: Some(8.),
            displacements: vec![[0.1, 0., 0.]; studio.structure.atoms.len()],
        });
        let mut frame = result.frames[0].clone();
        frame.coords[0][0] += 0.5;
        result.frames.push(frame);
        studio.finish_compute(studio.geometry_state_id, false, Ok(result.clone()));
        let labels = |s: &Studio| s.mode_labels(s.compute_result.as_ref().unwrap());
        let shift = |s: &Studio| {
            s.frame_displacement(s.compute_result.as_ref().unwrap())
                .unwrap()
                .0
        };
        let first = labels(&studio);
        assert_eq!(
            first[0].name,
            "Mode 1 · -75.0 cm⁻¹ · Imaginary · 8.0 km/mol"
        );
        assert!(shift(&studio) < 1e-6);
        studio.mode_phase = 0.3;
        studio.compute_result.as_mut().unwrap().active_frame = 1;
        assert!(Arc::ptr_eq(&first, &labels(&studio)));
        assert!(shift(&studio) > 0.01);
        result.modes[0].freq_cm1 = 920.;
        result.active_frame = 1;
        result.frames[1] = result.frames[0].clone();
        studio.finish_compute(studio.geometry_state_id, false, Ok(result));
        assert_eq!(labels(&studio)[0].name, "Mode 1 · 920.0 cm⁻¹ · 8.0 km/mol");
        assert!(shift(&studio) < 1e-6);
    }

    #[test]
    fn conformer_comparison_tracks_the_viewed_frame_and_keeps_the_analysis_reference() {
        use crate::app::studio3d::{
            InspectorPage,
            ensemble::{ConformerEnsemble, ConformerEntry},
        };
        let (mut studio, mut result) = symmetry_preview(Preset::Ethanol);
        let original = studio.structure.clone();
        let make_frame = |dz: f64| {
            let mut frame = result.frames[0].clone();
            frame.coords[0][2] += dz;
            frame
        };
        result.frames = vec![make_frame(0.3), make_frame(0.6), make_frame(1.1)];
        result.task = ComputeTask::Conformers;
        let best = result.frames[0].coords.clone();
        let expected = |s: &Studio| {
            let mut reference = original.clone();
            reference.apply_frame(&best, None);
            analyze::compute_overlay_alignment(s.displayed_structure(), &reference, true).unwrap()
        };
        studio.finish_compute(studio.geometry_state_id, false, Ok(result));
        studio.conformer_ensemble = Some(ConformerEnsemble {
            backend_label: "Local Preview".into(),
            temperature_k: 298.,
            rotatable_bonds: 1,
            generated_starts: 3,
            entries: (0..3)
                .map(|i| ConformerEntry {
                    rank: i + 1,
                    frame_index: i,
                    rel_kcal: i as f64,
                    boltzmann_pct: 0.,
                    rmsd_to_best_ang: 0.,
                    converged: true,
                })
                .collect(),
        });
        let ghost = |studio: &Studio| {
            view::viewport(studio, CanvasTheme::Light, ColorTheme::default()).reference_overlay
        };
        handle_studio_local_action(&mut studio, Action::SnapshotReferenceOverlay);
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(2));
        handle_studio_local_action(&mut studio, Action::CompareConformerToBest);
        let third = ghost(&studio).expect("ghost for the conformer being previewed");
        let aligned = expected(&studio);
        assert!(aligned.heavy_rmsd_ang.unwrap() > 0.01);
        assert_eq!(third.heavy_rmsd_ang, aligned.heavy_rmsd_ang);
        assert_eq!(
            third.reference_in_current_frame,
            aligned.reference_in_current_frame
        );
        assert!(Arc::ptr_eq(&third, &ghost(&studio).unwrap()));
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(1));
        let second = ghost(&studio).unwrap();
        assert_ne!(second.heavy_rmsd_ang, third.heavy_rmsd_ang);
        assert_eq!(second.heavy_rmsd_ang, expected(&studio).heavy_rmsd_ang);
        assert_eq!(studio.structure, original);
        assert!(
            studio
                .compute_result
                .as_ref()
                .unwrap()
                .applied_frame
                .is_none()
        );
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Analyze));
        assert_eq!(
            studio.reference_overlay.as_ref().unwrap().structure,
            original
        );
        assert!(ghost(&studio).unwrap().all_rmsd_ang < 1e-6);
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Compute));
        handle_studio_local_action(&mut studio, Action::CompareConformerToBest);
        assert!(ghost(&studio).is_none());
    }

    #[test]
    fn hud_symmetry_tracks_the_displayed_frame_across_scrub_apply_and_revert() {
        use crate::app::studio3d::{InspectorPage, compute::ComputeTask};
        let (mut studio, mut result) = symmetry_preview(Preset::Benzene);
        let original = studio.analysis();
        assert!(original.point_group.is_some());
        let start = result.frames[0].clone();
        result.task = ComputeTask::Neb;
        result.frames = vec![start; 9];
        result.frames[4].coords[0][2] += 0.8;
        result.active_frame = 4;
        studio.finish_compute(studio.geometry_state_id, false, Ok(result));
        assert!(!studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Build));
        assert!(studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::SelectPage(InspectorPage::Compute));
        assert!(!studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(0));
        assert!(studio.show_working_symmetry());
        handle_studio_local_action(
            &mut studio,
            Action::Viewport(ViewportEvent::Orbit(4., 3., false)),
        );
        assert!(studio.show_working_symmetry());
        assert!(Arc::ptr_eq(&original, &studio.analysis()));
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(4));
        assert!(!studio.show_working_symmetry());
        assert!(!studio.can_undo());
        handle_studio_local_action(&mut studio, Action::ApplyTrajectoryFrame);
        assert!(studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(0));
        assert!(!studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::RevertTrajectory);
        assert!(studio.show_working_symmetry());
    }

    #[test]
    fn hud_symmetry_checks_the_preview_cell_even_when_no_atoms_move() {
        let (mut studio, mut result) = symmetry_preview(Preset::NaCl);
        let mut strained = result.frames[0].clone();
        result.frames[0].cell = None;
        strained.cell = studio.structure.cell;
        strained.cell.as_mut().unwrap().vectors[0][0] += 0.2;
        result.frames.push(strained);
        studio.finish_compute(studio.geometry_state_id, false, Ok(result));
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(0));
        assert!(studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(1));
        assert!(!studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::ApplyTrajectoryFrame);
        assert!(studio.show_working_symmetry());
        // The implicit cell in frame zero comes from the pre-Apply structure.
        handle_studio_local_action(&mut studio, Action::ScrubTrajectory(0));
        assert!(!studio.show_working_symmetry());
    }

    #[test]
    fn hud_symmetry_excludes_unapplied_single_frame_changes_and_paused_vibrations() {
        use crate::app::studio3d::compute::{ComputeTask, VibrationalMode};
        let (mut studio, mut result) = symmetry_preview(Preset::Benzene);
        result.task = ComputeTask::GeometryOpt;
        result.frames[0].coords[0][2] += 0.8;
        studio.finish_compute(studio.geometry_state_id, false, Ok(result));
        assert!(!studio.show_working_symmetry());

        let mut result = studio.compute_result.take().unwrap();
        result.frames[0].coords[0] = studio.structure.atoms[0].xyz;
        result.task = ComputeTask::Frequencies;
        let mut displacements = vec![[0.; 3]; studio.structure.atoms.len()];
        displacements[0][2] = 1.;
        result.modes.push(VibrationalMode {
            freq_cm1: 100.,
            ir_intensity_km_mol: None,
            displacements,
        });
        studio.finish_compute(studio.geometry_state_id, false, Ok(result));
        assert!(studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::ToggleModeAnimation);
        assert!(!studio.show_working_symmetry());
        studio.mode_phase = 1.;
        handle_studio_local_action(&mut studio, Action::ToggleModeAnimation);
        assert!(!studio.show_working_symmetry());
        handle_studio_local_action(&mut studio, Action::SelectMode(0));
        assert!(studio.show_working_symmetry());
    }

    #[test]
    fn collapsed_analyze_cards_skip_geometry_and_overlay_calculations() {
        use crate::app::studio3d::analyze::{ReferenceOverlay, TrajectoryPlotMode};
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        studio.selection = vec![0, 1];
        studio.set_reference_overlay(Some(ReferenceOverlay {
            label: "Original".into(),
            structure: studio.structure.clone(),
        }));
        studio.trajectory_plot_mode = TrajectoryPlotMode::Rdf;
        for title in [
            "Molecular & Steric Descriptors",
            "Structure Overlay & RMSD",
            "Trajectory & MD Analysis",
        ] {
            studio.collapsed_sections.insert(title);
        }
        for open in [false, true] {
            if open {
                studio.collapsed_sections.clear();
            }
            drop(view::analyze_page(&studio));
            let cache = &studio.view_cache;
            assert_eq!(cache.descriptors.borrow().is_some(), open);
            assert_eq!(cache.sterimol.borrow().is_some(), open);
            assert_eq!(cache.buried_volume.borrow().is_some(), open);
            assert_eq!(cache.tolman.borrow().is_some(), open);
            assert!(cache.solid_angle.borrow().is_none());
            assert_eq!(cache.overlay_alignment.borrow().is_some(), open);
            assert_eq!(cache.rdf_pairs.borrow().is_some(), open);
            assert_eq!(cache.rdf.borrow().is_some(), open);
        }
    }

    #[test]
    fn rdf_options_follow_structure_replacement_and_undo() {
        let mut studio = Studio::new(None, Structure::preset(Preset::Ethanol), None, None, [1; 3]);
        let pairs = studio.rdf_pairs();
        assert!(pairs.iter().any(|pair| pair == "C–O"));
        studio.selection = vec![0, 1];
        assert!(Arc::ptr_eq(&pairs, &studio.rdf_pairs()));
        handle_studio_local_action(&mut studio, Action::LoadPreset(Preset::Caffeine));
        assert!(studio.rdf_pairs().iter().any(|pair| pair == "N–O"));
        handle_studio_local_action(&mut studio, Action::Undo);
        assert_eq!(pairs, studio.rdf_pairs());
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
