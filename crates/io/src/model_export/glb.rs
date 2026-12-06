//! Self-contained glTF 2.0 binary meshes, using only core materials and attributes.

pub mod animation;

use std::collections::BTreeMap;

use reshiki_model::models3d::{Style, export_geometry::Geometry};
use serde_json::{Value, json};

// A centimetre per ångström gives Office a useful physical insertion size while
// retaining molecular proportions. The current view already has glTF's +Y up
// and +Z toward the viewer; no reflection or extra rotation is needed.
const METRES_PER_ANGSTROM: f64 = 0.01;
// Bound both the file size and the memory used when expanding large structures.
const MAX_BINARY_BYTES: usize = 256 * 1024 * 1024;
// glTF forbids the all-ones index, so 65,535 vertices is the u16 limit.
const MAX_BATCH_VERTICES: usize = u16::MAX as usize;
const VERTEX_BYTES: usize = 24;
const SPHERE_SEGMENTS: u16 = 24;
const SPHERE_RINGS: u16 = 16;
const CYLINDER_SEGMENTS: u16 = 24;
// Angular half-width of ORTEP principal-section bands on the unit sphere.
const SECTION_HALF_WIDTH: f32 = 0.025;
const OUTLINE_ANGSTROM: f64 = 0.026;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Material {
    Fill([u8; 3]),
    Outline,
}

type Materials = BTreeMap<Material, Vec<Mesh>>;

#[derive(Clone, Copy)]
struct Vertex {
    position: [f32; 3],
    normal: [f32; 3],
}

#[derive(Default)]
struct Mesh {
    vertices: Vec<Vertex>,
    indices: Vec<u16>,
}

/// The extractor has already validated the molecular geometry. Check generated
/// floats and encoded lengths here so malformed binary data cannot be emitted.
pub(super) fn encode(geometry: &Geometry, style: Style) -> Result<Vec<u8>, String> {
    let sphere = sphere();
    let cylinder = cylinder();
    let mut materials = Materials::new();
    let mut binary_bytes = 0usize;
    let matte = !geometry.glossy;
    let outlined = matte && style != Style::Wireframe;

    for ball in &geometry.balls {
        let center = ball.center.map(f64::from);
        let radius = f64::from(ball.radius);
        let transform = |vertex: &Vertex| Vertex {
            position: zip(center, vertex.position, |a, b| {
                ((a + f64::from(b) * radius) * METRES_PER_ANGSTROM) as f32
            }),
            normal: vertex.normal,
        };
        append(
            &mut materials,
            Material::Fill(ball.color),
            &sphere,
            &mut binary_bytes,
            transform,
        )?;
        if outlined {
            append_shell(
                &mut materials,
                &sphere,
                &mut binary_bytes,
                outline_offset(radius),
                transform,
            )?;
        }
    }
    for ellipsoid in &geometry.ellipsoids {
        let center = ellipsoid.center.map(f64::from);
        let axes = ellipsoid.axes.map(|axis| axis.map(f64::from));
        let [a, b, c] = axes;
        let contour_offset = outline_offset(
            axes.map(|axis| axis.into_iter().map(|v| v * v).sum::<f64>().sqrt())
                .into_iter()
                .fold(f64::INFINITY, f64::min),
        );
        let determinant = zip(a, cross(b, c), |a, b| a * b).into_iter().sum::<f64>();
        // The extractor supplies proper-handed principal semiaxes. Applying
        // their inverse transpose keeps lighting perpendicular to the curved
        // surface, including strongly anisotropic displacement ellipsoids.
        let inverse_transpose = [cross(b, c), cross(c, a), cross(a, b)]
            .map(|axis| axis.map(|component| component / determinant));
        let transform = |vertex: &Vertex| Vertex {
            position: zip(
                center,
                transformed(axes, vertex.position.map(f64::from)),
                |center, offset| ((center + offset) * METRES_PER_ANGSTROM) as f32,
            ),
            normal: normalized(transformed(inverse_transpose, vertex.normal.map(f64::from)))
                .map(|component| component as f32),
        };
        if ellipsoid.anisotropic {
            let facing = axes.map(|[_, _, z]| if z < 0. { -1. } else { 1. });
            let [base, octant, sections] = sectioned_sphere(facing);
            for (mesh, color) in [
                (&base, ellipsoid.color),
                (&octant, darkened(ellipsoid.color, 0.26)),
                (&sections, darkened(ellipsoid.color, 0.65)),
            ] {
                append(
                    &mut materials,
                    Material::Fill(color),
                    mesh,
                    &mut binary_bytes,
                    transform,
                )?;
            }
            if outlined {
                // One closed hull covers the whole ellipsoid; section material
                // boundaries never receive their own overlapping shells.
                let mut hull = base;
                hull.indices.extend(octant.indices);
                hull.indices.extend(sections.indices);
                append_shell(
                    &mut materials,
                    &hull,
                    &mut binary_bytes,
                    contour_offset,
                    transform,
                )?;
            }
        } else {
            append(
                &mut materials,
                Material::Fill(ellipsoid.color),
                &sphere,
                &mut binary_bytes,
                transform,
            )?;
            if outlined {
                append_shell(
                    &mut materials,
                    &sphere,
                    &mut binary_bytes,
                    contour_offset,
                    transform,
                )?;
            }
        }
    }
    for bond in geometry.bonds.iter().chain(&geometry.dashes) {
        let start = bond.start.map(f64::from);
        let end = bond.end.map(f64::from);
        if bond.start_color == bond.end_color {
            append_cylinder(
                &mut materials,
                &cylinder,
                &mut binary_bytes,
                [start, end],
                bond.radius,
                Some(bond.start_color),
                outlined,
            )?;
        } else {
            // Separate closed halves preserve the renderer's sharp element
            // color boundary without textures or interpolated vertex colors.
            let middle = bond.middle.map(f64::from);
            for (a, b, color) in [
                (start, middle, bond.start_color),
                (middle, end, bond.end_color),
            ] {
                append_cylinder(
                    &mut materials,
                    &cylinder,
                    &mut binary_bytes,
                    [a, b],
                    bond.radius,
                    Some(color),
                    false,
                )?;
            }
            if outlined {
                // Color seams divide the fill, never the contour: a single
                // full-length hull avoids visible internal cap rings.
                append_cylinder(
                    &mut materials,
                    &cylinder,
                    &mut binary_bytes,
                    [start, end],
                    bond.radius,
                    None,
                    true,
                )?;
            }
        }
    }
    if materials.is_empty() {
        return Err("The 3D model has no visible geometry to export.".into());
    }

    let mut binary = Vec::with_capacity(binary_bytes);
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut gltf_materials = Vec::new();
    let mut primitives = Vec::new();
    for (kind, batches) in materials {
        let material = gltf_materials.len();
        gltf_materials.push(material_value(kind, matte));
        for batch in batches {
            let vertex_view = views.len();
            let vertex_offset = binary.len();
            let mut min = [f32::INFINITY; 3];
            let mut max = [f32::NEG_INFINITY; 3];
            for vertex in &batch.vertices {
                for ((minimum, maximum), value) in
                    min.iter_mut().zip(max.iter_mut()).zip(vertex.position)
                {
                    *minimum = minimum.min(value);
                    *maximum = maximum.max(value);
                }
                for value in vertex.position.into_iter().chain(vertex.normal) {
                    binary.extend_from_slice(&value.to_le_bytes());
                }
            }
            views.push(json!({
                "buffer": 0,
                "byteOffset": vertex_offset,
                "byteLength": binary.len() - vertex_offset,
                "byteStride": VERTEX_BYTES,
                "target": 34962
            }));
            let position = accessors.len();
            accessors.push(json!({
                "bufferView": vertex_view,
                "byteOffset": 0,
                "componentType": 5126,
                "count": batch.vertices.len(),
                "type": "VEC3",
                "min": min,
                "max": max
            }));
            let normal = accessors.len();
            accessors.push(json!({
                "bufferView": vertex_view,
                "byteOffset": 12,
                "componentType": 5126,
                "count": batch.vertices.len(),
                "type": "VEC3"
            }));
            let index_offset = binary.len();
            for index in &batch.indices {
                binary.extend_from_slice(&index.to_le_bytes());
            }
            let index_view = views.len();
            views.push(json!({
                "buffer": 0,
                "byteOffset": index_offset,
                "byteLength": binary.len() - index_offset,
                "target": 34963
            }));
            let indices = accessors.len();
            accessors.push(json!({
                "bufferView": index_view,
                "componentType": 5123,
                "count": batch.indices.len(),
                "type": "SCALAR"
            }));
            primitives.push(json!({
                "attributes": { "POSITION": position, "NORMAL": normal },
                "indices": indices,
                "material": material,
                "mode": 4
            }));
            while !binary.len().is_multiple_of(4) {
                binary.push(0);
            }
        }
    }
    let document = json!({
        "asset": {
            "version": "2.0",
            "generator": "ReShiki",
            "extras": { "sourceUnit": "angstrom", "metresPerAngstrom": METRES_PER_ANGSTROM }
        },
        "scene": 0,
        "scenes": [{ "name": "Molecular model", "nodes": [0] }],
        "nodes": [{ "name": "Molecular model", "mesh": 0 }],
        "meshes": [{ "name": "Atoms and bonds", "primitives": primitives }],
        "materials": gltf_materials,
        "buffers": [{ "byteLength": binary.len() }],
        "bufferViews": views,
        "accessors": accessors
    });
    package(document, binary)
}

