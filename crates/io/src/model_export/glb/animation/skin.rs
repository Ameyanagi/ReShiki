//! A single glTF skin with one rigid joint per atom sphere or bond half.
use super::{Buffers, Color, Pose};
use crate::model_export::glb::{
    MAX_BATCH_VERTICES, MAX_BINARY_BYTES, Material, Mesh, Vertex, material_value, normalized,
    transformed, zip,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const IDENTITY: [f32; 16] = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];

// Bake the visible bind pose into the vertex data as well as into the skeleton.
// A vertex is then carried by joint(t) * inverse_bind * bind_vertex.
struct Binding {
    axes: [[f64; 3]; 3],
    scale: [f64; 3],
    translation: [f64; 3],
}
impl Binding {
    fn new(pose: Pose) -> Self {
        let [x, y, z, w] = pose.rotation.map(f64::from);
        Self {
            axes: [
                [
                    1. - 2. * (y * y + z * z),
                    2. * (x * y + w * z),
                    2. * (x * z - w * y),
                ],
                [
                    2. * (x * y - w * z),
                    1. - 2. * (x * x + z * z),
                    2. * (y * z + w * x),
                ],
                [
                    2. * (x * z + w * y),
                    2. * (y * z - w * x),
                    1. - 2. * (x * x + y * y),
                ],
            ],
            scale: pose.scale.map(f64::from),
            translation: pose.translation.map(f64::from),
        }
    }
    fn vertex(&self, v: &Vertex) -> Vertex {
        let scaled = zip(v.position, self.scale, |p, s| f64::from(p) * s);
        let normal = zip(v.normal, self.scale, |n, s| f64::from(n) / s);
        Vertex {
            position: zip(transformed(self.axes, scaled), self.translation, |p, t| {
                (p + t) as f32
            }),
            normal: normalized(transformed(self.axes, normal)).map(|n| n as f32),
        }
    }
    fn inverse(&self) -> [f32; 16] {
        // Column-major inverse of T * R * S, including nonuniform bond scale.
        let rows = zip(self.axes, self.scale, |axis, scale| {
            let [x, y, z] = axis.map(|v| (v / scale) as f32);
            let dot: f64 = zip(axis, self.translation, |a, t| a * t).into_iter().sum();
            [x, y, z, (-dot / scale) as f32]
        });
        let [[xx, xy, xz, tx], [yx, yy, yz, ty], [zx, zy, zz, tz]] = rows;
        [
            xx, yx, zx, 0., xy, yy, zy, 0., xz, yz, zz, 0., tx, ty, tz, 1.,
        ]
    }
}

#[derive(Default)]
struct Batch {
    mesh: Mesh,
    joints: Vec<u16>,
}

pub(super) struct Skin {
    batches: BTreeMap<Color, Vec<Batch>>,
    inverse_binds: Vec<[f32; 16]>,
    bytes: usize,
}
impl Skin {
    pub(super) fn new() -> Self {
        Self {
            batches: BTreeMap::new(),
            inverse_binds: vec![IDENTITY],
            bytes: 64,
        }
    }
    pub(super) fn add(
        &mut self,
        template: &Mesh,
        color: Color,
        bind: Pose,
        animation_bytes: usize,
    ) -> Result<(), String> {
        let joint = u16::try_from(self.inverse_binds.len())
            .map_err(|_| "Too many joints in the GLB animation.")?;
        // Each vertex has position, normal, four u16 joint indices and four f32 weights.
        self.bytes += template.vertices.len() * 48 + template.indices.len() * 2 + 64;
        if self.bytes.saturating_add(animation_bytes) > MAX_BINARY_BYTES {
            return Err("The animation exceeds the GLB mesh limit.".into());
        }
        let batches = self.batches.entry(color).or_default();
        if batches
            .last()
            .is_none_or(|b| b.joints.len() + template.vertices.len() > MAX_BATCH_VERTICES)
        {
            batches.push(Batch::default());
        }
        let batch = batches.last_mut().ok_or("Missing GLB mesh batch.")?;
        let binding = Binding::new(bind);
        batch
            .mesh
            .append_vertices(template, |v| binding.vertex(v))?;
        batch.joints.resize(batch.mesh.vertices.len(), joint);
        self.inverse_binds.push(binding.inverse());
        Ok(())
    }
    pub(super) fn write(
        self,
        data: &mut Buffers,
        glossy: bool,
        extra_joints: usize,
        canceled: &impl Fn() -> bool,
    ) -> Option<(Value, Vec<Value>, usize)> {
        let mut materials = Vec::new();
        let mut primitives = Vec::new();
        for (color, batches) in self.batches {
            let material = materials.len();
            materials.push(material_value(Material::Fill(color), !glossy));
            for batch in batches {
                if canceled() {
                    return None;
                }
                let (positions, normals, indices) = data.template(batch.mesh);
                let count = batch.joints.len();
                let start = data.binary.len();
                for joint in batch.joints {
                    data.binary.extend_from_slice(&joint.to_le_bytes());
                    data.binary.extend_from_slice(&[0; 6]);
                }
                let joints = data.accessor(start, 5123, "VEC4", count);
                data.views.last_mut()?["target"] = json!(34962);
                let weights = data.floats("VEC4", std::iter::repeat_n([1., 0., 0., 0.], count));
                data.views.last_mut()?["target"] = json!(34962);
                primitives.push(json!({
                    "attributes": {"POSITION": positions, "NORMAL": normals, "JOINTS_0": joints, "WEIGHTS_0": weights},
                    "indices": indices, "material": material
                }));
            }
        }
        let matrices = data.floats(
            "MAT4",
            self.inverse_binds
                .into_iter()
                .chain(std::iter::repeat_n(IDENTITY, extra_joints)),
        );
        Some((json!({"primitives": primitives}), materials, matrices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inverse_bind_recovers_a_point_on_a_rotated_nonuniform_bond() {
        let pose = Pose::stick([1.5, -0.6, 2.], [-0.5, 1.4, 1.], 0.15).unwrap();
        let bind = Binding::new(pose);
        let matrix = bind.inverse();
        let local = Vertex {
            position: [0.6, 0.8, 1.],
            normal: [0.6, 0.8, 0.],
        };
        let bound = bind.vertex(&local);
        for (row, expected) in local.position.into_iter().enumerate() {
            let recovered = matrix[12 + row]
                + bound
                    .position
                    .iter()
                    .enumerate()
                    .map(|(col, x)| matrix[4 * col + row] * x)
                    .sum::<f32>();
            assert!((recovered - expected).abs() < 1e-5);
        }
        let normal_length = bound.normal.map(|n| n * n).into_iter().sum::<f32>();
        assert!((normal_length - 1.).abs() < 1e-5);
    }
}
