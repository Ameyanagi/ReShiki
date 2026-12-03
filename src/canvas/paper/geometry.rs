//! Retain the paper's static selection markers and tessellated scene together.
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
}

struct Entry {
    scene: Rc<[Primitive]>,
    markers: Rc<Markers>,
    view: View,
    nmr_ids: Vec<u64>,
    center: World,
    /// How far the view can pan, in pixels, before the edges need tessellating.
    margin: Vector,
    // Raster sampling is frame-local; retain the vector layers around each run.
    layers: Vec<Layer>,
    raster: Vec<models3d::PreparedRun>,
    outline: Vec<layered::RetainedGeometry>,
}

#[cfg(test)]
mod tests;

enum Layer {
    Retained(Vec<layered::RetainedGeometry>),
    Raster {
        range: std::ops::Range<usize>,
        run: usize,
    },
}

#[derive(PartialEq, Eq)]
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
        let same = self.entry.as_ref().filter(|entry| {
            Rc::ptr_eq(&entry.scene, &scene)
                && Rc::ptr_eq(&entry.markers, &markers)
                && entry.view == view
                && entry.nmr_ids == nmr_ids
        });
        let shift = same.map(|entry| entry.shift(camera));
        let reuse = same.zip(shift).is_some_and(|(entry, shift)| {
            shift.x.abs() <= entry.margin.x && shift.y.abs() <= entry.margin.y
        });
        if !reuse {
            // A drag can cross the entire viewport, including a single atom
            // with no selection outline. A resting canvas expands on first pan.
            let fraction = if shift.is_some() {
                self.margin_fraction.max(0.5)
            } else {
                self.margin_fraction
            };
            let margin = Vector::new(bounds.width * fraction, bounds.height * fraction);
            let wide = Rectangle {
                width: bounds.width + 2. * margin.x,
                height: bounds.height + 2. * margin.y,
                ..bounds
            };
            let retain = |layer: layered::Frame<'_>| {
                layer
                    .finish()
                    .into_iter()
                    .map(|geometry| geometry.cache(Group::unique(), None))
                    .collect()
            };
            let mut layers = Vec::new();
            // View/selection changes need new vector geometry, but an unchanged
            // immutable scene keeps each raster run's bounds and content hashes.
            let mut raster = self
                .entry
                .as_mut()
                .filter(|entry| Rc::ptr_eq(&entry.scene, &scene))
                .map(|entry| std::mem::take(&mut entry.raster))
                .unwrap_or_default();
            let mut raster_index = 0;
            let mut vector = frame.layer(margin);
            if !reviewing_pair {
                markers.draw_selection(&mut vector, camera, wide, nmr_ids);
            }
            let mut start = 0;
            for run in scene.chunk_by(|a, b| models3d::is_model(a) == models3d::is_model(b)) {
                let end = start + run.len();
                if run.first().is_some_and(models3d::is_model) {
                    layers.push(Layer::Retained(retain(vector)));
                    if raster_index == raster.len() {
                        raster.push(models3d::PreparedRun::new(run));
                    }
                    layers.push(Layer::Raster {
                        range: start..end,
                        run: raster_index,
                    });
                    raster_index += 1;
                    vector = frame.layer(margin);
                } else {
                    draw_primitives(&mut vector, run, camera, wide, 0.);
                }
                start = end;
            }
            layers.push(Layer::Retained(retain(vector)));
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
                markers: markers.clone(),
                view,
                nmr_ids: nmr_ids.to_vec(),
                center: camera.center,
                margin,
                layers,
                raster,
            });
        }
        if let Some(entry) = self.entry.as_mut() {
            let shift = entry.shift(camera);
            for layer in &entry.layers {
                match layer {
                    Layer::Retained(geometry) => frame.retained(geometry, shift),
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
                entry
                    .layers
                    .iter()
                    .filter_map(|layer| match layer {
                        Layer::Retained(geometry) => Some(geometry),
                        Layer::Raster { .. } => None,
                    })
                    .flatten()
                    .chain(&entry.outline)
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