fn material_value(kind: Material, matte: bool) -> Value {
    match kind {
        Material::Fill(color) => {
            let [red, green, blue] = color;
            let rgb = color.map(linear);
            let [r, g, b] = rgb;
            let [dr, dg, db] = if matte { rgb.map(|c| c * 0.35) } else { rgb };
            let mut material = serde_json::Map::new();
            material.insert(
                "name".into(),
                json!(format!("#{red:02X}{green:02X}{blue:02X}")),
            );
            material.insert(
                "pbrMetallicRoughness".into(),
                json!({
                    "baseColorFactor": [dr, dg, db, 1.0],
                    "metallicFactor": 0.0,
                    "roughnessFactor": if matte { 1.0 } else { 0.3 }
                }),
            );
            if matte {
                material.insert("emissiveFactor".into(), json!(rgb.map(|c| c * 0.45)));
                material.insert(
                    "extras".into(),
                    json!({ "sourceBaseColorFactor": [r, g, b, 1.0] }),
                );
            }
            Value::Object(material)
        }
        Material::Outline => json!({
            "name": "ReShiki flat outline",
            "pbrMetallicRoughness": {
                "baseColorFactor": [0.0, 0.0, 0.0, 1.0],
                "metallicFactor": 0.0,
                "roughnessFactor": 1.0
            },
            "emissiveFactor": ([64, 67, 71].map(linear)),
            "doubleSided": false,
            "extras": { "maximumThicknessAngstrom": OUTLINE_ANGSTROM }
        }),
    }
}

fn append(
    materials: &mut Materials,
    material: Material,
    template: &Mesh,
    binary_bytes: &mut usize,
    transform: impl Fn(&Vertex) -> Vertex,
) -> Result<(), String> {
    let added = template.vertices.len() * VERTEX_BYTES + template.indices.len() * 2;
    *binary_bytes = binary_bytes
        .checked_add(added)
        .filter(|bytes| *bytes <= MAX_BINARY_BYTES)
        .ok_or_else(|| {
            "The 3D model is too large to export as GLB (256 MiB mesh limit).".to_string()
        })?;
    let batches = materials.entry(material).or_default();
    if batches
        .last()
        .is_none_or(|batch| batch.vertices.len() + template.vertices.len() > MAX_BATCH_VERTICES)
    {
        batches.push(Mesh::default());
    }
    let Some(batch) = batches.last_mut() else {
        return Err("Could not prepare the GLB mesh.".into());
    };
    batch.append_vertices(template, transform)
}

