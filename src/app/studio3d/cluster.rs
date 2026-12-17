//! Session clipboard, slab placement preview and camera-independent rigid edits.
use super::{
    AdsorbateSite, InspectorPage, Structure, Studio, Tool, plural, structure::SurfaceCluster,
};
use reshiki::materials3d::{SurfaceSite, SurfaceSiteKind};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformAxis {
    X,
    Y,
    Z,
    Normal,
}

impl TransformAxis {
    pub(super) const ALL: [Self; 4] = [Self::X, Self::Y, Self::Z, Self::Normal];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::Normal => "Normal",
        }
    }
}

pub(super) struct PendingCluster {
    pub(super) cluster: Arc<SurfaceCluster>,
    pub(super) height: String,
    pub(super) tilt: String,
    pub(super) azimuth: String,
    pub(super) site: AdsorbateSite,
    /// User-picked markers stay pinned across edits to the pose. None selects a free site.
    pub(super) selected_site: Option<usize>,
    pub(super) sites: Arc<[SurfaceSite]>,
    /// Resolved placement base, even when the slab is too large for markers.
    pub(super) target: Option<[f64; 3]>,
    pub(super) positions: Result<Vec<[f64; 3]>, String>,
}

fn finite(input: &str) -> Option<f64> {
    input.trim().parse::<f64>().ok().filter(|x| x.is_finite())
}

impl PendingCluster {
    pub(super) fn shows(&self, kind: SurfaceSiteKind) -> bool {
        self.site
            == match kind {
                SurfaceSiteKind::Top => AdsorbateSite::Top,
                SurfaceSiteKind::Bridge => AdsorbateSite::Bridge,
                SurfaceSiteKind::HollowFcc
                | SurfaceSiteKind::HollowHcp
                | SurfaceSiteKind::Hollow4Fold => AdsorbateSite::Hollow,
            }
    }

    fn pose(&self, structure: &Structure) -> Result<([f64; 3], f64, f64), String> {
        let height = finite(&self.height)
            .filter(|v| (0.8..=5.).contains(v))
            .ok_or("Enter a height from 0.8 to 5 Å.")?;
        let tilt = finite(&self.tilt)
            .filter(|v| (-75.0..=75.0).contains(v))
            .ok_or("Enter a tilt from −75° to 75°.")?;
        let azimuth = finite(&self.azimuth).ok_or("Enter a finite azimuth in degrees.")?;
        let base = match self.selected_site {
            Some(index) => {
                self.sites
                    .get(index)
                    .ok_or("Choose an available surface site.")?
                    .position
            }
            None => {
                structure
                    .resolve_cluster_site(self.site, &self.cluster, height, tilt, azimuth)?
                    .1
            }
        };
        Ok((base, tilt, azimuth))
    }

    fn refresh(&mut self, structure: &Structure) {
        // Markers have a separate slab-size limit. The named site resolver can still place
        // the cluster on larger slabs, or report the specific reason a pose is unavailable.
        self.sites = match (
            finite(&self.height),
            finite(&self.tilt),
            finite(&self.azimuth),
        ) {
            (Some(h), Some(t), Some(a)) => structure
                .cluster_sites(&self.cluster, h, t, a)
                .map(Arc::from)
                .unwrap_or_default(),
            _ => Arc::default(),
        };
        let pose = self.pose(structure);
        self.target = pose.as_ref().ok().map(|&(base, _, _)| base);
        self.positions = pose.and_then(|(base, tilt, azimuth)| {
            structure.cluster_positions(&self.cluster, base, tilt, azimuth)
        });
    }
}

