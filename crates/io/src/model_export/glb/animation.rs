//! Animated path geometry with instanced spheres and cylinders and core glTF keyframes.
use super::{MAX_BINARY_BYTES, Material, Mesh, cylinder, material_value, package, sphere};
use reshiki_model::models3d::export_geometry::Geometry;
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Color = [u8; 3];
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shape {
    Ball,
    Bond,
}

#[derive(Clone, Copy)]
struct Pose {
    translation: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 3],
}
impl Pose {
    const HIDDEN: Self = Self {
        translation: [0.; 3],
        rotation: [0., 0., 0., 1.],
        scale: [0.; 3],
    };
    fn ball(center: [f32; 3], radius: f32) -> Self {
        Self {
            translation: metres(center),
            scale: metres([radius; 3]),
            ..Self::HIDDEN
        }
    }
    fn stick(start: [f32; 3], end: [f32; 3], radius: f32) -> Option<Self> {
        let [x, y, z] = super::zip(end, start, |a, b| a - b);
        let length = x.hypot(y).hypot(z);
        if length <= 1e-7 {
            return None;
        }
        // Rotate the template's +Z axis onto this (possibly antiparallel) bond.
        let azimuth = y.atan2(x);
        let (sin, cos) = (0.5 * x.hypot(y).atan2(z)).sin_cos();
        Some(Self {
            translation: metres(start),
            rotation: [-azimuth.sin() * sin, azimuth.cos() * sin, 0., cos],
            scale: metres([radius, radius, length]),
        })
    }
}
fn metres(p: [f32; 3]) -> [f32; 3] {
    p.map(|v| v * super::METRES_PER_ANGSTROM as f32)
}

/// Frames arrive in presentation order. Geometry can change bond count or element
/// colors between steps. Tracks sharing a primitive and color share one mesh.
#[derive(Default)]
pub struct AnimatedGlb {
    times: Vec<f32>,
    tracks: BTreeMap<(Shape, Color, usize), Vec<(usize, Pose)>>,
    glossy: bool,
}

impl AnimatedGlb {
    /// Add a changed geometry at its time in seconds (the first starts at zero).
    pub fn frame(&mut self, time: f32, geometry: Geometry) -> Result<(), String> {
        if !time.is_finite() || self.times.last().map_or(time != 0., |&t| time <= t) {
            return Err("Invalid GLB animation time.".into());
        }
        let frame = self.times.len();
        self.times.push(time);
        self.glossy = geometry.glossy;
        let mut counts = BTreeMap::new();
        let mut add = |shape, color, pose| {
            let ordinal = counts.entry((shape, color)).or_insert(0);
            self.tracks
                .entry((shape, color, *ordinal))
                .or_default()
                .push((frame, pose));
            *ordinal += 1;
        };
        for ball in geometry.balls {
            add(
                Shape::Ball,
                ball.color,
                Pose::ball(ball.center, ball.radius),
            );
        }
        // An IRC carries coordinates and bonds only, never crystallographic displacement tensors.
        if !geometry.ellipsoids.is_empty() {
            return Err("Thermal tensors are unavailable for path animations.".into());
        }
        for bond in geometry.bonds {
            for (a, b, color) in [
                (bond.start, bond.middle, bond.start_color),
                (bond.middle, bond.end, bond.end_color),
            ] {
                if let Some(pose) = Pose::stick(a, b, bond.radius) {
                    add(Shape::Bond, color, pose);
                }
            }
        }
        if self
            .tracks
            .len()
            .saturating_mul(self.times.len())
            .saturating_mul(40)
            > MAX_BINARY_BYTES
        {
            return Err("The animation exceeds the GLB mesh limit.".into());
        }
        Ok(())
    }