impl Mesh {
    fn append_vertices(
        &mut self,
        template: &Mesh,
        transform: impl Fn(&Vertex) -> Vertex,
    ) -> Result<(), String> {
        let base = u16::try_from(self.vertices.len())
            .map_err(|_| "The GLB mesh has too many vertices.".to_string())?;
        for vertex in &template.vertices {
            let vertex = transform(vertex);
            if !vertex
                .position
                .into_iter()
                .chain(vertex.normal)
                .all(f32::is_finite)
            {
                return Err("The 3D model contains invalid mesh coordinates.".into());
            }
            self.vertices.push(vertex);
        }
        for index in &template.indices {
            self.indices.push(
                base.checked_add(*index)
                    .ok_or_else(|| "The GLB mesh has too many vertices.".to_string())?,
            );
        }
        Ok(())
    }
}

fn outline_offset(radius: f64) -> f64 {
    OUTLINE_ANGSTROM.min(radius * 0.5) * METRES_PER_ANGSTROM
}

fn append_shell(
    materials: &mut Materials,
    template: &Mesh,
    binary_bytes: &mut usize,
    offset: f64,
    transform: impl Fn(&Vertex) -> Vertex,
) -> Result<(), String> {
    let hull = Mesh {
        vertices: template.vertices.clone(),
        indices: template
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|triangle| triangle.iter().rev().copied())
            .collect(),
    };
    append(
        materials,
        Material::Outline,
        &hull,
        binary_bytes,
        |vertex| {
            let vertex = transform(vertex);
            let normal = normalized(vertex.normal.map(f64::from));
            Vertex {
                position: zip(vertex.position, normal, |p, n| {
                    (f64::from(p) + offset * n) as f32
                }),
                normal: normal.map(|n| -n as f32),
            }
        },
    )
}

fn append_cylinder(
    materials: &mut Materials,
    template: &Mesh,
    binary_bytes: &mut usize,
    [start, end]: [[f64; 3]; 2],
    radius: f32,
    color: Option<[u8; 3]>,
    outlined: bool,
) -> Result<(), String> {
    let delta = zip(end, start, |a, b| a - b);
    let axis = normalized(delta);
    let [_, _, z] = axis;
    let reference = if z.abs() < 0.9 {
        [0., 0., 1.]
    } else {
        [0., 1., 0.]
    };
    let u = normalized(cross(reference, axis));
    let v = cross(axis, u);
    let radius = f64::from(radius);
    let transform = |start: [f64; 3], delta: [f64; 3], radius: f64, vertex: &Vertex| {
        let [x, y, t] = vertex.position.map(f64::from);
        let [nx, ny, nz] = vertex.normal.map(f64::from);
        let position = zip(
            zip(start, delta, |a, d| a + d * t),
            zip(u, v, |a, b| radius * (a * x + b * y)),
            |a, b| ((a + b) * METRES_PER_ANGSTROM) as f32,
        );
        let normal = zip(zip(u, v, |a, b| a * nx + b * ny), axis, |a, b| {
            (a + b * nz) as f32
        });
        Vertex { position, normal }
    };
    if let Some(color) = color {
        append(
            materials,
            Material::Fill(color),
            template,
            binary_bytes,
            |vertex| transform(start, delta, radius, vertex),
        )?;
    }
    if outlined {
        let offset = outline_offset(radius) / METRES_PER_ANGSTROM;
        let start = zip(start, axis, |p, axis| p - axis * offset);
        let delta = zip(delta, axis, |d, axis| d + axis * offset * 2.);
        // Offset both copies of a sharp rim together, keeping caps joined to
        // the cylinder sides instead of opening normal-offset cracks.
        append_shell(materials, template, binary_bytes, 0., |vertex| {
            transform(start, delta, radius + offset, vertex)
        })?;
    }
    Ok(())
}

fn sphere() -> Mesh {
    let rings: Vec<_> = (1..SPHERE_RINGS)
        .map(|ring| std::f32::consts::PI * f32::from(ring) / f32::from(SPHERE_RINGS))
        .collect();
    let segments: Vec<_> = (0..SPHERE_SEGMENTS)
        .map(|segment| std::f32::consts::TAU * f32::from(segment) / f32::from(SPHERE_SEGMENTS))
        .collect();
    sphere_grid(&rings, &segments)
}

fn sphere_grid(rings: &[f32], segments: &[f32]) -> Mesh {
    let mut mesh = Mesh::default();
    mesh.vertices.push(Vertex {
        position: [0., 0., 1.],
        normal: [0., 0., 1.],
    });
    for &theta in rings {
        let (sin, cos) = theta.sin_cos();
        for &phi in segments {
            let (s, c) = phi.sin_cos();
            let normal = [sin * c, sin * s, cos];
            mesh.vertices.push(Vertex {
                position: normal,
                normal,
            });
        }
    }
    // Both callers use fixed grids with at most 546 vertices.
    let count = segments.len() as u16;
    let south = 1 + rings.len() as u16 * count;
    mesh.vertices.push(Vertex {
        position: [0., 0., -1.],
        normal: [0., 0., -1.],
    });
    for segment in 0..count {
        let next = (segment + 1) % count;
        mesh.indices.extend([0, 1 + segment, 1 + next]);
        for ring in 0..rings.len() as u16 - 1 {
            let a = 1 + ring * count + segment;
            let b = 1 + ring * count + next;
            let c = a + count;
            let d = b + count;
            mesh.indices.extend([a, c, b, b, c, d]);
        }
        let last = 1 + (rings.len() as u16 - 1) * count;
        mesh.indices.extend([south, last + next, last + segment]);
    }
    mesh
}

