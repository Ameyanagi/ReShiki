//! Per-tab adsorption preview, site markers and placement feedback.
use super::{AdsorbateKind, AdsorbateSite, Studio};
use reshiki::materials3d::SurfaceSite;
use std::{cell::RefCell, sync::Arc};

type Cached<T> = RefCell<Option<(SurfaceKey, T)>>;
type Preview = ([f64; 3], [f64; 3], String);
type Markers = Result<Arc<[SurfaceSite]>, String>;

// Positions are in world space. Rotating, zooming and hovering change only
// the projection, so they can reuse the last calculation for this tab.
#[derive(Default)]
pub(super) struct SurfaceCache {
    preview: Cached<Option<Preview>>,
    markers: Cached<Markers>,
}

#[derive(PartialEq)]
struct SurfaceKey {
    geometry: u64,
    kind: AdsorbateKind,
    height: f64,
    tilt: f64,
    // The preview chooses one site type. The marker set contains all types.
    site: Option<AdsorbateSite>,
}

impl Studio {
    pub(super) fn adsorbate_inputs(&self) -> Result<(f64, f64), &'static str> {
        let finite = |value: &str| value.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        let height =
            finite(&self.adsorbate_height_input).ok_or("Enter a finite adsorbate height.")?;
        let tilt = finite(&self.adsorbate_tilt_input).ok_or("Enter a finite adsorbate tilt.")?;
        Ok((height.clamp(0.8, 5.), tilt.clamp(-75., 75.)))
    }

    fn cached_surface<T: Clone>(
        &self,
        cache: &Cached<T>,
        site: Option<AdsorbateSite>,
        build: impl FnOnce(f64, f64) -> T,
    ) -> Result<T, &'static str> {
        let (height, tilt) = self.adsorbate_inputs()?;
        let key = SurfaceKey {
            geometry: self.geometry_state_id,
            kind: self.adsorbate_kind,
            height,
            tilt,
            site,
        };
        if let Some((prev, value)) = &*cache.borrow()
            && *prev == key
        {
            return Ok(value.clone());
        }
        let value = build(height, tilt);
        *cache.borrow_mut() = Some((key, value.clone()));
        Ok(value)
    }

    pub(super) fn adsorption_markers(&self) -> Markers {
        self.cached_surface(&self.surface_cache.markers, None, |height, tilt| {
            self.structure
                .enumerated_adsorption_sites(height, self.adsorbate_kind, tilt)
                .map(Arc::from)
        })?
    }

    pub(super) fn adsorbate_preview(&self) -> Option<Preview> {
        let site = self.adsorbate_site;
        let kind = self.adsorbate_kind;
        self.cached_surface(&self.surface_cache.preview, Some(site), |height, tilt| {
            let (surface, base, _) = self
                .structure
                .resolve_adsorbate_site(site, kind, height, tilt)
                .ok()?;
            Some((
                surface,
                base,
                format!("{} · {} ({height:.2} Å)", site.label(), kind.label()),
            ))
        })
        .ok()
        .flatten()
    }

    pub(super) fn refresh_visible_markers(&mut self) {
        if self.show_adsorption_sites {
            self.refresh_marker_status();
        }
    }

    pub(super) fn refresh_marker_status(&mut self) {
        match self.adsorption_markers() {
            Ok(sites) => {
                self.show_adsorption_sites = true;
                let free = sites.iter().filter(|s| !s.occupied).count();
                self.status = format!(
                    "{} sites ({free} free) — use Select to place {}",
                    sites.len(),
                    self.adsorbate_kind.label()
                );
            }
            // Keep an active overlay enabled during a partial text edit.
            Err(reason) => self.status = reason,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::{Action, Preset, Structure, handle_studio_local_action};

    #[test]
    fn surface_cache_tracks_geometry_and_placement_settings_but_not_camera_motion() {
        let mut tab = Studio::new(
            None,
            Structure::preset(Preset::Pt111Slab),
            None,
            None,
            [1; 3],
        );
        let original = tab.adsorption_markers().unwrap();
        let top = tab.adsorbate_preview().unwrap();
        tab.camera.zoom *= 2.;
        assert!(Arc::ptr_eq(&original, &tab.adsorption_markers().unwrap()));
        handle_studio_local_action(&mut tab, Action::SetAdsorbateSite(AdsorbateSite::Bridge));
        let bridge = tab.adsorbate_preview().unwrap();
        assert_ne!(bridge.0, top.0);
        assert!(Arc::ptr_eq(&original, &tab.adsorption_markers().unwrap()));

        handle_studio_local_action(&mut tab, Action::SetAdsorbateHeight("2.25".into()));
        let raised = tab.adsorption_markers().unwrap();
        assert!((raised[0].position[2] - original[0].position[2] - 0.3).abs() < 1e-8);
        assert!((tab.adsorbate_preview().unwrap().1[2] - bridge.1[2] - 0.3).abs() < 1e-8);
        handle_studio_local_action(&mut tab, Action::SetAdsorbateKind(AdsorbateKind::H));
        assert!(!Arc::ptr_eq(&raised, &tab.adsorption_markers().unwrap()));
        handle_studio_local_action(&mut tab, Action::PlaceAdsorbate);
        let placed = tab.adsorption_markers().unwrap();
        assert!(tab.can_undo());
        handle_studio_local_action(&mut tab, Action::Undo);
        let undone = tab.adsorption_markers().unwrap();
        assert!(!Arc::ptr_eq(&placed, &undone));
        assert!(
            placed
                .iter()
                .zip(undone.iter())
                .any(|(a, b)| a.occupied && !b.occupied)
        );
        handle_studio_local_action(&mut tab, Action::Redo);
        let redone = tab.adsorption_markers().unwrap();
        assert!(
            placed
                .iter()
                .map(|s| s.occupied)
                .eq(redone.iter().map(|s| s.occupied))
        );
        handle_studio_local_action(&mut tab, Action::SetAdsorbateTilt("15".into()));
        assert!(!Arc::ptr_eq(&redone, &tab.adsorption_markers().unwrap()));
    }
}
