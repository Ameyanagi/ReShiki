//! Retain selection markers separately from the paper's tessellated scene.
//!
//! Panning reuses the tessellation, shifted: the first pan at a zoom level
//! tessellates half a view beyond each edge, so later pans within that margin
//! draw nothing new.
use super::super::{Camera, World, layered, markers::Markers, models3d, render::draw_primitives};
use iced::{Rectangle, Vector};
use reshiki::scene::Primitive;
use std::rc::Rc;

#[derive(Default)]
pub(in crate::canvas) struct SceneGeometryCache {
    entry: Option<Entry>,
    /// Extra viewports to prepare on each edge before the first shift.
    margin_fraction: f32,
    selection: Option<crate::canvas::SelectionBox>,
    /// Prepared raster runs for the first draw of this scene, one per run.
    seed: Option<Seed>,
    /// Interior vector bands for the first draw of this scene in the same view.
    bands: Option<Bands>,
}

/// A scene and the resting prepared run, if any, for each of its raster runs.
type Seed = (Rc<[Primitive]>, Vec<Option<models3d::PreparedRun>>);

/// The resting view's geometry for each vector run of `scene`, where that run
/// lies between two raster runs and the resting scene had it unchanged.
struct Bands {
    scene: Rc<[Primitive]>,
    view: View,
    center: World,
    margin: Vector,
    layers: Vec<Option<Vec<layered::RetainedGeometry>>>,
}

struct Entry {
    scene: Rc<[Primitive]>,
    markers: Option<MarkerLayer>,
    view: View,
    center: World,
    /// How far the view can pan, in pixels, before the edges need tessellating.
    margin: Vector,
    // Raster sampling is frame-local; retain the vector layers around each run.
    layers: Vec<Layer>,
    raster: Vec<models3d::PreparedRun>,
    outline: Vec<layered::RetainedGeometry>,
}

struct MarkerLayer {
    source: Rc<Markers>,
    nmr_ids: Vec<u64>,
    geometry: Vec<layered::RetainedGeometry>,
}

#[cfg(test)]
mod tests;

