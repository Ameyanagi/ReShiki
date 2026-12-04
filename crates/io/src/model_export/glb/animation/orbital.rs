//! Sampled orbital surfaces composed with the ordinary rigidly skinned molecule.
//!
//! Independently meshed isosurfaces need not have matching topology. Each saved
//! sample is bound rigidly to one joint in its molecule’s skin. Closely spaced
//! LINEAR scale keys switch the visible sample at its presentation time.
use super::{AnimatedGlb, Buffers, Clip, Geometry, MAX_BINARY_BYTES, metres};
use reshiki_model::models3d::surface::{Fill, Look, mesh::Mesh as SurfaceMesh};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

// A zero-scale joint can reactivate mirrored in PowerPoint.
const HIDDEN_SCALE: f32 = 1. / 1024.;

/// One selected orbital and the molecular frame below it. Mesh coordinates are
/// the saved sample's original coordinates in Å. `center` is the current
/// molecular frame's heavy-atom centroid, before the normalized `[w,x,y,z]`
/// camera rotation already used for `geometry`.
pub struct OrbitalGlbFrame<'a> {
    pub geometry: &'a Geometry,
    pub meshes: Arc<[SurfaceMesh; 2]>,
    /// Stable, panel-local identity of the nearest computed orbital sample.
    pub sample: usize,
    pub center: [f32; 3],
    pub rotation: [f32; 4],
    /// Positive and negative phase colours, in that order, in sRGB.
    pub colors: [[u8; 3]; 2],
    pub look: Look,
}

struct Sample {
    meshes: Arc<[SurfaceMesh; 2]>,
    colors: [[u8; 3]; 2],
    look: Look,
}

impl Sample {
    fn surface(&self) -> &SurfaceMesh {
        let [surface, _] = self.meshes.as_ref();
        surface
    }
}

#[derive(Clone, Copy)]
struct Alignment {
    hidden_translation: [f32; 3],
    translation: [f32; 3],
    rotation: [f32; 4],
}

struct Panel {
    label: String,
    molecule: AnimatedGlb,
    samples: BTreeMap<usize, Sample>,
    active: Vec<usize>,
    alignment: Vec<Alignment>,
}

/// A synchronized clip containing one or more labelled orbital panels. The
/// panel placements stay fixed while each molecule and orbital spin in place.
pub struct AnimatedOrbitalGlb {
    panels: Vec<Panel>,
    times: Vec<f32>,
    reach: f32,
    mesh_bytes: usize,
}

impl AnimatedOrbitalGlb {
    pub fn new(labels: impl IntoIterator<Item = String>) -> Self {
        Self {
            panels: labels
                .into_iter()
                .map(|label| Panel {
                    label,
                    molecule: AnimatedGlb::default(),
                    samples: BTreeMap::new(),
                    active: vec![],
                    alignment: vec![],
                })
                .collect(),
            times: vec![],
            reach: 0.,
            mesh_bytes: 0,
        }
    }

