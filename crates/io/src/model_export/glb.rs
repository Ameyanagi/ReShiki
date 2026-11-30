//! Self-contained glTF 2.0 binary meshes, using only core materials and attributes.

use std::collections::BTreeMap;

use reshiki_model::models3d::export_geometry::Geometry;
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
pub(super) fn encode(geometry: &Geometry) -> Result<Vec<u8>, String> {
    let sphere = sphere();
    let cylinder = cylinder();
    let mut materials: BTreeMap<[u8; 3], Vec<Mesh>> = BTreeMap::new();
    let mut binary_bytes = 0usize;

    for ball in &geometry.balls {
        let center = ball.center.map(f64::from);
        let radius = f64::from(ball.radius);
        append(
            &mut materials,
            ball.color,
            &sphere,
            &mut binary_bytes,
            |vertex| Vertex {
                position: zip(center, vertex.position, |a, b| {
                    ((a + f64::from(b) * radius) * METRES_PER_ANGSTROM) as f32
                }),
                normal: vertex.normal,
            },
        )?;
    }
    for bond in &geometry.bonds {
        let start = bond.start.map(f64::from);
        let end = bond.end.map(f64::from);
        if bond.start_color == bond.end_color {
            append_cylinder(
                &mut materials,
                &cylinder,
                &mut binary_bytes,
                start,
                end,
                bond.radius,
                bond.start_color,
            )?;
        } else {
            // Separate closed halves preserve the renderer's sharp element
            // color boundary without textures or interpolated vertex colors.
            let middle = zip(start, end, |a, b| (a + b) / 2.);
            for (a, b, color) in [
                (start, middle, bond.start_color),
                (middle, end, bond.end_color),
            ] {
                append_cylinder(
                    &mut materials,
                    &cylinder,
                    &mut binary_bytes,
                    a,
                    b,
                    bond.radius,
                    color,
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
    for (color, batches) in materials {
        let material = gltf_materials.len();
        let [red, green, blue] = color;
        let [r, g, b] = color.map(linear);
        gltf_materials.push(json!({
            "name": format!("#{red:02X}{green:02X}{blue:02X}"),
            "pbrMetallicRoughness": {
                "baseColorFactor": [r, g, b, 1.0],
                "metallicFactor": 0.0,
                "roughnessFactor": 0.5
            }
        }));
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

fn append(
    materials: &mut BTreeMap<[u8; 3], Vec<Mesh>>,
    color: [u8; 3],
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
    let batches = materials.entry(color).or_default();
    if batches
        .last()
        .is_none_or(|batch| batch.vertices.len() + template.vertices.len() > MAX_BATCH_VERTICES)
    {
        batches.push(Mesh::default());
    }
    let Some(batch) = batches.last_mut() else {
        return Err("Could not prepare the GLB mesh.".into());
    };
    let base = u16::try_from(batch.vertices.len())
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
        batch.vertices.push(vertex);
    }
    for index in &template.indices {
        batch.indices.push(
            base.checked_add(*index)
                .ok_or_else(|| "The GLB mesh has too many vertices.".to_string())?,
        );
    }
    Ok(())
}

fn append_cylinder(
    materials: &mut BTreeMap<[u8; 3], Vec<Mesh>>,
    template: &Mesh,
    binary_bytes: &mut usize,
    start: [f64; 3],
    end: [f64; 3],
    radius: f32,
    color: [u8; 3],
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
    append(materials, color, template, binary_bytes, |vertex| {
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
    })
}

fn sphere() -> Mesh {
    let mut mesh = Mesh::default();
    mesh.vertices.push(Vertex {
        position: [0., 0., 1.],
        normal: [0., 0., 1.],
    });
    for ring in 1..SPHERE_RINGS {
        let theta = std::f32::consts::PI * f32::from(ring) / f32::from(SPHERE_RINGS);
        let (sin, cos) = theta.sin_cos();
        for segment in 0..SPHERE_SEGMENTS {
            let phi = std::f32::consts::TAU * f32::from(segment) / f32::from(SPHERE_SEGMENTS);
            let (s, c) = phi.sin_cos();
            let normal = [sin * c, sin * s, cos];
            mesh.vertices.push(Vertex {
                position: normal,
                normal,
            });
        }
    }
    let south = 1 + (SPHERE_RINGS - 1) * SPHERE_SEGMENTS;
    mesh.vertices.push(Vertex {
        position: [0., 0., -1.],
        normal: [0., 0., -1.],
    });
    for segment in 0..SPHERE_SEGMENTS {
        let next = (segment + 1) % SPHERE_SEGMENTS;
        mesh.indices.extend([0, 1 + segment, 1 + next]);
        for ring in 0..SPHERE_RINGS - 2 {
            let a = 1 + ring * SPHERE_SEGMENTS + segment;
            let b = 1 + ring * SPHERE_SEGMENTS + next;
            let c = a + SPHERE_SEGMENTS;
            let d = b + SPHERE_SEGMENTS;
            mesh.indices.extend([a, c, b, b, c, d]);
        }
        let last = 1 + (SPHERE_RINGS - 2) * SPHERE_SEGMENTS;
        mesh.indices.extend([south, last + next, last + segment]);
    }
    mesh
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
    use reshiki_model::models3d::export_geometry::{Ball, Stick};

    fn unpack(bytes: &[u8]) -> (Value, &[u8]) {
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

    #[test]
    fn glb_is_self_contained_with_valid_buffers_indices_bounds_and_colors() {
        let color = [128, 64, 255];
        let bytes = encode(&Geometry {
            balls: vec![Ball {
                center: [1., 2., 3.],
                radius: 0.5,
                color,
            }],
            bonds: vec![Stick {
                start: [-1., -2., -3.],
                end: [1., 2., 3.],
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
        assert!((base[0].as_f64().unwrap() - 0.2158605001).abs() < 1e-9);
        assert!((base[1].as_f64().unwrap() - 0.0512694584).abs() < 1e-9);
        assert_eq!(base[2], 1.);
        assert_eq!(base[3], 1.);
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
            let index = &document["accessors"][primitive["indices"].as_u64().unwrap() as usize];
            assert_eq!(index["componentType"], 5123);
            let view = &document["bufferViews"][index["bufferView"].as_u64().unwrap() as usize];
            let offset = view["byteOffset"].as_u64().unwrap() as usize;
            let indices: Vec<_> = binary
                [offset..offset + index["count"].as_u64().unwrap() as usize * 2]
                .chunks_exact(2)
                .map(|bytes| u16::from_le_bytes(bytes.try_into().unwrap()) as usize)
                .collect();
            for triangle in indices.chunks_exact(3) {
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
        let bytes = encode(&Geometry {
            balls: vec![Ball {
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
        for mesh in [sphere(), cylinder()] {
            let mut edges: BTreeMap<_, (usize, i32)> = BTreeMap::new();
            for triangle in mesh.indices.chunks_exact(3) {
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
    fn material_batches_split_before_u16_index_limit() {
        let bytes = encode(&Geometry {
            balls: vec![
                Ball {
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
            encode(&Geometry {
                balls: vec![Ball {
                    center: [f32::NAN, 0., 0.],
                    radius: 1.,
                    color: [0; 3]
                }],
                bonds: vec![],
            })
            .is_err()
        );
        assert!(
            encode(&Geometry {
                balls: vec![],
                bonds: vec![Stick {
                    start: [0.; 3],
                    end: [0.; 3],
                    radius: 1.,
                    start_color: [0; 3],
                    end_color: [0; 3]
                }],
            })
            .is_err()
        );
        let mut bytes = MAX_BINARY_BYTES;
        let mut materials = BTreeMap::new();
        let error = append(&mut materials, [0; 3], &sphere(), &mut bytes, |v| *v).unwrap_err();
        assert!(error.contains("256 MiB"));
        assert!(materials.is_empty());
    }
}