fn sectioned_sphere(facing: [f64; 3]) -> [Mesh; 3] {
    let mut rings: Vec<_> = (1..SPHERE_RINGS)
        .map(|ring| std::f32::consts::PI * f32::from(ring) / f32::from(SPHERE_RINGS))
        .collect();
    rings.extend([
        std::f32::consts::FRAC_PI_2 - SECTION_HALF_WIDTH,
        std::f32::consts::FRAC_PI_2 + SECTION_HALF_WIDTH,
    ]);
    rings.sort_by(f32::total_cmp);
    let mut segments: Vec<_> = (0..SPHERE_SEGMENTS)
        .map(|segment| std::f32::consts::TAU * f32::from(segment) / f32::from(SPHERE_SEGMENTS))
        .collect();
    for quarter in 0..4 {
        let angle = quarter as f32 * std::f32::consts::FRAC_PI_2;
        segments.extend([
            (angle - SECTION_HALF_WIDTH).rem_euclid(std::f32::consts::TAU),
            angle + SECTION_HALF_WIDTH,
        ]);
    }
    segments.sort_by(f32::total_cmp);
    let template = sphere_grid(&rings, &segments);
    let mut base = Mesh {
        vertices: template.vertices.clone(),
        indices: vec![],
    };
    let mut octant = Mesh {
        vertices: template.vertices.clone(),
        indices: vec![],
    };
    let mut sections = Mesh {
        vertices: template.vertices.clone(),
        indices: vec![],
    };
    for triangle in template.indices.as_chunks::<3>().0 {
        let center = triangle
            .iter()
            .filter_map(|&index| template.vertices.get(usize::from(index)))
            .fold([0.; 3], |sum, vertex| {
                zip(sum, vertex.position, |sum, component| {
                    sum + f64::from(component)
                })
            });
        let [x, y, z] = normalized(center);
        let latitude = z.asin().abs();
        let quarter_angle = y.atan2(x).rem_euclid(std::f64::consts::FRAC_PI_2);
        let longitude = quarter_angle.min(std::f64::consts::FRAC_PI_2 - quarter_angle);
        let mesh = if latitude < f64::from(SECTION_HALF_WIDTH)
            || longitude < f64::from(SECTION_HALF_WIDTH)
        {
            &mut sections
        } else if zip(center, facing, |component, sign| component * sign)
            .into_iter()
            .all(|component| component >= 0.)
        {
            &mut octant
        } else {
            &mut base
        };
        mesh.indices.extend_from_slice(triangle);
    }
    [base, octant, sections]
}

fn cylinder() -> Mesh {
    let mut mesh = Mesh::default();
    // Duplicate the cap rim vertices so cap normals remain flat and side
    // normals remain smooth; the positions still form a closed solid.
    for (z, cap) in [(0., false), (1., false), (0., true), (1., true)] {
        for segment in 0..CYLINDER_SEGMENTS {
            let angle = std::f32::consts::TAU * f32::from(segment) / f32::from(CYLINDER_SEGMENTS);
            let (s, c) = angle.sin_cos();
            mesh.vertices.push(Vertex {
                position: [c, s, z],
                normal: if cap {
                    [0., 0., z * 2. - 1.]
                } else {
                    [c, s, 0.]
                },
            });
        }
    }
    let bottom = CYLINDER_SEGMENTS * 4;
    let top = bottom + 1;
    for z in [0., 1.] {
        mesh.vertices.push(Vertex {
            position: [0., 0., z],
            normal: [0., 0., z * 2. - 1.],
        });
    }
    for segment in 0..CYLINDER_SEGMENTS {
        let next = (segment + 1) % CYLINDER_SEGMENTS;
        mesh.indices.extend([
            segment,
            next,
            segment + CYLINDER_SEGMENTS,
            next,
            next + CYLINDER_SEGMENTS,
            segment + CYLINDER_SEGMENTS,
            bottom,
            CYLINDER_SEGMENTS * 2 + next,
            CYLINDER_SEGMENTS * 2 + segment,
            top,
            CYLINDER_SEGMENTS * 3 + segment,
            CYLINDER_SEGMENTS * 3 + next,
        ]);
    }
    mesh
}

fn zip<A: Copy, B: Copy, C>(a: [A; 3], b: [B; 3], f: impl Fn(A, B) -> C) -> [C; 3] {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [f(ax, bx), f(ay, by), f(az, bz)]
}

fn transformed([a, b, c]: [[f64; 3]; 3], [x, y, z]: [f64; 3]) -> [f64; 3] {
    zip(zip(a, b, |a, b| a * x + b * y), c, |ab, c| ab + c * z)
}