    /// Add one run of identical molecular display frames. Orbital samples can
    /// repeat on the return pass without duplicating their surface buffers.
    pub fn frame(
        &mut self,
        time: f32,
        last: f32,
        frames: &[OrbitalGlbFrame<'_>],
    ) -> Result<usize, String> {
        if self.panels.is_empty() || frames.len() != self.panels.len() {
            return Err("The orbital animation has no panels or mismatched panel frames.".into());
        }
        if !time.is_finite()
            || !last.is_finite()
            || last < time
            || self.times.last().map_or(time != 0., |&t| time <= t)
        {
            return Err("Invalid GLB animation time.".into());
        }
        let key = self.times.len();
        let held = last > time;
        // Validate before passing geometry to the ordinary molecule encoder.
        for (panel, frame) in self.panels.iter().zip(frames) {
            let [mesh, _] = frame.meshes.as_ref();
            alignment(frame)?;
            Look::new(frame.look.fill, frame.look.mesh, frame.look.opacity)?;
            if let Some(sample) = panel.samples.get(&frame.sample) {
                if !Arc::ptr_eq(&sample.meshes, &frame.meshes)
                    || sample.colors != frame.colors
                    || sample.look != frame.look
                {
                    return Err("A saved orbital sample changed during export.".into());
                }
            } else {
                validate(mesh)?;
            }
        }
        for (panel, frame) in self.panels.iter_mut().zip(frames) {
            let [mesh, _] = frame.meshes.as_ref();
            panel.molecule.frame(time, last, frame.geometry.clone())?;
            let pose = alignment(frame)?;
            panel.alignment.push(pose);
            panel.active.push(frame.sample);
            if held {
                panel.alignment.push(pose);
                panel.active.push(frame.sample);
            }
            for ball in &frame.geometry.balls {
                self.reach = self.reach.max(length(ball.center) + ball.radius);
            }
            for bond in &frame.geometry.bonds {
                self.reach = self
                    .reach
                    .max(length(bond.start).max(length(bond.end)) + bond.radius);
            }
            // Rotation preserves radius. The source sample remains in its own
            // saved coordinates and uses the current frame's center, exactly
            // as the path renderer does when displaying its nearest sample.
            for &position in &mesh.positions {
                self.reach =
                    self.reach
                        .max(length(super::super::zip(position, frame.center, |p, c| {
                            p - c
                        })));
            }
            if let std::collections::btree_map::Entry::Vacant(entry) =
                panel.samples.entry(frame.sample)
            {
                let bytes = surface_bytes(mesh, frame.look);
                self.mesh_bytes = self
                    .mesh_bytes
                    .checked_add(bytes)
                    .filter(|&n| n <= MAX_BINARY_BYTES)
                    .ok_or("The orbital animation exceeds the GLB mesh limit (256 MiB).")?;
                entry.insert(Sample {
                    meshes: frame.meshes.clone(),
                    colors: frame.colors,
                    look: frame.look,
                });
            }
        }
        self.times.push(time);
        if held {
            self.times.push(last);
        }
        if self
            .times
            .len()
            .saturating_mul(self.panels.iter().map(|p| p.samples.len()).sum::<usize>())
            .saturating_mul(24)
            .saturating_add(self.mesh_bytes)
            > MAX_BINARY_BYTES
        {
            return Err("The orbital animation exceeds the GLB mesh limit (256 MiB).".into());
        }
        Ok(key)
    }

    /// Finish the single timed scene. The poster is a key returned by `frame`;
    /// a viewer that does not play animations still shows that molecular frame
    /// and its nearest saved orbital sample.
    pub fn finish(
        self,
        duration: f32,
        spin: f32,
        poster: usize,
        canceled: impl Fn() -> bool,
    ) -> Result<Option<Vec<u8>>, String> {
        if self.panels.is_empty()
            || !duration.is_finite()
            || !spin.is_finite()
            || self.times.last().is_none_or(|&t| t >= duration)
            || poster >= self.times.len()
            || !self.reach.is_finite()
        {
            return Err("Invalid GLB animation duration or poster.".into());
        }
        let mut times = self.times;
        times.push(duration);
        let count = self.panels.len();
        let columns = if count <= 3 {
            count
        } else {
            (count as f64).sqrt().ceil() as usize
        };
        let rows = count.div_ceil(columns);
        let spacing = (self.reach.max(0.5) * 2.24) * super::super::METRES_PER_ANGSTROM as f32;
        let mut scene = Scene::default();
        let mut roots = Vec::with_capacity(count);
        for (index, mut panel) in self.panels.into_iter().enumerate() {
            if canceled() {
                return Ok(None);
            }
            panel
                .samples
                .retain(|_, s| !s.surface().triangles.is_empty());
            let extra_joints = panel.samples.len() + usize::from(!panel.samples.is_empty());
            let Some((document, binary)) =
                panel
                    .molecule
                    .finish_scene(duration, spin, poster, extra_joints, &canceled)?
            else {
                return Ok(None);
            };
            let children = scene.molecule(document, binary)?;
            let (&molecule, skinned_meshes) = children
                .split_first()
                .ok_or("Missing GLB molecular root.")?;
            let row = index / columns;
            let row_count = (count - row * columns).min(columns);
            let translation = [
                (index % columns) as f32 - (row_count - 1) as f32 / 2.,
                (rows - 1) as f32 / 2. - row as f32,
                0.,
            ]
            .map(|v| v * spacing);
            let slot = scene.nodes.len();
            roots.push(slot);
            // glTF applies joint transforms in world space. Keep the skinned
            // mesh at the scene root and put only its joint tree in the panel.
            roots.extend_from_slice(skinned_meshes);
            scene.nodes.push(json!({"name":panel.label,"children":[molecule],"translation":translation,"extras":{"orbitalPanel":index}}));
            if panel.samples.is_empty() {
                continue;
            }
            let alignment_node = scene.nodes.len();
            let pose = *panel
                .alignment
                .get(poster)
                .ok_or("Missing orbital poster alignment.")?;
            scene.nodes.push(json!({"name":format!("{} — camera and center", panel.label),"translation":pose.translation,"rotation":pose.rotation,"children":[]}));
            scene
                .nodes
                .get_mut(molecule)
                .and_then(|n| n.get_mut("children"))
                .and_then(Value::as_array_mut)
                .ok_or("Missing GLB molecular children.")?
                .push(json!(alignment_node));
            let terminal = *panel.alignment.last().ok_or("Missing orbital alignment.")?;
            panel.alignment.push(terminal);
            let terminal = *panel.active.last().ok_or("Missing orbital sample.")?;
            panel.active.push(terminal);
            scene.clip.changed(
                &mut scene.data,
                &times,
                alignment_node,
                "translation",
                panel.alignment.iter().map(|p| p.translation),
                pose.translation,
            );
            scene.clip.changed(
                &mut scene.data,
                &times,
                alignment_node,
                "rotation",
                panel.alignment.iter().map(|p| p.rotation),
                pose.rotation,
            );
            // The root and molecular joints already occupy the first skin slots.
            let first_extra = scene
                .skins
                .last()
                .and_then(|s| s.get("joints").and_then(Value::as_array))
                .ok_or("Missing molecular joints.")?
                .len();
            let mut joints = vec![json!(alignment_node)];
            let mut children = Vec::new();
            let mut primitives = Vec::new();
            let weights = scene.rigid_weights(
                panel
                    .samples
                    .values()
                    .map(|s| s.surface().positions.len())
                    .collect(),
            )?;
            for (sample, source) in panel.samples {
                if canceled() {
                    return Ok(None);
                }
                let joint = u16::try_from(first_extra + joints.len())
                    .map_err(|_| "Too many joints in the orbital animation.")?;
                let weight = *weights
                    .get(&source.surface().positions.len())
                    .ok_or("Missing orbital vertex weights.")?;
                let Some(surface) = scene.surface(&source, joint, weight, &canceled)? else {
                    return Ok(None);
                };
                primitives.extend(surface);
                let node = scene.nodes.len();
                let poster_pose = SamplePose::new(
                    panel.active.get(poster) == Some(&sample),
                    pose.hidden_translation,
                );
                scene.nodes.push(json!({"name":format!("{} — sample {sample}",panel.label),"scale":poster_pose.scale(),"translation":poster_pose.translation,"extras":{"orbitalSample":sample}}));
                children.push(json!(node));
                joints.push(json!(node));
                scene.sample_visibility(node, sample, &times, &panel.active, &panel.alignment);
            }
            insert_field(
                scene
                    .nodes
                    .get_mut(alignment_node)
                    .ok_or("Missing orbital alignment.")?,
                "children",
                Value::Array(children),
                "orbital alignment",
            )?;
            scene
                .skins
                .last_mut()
                .and_then(|s| s.get_mut("joints"))
                .and_then(Value::as_array_mut)
                .ok_or("Missing molecular joints.")?
                .extend(joints);
            scene
                .meshes
                .last_mut()
                .and_then(|m| m.get_mut("primitives"))
                .and_then(Value::as_array_mut)
                .ok_or("Missing molecular primitives.")?
                .extend(primitives);
            scene.check_size()?;
        }
        if canceled() {
            return Ok(None);
        }
        let document = json!({
            "asset":{"version":"2.0","generator":"ReShiki","extras":{"sourceUnit":"angstrom","metresPerAngstrom":super::super::METRES_PER_ANGSTROM}},
            "scene":0,"scenes":[{"name":"Reaction path orbitals","nodes":roots}],
            "nodes":scene.nodes,"meshes":scene.meshes,"materials":scene.materials,"skins":scene.skins,
            "animations":[{"name":"Reaction path orbitals","channels":scene.clip.channels,"samplers":scene.clip.samplers}],
            "buffers":[{"byteLength":scene.data.binary.len()}],"bufferViews":scene.data.views,"accessors":scene.data.accessors
        });
        super::super::package(document, scene.data.binary).map(Some)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct SamplePose {
    visible: bool,
    translation: [f32; 3],
}

impl SamplePose {
    fn new(visible: bool, hidden_translation: [f32; 3]) -> Self {
        Self {
            visible,
            translation: if visible { [0.; 3] } else { hidden_translation },
        }
    }

    fn scale(self) -> [f32; 3] {
        [if self.visible { 1. } else { HIDDEN_SCALE }; 3]
    }
}

fn length([x, y, z]: [f32; 3]) -> f32 {
    x.hypot(y).hypot(z)
}

fn alignment(frame: &OrbitalGlbFrame<'_>) -> Result<Alignment, String> {
    let center = frame.center;
    let rotation = frame.rotation;
    let norm = rotation
        .iter()
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt();
    if center.iter().any(|v| !v.is_finite()) || !norm.is_finite() || norm < 1e-6 {
        return Err("Invalid orbital camera or molecular center.".into());
    }
    let [w, x, y, z] = rotation.map(|v| (f64::from(v) / norm) as f32);
    let translation = metres(rotate([w, x, y, z], center.map(|v| -v)));
    // Scale around the center of an opaque solid. Even a subpixel mesh at the
    // coordinate origin can otherwise register on a multisampled pixel.
    let solid = frame
        .geometry
        .balls
        .first()
        .map(|b| b.center)
        .or_else(|| {
            frame
                .geometry
                .bonds
                .first()
                .map(|b| super::super::zip(b.start, b.middle, |a, b| a.midpoint(b)))
        })
        .unwrap_or([0.; 3]);
    let unrotated = rotate([w, -x, -y, -z], solid);
    let pivot = super::super::zip(center, unrotated, |a, b| a + b);
    let hidden_translation = metres(pivot.map(|v| v * (1. - HIDDEN_SCALE)));
    if translation
        .iter()
        .chain(&hidden_translation)
        .any(|v| !v.is_finite())
    {
        return Err("Invalid orbital camera or molecular center.".into());
    }
    Ok(Alignment {
        hidden_translation,
        translation,
        rotation: [x, y, z, w],
    })
}

fn rotate([w, x, y, z]: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [vx, vy, vz] = v;
    let dot = x * vx + y * vy + z * vz;
    let cross = [y * vz - z * vy, z * vx - x * vz, x * vy - y * vx];
    let uu = x * x + y * y + z * z;
    let along = super::super::zip([x, y, z], v, |u, v| 2. * dot * u + (w * w - uu) * v);
    super::super::zip(along, cross, |a, c| a + 2. * w * c)
}

fn validate(mesh: &SurfaceMesh) -> Result<(), String> {
    if mesh.truncated
        || mesh.positions.len() != mesh.normals.len()
        || mesh.positive.len() != mesh.triangles.len()
        || mesh.positions.len() >= u32::MAX as usize
        || mesh.positions.iter().flatten().any(|v| !v.is_finite())
        || mesh
            .normals
            .iter()
            .any(|&n| !length(n).is_finite() || length(n) < 1e-8)
        || mesh
            .triangles
            .iter()
            .flatten()
            .any(|&i| i as usize >= mesh.positions.len())
    {
        return Err("Invalid or incomplete saved orbital surface mesh.".into());
    }
    Ok(())
}

#[derive(Default)]
struct Scene {
    data: Buffers,
    nodes: Vec<Value>,
    meshes: Vec<Value>,
    materials: Vec<Value>,
    skins: Vec<Value>,
    clip: Clip,
}

impl Scene {
    fn check_size(&self) -> Result<(), String> {
        if self.data.binary.len() > MAX_BINARY_BYTES {
            Err("The orbital animation exceeds the GLB mesh limit (256 MiB).".into())
        } else {
            Ok(())
        }
    }

    /// Append an unchanged ordinary molecule scene and remap its references.
    /// The joint tree receives panel placement; its skinned mesh stays a root.
    fn molecule(&mut self, mut doc: Value, binary: Vec<u8>) -> Result<Vec<usize>, String> {
        let node_base = self.nodes.len();
        let mesh_base = self.meshes.len();
        let material_base = self.materials.len();
        let skin_base = self.skins.len();
        let accessor_base = self.data.accessors.len();
        let view_base = self.data.views.len();
        let binary_base = self.data.binary.len();
        let roots = doc
            .get("scenes")
            .and_then(Value::as_array)
            .and_then(|scenes| scenes.first())
            .and_then(|scene| scene.get("nodes"))
            .and_then(Value::as_array)
            .ok_or("Missing molecular GLB scene.")?
            .iter()
            .map(|n| {
                n.as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .and_then(|n| n.checked_add(node_base))
                    .ok_or("Invalid molecular GLB node.".to_string())
            })
            .collect::<Result<_, _>>()?;
        for mut node in take(&mut doc, "nodes")? {
            if let Some(mesh) = node.get_mut("mesh") {
                shift(mesh, mesh_base)?;
            }
            if let Some(skin) = node.get_mut("skin") {
                shift(skin, skin_base)?;
            }
            if let Some(children) = node.get_mut("children").and_then(Value::as_array_mut) {
                for child in children {
                    shift(child, node_base)?;
                }
            }
            self.nodes.push(node);
        }
        for mut mesh in take(&mut doc, "meshes")? {
            for primitive in mesh
                .get_mut("primitives")
                .and_then(Value::as_array_mut)
                .ok_or("Invalid molecular GLB mesh.")?
            {
                for accessor in primitive
                    .get_mut("attributes")
                    .and_then(Value::as_object_mut)
                    .ok_or("Invalid molecular GLB attributes.")?
                    .values_mut()
                {
                    shift(accessor, accessor_base)?;
                }
                if let Some(indices) = primitive.get_mut("indices") {
                    shift(indices, accessor_base)?;
                }
                if let Some(material) = primitive.get_mut("material") {
                    shift(material, material_base)?;
                }
            }
            self.meshes.push(mesh);
        }
        self.materials.extend(take(&mut doc, "materials")?);
        for mut skin in take(&mut doc, "skins")? {
            if let Some(skeleton) = skin.get_mut("skeleton") {
                shift(skeleton, node_base)?;
            }
            shift_field(&mut skin, "inverseBindMatrices", accessor_base)?;
            for joint in skin
                .get_mut("joints")
                .and_then(Value::as_array_mut)
                .ok_or("Invalid molecular GLB skin.")?
            {
                shift(joint, node_base)?;
            }
            self.skins.push(skin);
        }
        for mut animation in take(&mut doc, "animations")? {
            let sampler_base = self.clip.samplers.len();
            for mut sampler in take(&mut animation, "samplers")? {
                shift_field(&mut sampler, "input", accessor_base)?;
                shift_field(&mut sampler, "output", accessor_base)?;
                self.clip.samplers.push(sampler);
            }
            for mut channel in take(&mut animation, "channels")? {
                shift_field(&mut channel, "sampler", sampler_base)?;
                let target = channel
                    .get_mut("target")
                    .ok_or("Missing molecular GLB animation target.")?;
                shift_field(target, "node", node_base)?;
                self.clip.channels.push(channel);
            }
        }
        for mut view in take(&mut doc, "bufferViews")? {
            let offset = match view.get("byteOffset") {
                Some(value) => value
                    .as_u64()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("Invalid molecular GLB buffer byte offset.")?,
                None => 0,
            }
            .checked_add(binary_base)
            .ok_or("Molecular GLB buffer byte offset overflow.")?;
            insert_field(
                &mut view,
                "byteOffset",
                json!(offset),
                "molecular GLB buffer view",
            )?;
            self.data.views.push(view);
        }
        for mut accessor in take(&mut doc, "accessors")? {
            shift_field(&mut accessor, "bufferView", view_base)?;
            self.data.accessors.push(accessor);
        }
        if binary_base.saturating_add(binary.len()) > MAX_BINARY_BYTES {
            return Err("The orbital animation exceeds the GLB mesh limit (256 MiB).".into());
        }
        self.data.binary.extend(binary);
        Ok(roots)
    }

    /// One weight buffer covers every rigid orbital vertex in the panel. Shorter
    /// accessors read its prefix, including when phases have unequal topology.
    fn rigid_weights(&mut self, counts: BTreeSet<usize>) -> Result<BTreeMap<usize, usize>, String> {
        let max = *counts.last().ok_or("Missing orbital vertices.")?;
        if max
            .saturating_mul(16)
            .saturating_add(self.data.binary.len())
            > MAX_BINARY_BYTES
        {
            return Err("The orbital animation exceeds the GLB mesh limit (256 MiB).".into());
        }
        let view = self.data.views.len();
        let longest = self
            .data
            .floats("VEC4", std::iter::repeat_n([1., 0., 0., 0.], max));
        self.buffer_target(34962)?;
        if let Some(weights) = self.data.views.get_mut(view) {
            insert_field(weights, "byteStride", json!(16), "orbital weight buffer")?;
        }
        let mut weights = BTreeMap::from([(max, longest)]);
        for count in counts.into_iter().filter(|&n| n < max) {
            weights.insert(count, self.data.accessors.len());
            self.data
                .accessors
                .push(json!({"bufferView":view,"componentType":5126,"type":"VEC4","count":count}));
        }
        Ok(weights)
    }

    /// The scale and the shrink pivot follow one LINEAR timeline. At a sample
    /// change the old pose holds until the last millisecond before the new pose.
    fn sample_visibility(
        &mut self,
        node: usize,
        sample: usize,
        times: &[f32],
        active: &[usize],
        alignment: &[Alignment],
    ) {
        let mut frames = times
            .iter()
            .zip(active)
            .zip(alignment)
            .map(|((&t, &id), pose)| (t, id == sample, pose.hidden_translation));
        let Some(mut previous) = frames.next() else {
            return;
        };
        let first = SamplePose::new(previous.1, previous.2);
        let mut keys = vec![(previous.0, first)];
        let mut append = |time, pose| {
            // Keep the endpoints of each stationary interval.
            if let [.., (_, a), (end, b)] = keys.as_mut_slice()
                && *a == pose
                && *b == pose
            {
                *end = time;
            } else {
                keys.push((time, pose));
            }
        };
        for current in frames {
            let (previous_time, old, from) = previous;
            let (time, new, to) = current;
            if old != new {
                let hold = (time - 0.001).min(time.next_down());
                if hold > previous_time {
                    let u = (hold - previous_time) / (time - previous_time);
                    append(
                        hold,
                        SamplePose::new(old, super::super::zip(from, to, |a, b| a + u * (b - a))),
                    );
                }
            }
            append(time, SamplePose::new(new, to));
            previous = current;
        }
        if keys.iter().all(|&(_, pose)| pose == first) {
            return;
        }
        let input = self
            .data
            .times(&keys.iter().map(|&(t, _)| t).collect::<Vec<_>>());
        let scale = self
            .data
            .floats("VEC3", keys.iter().map(|&(_, p)| p.scale()));
        self.clip.channel(input, scale, node, "scale");
        if keys
            .iter()
            .any(|&(_, p)| p.translation != first.translation)
        {
            let shift = self
                .data
                .floats("VEC3", keys.iter().map(|&(_, p)| p.translation));
            self.clip.channel(input, shift, node, "translation");
        }
    }

    fn surface(
        &mut self,
        sample: &Sample,
        joint: u16,
        weights: usize,
        canceled: &impl Fn() -> bool,
    ) -> Result<Option<Vec<Value>>, String> {
        let mesh = sample.surface();
        let bytes = surface_bytes(mesh, sample.look);
        if self.data.binary.len().saturating_add(bytes) > MAX_BINARY_BYTES {
            return Err("The orbital animation exceeds the GLB mesh limit (256 MiB).".into());
        }
        let positions = self
            .data
            .floats("VEC3", mesh.positions.iter().copied().map(metres));
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for &point in &mesh.positions {
            min = super::super::zip(min, metres(point), f32::min);
            max = super::super::zip(max, metres(point), f32::max);
        }
        let accessor = self
            .data
            .accessors
            .get_mut(positions)
            .ok_or("Missing orbital position accessor.")?;
        insert_field(accessor, "min", json!(min), "orbital position accessor")?;
        insert_field(accessor, "max", json!(max), "orbital position accessor")?;
        self.buffer_target(34962)?;
        let normals = if sample.look.fill == Fill::None {
            None
        } else {
            let normals = self.data.floats(
                "VEC3",
                mesh.normals
                    .iter()
                    .map(|&normal| normal.map(|v| v / length(normal))),
            );
            self.buffer_target(34962)?;
            Some(normals)
        };
        let start = self.data.binary.len();
        for _ in &mesh.positions {
            self.data.binary.extend_from_slice(&joint.to_le_bytes());
            self.data.binary.extend_from_slice(&[0; 6]);
        }
        let joints = self
            .data
            .accessor(start, 5123, "VEC4", mesh.positions.len());
        self.buffer_target(34962)?;
        let mut primitives = Vec::new();
        for positive in [true, false] {
            if canceled() {
                return Ok(None);
            }
            let triangles: Vec<_> = mesh
                .triangles
                .iter()
                .zip(&mesh.positive)
                .filter_map(|(t, &p)| (p == positive).then_some(*t))
                .collect();
            if triangles.is_empty() {
                continue;
            }
            let [positive_color, negative_color] = sample.colors;
            let color = if positive {
                positive_color
            } else {
                negative_color
            };
            if let Some(normals) = normals {
                let material = self.material(surface_material(color, positive, sample.look, false));
                let indices =
                    self.indices(mesh.positions.len(), triangles.iter().flatten().copied())?;
                primitives.push(json!({"attributes":{"POSITION":positions,"NORMAL":normals,"JOINTS_0":joints,"WEIGHTS_0":weights},"indices":indices,"material":material,"mode":4}));
            }
            if sample.look.mesh || sample.look.fill == Fill::None {
                let mut edges = BTreeSet::new();
                for [a, b, c] in &triangles {
                    for [a, b] in [[*a, *b], [*b, *c], [*c, *a]] {
                        edges.insert([a.min(b), a.max(b)]);
                    }
                }
                let material = self.material(surface_material(color, positive, sample.look, true));
                let indices = self.indices(mesh.positions.len(), edges.into_iter().flatten())?;
                primitives.push(json!({"attributes":{"POSITION":positions,"JOINTS_0":joints,"WEIGHTS_0":weights},"indices":indices,"material":material,"mode":1}));
            }
        }
        Ok(Some(primitives))
    }

    fn indices(
        &mut self,
        vertices: usize,
        indices: impl IntoIterator<Item = u32>,
    ) -> Result<usize, String> {
        let start = self.data.binary.len();
        let mut count = 0;
        let short = vertices <= usize::from(u16::MAX);
        for index in indices {
            if short {
                let index = u16::try_from(index).map_err(|_| "Invalid orbital mesh index.")?;
                self.data.binary.extend_from_slice(&index.to_le_bytes());
            } else {
                self.data.binary.extend_from_slice(&index.to_le_bytes());
            }
            count += 1;
        }
        let accessor = self
            .data
            .accessor(start, if short { 5123 } else { 5125 }, "SCALAR", count);
        self.buffer_target(34963)?;
        Ok(accessor)
    }

    fn buffer_target(&mut self, target: u32) -> Result<(), String> {
        let view = self
            .data
            .views
            .last_mut()
            .ok_or("Missing orbital buffer view.")?;
        insert_field(view, "target", json!(target), "orbital buffer view")
    }

    fn material(&mut self, material: Value) -> usize {
        if let Some(index) = self.materials.iter().position(|m| *m == material) {
            index
        } else {
            let index = self.materials.len();
            self.materials.push(material);
            index
        }
    }
}

fn surface_bytes(mesh: &SurfaceMesh, look: Look) -> usize {
    let index_bytes = if mesh.positions.len() <= usize::from(u16::MAX) {
        2
    } else {
        4
    };
    let triangle_indices = 3 * usize::from(look.fill != Fill::None);
    let edge_indices = 6 * usize::from(look.mesh || look.fill == Fill::None);
    let vertex_bytes = 20 + 12 * usize::from(look.fill != Fill::None);
    mesh.positions
        .len()
        .saturating_mul(vertex_bytes)
        .saturating_add(
            mesh.triangles
                .len()
                .saturating_mul(index_bytes * (triangle_indices + edge_indices)),
        )
}

fn surface_material(color: [u8; 3], positive: bool, look: Look, lines: bool) -> Value {
    let rgb = color.map(super::super::linear);
    let rgb = if lines { rgb.map(|v| v * 0.55) } else { rgb };
    let [red, green, blue] = rgb;
    let mut material = serde_json::Map::from_iter([
        (
            "name".into(),
            json!(format!(
                "Orbital {}{}",
                if positive { "positive" } else { "negative" },
                if lines { " mesh" } else { "" }
            )),
        ),
        (
            "pbrMetallicRoughness".into(),
            json!({"baseColorFactor":[red,green,blue,look.alpha()],"metallicFactor":0.,"roughnessFactor":1.}),
        ),
        ("doubleSided".into(), json!(true)),
        (
            "extras".into(),
            json!({"phase":if positive {"positive"} else {"negative"},"sourceSrgb":color,"surfaceLook":look.to_string(),"opacityPercent":look.opacity}),
        ),
    ]);
    if look.fill == Fill::Solid || lines {
        material.insert("emissiveFactor".into(), json!(rgb));
    }
    if look.alpha() < 1. {
        material.insert("alphaMode".into(), json!("BLEND"));
    }
    Value::Object(material)
}

fn insert_field(
    object: &mut Value,
    field: &str,
    value: Value,
    context: &str,
) -> Result<(), String> {
    object
        .as_object_mut()
        .ok_or_else(|| format!("Invalid {context}: expected an object."))?
        .insert(field.into(), value);
    Ok(())
}

fn shift_field(object: &mut Value, field: &str, offset: usize) -> Result<(), String> {
    let value = object
        .get_mut(field)
        .ok_or_else(|| format!("Missing molecular GLB {field} reference."))?;
    shift(value, offset)
}

fn take(doc: &mut Value, field: &str) -> Result<Vec<Value>, String> {
    doc.get_mut(field)
        .and_then(Value::as_array_mut)
        .map(std::mem::take)
        .ok_or_else(|| format!("Missing molecular GLB {field}."))
}

fn shift(value: &mut Value, offset: usize) -> Result<(), String> {
    let index = value.as_u64().ok_or("Invalid molecular GLB reference.")?;
    let index = index
        .checked_add(offset as u64)
        .ok_or("Molecular GLB reference overflow.")?;
    *value = json!(index);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_model::models3d::export_geometry::Ball;

    fn geometry() -> Geometry {
        Geometry {
            balls: vec![Ball {
                center: [0.; 3],
                radius: 0.5,
                color: [120; 3],
            }],
            bonds: vec![],
            ellipsoids: vec![],
            glossy: false,
        }
    }

    fn mesh(extra: bool) -> Arc<[SurfaceMesh; 2]> {
        let mut mesh = SurfaceMesh {
            positions: vec![[1., 0., 0.], [2., 0., 0.], [1., 1., 0.]],
            normals: vec![[0., 0., 1.]; 3],
            triangles: vec![[0, 1, 2]],
            positive: vec![true],
            ..SurfaceMesh::default()
        };
        if extra {
            mesh.positions
                .extend([[1., 0., 1.], [2., 0., 1.], [1., 1., 1.]]);
            mesh.normals.extend([[0., 0., 1.]; 3]);
            mesh.triangles.push([3, 4, 5]);
            mesh.positive.push(false);
        }
        Arc::new([mesh, SurfaceMesh::default()])
    }

    fn frame(
        geometry: &Geometry,
        meshes: Arc<[SurfaceMesh; 2]>,
        sample: usize,
    ) -> OrbitalGlbFrame<'_> {
        OrbitalGlbFrame {
            geometry,
            meshes,
            sample,
            center: [1., 0., 0.],
            rotation: [
                std::f32::consts::FRAC_1_SQRT_2,
                0.,
                0.,
                std::f32::consts::FRAC_1_SQRT_2,
            ],
            colors: [[58, 120, 189], [218, 122, 48]],
            look: Look::new(Fill::Shaded, false, 60).unwrap(),
        }
    }

    fn values(document: &Value, binary: &[u8], accessor: &Value) -> Vec<f32> {
        let accessor = &document["accessors"][accessor.as_u64().unwrap() as usize];
        let view = &document["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
        let offset = view["byteOffset"].as_u64().unwrap_or(0) as usize
            + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
        let count = accessor["count"].as_u64().unwrap() as usize;
        let components = match accessor["type"].as_str().unwrap() {
            "VEC3" => 3,
            "VEC4" => 4,
            "MAT4" => 16,
            _ => 1,
        };
        binary[offset..offset + count * components * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| f32::from_le_bytes(*v))
            .collect()
    }

    #[test]
    fn sample_switches_reuse_meshes_with_unequal_topology_and_saved_phase_alpha() {
        let mut movie = AnimatedOrbitalGlb::new(["HOMO".into()]);
        let geometry = geometry();
        let a = mesh(false);
        let b = mesh(true);
        movie
            .frame(0., 0.5, &[frame(&geometry, a.clone(), 0)])
            .unwrap();
        movie.frame(1., 1.5, &[frame(&geometry, b, 1)]).unwrap();
        movie.frame(2., 2.5, &[frame(&geometry, a, 0)]).unwrap();
        let bytes = movie.finish(3., 120., 4, || false).unwrap().unwrap();
        let (document, binary) = super::super::super::tests::unpack(&bytes);
        // The molecular primitives and both sampled surfaces share one skin.
        assert_eq!(document["meshes"].as_array().unwrap().len(), 1);
        assert_eq!(document["skins"].as_array().unwrap().len(), 1);
        assert!(document["meshes"].as_array().unwrap().iter().all(|m| {
            m["primitives"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p.get("targets").is_none())
        }));
        let lobes: Vec<_> = document["materials"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| {
                m["name"]
                    .as_str()
                    .is_some_and(|n| n.starts_with("Orbital "))
            })
            .collect();
        assert_eq!(lobes.len(), 2);
        for material in lobes {
            assert_eq!(material["alphaMode"], "BLEND");
            assert_eq!(
                material["pbrMetallicRoughness"]["baseColorFactor"][3],
                0.6_f32
            );
        }
        let nodes = document["nodes"].as_array().unwrap();
        let sample = nodes
            .iter()
            .position(|n| n["name"] == "HOMO — sample 1")
            .unwrap();
        let hidden = [1.0_f32 / 1024.0; 3];
        let shown = [1.; 3];
        assert_eq!(nodes[sample]["scale"], json!(hidden));
        let hidden_x = 0.01 * (1. - hidden[0]);
        let shift = nodes[sample]["translation"][0].as_f64().unwrap_or_default() as f32;
        assert!(
            (shift - hidden_x).abs() < 1e-7,
            "hide the poster inside the atom"
        );
        let animation = &document["animations"][0];
        let channel = animation["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["target"]["node"] == sample && c["target"]["path"] == "scale")
            .unwrap();
        let sampler = &animation["samplers"][channel["sampler"].as_u64().unwrap() as usize];
        let joints = document["skins"][0]["joints"].as_array().unwrap();
        assert!(
            joints.contains(&json!(sample)),
            "orbital visibility must drive a skin joint"
        );
        assert_eq!(sampler["interpolation"], "LINEAR");
        assert_eq!(
            values(&document, binary, &sampler["input"]),
            [0., 0.999, 1., 1.999, 2., 3.]
        );
        assert_eq!(
            values(&document, binary, &sampler["output"]),
            [hidden, hidden, shown, shown, hidden, hidden].concat()
        );
        let alignment = nodes
            .iter()
            .find(|n| n["name"] == "HOMO — camera and center")
            .unwrap();
        let translation: Vec<_> = alignment["translation"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_f64().unwrap())
            .collect();
        assert!(translation[0].abs() < 1e-7);
        assert!((translation[1] + 0.01).abs() < 1e-7);
        let skin = &document["skins"][0];
        let matrix = &document["accessors"][skin["inverseBindMatrices"].as_u64().unwrap() as usize];
        assert_eq!(matrix["count"], joints.len());
        let inverse = values(&document, binary, &skin["inverseBindMatrices"]);
        let identity = [
            1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
        ];
        for (joint, bind) in joints.iter().zip(inverse.as_chunks::<16>().0.iter()) {
            let node = &nodes[joint.as_u64().unwrap() as usize];
            if node.pointer("/extras/orbitalSample").is_some() || node == alignment {
                assert_eq!(*bind, identity);
            }
        }
        assert!(
            animation["channels"]
                .as_array()
                .unwrap()
                .iter()
                .all(|c| joints.contains(&c["target"]["node"]))
        );
        let mut samples = Vec::new();
        for primitive in document["meshes"][0]["primitives"].as_array().unwrap() {
            let material = &document["materials"][primitive["material"].as_u64().unwrap() as usize];
            if material.pointer("/extras/phase").is_none() {
                continue;
            }
            let attr = &primitive["attributes"];
            let a = &document["accessors"][attr["JOINTS_0"].as_u64().unwrap() as usize];
            let v = &document["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
            let start = v["byteOffset"].as_u64().unwrap() as usize;
            let count = a["count"].as_u64().unwrap() as usize;
            let ids = &binary[start..start + 8 * count];
            let joint = usize::from(u16::from_le_bytes(ids[..2].try_into().unwrap()));
            let node = &nodes[joints[joint].as_u64().unwrap() as usize];
            samples.push(node["extras"]["orbitalSample"].as_u64().unwrap());
            assert!(
                ids.as_chunks::<8>()
                    .0
                    .iter()
                    .all(|id| id == &ids[..8] && id[2..] == [0; 6])
            );
            assert!(
                values(&document, binary, &attr["WEIGHTS_0"])
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .all(|w| *w == [1., 0., 0., 0.])
            );
            let index = &document["accessors"][primitive["indices"].as_u64().unwrap() as usize];
            assert_eq!(index["componentType"], 5123);
            assert_eq!(index["count"], 3);
        }
        assert_eq!(samples, [0, 1, 1]);
    }

    #[test]
    fn hidden_samples_follow_the_moving_atom_until_the_switch() {
        let mut geometry = geometry();
        let samples = [mesh(false), mesh(true)];
        let mut movie = AnimatedOrbitalGlb::new(["HOMO".into()]);
        for (key, sample) in [0, 1, 1, 0].into_iter().enumerate() {
            let t = key as f32;
            geometry.balls[0].center = [0., t, 0.];
            movie
                .frame(t, t, &[frame(&geometry, samples[sample].clone(), sample)])
                .unwrap();
        }
        let glb = movie.finish(4., 0., 1, || false).unwrap().unwrap();
        let (doc, data) = super::super::super::tests::unpack(&glb);
        let node = doc["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .position(|n| n["name"] == "HOMO — sample 0")
            .unwrap();
        let clip = &doc["animations"][0];
        let channel = clip["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["target"]["node"] == node && c["target"]["path"] == "translation")
            .unwrap();
        let sampler = &clip["samplers"][channel["sampler"].as_u64().unwrap() as usize];
        let keys = values(&doc, data, &sampler["input"]);
        assert_eq!(keys, [0., 0.999, 1., 2., 2.999, 3., 4.]);
        let positions = values(&doc, data, &sampler["output"]);
        for (t, xyz) in keys.into_iter().zip(positions.as_chunks::<3>().0) {
            // Undoing the 90° camera turn puts the atom on the sample's X axis.
            let x = if (1.0..3.0).contains(&t) {
                (1. + t) * 0.01 * (1. - 1. / 1024.)
            } else {
                0.
            };
            assert!((xyz[0] - x).abs() < 1e-6 && xyz[1].abs() < 1e-6 && xyz[2].abs() < 1e-6);
        }
    }

    #[test]
    fn empty_samples_hide_the_wireframe_joint_and_adjacent_keys_remain_distinct() {
        let mut movie = AnimatedOrbitalGlb::new(["LUMO".into()]);
        let geometry = geometry();
        let surface = mesh(false);
        let empty = Arc::new([SurfaceMesh::default(), SurfaceMesh::default()]);
        let t = 1_f32;
        for (time, sample, mesh) in [
            (0., 0, surface.clone()),
            (t, 1, empty),
            (t.next_up(), 0, surface),
        ] {
            let mut f = frame(&geometry, mesh, sample);
            f.look = Look::new(Fill::None, true, 100).unwrap();
            movie.frame(time, time, &[f]).unwrap();
        }
        let glb = movie.finish(2., 0., 1, || false).unwrap().unwrap();
        let (doc, bytes) = super::super::super::tests::unpack(&glb);
        let channel = doc["animations"][0]["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["target"]["path"] == "scale")
            .unwrap();
        let node = channel["target"]["node"].as_u64().unwrap() as usize;
        let hidden = [1.0_f32 / 1024.0; 3];
        assert_eq!(doc["nodes"][node]["scale"], json!(hidden));
        let sampler =
            &doc["animations"][0]["samplers"][channel["sampler"].as_u64().unwrap() as usize];
        assert_eq!(
            values(&doc, bytes, &sampler["input"]),
            [0., 0.999, t, t.next_up(), 2.]
        );
        let line = doc["meshes"][0]["primitives"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["mode"] == 1)
            .unwrap();
        assert!(line["attributes"]["JOINTS_0"].is_number());
        assert!(line["attributes"]["WEIGHTS_0"].is_number());
    }

    #[test]
    fn index_width_changes_at_65536_vertices_and_keeps_buffers_aligned() {
        let mut scene = Scene::default();
        for (vertices, last, component, offset, len) in
            [(65_535, 65_534, 5123, 0, 6), (65_536, 65_535, 5125, 8, 12)]
        {
            let id = scene.indices(vertices, [0, 1, last]).unwrap();
            assert_eq!(scene.data.accessors[id]["componentType"], component);
            assert_eq!(scene.data.views[id]["byteOffset"], offset);
            assert_eq!(scene.data.views[id]["byteLength"], len);
        }
        assert_eq!(&scene.data.binary[4..6], &65_534u16.to_le_bytes());
        assert_eq!(&scene.data.binary[16..20], &65_535u32.to_le_bytes());
    }

    #[test]
    fn fixed_slots_form_a_centered_grid_and_spin_each_panel_in_place() {
        let labels: Vec<_> = (0..5).map(|i| format!("Orbital {i}")).collect();
        let mut movie = AnimatedOrbitalGlb::new(labels.clone());
        let geometry = geometry();
        let meshes = mesh(false);
        let frames: Vec<_> = (0..5)
            .map(|_| frame(&geometry, meshes.clone(), 0))
            .collect();
        movie.frame(0., 0.5, &frames).unwrap();
        let bytes = movie.finish(1., 360., 0, || false).unwrap().unwrap();
        let (document, _) = super::super::super::tests::unpack(&bytes);
        let nodes = document["nodes"].as_array().unwrap();
        let roots = document["scenes"][0]["nodes"].as_array().unwrap();
        assert_eq!(roots.len(), 10);
        for (i, node) in nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.get("skin").is_some())
        {
            assert!(roots.contains(&json!(i)));
            assert!(node.get("translation").is_none());
        }
        let slots: Vec<_> = roots
            .iter()
            .map(|n| &nodes[n.as_u64().unwrap() as usize])
            .filter(|node| node.pointer("/extras/orbitalPanel").is_some())
            .collect();
        assert_eq!(
            slots
                .iter()
                .map(|n| n["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            labels
        );
        let x = |i: usize| slots[i]["translation"][0].as_f64().unwrap();
        let y = |i: usize| slots[i]["translation"][1].as_f64().unwrap();
        assert!(x(0) < x(1) && x(1) < x(2));
        assert!(x(3) < 0. && x(4) > 0.);
        assert_eq!(x(3), -x(4));
        assert!(y(0) > y(3));
        for channel in document["animations"][0]["channels"].as_array().unwrap() {
            assert!(!roots.contains(&channel["target"]["node"]));
        }
    }

    #[test]
    fn malformed_surfaces_fail_and_canceling_does_not_package_a_partial_scene() {
        let geometry = geometry();
        let mut bad = mesh(false);
        Arc::get_mut(&mut bad).unwrap()[0].triangles[0][0] = 999;
        let mut movie = AnimatedOrbitalGlb::new(["HOMO".into()]);
        assert!(
            movie
                .frame(0., 0., &[frame(&geometry, bad, 0)])
                .unwrap_err()
                .contains("orbital")
        );
        let mut movie = AnimatedOrbitalGlb::new(["HOMO".into()]);
        movie
            .frame(0., 0., &[frame(&geometry, mesh(false), 0)])
            .unwrap();
        assert!(movie.finish(1., 0., 0, || true).unwrap().is_none());
    }
}
