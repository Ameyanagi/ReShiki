//! A single union boundary for slicers, rather than intersecting primitive shells.

use reshiki_model::models3d::{
    export_geometry::Geometry,
    surface::mesh::{Grid, MAX_FIXED_SAMPLES, isosurface_grid, isosurface_sparse},
};
use std::collections::HashMap;

const MAX_SAMPLE_VISITS: usize = 100_000_000;
const RESOLUTION_ERROR: &str = "STL mesh is too large to preserve its thinnest bonds. Try a smaller molecule or a style with thicker bonds.";

enum Samples {
    Dense(Vec<f32>),
    Sparse(HashMap<usize, f32>),
}

pub(super) fn encode(geometry: &Geometry, longest_mm: f32) -> Result<Vec<u8>, String> {
    if !longest_mm.is_finite() || longest_mm <= 0. {
        return Err("STL print size must be finite and positive.".into());
    }
    let primitives = || {
        geometry
            .balls
            .iter()
            .map(|ball| (ball.center, ball.center, ball.radius))
            .chain(
                geometry
                    .bonds
                    .iter()
                    .map(|bond| (bond.start, bond.end, bond.radius)),
            )
    };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut smallest = f64::INFINITY;
    for (start, end, radius) in primitives() {
        let radius = f64::from(radius);
        smallest = smallest.min(radius);
        for point in [start, end] {
            for ((lo, hi), value) in lo.iter_mut().zip(&mut hi).zip(point) {
                *lo = lo.min(f64::from(value) - radius);
                *hi = hi.max(f64::from(value) + radius);
            }
        }
    }
    for ellipsoid in &geometry.ellipsoids {
        let axes = ellipsoid.axes.map(|a| a.map(f64::from));
        smallest = axes
            .into_iter()
            .map(|axis| dot(axis, axis).sqrt())
            .fold(smallest, f64::min);
        for ((lo, hi), (value, radius)) in lo
            .iter_mut()
            .zip(&mut hi)
            .zip(ellipsoid.center.into_iter().zip(ellipsoid_reach(axes)))
        {
            *lo = lo.min(f64::from(value) - radius);
            *hi = hi.max(f64::from(value) + radius);
        }
    }
    if !smallest.is_finite() {
        return Err("There is no molecular geometry to export as STL.".into());
    }

    // Work in units of the smallest radius, retaining at least four cells across
    // its diameter and 64 along the model. The latter keeps isolated atoms and
    // Space Filling smooth. Normalizing avoids precision loss at unusual Å scales.
    let extent = sub(hi, lo);
    let longest = extent.into_iter().fold(0f64, f64::max) / smallest;
    let step = (longest / 64.).min(0.5);
    let spans = extent.map(|d| (d / smallest / step).ceil() + 5.);
    if spans
        .iter()
        .any(|&n| !n.is_finite() || n > MAX_FIXED_SAMPLES as f64)
    {
        return Err(RESOLUTION_ERROR.into());
    }
    let size = spans.map(|n| n as usize);
    let padded_count = size
        .into_iter()
        .try_fold(1usize, |n, side| n.checked_mul(side + 2));
    let Some(padded_count) = padded_count else {
        return Err(RESOLUTION_ERROR.into());
    };
    if padded_count > (1usize << 31) {
        return Err(RESOLUTION_ERROR.into());
    }
    let center = sub(hi, lo).map(|d| d * 0.5);
    let [lx, ly, lz] = lo;
    let [cx, cy, cz] = center;
    let center = [lx + cx, ly + cy, lz + cz];
    let origin = sub(lo, center).map(|x| (x / smallest - 2. * step) as f32);
    // Use precisely the f32 spacing consumed by the mesher for every sample.
    let step = f64::from(step as f32);
    let grid = Grid {
        origin,
        step: step as f32,
        size,
    };
    let [nx, ny, nz] = size;
    let mut values = if padded_count <= MAX_FIXED_SAMPLES {
        Samples::Dense(vec![0f32; nx * ny * nz])
    } else {
        Samples::Sparse(HashMap::new())
    };
    let mut sample_visits = 0usize;
    for (start, end, radius) in primitives() {
        let start = sub(start.map(f64::from), center).map(|x| x / smallest);
        let end = sub(end.map(f64::from), center).map(|x| x / smallest);
        let radius = f64::from(radius) / smallest;
        let [sx, sy, sz] = start;
        let [ex, ey, ez] = end;
        let bounds = [
            [
                sx.min(ex) - radius,
                sy.min(ey) - radius,
                sz.min(ez) - radius,
            ],
            [
                sx.max(ex) + radius,
                sy.max(ey) + radius,
                sz.max(ez) + radius,
            ],
        ];
        let direction = sub(end, start);
        let length2 = dot(direction, direction);
        sample_box(grid, &mut values, bounds, &mut sample_visits, |point| {
            let offset = sub(point, start);
            let along = if length2 > 0. {
                (dot(offset, direction) / length2).clamp(0., 1.)
            } else {
                0.
            };
            let offset = sub(offset, direction.map(|d| d * along));
            (1. + (radius - dot(offset, offset).sqrt()) / step).max(0.)
        })?;
    }
    for ellipsoid in &geometry.ellipsoids {
        let position = sub(ellipsoid.center.map(f64::from), center).map(|x| x / smallest);
        let axes = ellipsoid.axes.map(|a| a.map(|v| f64::from(v) / smallest));
        let radius = axes
            .into_iter()
            .map(|axis| dot(axis, axis).sqrt())
            .fold(f64::INFINITY, f64::min);
        let inverse_axes = axes.map(|axis| {
            let length2 = dot(axis, axis);
            axis.map(|x| x / length2)
        });
        let [cx, cy, cz] = position;
        let [rx, ry, rz] = ellipsoid_reach(axes);
        let bounds = [[cx - rx, cy - ry, cz - rz], [cx + rx, cy + ry, cz + rz]];
        sample_box(grid, &mut values, bounds, &mut sample_visits, |point| {
            let offset = sub(point, position);
            let rho = inverse_axes
                .map(|axis| dot(offset, axis).powi(2))
                .into_iter()
                .sum::<f64>()
                .sqrt();
            // rho = 1 is the true oriented ellipsoid, including anisotropy.
            (1. + (1. - rho) * radius / step).max(0.)
        })?;
    }
    let mesh = match values {
        Samples::Dense(values) => isosurface_grid(grid, 1., &values),
        Samples::Sparse(values) => isosurface_sparse(grid, 1., values),
    }
    .ok_or_else(|| RESOLUTION_ERROR.to_owned())?;

    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for point in &mesh.positions {
        for ((lo, hi), &value) in lo.iter_mut().zip(&mut hi).zip(point) {
            *lo = lo.min(f64::from(value));
            *hi = hi.max(f64::from(value));
        }
    }
    let longest = sub(hi, lo).into_iter().fold(0f64, f64::max);
    let scale = f64::from(longest_mm) / longest;
    let [lx, ly, lz] = lo;
    let [hx, hy, _] = hi;
    let plate_origin = [(lx + hx) * 0.5, (ly + hy) * 0.5, lz];
    let positions = mesh
        .positions
        .iter()
        .map(|p| sub(p.map(f64::from), plate_origin).map(|v| (v * scale) as f32))
        .collect::<Vec<_>>();
    let triangle_count = mesh.triangles.len();
    let mut bytes = vec![0; 80];
    bytes.extend_from_slice(&(triangle_count as u32).to_le_bytes());
    bytes.reserve(triangle_count * 50);
    for triangle in mesh.triangles {
        let [a, b, c] = triangle.map(|v| positions.get(v as usize).copied());
        let (Some(a), Some(b), Some(c)) = (a, b, c) else {
            return Err("STL mesher produced an invalid triangle.".into());
        };
        let [da, db, dc] = [a, b, c].map(|p| p.map(f64::from));
        let [ux, uy, uz] = sub(db, da);
        let [vx, vy, vz] = sub(dc, da);
        let normal = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
        let length = dot(normal, normal).sqrt();
        if !length.is_finite() || length == 0. {
            return Err("STL print size cannot represent this mesh accurately.".into());
        }
        for value in normal
            .map(|v| (v / length) as f32)
            .into_iter()
            .chain(a)
            .chain(b)
            .chain(c)
        {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
    }
    Ok(bytes)
}

fn sample_box(
    grid: Grid,
    values: &mut Samples,
    [lo, hi]: [[f64; 3]; 2],
    visits: &mut usize,
    field: impl Fn([f64; 3]) -> f64,
) -> Result<(), String> {
    let [nx, ny, nz] = grid.size;
    let [ox, oy, oz] = grid.origin.map(f64::from);
    let step = f64::from(grid.step);
    let [lx, ly, lz] = lo;
    let [hx, hy, hz] = hi;
    let ranges = [(lx, hx, ox, nx), (ly, hy, oy, ny), (lz, hz, oz, nz)].map(
        |(lower, upper, origin, size)| {
            let lower = ((lower - step - origin) / step).floor().max(0.) as usize;
            let upper = (((upper + step - origin) / step).ceil() as usize).min(size - 1);
            (lower, upper)
        },
    );
    *visits += ranges
        .map(|(lo, hi)| hi - lo + 1)
        .into_iter()
        .product::<usize>();
    if *visits > MAX_SAMPLE_VISITS {
        return Err(RESOLUTION_ERROR.into());
    }
    let [(xl, xh), (yl, yh), (zl, zh)] = ranges;
    match values {
        Samples::Dense(values) => {
            for (z, plane) in values
                .chunks_exact_mut(nx * ny)
                .enumerate()
                .take(zh + 1)
                .skip(zl)
            {
                for (y, row) in plane.chunks_exact_mut(nx).enumerate().take(yh + 1).skip(yl) {
                    for (x, value) in row.iter_mut().enumerate().take(xh + 1).skip(xl) {
                        let point = [
                            ox + x as f64 * step,
                            oy + y as f64 * step,
                            oz + z as f64 * step,
                        ];
                        *value = value.max(field(point) as f32);
                    }
                }
            }
        }
        Samples::Sparse(values) => {
            for z in zl..=zh {
                for y in yl..=yh {
                    for x in xl..=xh {
                        let point = [
                            ox + x as f64 * step,
                            oy + y as f64 * step,
                            oz + z as f64 * step,
                        ];
                        let sample = field(point) as f32;
                        if sample > 0. {
                            let key = (x + 1) + (nx + 2) * ((y + 1) + (ny + 2) * (z + 1));
                            let value = values.entry(key).or_default();
                            *value = value.max(sample);
                            if values.len() > MAX_FIXED_SAMPLES {
                                return Err(RESOLUTION_ERROR.into());
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

// The support of an oriented ellipsoid along an axis is the norm of that row
// of its principal-axis matrix, rather than the longest principal radius.
fn ellipsoid_reach([[ax, ay, az], [bx, by, bz], [cx, cy, cz]]: [[f64; 3]; 3]) -> [f64; 3] {
    [
        (ax * ax + bx * bx + cx * cx).sqrt(),
        (ay * ay + by * by + cy * cy).sqrt(),
        (az * az + bz * bz + cz * cz).sqrt(),
    ]
}

fn sub([ax, ay, az]: [f64; 3], [bx, by, bz]: [f64; 3]) -> [f64; 3] {
    [ax - bx, ay - by, az - bz]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use reshiki_model::models3d::export_geometry::{Ball, Ellipsoid, Stick};
    use std::collections::{HashMap, HashSet};

    // Inspect the binary STL itself, including quantized positions, so rounding
    // during the print-size/plate transform cannot hide a broken vertex link.
    fn inspect(bytes: &[u8], expected_components: usize, longest_mm: f32) -> f64 {
        let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap()) as usize;
        assert_eq!(bytes.len(), 84 + count * 50);
        assert!(count > 0);
        let mut vertices = HashMap::new();
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        let mut directed = HashMap::new();
        for (face_index, record) in bytes[84..].as_chunks::<50>().0.iter().enumerate() {
            let floats = record[..48]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&v| f32::from_le_bytes(v))
                .collect::<Vec<_>>();
            assert!(floats.iter().all(|v| v.is_finite()));
            assert_eq!(&record[48..], &[0, 0]);
            let points = [
                [floats[3], floats[4], floats[5]],
                [floats[6], floats[7], floats[8]],
                [floats[9], floats[10], floats[11]],
            ];
            let [a, b, c] = points.map(|p| p.map(f64::from));
            let [ux, uy, uz] = sub(b, a);
            let [vx, vy, vz] = sub(c, a);
            let normal = [uy * vz - uz * vy, uz * vx - ux * vz, ux * vy - uy * vx];
            let length = dot(normal, normal).sqrt();
            assert!(length > 0.);
            let written = [floats[0], floats[1], floats[2]].map(f64::from);
            assert!((dot(written, normal) / length - 1.).abs() < 1e-6);
            let triangle = points.map(|p| {
                let key = p.map(|v| if v == 0. { 0 } else { v.to_bits() });
                *vertices.entry(key).or_insert_with(|| {
                    positions.push(p);
                    positions.len() - 1
                })
            });
            for (a, b) in [
                (triangle[0], triangle[1]),
                (triangle[1], triangle[2]),
                (triangle[2], triangle[0]),
            ] {
                assert!(directed.insert((a, b), face_index).is_none(), "reused edge");
            }
            triangles.push(triangle);
        }
        let mut links = vec![HashMap::new(); positions.len()];
        for &[a, b, c] in &triangles {
            for (u, v, w) in [(a, b, c), (b, c, a), (c, a, b)] {
                assert!(directed.contains_key(&(v, u)), "open boundary");
                assert!(links[u].insert(v, w).is_none());
            }
        }
        for link in links {
            let first = *link.keys().next().unwrap();
            let mut current = first;
            let mut seen = HashSet::new();
            while seen.insert(current) {
                current = link[&current];
            }
            assert_eq!(current, first);
            assert_eq!(seen.len(), link.len(), "nonmanifold vertex");
        }
        let mut seen = HashSet::new();
        let mut components = 0;
        let mut volume = 0.;
        for seed in 0..triangles.len() {
            if seen.contains(&seed) {
                continue;
            }
            components += 1;
            seen.insert(seed);
            let mut stack = vec![seed];
            let mut volume6 = 0.;
            while let Some(face) = stack.pop() {
                let triangle = triangles[face];
                let [a, b, c] = triangle.map(|v| positions[v].map(f64::from));
                let [bx, by, bz] = b;
                let [cx, cy, cz] = c;
                volume6 += dot(a, [by * cz - bz * cy, bz * cx - bx * cz, bx * cy - by * cx]);
                for (a, b) in [
                    (triangle[0], triangle[1]),
                    (triangle[1], triangle[2]),
                    (triangle[2], triangle[0]),
                ] {
                    let next = directed[&(b, a)];
                    if seen.insert(next) {
                        stack.push(next);
                    }
                }
            }
            assert!(volume6 > 0., "inward component");
            volume += volume6 / 6.;
        }
        assert_eq!(components, expected_components);
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for p in positions {
            for ((lo, hi), value) in lo.iter_mut().zip(&mut hi).zip(p) {
                *lo = lo.min(value);
                *hi = hi.max(value);
            }
        }
        let longest = sub(hi.map(f64::from), lo.map(f64::from))
            .into_iter()
            .fold(0f64, f64::max);
        assert!((longest - f64::from(longest_mm)).abs() < 1e-5 * f64::from(longest_mm));
        assert_eq!(lo[2], 0., "model is not on the print plate");
        volume
    }

    #[test]
    fn spheres_and_a_thin_tilted_bond_form_one_outward_watertight_union() {
        let a = [-1.5, -0.3, -0.7];
        let b = [1.5, 0.3, 0.7];
        let geometry = Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![
                Ball {
                    atom: 0,
                    center: a,
                    radius: 0.35,
                    color: [0; 3],
                },
                Ball {
                    atom: 1,
                    center: b,
                    radius: 0.5,
                    color: [0; 3],
                },
            ],
            bonds: vec![Stick {
                atoms: [0, 1],
                start: a,
                end: b,
                middle: [0.; 3],
                radius: 0.085,
                start_color: [0; 3],
                end_color: [0; 3],
            }],
        };
        let bytes = encode(&geometry, 80.).unwrap();
        inspect(&bytes, 1, 80.);
    }

    #[test]
    fn high_symmetry_grid_ties_survive_stl_quantization_at_print_sizes() {
        let geometry = Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![Ball {
                atom: 0,
                center: [0.; 3],
                radius: 1.,
                color: [0; 3],
            }],
            bonds: vec![],
        };
        for size in [0.1, 70.5, 1000.] {
            let bytes = encode(&geometry, size).unwrap();
            let volume = inspect(&bytes, 1, size);
            let sphere = std::f64::consts::PI / 6. * f64::from(size).powi(3);
            assert!((volume / sphere - 1.).abs() < 0.01);
        }
    }

    #[test]
    fn overlapping_balls_have_no_internal_shells() {
        let geometry = Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![
                Ball {
                    atom: 0,
                    center: [-0.3, 0., 0.],
                    radius: 1.,
                    color: [0; 3],
                },
                Ball {
                    atom: 1,
                    center: [0.3, 0., 0.],
                    radius: 1.,
                    color: [0; 3],
                },
            ],
            bonds: vec![],
        };
        inspect(&encode(&geometry, 50.).unwrap(), 1, 50.);
    }

    #[test]
    fn oriented_anisotropic_ellipsoid_preserves_its_true_shape_and_print_scale() {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        let axes = [
            [1.2 * q, 1.2 * q, 0.],
            [-0.6 * q, 0.6 * q, 0.],
            [0., 0., 0.25],
        ];
        let geometry = Geometry {
            balls: vec![],
            bonds: vec![],
            dashes: vec![],
            glossy: false,
            ellipsoids: vec![Ellipsoid {
                center: [0.; 3],
                axes,
                color: [0; 3],
                anisotropic: true,
            }],
        };
        let bytes = encode(&geometry, 70.).unwrap();
        let volume = inspect(&bytes, 1, 70.);
        let longest = 2. * (0.72f64 + 0.18).sqrt();
        let scale = 70. / longest;
        let expected_volume = 4. / 3. * std::f64::consts::PI * 1.2 * 0.6 * 0.25 * scale.powi(3);
        assert!((volume / expected_volume - 1.).abs() < 0.01);
        let points = bytes[84..]
            .as_chunks::<50>()
            .0
            .iter()
            .flat_map(|face| face[12..48].as_chunks::<12>().0)
            .map(|p| {
                [
                    f32::from_le_bytes(p[0..4].try_into().unwrap()),
                    f32::from_le_bytes(p[4..8].try_into().unwrap()),
                    f32::from_le_bytes(p[8..12].try_into().unwrap()),
                ]
            })
            .collect::<Vec<_>>();
        let height = points.iter().map(|p| p[2]).fold(0f32, f32::max);
        assert!((f64::from(height) / (0.5 * scale) - 1.).abs() < 0.01);
        let axes = axes.map(|a| a.map(f64::from));
        for point in points {
            let offset =
                sub(point.map(f64::from), [0., 0., f64::from(height) * 0.5]).map(|v| v / scale);
            let rho2 = axes
                .map(|axis| (dot(offset, axis) / dot(axis, axis)).powi(2))
                .into_iter()
                .sum::<f64>();
            assert!(
                (rho2 - 1.).abs() < 0.02,
                "ellipsoid lost its principal axes"
            );
        }
    }

    #[test]
    fn oriented_ellipsoids_and_thin_connectors_form_one_closed_union() {
        let a = [-1.4, -0.2, 0.3];
        let b = [1.4, 0.2, -0.3];
        let geometry = Geometry {
            balls: vec![],
            dashes: vec![],
            glossy: false,
            ellipsoids: vec![
                Ellipsoid {
                    center: a,
                    axes: [[0.5, 0.5, 0.], [-0.15, 0.15, 0.], [0., 0., 0.1]],
                    color: [0; 3],
                    anisotropic: true,
                },
                Ellipsoid {
                    center: b,
                    axes: [[0.5, 0., 0.], [0., 0.25, 0.25], [0., -0.12, 0.12]],
                    color: [0; 3],
                    anisotropic: true,
                },
            ],
            bonds: vec![Stick {
                atoms: [0, 1],
                start: a,
                end: b,
                middle: [0.; 3],
                radius: 0.075,
                start_color: [0; 3],
                end_color: [0; 3],
            }],
        };
        inspect(&encode(&geometry, 85.5).unwrap(), 1, 85.5);
    }

    #[test]
    fn actual_all_hydrogen_caffeine_wireframe_exports_within_the_mesh_budget() {
        use reshiki_model::{
            document::Document,
            models3d::{Hydrogens, Style},
        };
        let doc = Document::from_json(include_bytes!(
            "../../../../tests/fixtures/models3d/controls/caffeine.rsk"
        ))
        .unwrap();
        let mut model = doc.models[0].clone();
        assert_eq!(model.atoms.len() + model.hydrogens.len(), 24);
        model.style = Style::Wireframe;
        model.show_hydrogens = Hydrogens::All;
        for longest_mm in [0.1, 85.5, 1000.] {
            let bytes = crate::model_export::encode(
                &doc,
                &model,
                crate::model_export::Format::Stl { longest_mm },
            )
            .unwrap();
            inspect(&bytes, 1, longest_mm);
        }
    }

    #[test]
    fn actual_aspirin_cell_and_anisotropic_adps_export_as_one_closed_ortep_molecule() {
        use reshiki_model::models3d::{Hydrogens, Style};
        let (doc, _) = crate::crystal::read(
            "cif",
            include_str!("../../../../tests/fixtures/crystal/cod-1516479.cif"),
        )
        .unwrap();
        let mut model = doc.models[0].clone();
        model.style = Style::Ellipsoids;
        model.molecule_only = true;
        model.include_solvent = false;
        model.show_hydrogens = Hydrogens::None;
        assert!(model.cell.is_some());
        let geometry = reshiki_model::models3d::export_geometry::geometry(&doc, &model).unwrap();
        assert!(
            geometry
                .ellipsoids
                .iter()
                .any(|ellipsoid| ellipsoid.anisotropic)
        );
        assert!(!geometry.bonds.is_empty());
        let bytes = crate::model_export::encode(
            &doc,
            &model,
            crate::model_export::Format::Stl { longest_mm: 85.5 },
        )
        .unwrap();
        inspect(&bytes, 1, 85.5);
    }

    #[test]
    fn disconnected_molecular_fragments_remain_closed() {
        let geometry = Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![
                Ball {
                    atom: 0,
                    center: [-2., 0., 0.],
                    radius: 0.5,
                    color: [0; 3],
                },
                Ball {
                    atom: 1,
                    center: [2., 0., 0.],
                    radius: 0.5,
                    color: [0; 3],
                },
            ],
            bonds: vec![],
        };
        inspect(&encode(&geometry, 50.).unwrap(), 2, 50.);
    }

    #[test]
    fn public_export_keeps_methane_carbon_dioxide_and_planar_benzene_watertight() {
        use reshiki_model::{
            document::{Document, Point},
            models3d::{ForceField, Model3d, Placed},
        };
        let q = 1.09 / 3f32.sqrt();
        let methane = (
            "methane",
            vec![
                ("C", [0.; 3]),
                ("H", [q, q, q]),
                ("H", [q, -q, -q]),
                ("H", [-q, q, -q]),
                ("H", [-q, -q, q]),
            ],
            vec![(0, 1, 1), (0, 2, 1), (0, 3, 1), (0, 4, 1)],
        );
        let carbon_dioxide = (
            "carbon dioxide",
            vec![
                ("C", [0.; 3]),
                ("O", [-1.16, 0., 0.]),
                ("O", [1.16, 0., 0.]),
            ],
            vec![(0, 1, 2), (0, 2, 2)],
        );
        let mut benzene_atoms = Vec::new();
        for (element, radius) in [("C", 1.4), ("H", 2.48)] {
            for i in 0..6 {
                let theta = i as f32 * std::f32::consts::TAU / 6.;
                benzene_atoms.push((element, [radius * theta.cos(), radius * theta.sin(), 0.]));
            }
        }
        let benzene_bonds = (0..6)
            .flat_map(|i| [(i, (i + 1) % 6, 1 + i % 2), (i, i + 6, 1)])
            .collect();
        for (name, atoms, bonds) in [
            methane,
            carbon_dioxide,
            ("benzene", benzene_atoms, benzene_bonds),
        ] {
            let mut doc = Document::default();
            let ids = atoms
                .iter()
                .map(|(element, [x, y, _])| doc.add_atom(element, Point::new(x * 30., y * 30.)))
                .collect::<Vec<_>>();
            for (a, b, order) in bonds {
                doc.add_bond(ids[a], ids[b], order as u8, "plain");
            }
            let mut model = Model3d::new(
                &doc,
                ids.into_iter()
                    .zip(atoms)
                    .map(|(id, (_, xyz))| Placed { id, xyz })
                    .collect(),
                vec![],
                ForceField::Uff,
            );
            model.rotation = [1., 0., 0., 0.];
            let bytes = crate::model_export::encode(
                &doc,
                &model,
                crate::model_export::Format::Stl { longest_mm: 70. },
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
            inspect(&bytes, 1, 70.);
        }
    }

    #[test]
    fn refuses_sizes_and_resolution_budgets_that_cannot_be_represented() {
        let geometry = Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![Ball {
                atom: 0,
                center: [0.; 3],
                radius: 1.,
                color: [0; 3],
            }],
            bonds: vec![],
        };
        for size in [0., -1., f32::NAN, f32::INFINITY] {
            assert!(encode(&geometry, size).is_err());
        }
        assert!(
            encode(
                &Geometry {
                    ellipsoids: vec![],
                    dashes: vec![],
                    glossy: false,
                    balls: vec![],
                    bonds: vec![]
                },
                50.
            )
            .is_err()
        );
        let geometry = Geometry {
            ellipsoids: vec![],
            dashes: vec![],
            glossy: false,
            balls: vec![Ball {
                atom: 0,
                center: [0.; 3],
                radius: 1.,
                color: [0; 3],
            }],
            bonds: vec![Stick {
                atoms: [0, 1],
                start: [0.; 3],
                end: [10., 0., 0.],
                middle: [5., 0., 0.],
                radius: 0.001,
                start_color: [0; 3],
                end_color: [0; 3],
            }],
        };
        assert!(
            encode(&geometry, 50.)
                .unwrap_err()
                .contains("thinnest bonds")
        );
    }
}