    /// Finish the timed clip, with optional rotation around screen Y. The scene's
    /// default pose is the requested poster key even in viewers without playback.
    pub fn finish(
        mut self,
        duration: f32,
        degrees_per_second: f32,
        poster: usize,
        canceled: impl Fn() -> bool,
    ) -> Result<Option<Vec<u8>>, String> {
        if self.tracks.is_empty()
            || !duration.is_finite()
            || !degrees_per_second.is_finite()
            || self.times.last().is_none_or(|&t| t >= duration)
            || poster >= self.times.len()
        {
            return Err("Invalid GLB animation duration or poster.".into());
        }
        let mut data = Buffers::default();
        // A terminal key includes the final frame's full display interval.
        self.times.push(duration);

        let mut meshes = BTreeMap::new();
        let mut shapes = BTreeMap::new();
        let mut colors = BTreeMap::new();
        let mut materials = vec![];
        let mut definitions = vec![];
        let mut nodes = vec![json!({})];
        let mut clip = Clip::default();
        for ((shape, color, _), keys) in self.tracks {
            if canceled() {
                return Ok(None);
            }
            let mesh = *meshes.entry((shape, color)).or_insert_with(|| {
                let (position, normal, indices) = *shapes.entry(shape).or_insert_with(|| {
                    let template = match shape {
                        Shape::Ball => sphere(),
                        Shape::Bond => cylinder(),
                    };
                    data.template(template)
                });
                let material = *colors.entry(color).or_insert_with(|| {
                    materials.push(material_value(Material::Fill(color), !self.glossy));
                    materials.len() - 1
                });
                definitions.push(json!({
                    "primitives": [{
                        "attributes": { "POSITION": position, "NORMAL": normal },
                        "indices": indices,
                        "material": material
                    }]
                }));
                definitions.len() - 1
            });
            let mut poses = vec![Pose::HIDDEN; self.times.len()];
            for (frame, pose) in keys {
                if let Some(slot) = poses.get_mut(frame) {
                    *slot = pose;
                }
            }
            let last = poses.iter().rev().nth(1).copied().unwrap_or(Pose::HIDDEN);
            if let Some(end) = poses.last_mut() {
                *end = last;
            }
            let static_pose = poses.get(poster).ok_or("Missing poster frame")?;
            let node = nodes.len();
            nodes.push(json!({"mesh":mesh,"translation":static_pose.translation,"rotation":static_pose.rotation,"scale":static_pose.scale}));
            clip.changed(
                &mut data,
                &self.times,
                node,
                "translation",
                poses.iter().map(|p| p.translation),
                static_pose.translation,
            );
            clip.changed(
                &mut data,
                &self.times,
                node,
                "rotation",
                poses.iter().map(|p| p.rotation),
                static_pose.rotation,
            );
            clip.changed(
                &mut data,
                &self.times,
                node,
                "scale",
                poses.iter().map(|p| p.scale),
                static_pose.scale,
            );
        }
        // Quaternion interpolation needs intermediate keys for whole turns.
        let degrees = duration * degrees_per_second;
        let steps = (degrees.abs() / 90.).ceil().clamp(1., 1024.) as usize;
        if degrees != 0. || clip.channels.is_empty() {
            let times: Vec<_> = (0..=steps)
                .map(|i| duration * i as f32 / steps as f32)
                .collect();
            let input = data.times(&times);
            let rotations = times.iter().map(|t| {
                let (s, c) = (0.5 * (t * degrees_per_second).to_radians()).sin_cos();
                [0., s, 0., c]
            });
            let output = data.floats(rotations);
            clip.channel(input, output, 0, "rotation", "LINEAR");
        }
        let children: Vec<_> = (1..nodes.len()).collect();
        if let Some(root) = nodes.first_mut() {
            *root = json!({"name":"Reaction path","children":children});
        }
        let document = json!({
            "asset": { "version": "2.0", "generator": "ReShiki" },
            "scene": 0, "scenes": [{ "nodes": [0] }],
            "nodes": nodes, "meshes": definitions, "materials": materials,
            "animations": [{
                "name": "Reaction path", "channels": clip.channels, "samplers": clip.samplers
            }],
            "buffers": [{ "byteLength": data.binary.len() }],
            "bufferViews": data.views, "accessors": data.accessors
        });
        if canceled() {
            return Ok(None);
        }
        package(document, data.binary).map(Some)
    }
}

#[derive(Default)]
struct Clip {
    channels: Vec<Value>,
    samplers: Vec<Value>,
    geometry_time: Option<usize>,
}
impl Clip {
    fn channel(
        &mut self,
        input: usize,
        output: usize,
        node: usize,
        path: &str,
        interpolation: &str,
    ) {
        self.channels
            .push(json!({"sampler":self.samplers.len(),"target":{"node":node,"path":path}}));
        self.samplers
            .push(json!({"input":input,"output":output,"interpolation":interpolation}));
    }
    fn changed<const N: usize>(
        &mut self,
        data: &mut Buffers,
        times: &[f32],
        node: usize,
        path: &str,
        values: impl Iterator<Item = [f32; N]> + Clone,
        poster: [f32; N],
    ) {
        if values.clone().any(|v| v != poster) {
            let input = *self.geometry_time.get_or_insert_with(|| data.times(times));
            self.channel(input, data.floats(values), node, path, "STEP");
        }
    }
}
#[derive(Default)]
struct Buffers {
    binary: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}