impl Studio {
    pub(super) fn paste_cluster(&mut self, cluster: Arc<SurfaceCluster>) {
        if self.structure.cell.is_some() {
            if !self.structure.is_slab() {
                self.status = "Paste into a molecule or a slab with vacuum.".into();
                return;
            }
            self.page = InspectorPage::Cell;
            self.tool = Tool::Select;
            super::apply_local_action(self, super::Action::ClearSelection);
            self.mode_animating = false;
            self.pending_cluster = Some(PendingCluster {
                cluster,
                height: "2.5".into(),
                tilt: "0".into(),
                azimuth: "0".into(),
                site: AdsorbateSite::Top,
                selected_site: None,
                sites: Arc::default(),
                target: None,
                positions: Ok(Vec::new()),
            });
            self.update_cluster_preview(|_| {});
            return;
        }
        let mut positions: Vec<_> = cluster.atoms.iter().map(|atom| atom.xyz).collect();
        if !self.structure.atoms.is_empty() {
            // Place the copy next to the target, even when the two origins are far apart.
            let bounds = |atoms: &[super::structure::Atom3]| {
                let mut min = [f64::INFINITY; 3];
                let mut max = [f64::NEG_INFINITY; 3];
                for atom in atoms {
                    for axis in 0..3 {
                        min[axis] = min[axis].min(atom.xyz[axis]);
                        max[axis] = max[axis].max(atom.xyz[axis]);
                    }
                }
                (min, max)
            };
            let (lo, hi) = bounds(&self.structure.atoms);
            let (left, right) = bounds(&cluster.atoms);
            let shift = [
                hi[0] + 4.0 - left[0],
                (lo[1] + hi[1] - left[1] - right[1]) * 0.5,
                (lo[2] + hi[2] - left[2] - right[2]) * 0.5,
            ];
            for xyz in &mut positions {
                *xyz = super::add3(*xyz, shift);
            }
        }
        if let Some(added) = self.try_edit(|s| s.insert_cluster(&cluster, positions, false)) {
            self.select_pasted(added);
        }
    }

    pub(super) fn update_cluster_preview(&mut self, change: impl FnOnce(&mut PendingCluster)) {
        let Some(pending) = &mut self.pending_cluster else {
            return;
        };
        change(pending);
        pending.refresh(&self.structure);
        self.status = match &pending.positions {
            Ok(_) => "Cluster preview · Apply to place or Esc to cancel".into(),
            Err(reason) => reason.clone(),
        };
    }

    pub(super) fn pick_cluster_site(&mut self, index: usize) {
        let Some(site) = self
            .pending_cluster
            .as_ref()
            .and_then(|p| p.sites.get(index).filter(|s| p.shows(s.kind)))
        else {
            return;
        };
        if site.occupied {
            self.status = "This site is occupied. Raise the height or choose another site.".into();
            return;
        }
        self.update_cluster_preview(|p| p.selected_site = Some(index));
    }

    pub(super) fn apply_cluster(&mut self) {
        let Some(pending) = &self.pending_cluster else {
            return;
        };
        let (base, tilt, azimuth) = match pending.pose(&self.structure) {
            Ok(pose) => pose,
            Err(reason) => {
                self.status = reason;
                return;
            }
        };
        let cluster = Arc::clone(&pending.cluster);
        if let Some(added) =
            self.try_edit(|s| s.place_cluster_at_position(&cluster, base, tilt, azimuth))
        {
            self.select_pasted(added);
        }
    }

    fn select_pasted(&mut self, added: Vec<usize>) {
        self.status = format!(
            "Pasted {} · Move selection",
            plural(added.len(), "atom", "atoms")
        );
        super::apply_local_action(self, super::Action::ClearSelection);
        self.selection = added;
        self.tool = Tool::Move;
        self.page = InspectorPage::Build;
        self.mode_animating = false;
        self.active_preset = None;
        self.show_adsorption_sites = false;
        self.sync_selection_inputs();
        self.fit_camera();
    }

    pub(super) fn transform_selected(&mut self, rotate: bool, positive: bool) {
        let axis = match self.transform_axis {
            TransformAxis::X => [1., 0., 0.],
            TransformAxis::Y => [0., 1., 0.],
            TransformAxis::Z => [0., 0., 1.],
            TransformAxis::Normal => {
                // Reciprocal c* points normal to the a–b plane. The transform normalizes it.
                let Some([_, _, normal]) = self.structure.cell.and_then(|cell| cell.reciprocal())
                else {
                    self.status = "A surface normal needs a valid unit cell.".into();
                    return;
                };
                normal
            }
        };
        let input = if rotate {
            &self.transform_angle
        } else {
            &self.transform_step
        };
        let Some(step) = finite(input).filter(|v| *v > 0.) else {
            self.status = if rotate {
                "Enter a positive rotation angle in degrees."
            } else {
                "Enter a positive movement step in Å."
            }
            .into();
            return;
        };
        let value = if positive { step } else { -step };
        let (degrees, distance) = if rotate { (value, 0.) } else { (0., value) };
        let selection = self.selection.clone();
        if let Some(n) =
            self.try_edit(|s| s.transform_selection_along(&selection, axis, degrees, distance))
        {
            self.sync_selection_inputs();
            let (verb, unit) = if rotate {
                ("Rotated", "°")
            } else {
                ("Moved", " Å")
            };
            self.status = format!(
                "{verb} {} · {} {value:+}{unit}",
                plural(n, "atom", "atoms"),
                self.transform_axis.label()
            );
        }
    }
}