fn cross([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

fn normalized(v: [f64; 3]) -> [f64; 3] {
    let length = v.into_iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / length)
}

fn linear(channel: u8) -> f64 {
    let srgb = f64::from(channel) / 255.;
    if srgb <= 0.04045 {
        srgb / 12.92
    } else {
        ((srgb + 0.055) / 1.055).powf(2.4)
    }
}

fn darkened(color: [u8; 3], amount: f32) -> [u8; 3] {
    color.map(|channel| {
        let channel = f32::from(channel);
        (channel + (0. - channel) * amount).round() as u8
    })
}

fn package(document: Value, binary: Vec<u8>) -> Result<Vec<u8>, String> {
    let mut json = serde_json::to_vec(&document)
        .map_err(|error| format!("Could not encode the GLB scene: {error}"))?;
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let length = 12usize
        .checked_add(8)
        .and_then(|length| length.checked_add(json.len()))
        .and_then(|length| length.checked_add(8))
        .and_then(|length| length.checked_add(binary.len()))
        .and_then(|length| u32::try_from(length).ok())
        .ok_or_else(|| "The GLB file exceeds its 4 GiB format limit.".to_string())?;
    let json_length = u32::try_from(json.len())
        .map_err(|_| "The GLB scene exceeds its 4 GiB format limit.".to_string())?;
    let binary_length = u32::try_from(binary.len())
        .map_err(|_| "The GLB mesh exceeds its 4 GiB format limit.".to_string())?;
    let mut output = Vec::with_capacity(length as usize);
    for word in [0x4654_6c67, 2, length, json_length, 0x4e4f_534a] {
        output.extend_from_slice(&word.to_le_bytes());
    }
    output.extend_from_slice(&json);
    output.extend_from_slice(&binary_length.to_le_bytes());
    output.extend_from_slice(&0x004e_4942u32.to_le_bytes());
    output.extend_from_slice(&binary);
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_model::models3d::export_geometry::{Ball, Ellipsoid, Stick};

    fn encode_unoutlined(geometry: &Geometry) -> Result<Vec<u8>, String> {
        encode(geometry, Style::Wireframe)
    }

    pub(super) fn unpack(bytes: &[u8]) -> (Value, &[u8]) {
        let word = |offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(word(0), 0x4654_6c67);
        assert_eq!(word(4), 2);
        assert_eq!(word(8) as usize, bytes.len());
        assert_eq!(word(16), 0x4e4f_534a);
        let json_end = 20 + word(12) as usize;
        assert_eq!(json_end % 4, 0);
        let document: Value = serde_json::from_slice(&bytes[20..json_end]).unwrap();
        assert_eq!(word(json_end + 4), 0x004e_4942);
        let binary = &bytes[json_end + 8..];
        assert_eq!(binary.len(), word(json_end) as usize);
        assert_eq!(binary.len() % 4, 0);
        assert_eq!(document["buffers"][0]["byteLength"], binary.len());
        assert!(document["buffers"][0].get("uri").is_none());
        (document, binary)
    }

    fn vectors(document: &Value, binary: &[u8], accessor: usize) -> Vec<[f32; 3]> {
        let accessor = &document["accessors"][accessor];
        assert_eq!(accessor["componentType"], 5126);
        assert_eq!(accessor["type"], "VEC3");
        let view = &document["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
        let offset = view["byteOffset"].as_u64().unwrap() as usize
            + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
        let stride = view["byteStride"].as_u64().unwrap_or(12) as usize;
        (0..accessor["count"].as_u64().unwrap() as usize)
            .map(|vertex| {
                std::array::from_fn(|component| {
                    let start = offset + vertex * stride + component * 4;
                    f32::from_le_bytes(binary[start..start + 4].try_into().unwrap())
                })
            })
            .collect()
    }

    fn indices(document: &Value, binary: &[u8], primitive: &Value) -> Vec<usize> {
        let accessor = &document["accessors"][primitive["indices"].as_u64().unwrap() as usize];
        assert_eq!(accessor["componentType"], 5123);
        let view = &document["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
        let offset = view["byteOffset"].as_u64().unwrap() as usize;
        binary[offset..offset + accessor["count"].as_u64().unwrap() as usize * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|bytes| u16::from_le_bytes(*bytes) as usize)
            .collect()
    }

    fn contour_geometry() -> Geometry {
        let color = [120, 80, 200];
        Geometry {
            balls: vec![Ball {
                atom: 0,
                center: [-3., 0., 0.],
                radius: 0.33,
                color,
            }],
            ellipsoids: vec![Ellipsoid {
                center: [3., 0., 0.],
                axes: [[0.4, 0.4, 0.], [-0.2, 0.2, 0.], [0., 0., 0.15]],
                color,
                anisotropic: true,
            }],
            bonds: vec![Stick {
                atoms: [0, 1],
                start: [0., -3., 0.],
                end: [0., -2., 1.],
                middle: [0., -2.5, 0.5],
                radius: 0.085,
                start_color: color,
                end_color: color,
            }],
            dashes: vec![],
            glossy: false,
        }
    }

    /// A dashed bond's pieces reach the file as a stick does; STL leaves
    /// them out.
    #[test]
    fn dashed_bond_pieces_export_as_sticks() {
        let mut geometry = contour_geometry();
        let solid = encode(&geometry, Style::Stick).unwrap();
        geometry.dashes = std::mem::take(&mut geometry.bonds);
        let dashed = encode(&geometry, Style::Stick).unwrap();
        assert_eq!(unpack(&dashed), unpack(&solid));
        geometry.dashes.clear();
        assert_ne!(encode(&geometry, Style::Stick).unwrap(), dashed);
    }

    #[test]
    fn flat_matte_preserves_fill_geometry_and_adds_one_closed_inverted_contour() {
        let geometry = contour_geometry();
        let flat = encode(&geometry, Style::Ellipsoids).unwrap();
        let mut glossy_geometry = geometry.clone();
        glossy_geometry.glossy = true;
        let glossy = encode(&glossy_geometry, Style::Ellipsoids).unwrap();
        let (flat, flat_binary) = unpack(&flat);
        let (glossy, glossy_binary) = unpack(&glossy);
        let flat_materials = flat["materials"].as_array().unwrap();
        let glossy_materials = glossy["materials"].as_array().unwrap();
        assert_eq!(flat_materials.len(), glossy_materials.len() + 1);
        for (flat, glossy) in flat_materials.iter().zip(glossy_materials) {
            assert_eq!(flat["name"], glossy["name"]);
            let palette = &glossy["pbrMetallicRoughness"]["baseColorFactor"];
            assert_eq!(flat["extras"]["sourceBaseColorFactor"], *palette);
            assert_eq!(flat["pbrMetallicRoughness"]["roughnessFactor"], 1.0);
            assert!(glossy.get("emissiveFactor").is_none());
            assert_eq!(glossy["pbrMetallicRoughness"]["roughnessFactor"], 0.3);
            for axis in 0..3 {
                let source = palette[axis].as_f64().unwrap();
                assert_eq!(
                    flat["pbrMetallicRoughness"]["baseColorFactor"][axis]
                        .as_f64()
                        .unwrap(),
                    source * 0.35
                );
                assert_eq!(
                    flat["emissiveFactor"][axis].as_f64().unwrap(),
                    source * 0.45
                );
            }
        }
        let flat_primitives = flat["meshes"][0]["primitives"].as_array().unwrap();
        let glossy_primitives = glossy["meshes"][0]["primitives"].as_array().unwrap();
        for (flat_primitive, glossy_primitive) in flat_primitives.iter().zip(glossy_primitives) {
            for attribute in ["POSITION", "NORMAL"] {
                let flat_id = flat_primitive["attributes"][attribute].as_u64().unwrap() as usize;
                let glossy_id =
                    glossy_primitive["attributes"][attribute].as_u64().unwrap() as usize;
                assert_eq!(
                    vectors(&flat, flat_binary, flat_id),
                    vectors(&glossy, glossy_binary, glossy_id)
                );
            }
            assert_eq!(
                indices(&flat, flat_binary, flat_primitive),
                indices(&glossy, glossy_binary, glossy_primitive)
            );
        }
        let shell = flat_primitives.last().unwrap();
        let material = &flat_materials[shell["material"].as_u64().unwrap() as usize];
        assert_eq!(material["name"], "ReShiki flat outline");
        assert_eq!(material["doubleSided"], false);
        assert!(material.get("alphaMode").is_none());
        let positions = vectors(
            &flat,
            flat_binary,
            shell["attributes"]["POSITION"].as_u64().unwrap() as usize,
        );
        let normals = vectors(
            &flat,
            flat_binary,
            shell["attributes"]["NORMAL"].as_u64().unwrap() as usize,
        );
        // The three ORTEP fill regions share one complete contour surface.
        assert_eq!(positions.len(), 362 + 546 + 98);
        let triangles = indices(&flat, flat_binary, shell);
        assert_eq!(triangles.len() / 3, 720 + 1088 + 96);
        let mut edges: BTreeMap<_, (usize, i32)> = BTreeMap::new();
        for triangle in triangles.as_chunks::<3>().0 {
            let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
            let edge = |a: usize, b: usize| {
                zip(positions[a], positions[b], |a, b| {
                    f64::from(a) - f64::from(b)
                })
            };
            let face = cross(edge(b, a), edge(c, a));
            let normal = zip(
                zip(normals[a], normals[b], |a, b| a + b),
                normals[c],
                |a, b| a + b,
            );
            assert!(
                zip(face, normal, |a, b| a * f64::from(b))
                    .into_iter()
                    .sum::<f64>()
                    > 0.
            );
            for (a, b) in [(a, b), (b, c), (c, a)] {
                let a = positions[a].map(f32::to_bits);
                let b = positions[b].map(f32::to_bits);
                let (key, direction) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
                let edge = edges.entry(key).or_default();
                edge.0 += 1;
                edge.1 += direction;
            }
        }
        assert!(
            edges
                .values()
                .all(|&(count, direction)| count == 2 && direction == 0)
        );
        let original_primitive = glossy_primitives
            .iter()
            .find(|primitive| {
                glossy_materials[primitive["material"].as_u64().unwrap() as usize]["name"]
                    == "#7850C8"
            })
            .unwrap();
        let original = vectors(
            &glossy,
            glossy_binary,
            original_primitive["attributes"]["POSITION"]
                .as_u64()
                .unwrap() as usize,
        );
        // Filled atom glyphs retain their original radius; the hull alone expands.
        let offset = (f64::from(positions[0][2]) - f64::from(original[0][2])).abs();
        assert!((offset - OUTLINE_ANGSTROM * METRES_PER_ANGSTROM).abs() < 1e-8);
        assert!(
            normals
                .iter()
                .all(|n| (n.iter().map(|v| v * v).sum::<f32>() - 1.).abs() < 1e-5)
        );
    }

    #[test]
    fn wireframe_receives_matte_colors_without_changing_thin_geometry() {
        let mut geometry = contour_geometry();
        geometry.balls.clear();
        geometry.ellipsoids.clear();
        let flat = encode(&geometry, Style::Wireframe).unwrap();
        geometry.glossy = true;
        let glossy = encode(&geometry, Style::Wireframe).unwrap();
        let (flat, flat_binary) = unpack(&flat);
        let (glossy, glossy_binary) = unpack(&glossy);
        assert_eq!(flat["materials"].as_array().unwrap().len(), 1);
        assert_eq!(flat["meshes"][0]["primitives"].as_array().unwrap().len(), 1);
        assert!(flat["materials"][0].get("emissiveFactor").is_some());
        let flat_primitive = &flat["meshes"][0]["primitives"][0];
        let glossy_primitive = &glossy["meshes"][0]["primitives"][0];
        for attribute in ["POSITION", "NORMAL"] {
            assert_eq!(
                vectors(
                    &flat,
                    flat_binary,
                    flat_primitive["attributes"][attribute].as_u64().unwrap() as usize
                ),
                vectors(
                    &glossy,
                    glossy_binary,
                    glossy_primitive["attributes"][attribute].as_u64().unwrap() as usize
                )
            );
        }
        assert_eq!(
            indices(&flat, flat_binary, flat_primitive),
            indices(&glossy, glossy_binary, glossy_primitive)
        );
    }

    #[test]
    fn colored_bond_halves_share_one_contour_without_an_internal_cap_seam() {
        let mut geometry = contour_geometry();
        geometry.balls.clear();
        geometry.ellipsoids.clear();
        geometry.bonds[0].end_color = [200, 80, 120];
        let bytes = encode(&geometry, Style::Stick).unwrap();
        let (document, binary) = unpack(&bytes);
        let primitives = document["meshes"][0]["primitives"].as_array().unwrap();
        assert_eq!(primitives.len(), 3);
        for primitive in &primitives[..2] {
            assert_eq!(indices(&document, binary, primitive).len(), 96 * 3);
        }
        let shell = &primitives[2];
        assert_eq!(
            document["materials"][shell["material"].as_u64().unwrap() as usize]["name"],
            "ReShiki flat outline"
        );
        assert_eq!(indices(&document, binary, shell).len(), 96 * 3);
        assert_eq!(
            document["accessors"][shell["attributes"]["POSITION"].as_u64().unwrap() as usize]["count"],
            98
        );
    }

    #[test]
    fn tiny_glyph_contours_are_bounded_and_count_toward_the_mesh_budget() {
        assert_eq!(outline_offset(0.01), 0.005 * METRES_PER_ANGSTROM);
        assert_eq!(outline_offset(1.), OUTLINE_ANGSTROM * METRES_PER_ANGSTROM);
        let mut bytes = MAX_BINARY_BYTES;
        let mut materials = Materials::new();
        let error = append_shell(
            &mut materials,
            &sphere(),
            &mut bytes,
            outline_offset(1.),
            |v| *v,
        )
        .unwrap_err();
        assert!(error.contains("256 MiB"));
        assert!(materials.is_empty());
    }

    #[test]
    fn glb_is_self_contained_with_valid_buffers_indices_bounds_and_colors() {
        let color = [128, 64, 255];
        let bytes = encode_unoutlined(&Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![Ball {
                atom: 0,
                center: [1., 2., 3.],
                radius: 0.5,
                color,
            }],
            bonds: vec![Stick {
                atoms: [0, 1],
                start: [-1., -2., -3.],
                end: [1., 2., 3.],
                middle: [0.; 3],
                radius: 0.085,
                start_color: color,
                end_color: [255, 0, 0],
            }],
        })
        .unwrap();
        let (document, binary) = unpack(&bytes);
        assert_eq!(document["asset"]["version"], "2.0");
        assert_eq!(document["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(document["meshes"].as_array().unwrap().len(), 1);
        assert_eq!(document["materials"].as_array().unwrap().len(), 2);
        assert!(document.get("extensionsRequired").is_none());
        let base = &document["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"];
        assert!((base[0].as_f64().unwrap() - 0.2158605001 * 0.35).abs() < 1e-9);
        assert!((base[1].as_f64().unwrap() - 0.0512694584 * 0.35).abs() < 1e-9);
        assert_eq!(base[2], 0.35);
        assert_eq!(base[3], 1.);
        assert_eq!(
            document["materials"][0]["pbrMetallicRoughness"]["roughnessFactor"],
            1.0
        );
        for view in document["bufferViews"].as_array().unwrap() {
            let offset = view["byteOffset"].as_u64().unwrap() as usize;
            let length = view["byteLength"].as_u64().unwrap() as usize;
            assert_eq!(offset % 4, 0);
            assert!(offset + length <= binary.len());
        }
        for primitive in document["meshes"][0]["primitives"].as_array().unwrap() {
            assert_eq!(primitive["mode"], 4);
            let position_id = primitive["attributes"]["POSITION"].as_u64().unwrap() as usize;
            let normal_id = primitive["attributes"]["NORMAL"].as_u64().unwrap() as usize;
            let positions = vectors(&document, binary, position_id);
            let normals = vectors(&document, binary, normal_id);
            assert_eq!(positions.len(), normals.len());
            let accessor = &document["accessors"][position_id];
            for axis in 0..3 {
                let min = positions.iter().map(|p| p[axis]).reduce(f32::min).unwrap();
                let max = positions.iter().map(|p| p[axis]).reduce(f32::max).unwrap();
                assert_eq!(accessor["min"][axis].as_f64().unwrap() as f32, min);
                assert_eq!(accessor["max"][axis].as_f64().unwrap() as f32, max);
            }
            for normal in &normals {
                assert!((normal.iter().map(|x| x * x).sum::<f32>() - 1.).abs() < 1e-5);
            }
            for triangle in indices(&document, binary, primitive).as_chunks::<3>().0 {
                assert!(triangle.iter().all(|&i| i < positions.len()));
                let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
                let edge = |a: usize, b: usize| {
                    zip(positions[a], positions[b], |a, b| {
                        f64::from(a) - f64::from(b)
                    })
                };
                let face = cross(edge(b, a), edge(c, a));
                let normal = zip(
                    zip(normals[a], normals[b], |a, b| a + b),
                    normals[c],
                    |a, b| f64::from(a + b),
                );
                assert!(zip(face, normal, |a, b| a * b).into_iter().sum::<f64>() > 0.);
            }
        }
    }

    #[test]
    fn sphere_preserves_view_axes_and_uses_centimetres_per_angstrom() {
        let bytes = encode_unoutlined(&Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![Ball {
                atom: 0,
                center: [1., 2., 3.],
                radius: 0.5,
                color: [0, 0, 0],
            }],
            bonds: vec![],
        })
        .unwrap();
        let (document, _) = unpack(&bytes);
        let position = &document["accessors"][0];
        for (actual, expected) in position["min"]
            .as_array()
            .unwrap()
            .iter()
            .zip([0.005, 0.015, 0.025])
        {
            assert!((actual.as_f64().unwrap() - expected).abs() < 1e-7);
        }
        for (actual, expected) in position["max"]
            .as_array()
            .unwrap()
            .iter()
            .zip([0.015, 0.025, 0.035])
        {
            assert!((actual.as_f64().unwrap() - expected).abs() < 1e-7);
        }
    }

    #[test]
    fn templates_are_closed_non_degenerate_solids() {
        let [mut ellipsoid, octant, sections] = sectioned_sphere([-1., 1., -1.]);
        ellipsoid.indices.extend(octant.indices);
        ellipsoid.indices.extend(sections.indices);
        for mesh in [sphere(), cylinder(), ellipsoid] {
            let mut edges: BTreeMap<_, (usize, i32)> = BTreeMap::new();
            for triangle in mesh.indices.as_chunks::<3>().0 {
                let points = [triangle[0], triangle[1], triangle[2]]
                    .map(|index| mesh.vertices[usize::from(index)].position);
                let [a, b, c] = points.map(|p| p.map(f64::from));
                let face = cross(zip(b, a, |b, a| b - a), zip(c, a, |c, a| c - a));
                assert!(face.into_iter().map(|x| x * x).sum::<f64>() > 1e-12);
                for (a, b) in [
                    (points[0], points[1]),
                    (points[1], points[2]),
                    (points[2], points[0]),
                ] {
                    let a = a.map(f32::to_bits);
                    let b = b.map(f32::to_bits);
                    let (key, direction) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
                    let entry = edges.entry(key).or_default();
                    entry.0 += 1;
                    entry.1 += direction;
                }
            }
            assert!(
                edges
                    .values()
                    .all(|&(count, direction)| count == 2 && direction == 0)
            );
        }
    }

    #[test]
    fn anisotropic_ellipsoids_have_true_axes_surface_normals_and_ortep_sections() {
        let center = [1., -2., 3.];
        let axes = [[1., 1., 0.4], [-0.25, 0.25, 0.], [-0.2, -0.2, 1.]];
        let color = [200, 100, 50];
        let bytes = encode_unoutlined(&Geometry {
            balls: vec![],
            bonds: vec![],
            ellipsoids: vec![Ellipsoid {
                center,
                axes,
                color,
                anisotropic: true,
            }],
            dashes: vec![],
            glossy: true,
        })
        .unwrap();
        let (document, binary) = unpack(&bytes);
        let materials = document["materials"].as_array().unwrap();
        assert_eq!(materials.len(), 3);
        for (material, color) in
            materials
                .iter()
                .zip([darkened(color, 0.65), darkened(color, 0.26), color])
        {
            assert_eq!(material["pbrMetallicRoughness"]["roughnessFactor"], 0.3);
            for (value, channel) in material["pbrMetallicRoughness"]["baseColorFactor"]
                .as_array()
                .unwrap()
                .iter()
                .zip(color)
            {
                assert!((value.as_f64().unwrap() - linear(channel)).abs() < 1e-12);
            }
        }
        let axes = axes.map(|axis| axis.map(f64::from));
        let mut triangles = std::collections::BTreeSet::new();
        let mut greatest_radial_normal_difference = 0f64;
        for primitive in document["meshes"][0]["primitives"].as_array().unwrap() {
            let positions = vectors(
                &document,
                binary,
                primitive["attributes"]["POSITION"].as_u64().unwrap() as usize,
            );
            let normals = vectors(
                &document,
                binary,
                primitive["attributes"]["NORMAL"].as_u64().unwrap() as usize,
            );
            for (&position, &normal) in positions.iter().zip(&normals) {
                let offset = zip(position, center, |p, c| {
                    f64::from(p) / METRES_PER_ANGSTROM - f64::from(c)
                });
                let mut equation = 0.;
                let mut gradient = [0.; 3];
                for axis in axes {
                    let squared = axis.into_iter().map(|x| x * x).sum::<f64>();
                    let coordinate =
                        zip(offset, axis, |p, a| p * a).into_iter().sum::<f64>() / squared;
                    equation += coordinate * coordinate;
                    gradient = zip(gradient, axis, |g, a| g + a * coordinate / squared);
                }
                assert!((equation - 1.).abs() < 1e-5, "surface equation {equation}");
                let normal = normal.map(f64::from);
                let expected = normalized(gradient);
                assert!(
                    zip(normal, expected, |a, b| (a - b).abs())
                        .into_iter()
                        .all(|d| d < 1e-5)
                );
                let difference = zip(normal, normalized(offset), |a, b| (a - b).powi(2))
                    .into_iter()
                    .sum::<f64>()
                    .sqrt();
                greatest_radial_normal_difference =
                    greatest_radial_normal_difference.max(difference);
            }
            for triangle in indices(&document, binary, primitive).as_chunks::<3>().0 {
                assert!(
                    triangles.insert([triangle[0], triangle[1], triangle[2]]),
                    "a triangle must have one material"
                );
                let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
                let edge = |a: usize, b: usize| {
                    zip(positions[a], positions[b], |a, b| {
                        f64::from(a) - f64::from(b)
                    })
                };
                let face = cross(edge(b, a), edge(c, a));
                assert!(
                    zip(face, normals[a], |a, b| a * f64::from(b))
                        .into_iter()
                        .sum::<f64>()
                        > 0.
                );
            }
        }
        assert!(greatest_radial_normal_difference > 0.2);
        assert_eq!(triangles.len(), 1088);
    }

    #[test]
    fn isotropic_ellipsoids_have_no_section_marks() {
        let bytes = encode_unoutlined(&Geometry {
            balls: vec![],
            bonds: vec![],
            dashes: vec![],
            glossy: false,
            ellipsoids: vec![Ellipsoid {
                center: [0.; 3],
                axes: [[0.3, 0., 0.], [0., 0.3, 0.], [0., 0., 0.3]],
                color: [200; 3],
                anisotropic: false,
            }],
        })
        .unwrap();
        let (document, _) = unpack(&bytes);
        assert_eq!(document["materials"].as_array().unwrap().len(), 1);
        assert_eq!(
            document["meshes"][0]["primitives"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(document["accessors"][0]["count"], 362);
    }

    #[test]
    fn bond_color_seam_uses_the_thermal_surface_middle() {
        let bytes = encode_unoutlined(&Geometry {
            balls: vec![],
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            bonds: vec![Stick {
                atoms: [0, 1],
                start: [-1., 0., 0.],
                end: [1., 0., 0.],
                middle: [0.4, 0., 0.],
                radius: 0.1,
                start_color: [128, 0, 0],
                end_color: [255, 0, 0],
            }],
        })
        .unwrap();
        let (document, _) = unpack(&bytes);
        let start = &document["accessors"][0];
        let end = &document["accessors"][3];
        assert!((start["min"][0].as_f64().unwrap() + 0.01).abs() < 1e-8);
        assert!((start["max"][0].as_f64().unwrap() - 0.004).abs() < 1e-8);
        assert!((end["min"][0].as_f64().unwrap() - 0.004).abs() < 1e-8);
        assert!((end["max"][0].as_f64().unwrap() - 0.01).abs() < 1e-8);
    }

    #[test]
    fn material_batches_split_before_u16_index_limit() {
        let bytes = encode_unoutlined(&Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![
                Ball {
                    atom: 0,
                    center: [0.; 3],
                    radius: 1.,
                    color: [1, 2, 3]
                };
                182
            ],
            bonds: vec![],
        })
        .unwrap();
        let (document, _) = unpack(&bytes);
        assert_eq!(document["materials"].as_array().unwrap().len(), 1);
        assert_eq!(
            document["meshes"][0]["primitives"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(document["accessors"][0]["count"], 65_522);
        assert_eq!(document["accessors"][3]["count"], 362);
    }

    #[test]
    fn malformed_generated_floats_and_excessive_expansion_return_errors() {
        assert!(
            encode_unoutlined(&Geometry {
                ellipsoids: vec![],
                dashes: vec![],
                glossy: false,
                balls: vec![Ball {
                    atom: 0,
                    center: [f32::NAN, 0., 0.],
                    radius: 1.,
                    color: [0; 3]
                }],
                bonds: vec![],
            })
            .is_err()
        );
        assert!(
            encode_unoutlined(&Geometry {
                ellipsoids: vec![],
                dashes: vec![],
                glossy: false,
                balls: vec![],
                bonds: vec![Stick {
                    atoms: [0, 1],
                    start: [0.; 3],
                    end: [0.; 3],
                    middle: [0.; 3],
                    radius: 1.,
                    start_color: [0; 3],
                    end_color: [0; 3]
                }],
            })
            .is_err()
        );
        let mut bytes = MAX_BINARY_BYTES;
        let mut materials = BTreeMap::new();
        let error = append(
            &mut materials,
            Material::Fill([0; 3]),
            &sphere(),
            &mut bytes,
            |v| *v,
        )
        .unwrap_err();
        assert!(error.contains("256 MiB"));
        assert!(materials.is_empty());
    }
}