impl Buffers {
    fn accessor(&mut self, start: usize, component: u32, kind: &str, count: usize) -> usize {
        let value = json!({
            "bufferView": self.views.len(), "componentType": component,
            "type": kind, "count": count
        });
        self.views
            .push(json!({"buffer":0,"byteOffset": start,"byteLength":self.binary.len()-start}));
        self.accessors.push(value);
        while !self.binary.len().is_multiple_of(4) {
            self.binary.push(0);
        }
        self.accessors.len() - 1
    }
    fn floats<const N: usize>(&mut self, values: impl IntoIterator<Item = [f32; N]>) -> usize {
        let start = self.binary.len();
        for row in values {
            for v in row {
                self.binary.extend_from_slice(&v.to_le_bytes());
            }
        }
        let kind = match N {
            1 => "SCALAR",
            3 => "VEC3",
            _ => "VEC4",
        };
        self.accessor(start, 5126, kind, (self.binary.len() - start) / (4 * N))
    }
    fn times(&mut self, times: &[f32]) -> usize {
        let i = self.floats(times.iter().map(|&t| [t]));
        if let Some(a) = self.accessors.get_mut(i) {
            a["min"] = json!([times.first()]);
            a["max"] = json!([times.last()]);
        }
        i
    }
    fn template(&mut self, mesh: Mesh) -> (usize, usize, usize) {
        let position = self.floats(mesh.vertices.iter().map(|v| v.position));
        if let Some(a) = self.accessors.get_mut(position) {
            let mut min = [f32::INFINITY; 3];
            let mut max = [f32::NEG_INFINITY; 3];
            for v in &mesh.vertices {
                min = super::zip(min, v.position, f32::min);
                max = super::zip(max, v.position, f32::max);
            }
            a["min"] = json!(min);
            a["max"] = json!(max);
        }
        if let Some(v) = self.views.last_mut() {
            v["target"] = json!(34962);
        }
        let normal = self.floats(mesh.vertices.iter().map(|v| v.normal));
        if let Some(v) = self.views.last_mut() {
            v["target"] = json!(34962);
        }
        let start = self.binary.len();
        for i in &mesh.indices {
            self.binary.extend_from_slice(&i.to_le_bytes());
        }
        let indices = self.accessor(start, 5123, "SCALAR", mesh.indices.len());
        if let Some(v) = self.views.last_mut() {
            v["target"] = json!(34963);
        }
        (position, normal, indices)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_model::models3d::export_geometry::{Ball, Stick};

    #[test]
    fn shared_geometry_with_step_keyframes_hides_broken_bonds_and_stores_the_ts_poster() {
        let mut movie = AnimatedGlb::default();
        for i in 0..3 {
            movie
                .frame(
                    i as f32,
                    Geometry {
                        balls: vec![
                            Ball {
                                center: [i as f32, 0., 0.],
                                radius: 0.5,
                                color: [170; 3]
                            };
                            2
                        ],
                        bonds: if i == 1 {
                            vec![]
                        } else {
                            vec![Stick {
                                start: [0.; 3],
                                middle: [0., 0., -0.5],
                                end: [0., 0., -1.],
                                radius: 0.1,
                                start_color: [170; 3],
                                end_color: [170; 3],
                            }]
                        },
                        ellipsoids: vec![],
                        glossy: false,
                    },
                )
                .unwrap();
        }
        let glb = movie.finish(3., 120., 1, || false).unwrap().unwrap();
        let (gltf, bin) = super::super::tests::unpack(&glb);
        assert_eq!(gltf["meshes"].as_array().unwrap().len(), 2);
        assert_eq!(gltf["materials"].as_array().unwrap().len(), 1);
        assert_eq!(gltf["nodes"][1]["translation"], json!([0.01_f32, 0., 0.]));
        assert_eq!(gltf["nodes"][3]["scale"], json!([0., 0., 0.]));
        let animation = &gltf["animations"][0];
        for sampler in animation["samplers"].as_array().unwrap() {
            let t = &gltf["accessors"][sampler["input"].as_u64().unwrap() as usize];
            assert_eq!(t["max"], json!([3.0]));
            let view = &gltf["bufferViews"][t["bufferView"].as_u64().unwrap() as usize];
            let offset = view["byteOffset"].as_u64().unwrap() as usize;
            assert_eq!(
                f32::from_le_bytes(bin[offset..offset + 4].try_into().unwrap()),
                0.
            );
        }
        assert!(
            animation["channels"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["target"]["path"] == "rotation" && c["target"]["node"] == 0)
        );
    }
}