enum Layer {
    Retained {
        range: std::ops::Range<usize>,
        geometry: Vec<layered::RetainedGeometry>,
    },
    Raster {
        range: std::ops::Range<usize>,
        run: usize,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct View {
    zoom: u32,
    bounds: [u32; 4],
    frame: layered::FrameKey,
    reviewing_pair: bool,
}

impl Entry {
    fn shift(&self, camera: Camera) -> Vector {
        Vector::new(
            (self.center.x - camera.center.x) * camera.zoom,
            (self.center.y - camera.center.y) * camera.zoom,
        )
    }
}

impl SceneGeometryCache {
    pub(super) fn with_pan_margin() -> Self {
        Self {
            margin_fraction: 0.5,
            ..Self::default()
        }
    }

    pub(in crate::canvas) fn for_figure(selection: Option<crate::canvas::SelectionBox>) -> Self {
        Self {
            margin_fraction: 1.,
            selection,
            ..Self::default()
        }
    }

    /// Replay handles at their original paint position, above the editor overlays.
    pub(super) fn draw_outline(&self, frame: &mut layered::Frame<'_>, camera: Camera) {
        if let Some(entry) = &self.entry
            && !entry.outline.is_empty()
        {
            frame.retained(&entry.outline, entry.shift(camera));
        }
    }

    pub(super) fn draw_markers(
        &mut self,
        frame: &mut layered::Frame<'_>,
        markers: Rc<Markers>,
        camera: Camera,
        bounds: Rectangle,
    ) {
        self.margin_fraction = self.margin_fraction.max(0.5);
        let scene = self
            .entry
            .as_ref()
            .filter(|entry| entry.scene.is_empty())
            .map(|entry| entry.scene.clone())
            .unwrap_or_default();
        self.draw(frame, (markers, scene), (camera, bounds), None, &[], false);
    }

    /// Before a fragment band first draws, copy the resting scene's prepared
    /// raster runs that `scene` repeats exactly, in order. Their bounds and
    /// hashes depend only on the primitives; sampling stays per frame. The
    /// resting cache is only read. Returns how many runs were found.
    pub(in crate::canvas) fn adopt(&mut self, scene: &Rc<[Primitive]>, resting: &Self) -> usize {
        let Some(entry) = resting.entry.as_ref().filter(|_| self.entry.is_none()) else {
            return 0;
        };
        let mut rest = entry.layers.iter().filter_map(|layer| match layer {
            Layer::Raster { range, run } => {
                Some((entry.scene.get(range.clone())?, entry.raster.get(*run)?))
            }
            Layer::Retained { .. } => None,
        });
        let chunks: Vec<_> = scene
            .chunk_by(|a, b| models3d::is_model(a) == models3d::is_model(b))
            .collect();
        // Only adopt interior bands. Removing a figure can change the
        // first and last runs at the boundary of the fragment.
        let last = chunks.len().saturating_sub(1);
        let mut interior = entry
            .layers
            .get(1..entry.layers.len().saturating_sub(1))
            .unwrap_or_default()
            .iter()
            .filter_map(|layer| match layer {
                Layer::Retained { range, geometry } => {
                    Some((entry.scene.get(range.clone())?, geometry))
                }
                Layer::Raster { .. } => None,
            });
        let layers: Vec<_> = chunks
            .iter()
            .enumerate()
            .filter(|(_, run)| !run.first().is_some_and(models3d::is_model))
            .map(|(k, run)| {
                if k == 0 || k == last {
                    return None;
                }
                let mut ahead = interior.clone();
                let (_, geometry) = ahead
                    .find(|(primitives, _)| primitives.len() == run.len() && primitives == run)?;
                interior = ahead;
                Some(geometry.clone())
            })
            .collect();
        self.bands = layers.iter().any(Option::is_some).then(|| Bands {
            scene: scene.clone(),
            view: entry.view,
            center: entry.center,
            margin: entry.margin,
            layers,
        });
        let runs: Vec<_> = chunks
            .into_iter()
            .filter(|run| run.first().is_some_and(models3d::is_model))
            .map(|run| {
                let mut ahead = rest.clone();
                let (_, prepared) = ahead
                    .find(|(primitives, _)| primitives.len() == run.len() && *primitives == run)?;
                rest = ahead;
                Some(prepared.clone())
            })
            .collect();
        let found = runs.iter().flatten().count();
        self.seed = (found > 0).then(|| (scene.clone(), runs));
        found
    }

    pub(in crate::canvas) fn draw(
        &mut self,
        frame: &mut layered::Frame<'_>,
        rendered: (Rc<Markers>, Rc<[Primitive]>),
        view: (Camera, Rectangle),
        drag_origin: Option<Camera>,
        nmr_ids: &[u64],
        reviewing_pair: bool,
    ) {
        use iced::advanced::graphics::cache::{Cached, Group};
        let (markers, scene) = rendered;
        let (camera, bounds) = view;
        let view = View {
            zoom: camera.zoom.to_bits(),
            bounds: [
                bounds.x.to_bits(),
                bounds.y.to_bits(),
                bounds.width.to_bits(),
                bounds.height.to_bits(),
            ],
            frame: frame.key(),
            reviewing_pair,
        };
        let same = self
            .entry
            .as_ref()
            .filter(|entry| Rc::ptr_eq(&entry.scene, &scene) && entry.view == view);
        let shift = same.map(|entry| entry.shift(camera));
        let reuse = same.zip(shift).is_some_and(|(entry, shift)| {
            shift.x.abs() <= entry.margin.x && shift.y.abs() <= entry.margin.y
        });
        let retain = |layer: layered::Frame<'_>| {
            layer
                .finish()
                .into_iter()
                .map(|geometry| geometry.cache(Group::unique(), None))
                .collect()
        };
        if !reuse {
            // A drag can cross the entire viewport, including a single atom
            // with no selection outline. A resting canvas expands on first pan.
            let fraction = if shift.is_some() {
                self.margin_fraction.max(0.5)
            } else {
                self.margin_fraction
            };
            // Reused bands keep the resting view's tessellated extent.
            let bands = self.bands.take().filter(|bands| {
                Rc::ptr_eq(&bands.scene, &scene)
                    && bands.view == view
                    && bands.center == camera.center
            });
            let margin = bands.as_ref().map_or(
                Vector::new(bounds.width * fraction, bounds.height * fraction),
                |bands| bands.margin,
            );
            let mut bands = bands
                .map(|bands| bands.layers)
                .unwrap_or_default()
                .into_iter();
            let mut reused = None;
            let wide = Rectangle {
                width: bounds.width + 2. * margin.x,
                height: bounds.height + 2. * margin.y,
                ..bounds
            };
            let mut layers = Vec::new();
            // View changes need new vector geometry, but an unchanged
            // immutable scene keeps each raster run's bounds and content hashes.
            let mut raster = self
                .entry
                .as_mut()
                .filter(|entry| Rc::ptr_eq(&entry.scene, &scene))
                .map(|entry| std::mem::take(&mut entry.raster))
                .unwrap_or_default();
            let mut raster_index = 0;
            let mut seed = self
                .seed
                .take()
                .filter(|(seeded, _)| Rc::ptr_eq(seeded, &scene))
                .map(|(_, runs)| runs)
                .unwrap_or_default()
                .into_iter();
            let mut vector = frame.layer(margin);
            let mut start = 0;
            let mut band = 0;
            for run in scene.chunk_by(|a, b| models3d::is_model(a) == models3d::is_model(b)) {
                let end = start + run.len();
                if run.first().is_some_and(models3d::is_model) {
                    layers.push(Layer::Retained {
                        range: band..start,
                        geometry: reused.take().unwrap_or_else(|| retain(vector)),
                    });
                    band = end;
                    let seeded = seed.next().flatten();
                    if raster_index == raster.len() {
                        raster.push(seeded.unwrap_or_else(|| models3d::PreparedRun::new(run)));
                    }
                    layers.push(Layer::Raster {
                        range: start..end,
                        run: raster_index,
                    });
                    raster_index += 1;
                    vector = frame.layer(margin);
                } else {
                    // Only an interior band after a raster run.
                    reused = bands.next().flatten().filter(|_| !layers.is_empty());
                    if reused.is_none() {
                        draw_primitives(&mut vector, run, camera, wide, 0.);
                    }
                }
                start = end;
            }
            layers.push(Layer::Retained {
                range: band..start,
                geometry: reused.take().unwrap_or_else(|| retain(vector)),
            });
            let outline = self
                .selection
                .map(|selection| {
                    let mut layer = frame.layer(margin);
                    selection.with_view(camera, wide).draw(&mut layer, 0.);
                    retain(layer)
                })
                .unwrap_or_default();
            self.entry = Some(Entry {
                outline,
                scene: scene.clone(),
                markers: None,
                view,
                center: camera.center,
                margin,
                layers,
                raster,
            });
        }
        if let Some(entry) = self.entry.as_mut() {
            let shift = entry.shift(camera);
            if !reviewing_pair && markers.has_selection_ink() {
                if entry.markers.as_ref().is_none_or(|layer| {
                    !Rc::ptr_eq(&layer.source, &markers) || layer.nmr_ids != nmr_ids
                }) {
                    // The document may already have panned inside its margin.
                    // Rebuild highlights in the original camera, then shift both once.
                    let wide = Rectangle {
                        width: bounds.width + 2. * entry.margin.x,
                        height: bounds.height + 2. * entry.margin.y,
                        ..bounds
                    };
                    let mut layer = frame.layer(entry.margin);
                    let original = Camera {
                        center: entry.center,
                        ..camera
                    };
                    markers.draw_with_nmr(&mut layer, original, wide, true, nmr_ids);
                    entry.markers = Some(MarkerLayer {
                        source: markers,
                        nmr_ids: nmr_ids.to_vec(),
                        geometry: retain(layer),
                    });
                }
                if let Some(layer) = &entry.markers {
                    frame.retained(&layer.geometry, shift);
                }
            } else {
                entry.markers = None;
            }
            for layer in &entry.layers {
                match layer {
                    Layer::Retained { geometry, .. } => frame.retained(geometry, shift),
                    Layer::Raster { range, run } => {
                        // Both indices are authored together for this immutable
                        // scene; checked access keeps their pairing explicit.
                        if let (Some(prepared), Some(primitives)) =
                            (entry.raster.get_mut(*run), entry.scene.get(range.clone()))
                        {
                            prepared.draw(frame, primitives, camera, bounds, 1., drag_origin);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
impl SceneGeometryCache {
    /// These are the two inputs iced_wgpu's triangle storage checks before
    /// writing a cached vertex/index batch. A camera change only writes uniforms.
    pub(in crate::canvas) fn gpu_batches(
        &self,
    ) -> Vec<(
        iced::advanced::graphics::mesh::Id,
        *const [iced::advanced::graphics::mesh::Mesh],
    )> {
        self.entry
            .iter()
            .flat_map(|entry| {
                entry.markers.iter().flat_map(|m| &m.geometry).chain(
                    entry
                        .layers
                        .iter()
                        .filter_map(|layer| match layer {
                            Layer::Retained { geometry, .. } => Some(geometry),
                            Layer::Raster { .. } => None,
                        })
                        .flatten()
                        .chain(&entry.outline),
                )
            })
            .filter_map(|geometry| {
                let layered::RetainedGeometry::Primary(cache) = geometry else {
                    return None;
                };
                let batch = cache.meshes.as_ref()?;
                Some((batch.id(), batch.batch() as *const [_]))
            })
            .collect()
    }
}
