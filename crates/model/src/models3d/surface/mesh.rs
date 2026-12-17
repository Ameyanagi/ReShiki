//! Closed surfaces of a signed scalar field, in model coordinates (Å).
//!
//! Each lattice cube is cut into six tetrahedra (marching tetrahedra, Doi & Koide 1991), a
//! variant of marching cubes (Lorensen & Cline 1987) \[Lorensen1987MarchingCubes\]. Full
//! references: docs/references/xtb.md.

// Lattice strides, tetrahedron corners and triangle indices all refer to the
// corresponding bounded arrays. A collapse retains these indices until compaction.
#![allow(clippy::indexing_slicing)]

use std::collections::{HashMap, HashSet};

pub const MAX_SIDE: usize = 97;
pub const MAX_SAMPLES: usize = 1_500_000;
pub const MAX_RAW: usize = 3_000_000;
/// Dense lattice nodes (including padding), or sparse stored nodes/candidate cells.
pub const MAX_FIXED_SAMPLES: usize = 4_000_000;
const MAX_FIXED_TRIANGLES: usize = 1_000_000;

/// A closed triangle mesh with outward normals and one phase sign per face.
#[derive(Clone, Default)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Serialize, serde::Deserialize))]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    pub positive: Vec<bool>,
    /// The shown orbital each face belongs to, when a scene merges several
    /// orbitals into one mesh; empty means every face is the first's.
    #[cfg_attr(target_arch = "wasm32", serde(default))]
    pub orbital: Vec<u8>,
    /// Interpolated electrostatic potential per vertex, when mapped.
    pub esp: Option<EspSamples>,
    pub truncated: bool,
}

#[derive(Clone)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Serialize, serde::Deserialize))]
pub struct EspSamples {
    pub values: Vec<f32>,
    pub limit: f32,
}

/// A regular sample lattice in model space.
#[derive(Clone, Copy)]
pub struct Grid {
    pub origin: [f32; 3],
    pub step: f32,
    pub size: [usize; 3],
}

impl Grid {
    pub(super) fn coordinate(&self, axis: usize, index: usize) -> f32 {
        (self.origin[axis] as f64 + index as f64 * self.step as f64) as f32
    }

    /// Cover the box with cubic voxels.
    pub fn around(lo: [f32; 3], hi: [f32; 3]) -> Grid {
        Self::fit(lo, hi, MAX_SIDE)
    }

    fn fit(origin: [f32; 3], hi: [f32; 3], side: usize) -> Grid {
        let extent = std::array::from_fn::<_, 3, _>(|i| f64::from(hi[i]) - f64::from(origin[i]));
        let longest = extent.into_iter().fold(0., f64::max);
        let mut step = if longest > 0. {
            (longest / (side - 1) as f64) as f32
        } else {
            1.
        };
        if f64::from(step) * ((side - 1) as f64) < longest {
            step = step.next_up();
        }
        loop {
            let size = extent.map(|d| (1 + (d / f64::from(step)).ceil() as usize).min(side));
            if size.iter().product::<usize>() <= MAX_SAMPLES {
                return Grid { origin, step, size };
            }
            step *= 1.01;
        }
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn corner(i: usize) -> [usize; 3] {
    [i & 1, (i >> 1) & 1, i >> 2]
}

// Each mask lists oriented triangles whose vertices are pairs of cube corners.
type Crossings = Vec<[[usize; 2]; 3]>;

static CUBE_CASES: std::sync::LazyLock<[Crossings; 256]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|mask| {
        let mut triangles = Vec::new();
        for [a, b] in [[1, 3], [3, 2], [2, 6], [6, 4], [4, 5], [5, 1]] {
            let (inside, outside): (Vec<_>, Vec<_>) =
                [0, a, b, 7].into_iter().partition(|i| mask & (1 << i) != 0);
            let edges = match (inside.as_slice(), outside.as_slice()) {
                ([i], [a, b, c]) | ([a, b, c], [i]) => vec![[*i, *a], [*i, *b], [*i, *c]],
                ([i, j], [a, b]) => vec![[*i, *a], [*i, *b], [*j, *b], [*j, *a]],
                _ => continue,
            };
            for j in 1..edges.len() - 1 {
                let mut triangle = [edges[0], edges[j], edges[j + 1]];
                // Winding depends only on the mask. Midpoints avoid near-level ties.
                let [p, q, r] = triangle.map(|[u, v]| {
                    std::array::from_fn(|i| (corner(u)[i] + corner(v)[i]) as f64 * 0.5)
                });
                if dot(
                    cross(sub(q, p), sub(r, p)),
                    sub(corner(inside[0]).map(|x| x as f64), p),
                ) > 0.
                {
                    triangle.swap(1, 2);
                }
                triangles.push(triangle);
            }
        }
        triangles
    })
});

/// Extract both levels, growing the box to contain the field when possible.
pub fn isosurface(field: impl Fn([f32; 3]) -> f32, grid: Grid, iso: f32) -> Mesh {
    isosurface_with_step(field, grid, iso).0
}

/// Extract a sampled field at its supplied resolution, with normals from faces.
///
/// Values run x fastest. Unlike [`isosurface`], this never enlarges the box or
/// coarsens the lattice: a clipped field, invalid lattice or exhausted budget
/// returns `None`. This lets fabrication exports retain their smallest features.
pub fn isosurface_grid(grid: Grid, iso: f32, values: &[f32]) -> Option<Mesh> {
    let samples = grid
        .size
        .into_iter()
        .try_fold(1usize, |n, side| n.checked_mul(side.checked_add(2)?))?;
    if !iso.is_finite()
        || iso <= 0.
        || !grid.step.is_finite()
        || grid.step <= 0.
        || grid.origin.iter().any(|x| !x.is_finite())
        || grid.size.iter().any(|&n| n < 2)
        || samples > MAX_FIXED_SAMPLES
        || values.len() != grid.size.into_iter().product::<usize>()
        || values.iter().any(|v| !v.is_finite())
    {
        return None;
    }
    let (mesh, _) = isosurface_sampled_inner(
        &|_| 0.,
        grid,
        iso,
        |_| Some(values.iter().copied()),
        Extent::Fixed,
        &|| false,
    )?;
    (!mesh.truncated && !mesh.triangles.is_empty()).then_some(mesh)
}

/// Extract a sparse sampled field, treating absent samples as zero.
///
/// Keys address the x-fast lattice of size `grid.size + 2`, whose empty border
/// surrounds the supplied grid. An interior point `[x, y, z]` has the key
/// `(x + 1) + (nx + 2) * ((y + 1) + (ny + 2) * (z + 1))`.
/// Stored samples and candidate cells each have a [`MAX_FIXED_SAMPLES`] budget;
/// the enclosing lattice is separately limited to 2³¹ addressable nodes so the
/// packed weld keys remain collision-free. Clipping or insufficient coordinate
/// precision returns `None`, without changing the requested resolution.
pub fn isosurface_sparse(grid: Grid, iso: f32, values: HashMap<usize, f32>) -> Option<Mesh> {
    let padded = grid.size.map(|n| n.checked_add(2));
    let [Some(nx), Some(ny), Some(nz)] = padded else {
        return None;
    };
    let samples = nx.checked_mul(ny)?.checked_mul(nz)?;
    if !iso.is_finite()
        || iso <= 0.
        || !grid.step.is_finite()
        || grid.step <= 0.
        || grid.size.iter().any(|&n| n < 2)
        || samples > (1usize << 31)
        || values.len() > MAX_FIXED_SAMPLES
    {
        return None;
    }
    for (origin, size) in grid.origin.into_iter().zip(grid.size) {
        let end = origin + grid.step * size as f32;
        let reach = (origin - grid.step).abs().max(end.abs());
        let fraction = f64::from(reach.next_up() - reach) / f64::from(grid.step);
        if !origin.is_finite() || !reach.is_finite() || fraction >= 0.5 {
            return None;
        }
    }
    let mut values = SparseSamples(values);
    let mut peak = 0f32;
    for (&index, value) in &mut values.0 {
        if index >= samples || !value.is_finite() {
            return None;
        }
        let point = [index % nx, index / nx % ny, index / (nx * ny)];
        if point
            .into_iter()
            .zip([nx, ny, nz])
            .any(|(i, n)| i == 0 || i + 1 == n || (value.abs() >= iso && (i == 1 || i + 2 == n)))
        {
            return None;
        }
        peak = peak.max(value.abs());
        if (value.abs() - iso).abs() < 1e-6 * iso || value.abs() == iso {
            *value = (iso * (1. - 1e-6)).min(iso.next_down()).copysign(*value);
        }
    }
    let offsets = lattice_offsets([nx, ny, nz]);
    let mut candidates = HashSet::new();
    for (&index, &value) in &values.0 {
        if value.abs() > iso {
            for offset in offsets {
                candidates.insert(index - offset);
            }
            if candidates.len() > MAX_FIXED_SAMPLES {
                return None;
            }
        }
    }
    let mut candidates = candidates.into_iter().collect::<Vec<_>>();
    candidates.sort_unstable();
    let cases = &*CUBE_CASES;
    let mut active = Vec::new();
    let mut count = 0usize;
    for base in candidates {
        let mut masks = [0u8; 2];
        for (i, offset) in offsets.into_iter().enumerate() {
            let value = values[base + offset];
            masks[0] |= u8::from(value > iso) << i;
            masks[1] |= u8::from(value < -iso) << i;
        }
        for (phase, mask) in masks.into_iter().enumerate() {
            if mask != 0 && mask != 255 {
                count += cases[mask as usize].len();
                if count > MAX_FIXED_TRIANGLES {
                    return None;
                }
                active.push((base as u32, mask, phase == 0));
            }
        }
    }
    if active.is_empty() {
        return None;
    }
    let mut indices = values.0.keys().copied().collect::<Vec<_>>();
    indices.sort_unstable();
    // Zero samples are fixed points of the clearance adjustment: if their
    // margin exceeds iso, its outside magnitude is clamped back to zero.
    clear_level_ties(&mut values, grid, iso, peak, indices.into_iter());
    mesh_from_cells(&|_| 0., grid, iso, &values, active, false, &|| false)
}

struct SparseSamples(HashMap<usize, f32>);

impl std::ops::Index<usize> for SparseSamples {
    type Output = f32;

    fn index(&self, index: usize) -> &Self::Output {
        self.0.get(&index).unwrap_or(&0.)
    }
}

impl std::ops::IndexMut<usize> for SparseSamples {
    fn index_mut(&mut self, index: usize) -> &mut Self::Output {
        self.0.entry(index).or_default()
    }
}

/// Also return the spacing used after box growth or a coarser retry.
pub(super) fn isosurface_with_step(
    field: impl Fn([f32; 3]) -> f32,
    grid: Grid,
    iso: f32,
) -> (Mesh, f32) {
    let field = &field;
    isosurface_sampled(field, grid, iso, |grid| {
        let [nx, ny, nz] = grid.size;
        (0..nz).flat_map(move |z| {
            (0..ny).flat_map(move |y| {
                (0..nx).map(move |x| {
                    let point = [x, y, z];
                    field(std::array::from_fn(|axis| {
                        grid.coordinate(axis, point[axis])
                    }))
                })
            })
        })
    })
}

/// The sampler supplies interior values for each grid, x fastest.
pub(super) fn isosurface_sampled<I: IntoIterator<Item = f32>>(
    field: &impl Fn([f32; 3]) -> f32,
    grid: Grid,
    iso: f32,
    sample: impl Fn(Grid) -> I,
) -> (Mesh, f32) {
    isosurface_sampled_cancellable(field, grid, iso, |grid| Some(sample(grid)), &|| false)
        .unwrap_or_default()
}

pub(super) fn isosurface_sampled_cancellable<I: IntoIterator<Item = f32>>(
    field: &impl Fn([f32; 3]) -> f32,
    grid: Grid,
    iso: f32,
    sample: impl Fn(Grid) -> Option<I>,
    cancelled: &dyn Fn() -> bool,
) -> Option<(Mesh, f32)> {
    isosurface_sampled_inner(field, grid, iso, sample, Extent::Growing, cancelled)
}

#[derive(PartialEq, Eq)]
enum Extent {
    Growing,
    Fixed,
    Clipped,
}

/// Extract a sampled field without extrapolating beyond the recorded voxels.
/// The caller supplies a bounded lattice and validated values.
pub(super) fn isosurface_lattice(grid: Grid, iso: f32, values: &[f32]) -> Option<Mesh> {
    let (mesh, _) = isosurface_sampled_inner(
        &|_| 0.,
        grid,
        iso,
        |_| Some(values.iter().copied()),
        Extent::Clipped,
        &|| false,
    )?;
    (!mesh.truncated).then_some(mesh)
}

fn isosurface_sampled_inner<I: IntoIterator<Item = f32>>(
    field: &impl Fn([f32; 3]) -> f32,
    mut grid: Grid,
    iso: f32,
    sample: impl Fn(Grid) -> Option<I>,
    extent: Extent,
    cancelled: &dyn Fn() -> bool,
) -> Option<(Mesh, f32)> {
    assert!(
        iso.is_finite() && iso > 0.,
        "isovalue must be finite and positive"
    );
    if grid.size.contains(&0) {
        return Some((Mesh::default(), grid.step));
    }
    let fixed = extent != Extent::Growing;
    if !fixed && grid.size.iter().any(|&n| n > MAX_SIDE) {
        grid = Grid::around(
            grid.origin,
            std::array::from_fn(|i| grid.origin[i] + (grid.size[i] - 1) as f32 * grid.step),
        );
    }
    let cases = &*CUBE_CASES;
    let mut growths = 0;
    loop {
        // Expansion and coarsening both require a fresh sample pass.
        if cancelled() {
            return None;
        }
        let [nx, ny, nz] = grid.size.map(|n| n + 2);
        let mut values = vec![0f32; nx * ny * nz];
        let mut peak = 0f32;
        let mut grow_lo = [false; 3];
        let mut grow_hi = [false; 3];
        let mut samples = sample(grid)?.into_iter();
        for z in 1..nz - 1 {
            if cancelled() {
                return None;
            }
            for y in 1..ny - 1 {
                for (x, value) in (1..nx - 1).zip(&mut samples) {
                    let ijk = [x - 1, y - 1, z - 1];
                    let value = if value.is_finite() { value } else { 0. };
                    peak = peak.max(value.abs());
                    if value.abs() >= iso {
                        for i in 0..3 {
                            grow_lo[i] |= ijk[i] == 0;
                            grow_hi[i] |= ijk[i] + 1 == grid.size[i];
                        }
                    }
                    values[x + nx * (y + ny * z)] =
                        if (value.abs() - iso).abs() < 1e-6 * iso || value.abs() == iso {
                            (iso * (1. - 1e-6)).min(iso.next_down()).copysign(value)
                        } else {
                            value
                        };
                }
            }
        }
        drop(samples);
        let truncated = grow_lo.into_iter().chain(grow_hi).any(|b| b);
        if extent == Extent::Fixed && truncated {
            return Some((
                Mesh {
                    truncated: true,
                    ..Mesh::default()
                },
                grid.step,
            ));
        }
        if !fixed && truncated && growths < 3 {
            let extent = grid.size.map(|n| (n - 1) as f32 * grid.step);
            let lo = std::array::from_fn(|i| {
                grid.origin[i] - if grow_lo[i] { extent[i] * 0.25 } else { 0. }
            });
            let hi = std::array::from_fn(|i| {
                grid.origin[i] + extent[i] * if grow_hi[i] { 1.25 } else { 1. }
            });
            grid = Grid::fit(lo, hi, grid.size.into_iter().fold(2, usize::max));
            growths += 1;
            continue;
        }

        // Count crossings before allocating a potentially very large welded mesh.
        let offsets = lattice_offsets([nx, ny, nz]);
        let mut active = Vec::new();
        let mut count = 0;
        let limit = if fixed { MAX_FIXED_TRIANGLES } else { MAX_RAW };
        let inset = usize::from(extent == Extent::Clipped);
        'count: for z in inset..nz - 1 - inset {
            if cancelled() {
                return None;
            }
            for y in inset..ny - 1 - inset {
                for x in inset..nx - 1 - inset {
                    let base = x + nx * (y + ny * z);
                    let mut masks = [0u8; 2];
                    for (i, offset) in offsets.iter().enumerate() {
                        let v = values[base + offset];
                        masks[0] |= u8::from(v > iso) << i;
                        masks[1] |= u8::from(v < -iso) << i;
                    }
                    for (phase, mask) in masks.into_iter().enumerate() {
                        if mask != 0 && mask != 255 {
                            count += cases[mask as usize].len();
                            if count > limit {
                                break 'count;
                            }
                            active.push((base as u32, mask, phase == 0));
                        }
                    }
                }
            }
        }
        if count > limit {
            if fixed {
                return Some((
                    Mesh {
                        truncated: true,
                        ..Mesh::default()
                    },
                    grid.step,
                ));
            }
            grid.step *= 2.;
            grid.size = grid.size.map(|n| (n - 1).div_ceil(2) + 1);
            continue;
        }

        let indices = (1..nz - 1).flat_map(|z| {
            (1..ny - 1).flat_map(move |y| (1..nx - 1).map(move |x| x + nx * (y + ny * z)))
        });
        if cancelled() {
            return None;
        }
        clear_level_ties(&mut values, grid, iso, peak, indices);
        return Some((
            mesh_from_cells(
                field,
                grid,
                iso,
                &values,
                active,
                truncated && extent != Extent::Clipped,
                cancelled,
            )?,
            grid.step,
        ));
    }
}

fn lattice_offsets([nx, ny, _]: [usize; 3]) -> [usize; 8] {
    let strides = [1, nx, nx * ny];
    std::array::from_fn(|i| corner(i).iter().zip(strides).map(|(u, s)| u * s).sum())
}

#[cfg(test)]
mod sparse_tests {
    use super::*;

    #[test]
    fn sparse_and_dense_fields_have_identical_welded_topology_at_both_levels_and_ties() {
        let grid = Grid {
            origin: [-2.; 3],
            step: 0.25,
            size: [17; 3],
        };
        let [nx, ny, nz] = grid.size;
        let mut dense = Vec::new();
        let mut sparse = HashMap::new();
        for z in 0..nz {
            for y in 0..ny {
                for x in 0..nx {
                    let p = [x, y, z].map(|i| -2. + i as f32 * 0.25);
                    let lobe = |center: f32| {
                        let d = (p[0] - center).powi(2) + p[1].powi(2) + p[2].powi(2);
                        (1. + (0.5 - d.sqrt()) / 0.25).max(0.)
                    };
                    let (a, b) = (lobe(0.75), lobe(-0.75));
                    let value = if a >= b { a } else { -b };
                    dense.push(value);
                    if value != 0. {
                        sparse.insert((x + 1) + (nx + 2) * ((y + 1) + (ny + 2) * (z + 1)), value);
                    }
                }
            }
        }
        assert!(dense.contains(&1.) && dense.contains(&-1.));
        let dense = isosurface_grid(grid, 1., &dense).unwrap();
        let sparse = isosurface_sparse(grid, 1., sparse).unwrap();
        assert_eq!(dense.positions, sparse.positions);
        assert_eq!(dense.triangles, sparse.triangles);
        assert_eq!(dense.positive, sparse.positive);
        assert_eq!(dense.normals, sparse.normals);
        assert_eq!(
            super::super::tests::topology(&sparse),
            [(false, 2), (true, 2)]
        );
    }

    #[test]
    fn sparse_fields_reject_padding_clipping_address_overflow_and_precision_loss() {
        let grid = Grid {
            origin: [-2.; 3],
            step: 0.25,
            size: [17; 3],
        };
        assert!(isosurface_sparse(grid, 1., HashMap::from([(0, 0.5)])).is_none());
        let boundary = 1 + 19 * (9 + 19 * 9);
        assert!(isosurface_sparse(grid, 1., HashMap::from([(boundary, 1.)])).is_none());
        for size in [[usize::MAX, 2, 2], [1300; 3]] {
            assert!(isosurface_sparse(Grid { size, ..grid }, 1., HashMap::new()).is_none());
        }
        assert!(
            isosurface_sparse(
                Grid {
                    origin: [1e20; 3],
                    ..grid
                },
                1.,
                HashMap::new(),
            )
            .is_none()
        );
    }
}

fn clear_level_ties(
    values: &mut impl std::ops::IndexMut<usize, Output = f32>,
    grid: Grid,
    iso: f32,
    peak: f32,
    indices: impl Iterator<Item = usize>,
) {
    let offsets = lattice_offsets(grid.size.map(|n| n + 2));
    // A crossing extremely close to a grid node can round back onto it.
    // Move that sample away from its level, keeping its classification and
    // one shared linear field for every tetrahedron meeting at the node.
    // If the two level residuals have magnitudes a and b, their crossing
    // fraction is a/(a+b). For at least one coordinate ULP of clearance
    // (fraction u), enforce a >= b*u/(1-u) at either end of a cut edge.
    let axis_ulp: [f64; 3] = std::array::from_fn(|i| {
        let end = grid.origin[i] + grid.step * grid.size[i] as f32;
        let reach = (grid.origin[i] - grid.step).abs().max(end.abs());
        f64::from(reach.next_up() - reach)
    });
    let ratios: [f64; 8] = std::array::from_fn(|j| {
        let ulp = (0..3)
            .filter(|&d| corner(j)[d] != 0)
            .map(|d| axis_ulp[d])
            .fold(0., f64::max);
        let fraction = ulp / f64::from(grid.step);
        fraction / (1. - fraction)
    });
    let near_level = ratios.iter().copied().fold(0., f64::max) * (f64::from(peak) + f64::from(iso));
    let near = indices
        .filter(|&i| f64::from((values[i].abs() - iso).abs()) < near_level)
        .collect::<Vec<_>>();
    loop {
        let mut changed = false;
        for &i in &near {
            let v = values[i];
            let inside = v.abs() > iso;
            let mut margin = 0.;
            // The seven increasing grid directions and their reverses are
            // exactly the edges used by the tetrahedra at an interior node.
            for (&d, &ratio) in offsets[1..].iter().zip(&ratios[1..]) {
                for w in [values[i - d], values[i + d]] {
                    let residual =
                        f64::from(if v.is_sign_negative() { -w } else { w }) - f64::from(iso);
                    if (residual > 0.) != inside {
                        margin = f64::max(margin, ratio * residual.abs());
                    }
                }
            }
            if (f64::from(v.abs()) - f64::from(iso)).abs() < margin {
                let exact = if inside {
                    f64::from(iso) + margin
                } else {
                    (f64::from(iso) - margin).max(0.)
                };
                let mut magnitude = exact as f32;
                if inside && f64::from(magnitude) < exact {
                    magnitude = magnitude.next_up();
                }
                if !inside && f64::from(magnitude) > exact {
                    magnitude = magnitude.next_down();
                }
                let adjusted = magnitude.copysign(v);
                changed |= adjusted != v;
                values[i] = adjusted;
            }
        }
        if !changed {
            break;
        }
    }
}

fn mesh_from_cells(
    field: &impl Fn([f32; 3]) -> f32,
    grid: Grid,
    iso: f32,
    values: &impl std::ops::Index<usize, Output = f32>,
    active: Vec<(u32, u8, bool)>,
    truncated: bool,
    cancelled: &dyn Fn() -> bool,
) -> Option<Mesh> {
    let [nx, ny, _] = grid.size.map(|n| n + 2);
    let offsets = lattice_offsets(grid.size.map(|n| n + 2));
    let cases = &*CUBE_CASES;
    let count = active
        .iter()
        .map(|(_, mask, _)| cases[*mask as usize].len())
        .sum();
    let mut mesh = Mesh {
        triangles: Vec::with_capacity(count),
        positive: Vec::with_capacity(count),
        truncated,
        ..Mesh::default()
    };
    let mut welded = HashMap::new();
    let h = grid.step * 0.5;
    let mut needs_face_normals = false;
    // Edge normals evaluate the entire orbital six times per new vertex.
    for (i, (base, mask, positive)) in active.into_iter().enumerate() {
        if i.is_multiple_of(64) && cancelled() {
            return None;
        }
        let base = base as usize;
        let cell = [base % nx, base / nx % ny, base / (nx * ny)];
        let level = if positive { iso } else { -iso } as f64;
        for edges in &cases[mask as usize] {
            let triangle = edges.map(|[a, b]| {
                let [u, v] = [base + offsets[a], base + offsets[b]];
                let key = ((u.min(v) as u64) << 32) | ((u.max(v) as u64) << 1) | positive as u64;
                *welded.entry(key).or_insert_with(|| {
                    let t = (level - values[u] as f64) / (values[v] as f64 - values[u] as f64);
                    let p = std::array::from_fn(|i| {
                        let local =
                            corner(a)[i] as f64 + t * (corner(b)[i] as f64 - corner(a)[i] as f64);
                        (grid.origin[i] as f64 + (cell[i] as f64 - 1. + local) * grid.step as f64)
                            as f32
                    });
                    let id = mesh.positions.len() as u32;
                    mesh.positions.push(p);
                    let n = field_normal(field, p, h, positive);
                    needs_face_normals |= n == [0.; 3];
                    mesh.normals.push(n);
                    id
                })
            });
            mesh.triangles.push(triangle);
            mesh.positive.push(positive);
        }
    }
    if needs_face_normals {
        fill_face_normals(&mut mesh);
    }
    Some(mesh)
}

fn field_gradient(field: &impl Fn([f32; 3]) -> f32, p: [f32; 3], h: f32) -> Option<[f64; 3]> {
    let gradient = std::array::from_fn(|i| {
        let (mut lo, mut hi) = (p, p);
        hi[i] += h;
        lo[i] -= h;
        (f64::from(field(hi)) - f64::from(field(lo))) / (2. * f64::from(h))
    });
    let length2 = dot(gradient, gradient);
    (length2.is_finite() && length2 >= 1e-18).then_some(gradient)
}

fn field_normal(field: &impl Fn([f32; 3]) -> f32, p: [f32; 3], h: f32, positive: bool) -> [f32; 3] {
    field_gradient(field, p, h).map_or([0.; 3], |g| outward_normal(g, positive))
}

fn outward_normal(gradient: [f64; 3], positive: bool) -> [f32; 3] {
    let sign = if positive { -1. } else { 1. };
    unit_normal(gradient).map(|x| (sign * x) as f32)
}

fn face_normal([a, b, c]: [[f64; 3]; 3]) -> [f64; 3] {
    cross(sub(b, a), sub(c, a))
}

fn fill_face_normals(mesh: &mut Mesh) {
    let mut summed = vec![[0.; 3]; mesh.positions.len()];
    for &tri in &mesh.triangles {
        let n = face_normal(tri.map(|v| mesh.positions[v as usize].map(f64::from)));
        for v in tri {
            let sum = &mut summed[v as usize];
            for i in 0..3 {
                sum[i] += n[i];
            }
        }
    }
    for (normal, sum) in mesh.normals.iter_mut().zip(summed) {
        if *normal == [0.; 3] {
            *normal = unit_normal(sum).map(|v| v as f32);
        }
    }
}

pub(super) static REFINE_FALLBACKS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Relaxes a simplified mesh and puts its vertices back on the level set,
/// with normals from the field gradient. Topology and orientation are kept.
pub fn refine(mesh: &Mesh, field: impl Fn([f32; 3]) -> f32, iso: f32, step: f32) -> Mesh {
    refine_cancellable(mesh, field, iso, step, &|| false).unwrap_or_default()
}

pub(super) fn refine_cancellable(
    mesh: &Mesh,
    field: impl Fn([f32; 3]) -> f32,
    iso: f32,
    step: f32,
    cancelled: &dyn Fn() -> bool,
) -> Option<Mesh> {
    if cancelled() {
        return None;
    }
    assert!(iso.is_finite() && iso > 0. && step.is_finite() && step > 0.);
    let mut result = mesh.clone();
    if mesh.triangles.is_empty() {
        return Some(result);
    }

    let mut degree = vec![0usize; mesh.positions.len()];
    let mut levels = vec![iso; mesh.positions.len()];
    for (&tri, &positive) in mesh.triangles.iter().zip(&mesh.positive) {
        for v in tri {
            degree[v as usize] += 1;
            levels[v as usize] = if positive { iso } else { -iso };
        }
    }

    // Taubin (1995) [Taubin1995Smoothing], eqs. 6–8. Each directed edge occurs once on a closed,
    // oriented mesh, so this sums the one-ring without storing it separately.
    let mut sums = vec![[0.; 3]; mesh.positions.len()];
    for weight in [0.5, -0.53].into_iter().cycle().take(8) {
        if cancelled() {
            return None;
        }
        sums.fill([0.; 3]);
        for &[a, b, c] in &mesh.triangles {
            for (v, neighbour) in [(a, b), (b, c), (c, a)] {
                let sum = &mut sums[v as usize];
                let p = result.positions[neighbour as usize];
                for i in 0..3 {
                    sum[i] += f64::from(p[i]);
                }
            }
        }
        for ((p, sum), &count) in result.positions.iter_mut().zip(&sums).zip(&degree) {
            if count != 0 {
                *p = std::array::from_fn(|i| {
                    let x = f64::from(p[i]);
                    (x + weight * (sum[i] / count as f64 - x)) as f32
                });
            }
        }
    }

    for (i, &level) in levels.iter().enumerate() {
        if i.is_multiple_of(64) && cancelled() {
            return None;
        }
        (result.positions[i], result.normals[i]) =
            project_vertex(&field, result.positions[i], mesh.positions[i], level, step);
    }
    if !guard_refinement_cancellable(mesh, &mut result.positions, cancelled)? {
        REFINE_FALLBACKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        return Some(mesh.clone());
    }
    let mut needs_face_normals = false;
    for (i, normal) in result.normals.iter_mut().enumerate() {
        if i.is_multiple_of(64) && cancelled() {
            return None;
        }
        let p = result.positions[i];
        if p == mesh.positions[i] || *normal == [0.; 3] {
            *normal = field_normal(&field, p, 0.01 * step, levels[i] > 0.);
        }
        needs_face_normals |= *normal == [0.; 3];
    }
    if needs_face_normals {
        fill_face_normals(&mut result);
    }
    Some(result)
}

fn project_vertex(
    field: &impl Fn([f32; 3]) -> f32,
    smooth: [f32; 3],
    original: [f32; 3],
    level: f32,
    step: f32,
) -> ([f32; 3], [f32; 3]) {
    let mut p = smooth;
    let mut value = field(p);
    let mut remaining = 3;
    let gradient = loop {
        if !value.is_finite() {
            return (original, [0.; 3]);
        }
        let Some(g) = field_gradient(field, p, 0.01 * step) else {
            return (original, [0.; 3]);
        };
        if remaining == 0 || value == level {
            break g;
        }
        let length2 = dot(g, g);
        let limit = 0.5 * f64::from(step) / length2.sqrt();
        let scale = ((f64::from(value) - f64::from(level)) / length2).clamp(-limit, limit);
        let next = std::array::from_fn(|i| (f64::from(p[i]) - scale * g[i]) as f32);
        if next == p {
            break g;
        }
        p = next;
        value = field(p);
        remaining -= 1;
    };
    // Capped Newton steps can stop far from the level on a coarse mesh.
    let distance = (f64::from(value) - f64::from(level)).abs() / dot(gradient, gradient).sqrt();
    // A nearly flat field can hide a large move in that local distance estimate.
    let displacement = sub(p.map(f64::from), original.map(f64::from));
    if distance.is_finite()
        && distance <= 0.05 * f64::from(step)
        && dot(displacement, displacement) <= (0.5 * f64::from(step)).powi(2)
    {
        (p, outward_normal(gradient, level > 0.))
    } else {
        (original, [0.; 3])
    }
}

#[cfg(test)]
pub(super) fn guard_refinement(mesh: &Mesh, positions: &mut [[f32; 3]]) -> bool {
    guard_refinement_cancellable(mesh, positions, &|| false).unwrap()
}

fn guard_refinement_cancellable(
    mesh: &Mesh,
    positions: &mut [[f32; 3]],
    cancelled: &dyn Fn() -> bool,
) -> Option<bool> {
    if positions == mesh.positions {
        return Some(true);
    }
    let mut shapes = Vec::with_capacity(mesh.triangles.len());
    let mut normals = Vec::with_capacity(mesh.triangles.len());
    let mut bounds = Vec::with_capacity(mesh.triangles.len());
    let mut area = 0.;
    for t in &mesh.triangles {
        let original = t.map(|v| mesh.positions[v as usize].map(f64::from));
        let n = face_normal(original);
        // An existing needle may improve while still having an angle under 3°.
        let limit = SIN_3_DEGREES_SQUARED.min(dot(n, n) / largest_edge_product(original));
        shapes.push((n, limit));
        area += 0.5 * dot(n, n).sqrt();
        let p = t.map(|v| positions[v as usize].map(f64::from));
        normals.push(face_normal(p));
        bounds.push(qem_bounds(p));
    }
    let mut grid = QemGrid::new(&bounds, &vec![true; bounds.len()], area, cancelled)?;
    let mut seen = vec![0; mesh.triangles.len()];
    let mut stamp = 0;
    let mut candidates = Vec::new();
    let mut groups = None;
    let mut changed: Vec<_> = positions
        .iter()
        .zip(&mesh.positions)
        .map(|(a, b)| a != b)
        .collect();

    // A restored corner also changes its incident faces. Recheck them against
    // both phases, including faces sharing just a vertex or edge.
    for round in 0..=4 {
        let mut restore = vec![false; positions.len()];
        let mut checked = vec![false; mesh.triangles.len()];
        for (id, &tri) in mesh.triangles.iter().enumerate() {
            if id.is_multiple_of(256) && cancelled() {
                return None;
            }
            if !tri.iter().any(|&v| changed[v as usize]) {
                continue;
            }
            let p = tri.map(|v| positions[v as usize].map(f64::from));
            if tri
                .iter()
                .any(|&v| positions[v as usize] != mesh.positions[v as usize])
                && !refine_shape_ok(shapes[id], normals[id], p)
            {
                for v in tri {
                    restore[v as usize] = true;
                }
            }
            checked[id] = true;
            let bound = bounds[id];
            grid.query(bound, &checked, &mut seen, &mut stamp, &mut candidates);
            for &other in &candidates {
                if (0..3)
                    .any(|k| bound.1[k] < bounds[other].0[k] || bounds[other].1[k] < bound.0[k])
                {
                    continue;
                }
                let t = mesh.triangles[other];
                if qem_triangles_intersect(
                    p,
                    normals[id],
                    t.map(|v| positions[v as usize].map(f64::from)),
                    normals[other],
                    (tri, t),
                ) {
                    for v in tri.into_iter().chain(t) {
                        restore[v as usize] = true;
                    }
                }
            }
        }
        if !restore.contains(&true) {
            return Some(true);
        }
        if round == 4 {
            break;
        }
        if round > 0 {
            let groups = groups.get_or_insert_with(|| rollback_groups(mesh, positions, &shapes));
            for (v, &group) in groups.iter().enumerate() {
                if restore[v] {
                    restore[group] = true;
                }
            }
            for (v, &group) in groups.iter().enumerate() {
                restore[v] = restore[group];
            }
        }
        for (v, p) in positions.iter_mut().enumerate() {
            changed[v] = restore[v] && *p != mesh.positions[v];
            if changed[v] {
                *p = mesh.positions[v];
            }
        }
        for (id, tri) in mesh.triangles.iter().enumerate() {
            if tri.iter().any(|&v| changed[v as usize]) {
                let p = tri.map(|v| positions[v as usize].map(f64::from));
                normals[id] = face_normal(p);
                bounds[id] = qem_bounds(p);
                grid.update(id, bounds[id]);
            }
        }
    }
    Some(false)
}

fn refine_shape_ok(shape: ([f64; 3], f64), normal: [f64; 3], p: [[f64; 3]; 3]) -> bool {
    dot(shape.0, normal) > 0. && dot(normal, normal) >= shape.1 * largest_edge_product(p)
}

// If restoring part of a face could fold it, restore its corners together.
// These fixed groups stop a local repair from advancing one face per round.
fn rollback_groups(mesh: &Mesh, positions: &[[f32; 3]], shapes: &[([f64; 3], f64)]) -> Vec<usize> {
    fn root(parent: &mut [usize], mut v: usize) -> usize {
        while v != parent[v] {
            parent[v] = parent[parent[v]];
            v = parent[v];
        }
        v
    }
    let mut parent: Vec<_> = (0..positions.len()).collect();
    for (tri, &shape) in mesh.triangles.iter().zip(shapes) {
        let old = tri.map(|v| mesh.positions[v as usize].map(f64::from));
        let new = tri.map(|v| positions[v as usize].map(f64::from));
        let unsafe_mix = (1..7).any(|mask| {
            let p = std::array::from_fn(|i| if mask & (1 << i) == 0 { old[i] } else { new[i] });
            p != old && !refine_shape_ok(shape, face_normal(p), p)
        });
        if unsafe_mix {
            let mut moved = (0..3).filter(|&i| old[i] != new[i]);
            if let Some(first) = moved.next() {
                let group = root(&mut parent, tri[first] as usize);
                for i in moved {
                    let other = root(&mut parent, tri[i] as usize);
                    parent[other] = group;
                }
            }
        }
    }
    for v in 0..parent.len() {
        parent[v] = root(&mut parent, v);
    }
    parent
}

/// Reduce a closed surface with area-weighted Garland–Heckbert quadrics
/// \[Garland1997Simplification\].
/// Geometry and topology checks may leave the result above the requested budget.
pub fn simplify(mesh: &Mesh, target: usize) -> Mesh {
    simplify_cancellable(mesh, target, &|| false).unwrap_or_default()
}

pub(super) fn simplify_cancellable(
    mesh: &Mesh,
    target: usize,
    cancelled: &dyn Fn() -> bool,
) -> Option<Mesh> {
    if cancelled() {
        return None;
    }
    if mesh.triangles.len() <= target {
        return Some(qem_compact(
            &mesh.positions,
            &mesh.normals,
            mesh.triangles
                .iter()
                .copied()
                .zip(mesh.positive.iter().copied()),
            mesh.truncated,
        ));
    }
    let vertex_count = mesh.positions.len();
    let mut positions = mesh.positions.clone();
    let mut normals = mesh.normals.clone();
    let mut triangles = mesh.triangles.clone();
    let mut alive = vec![true; triangles.len()];
    let mut degree = vec![0usize; vertex_count];
    for triangle in &triangles {
        for &v in triangle {
            degree[v as usize] += 1;
        }
    }
    let mut incident: Vec<_> = degree.into_iter().map(Vec::with_capacity).collect();
    let mut quadrics = vec![[0.0; 10]; vertex_count];
    let mut face_normals = Vec::with_capacity(triangles.len());
    let mut bounds = Vec::with_capacity(triangles.len());
    let mut area = 0.0;
    for (id, &t) in triangles.iter().enumerate() {
        if id.is_multiple_of(1024) && cancelled() {
            return None;
        }
        let p = t.map(|v| positions[v as usize].map(f64::from));
        let n = cross(sub(p[1], p[0]), sub(p[2], p[0]));
        face_normals.push(n);
        bounds.push(qem_bounds(p));
        let length = dot(n, n).sqrt();
        let weight = length * 0.5;
        area += weight;
        if length > 0.0 {
            let n = n.map(|v| v / length);
            let plane = [n[0], n[1], n[2], -dot(n, p[0])];
            // Upper triangle of the symmetric homogeneous plane quadric.
            let [x, y, z, w] = plane;
            let q = [
                x * x,
                x * y,
                x * z,
                x * w,
                y * y,
                y * z,
                y * w,
                z * z,
                z * w,
                w * w,
            ]
            .map(|v| v * weight);
            for &v in &t {
                qem_add_assign(&mut quadrics[v as usize], q);
            }
        }
        for &v in &t {
            incident[v as usize].push(id);
        }
    }
    let mut grid = QemGrid::new(&bounds, &alive, area, cancelled)?;
    let mut versions = vec![0u32; vertex_count];
    let mut heap = qem_heap(
        &positions, &quadrics, &versions, &incident, &triangles, cancelled,
    )?;
    let mut seen = vec![0u32; triangles.len()];
    let mut query_stamp = 0u32;
    let mut candidates = Vec::new();
    let mut omitted = vec![false; triangles.len()];
    let mut adjacent_a = Vec::new();
    let mut adjacent_b = Vec::new();
    let mut changes = Vec::new();
    let mut remaining = triangles.len();
    let mut last_rebuild = remaining;
    let mut grid_rebuild = remaining;

    // Count attempts, including rejected and stale heap entries.
    let mut attempts = 0usize;
    while remaining > target {
        if attempts.is_multiple_of(64) && cancelled() {
            return None;
        }
        attempts += 1;
        let Some(edge) = heap.pop() else {
            // An earlier refusal may become legal after nearby geometry changes.
            if remaining == last_rebuild {
                break;
            }
            heap = qem_heap(
                &positions, &quadrics, &versions, &incident, &triangles, cancelled,
            )?;
            last_rebuild = remaining;
            continue;
        };
        let (a, b) = (edge.a as usize, edge.b as usize);
        if edge.va != versions[a]
            || edge.vb != versions[b]
            || incident[a].is_empty()
            || incident[b].is_empty()
        {
            continue;
        }
        qem_neighbours(a, &incident, &triangles, &mut adjacent_a);
        qem_neighbours(b, &incident, &triangles, &mut adjacent_b);
        let mut opposite = [0usize; 2];
        let mut edge_faces = [0usize; 2];
        let mut edge_uses = 0usize;
        for &id in &incident[a] {
            let t = triangles[id];
            if t.contains(&(b as u32)) {
                if edge_uses < 2 {
                    for v in t {
                        if v as usize != a && v as usize != b {
                            opposite[edge_uses] = v as usize;
                            edge_faces[edge_uses] = id;
                        }
                    }
                }
                edge_uses += 1;
            }
        }
        if edge_uses != 2 || opposite[0] == opposite[1] {
            continue;
        }
        // Both vertices and edges must satisfy the link condition. A shared
        // opposite edge is the boundary of a tetrahedron, which must stay closed.
        let common = adjacent_a
            .iter()
            .filter(|v| adjacent_b.binary_search(v).is_ok())
            .count();
        if common != 2 {
            continue;
        }
        if [a, b].into_iter().all(|v| {
            incident[v].iter().any(|&id| {
                triangles[id].contains(&(opposite[0] as u32))
                    && triangles[id].contains(&(opposite[1] as u32))
            })
        }) {
            continue;
        }
        changes.clear();
        let mut legal = true;
        for &id in incident[a].iter().chain(&incident[b]) {
            let old = triangles[id];
            if edge_faces.contains(&id) {
                continue;
            }
            let new = old.map(|v| if v as usize == b { a as u32 } else { v });
            let points = new.map(|v| {
                if v as usize == a {
                    edge.point.map(f64::from)
                } else {
                    positions[v as usize].map(f64::from)
                }
            });
            let previous = if old.contains(&(a as u32)) { a } else { b };
            let moved = edge.point != positions[previous];
            let normal = if moved {
                cross(sub(points[1], points[0]), sub(points[2], points[0]))
            } else {
                face_normals[id]
            };
            if moved && !qem_shape_ok(face_normals[id], normal, points) {
                legal = false;
                break;
            }
            let bound = qem_bounds(points);
            changes.push((id, new, bound, points, moved, normal));
        }
        if legal {
            for &id in incident[a].iter().chain(&incident[b]) {
                omitted[id] = true;
            }
            'faces: for (index, change) in changes.iter().enumerate() {
                let &(_, new, bound, points, moved, normal) = change;
                if !moved {
                    continue;
                }
                // Earlier moved faces have already checked this pair.
                let earlier = changes[..index]
                    .iter()
                    .filter(|other| !other.4)
                    .map(|other| (other, change));
                let later = changes[index + 1..].iter().map(|other| (change, other));
                for (
                    &(_, first, _, first_points, _, first_normal),
                    &(_, second, _, second_points, _, second_normal),
                ) in earlier.chain(later)
                {
                    if qem_triangles_intersect(
                        first_points,
                        first_normal,
                        second_points,
                        second_normal,
                        (first, second),
                    ) {
                        legal = false;
                        break 'faces;
                    }
                }
                grid.query(
                    bound,
                    &omitted,
                    &mut seen,
                    &mut query_stamp,
                    &mut candidates,
                );
                for &other in &candidates {
                    if (0..3)
                        .any(|k| bound.1[k] < bounds[other].0[k] || bounds[other].1[k] < bound.0[k])
                    {
                        continue;
                    }
                    if qem_triangles_intersect(
                        points,
                        normal,
                        triangles[other].map(|v| positions[v as usize].map(f64::from)),
                        face_normals[other],
                        (new, triangles[other]),
                    ) {
                        legal = false;
                        break 'faces;
                    }
                }
            }
            for &id in incident[a].iter().chain(&incident[b]) {
                omitted[id] = false;
            }
        }
        if !legal {
            // A legal endpoint can remove a narrow face when the optimum would
            // make a new needle. Queue each remaining position at its own cost.
            let mut q = quadrics[a];
            qem_add_assign(&mut q, quadrics[b]);
            let alternatives = qem_fallbacks(a, b, &positions, &q);
            for alternative in (edge.alternative + 1)..=3 {
                let point = alternatives[usize::from(alternative) - 1];
                if point != edge.point {
                    heap.push(QemCollapse {
                        point,
                        cost: qem_error(&q, point.map(f64::from)),
                        alternative,
                        ..edge
                    });
                    break;
                }
            }
            continue;
        }

        let direction = sub(positions[b].map(f64::from), positions[a].map(f64::from));
        let length2 = dot(direction, direction);
        let t = if length2 > 0.0 {
            (dot(
                sub(edge.point.map(f64::from), positions[a].map(f64::from)),
                direction,
            ) / length2)
                .clamp(0.0, 1.0)
        } else {
            0.5
        };
        let normal = unit_normal(std::array::from_fn(|i| {
            f64::from(normals[a][i]) * (1.0 - t) + f64::from(normals[b][i]) * t
        }));
        for id in edge_faces {
            grid.remove(id);
            for v in triangles[id] {
                let faces = &mut incident[v as usize];
                if let Some(index) = faces.iter().position(|&face| face == id) {
                    faces.swap_remove(index);
                }
            }
            alive[id] = false;
        }
        positions[a] = edge.point;
        normals[a] = if dot(normal, normal) > 0.0 {
            normal.map(|v| v as f32)
        } else {
            normals[a]
        };
        let removed_quadric = quadrics[b];
        qem_add_assign(&mut quadrics[a], removed_quadric);
        versions[a] += 1;
        versions[b] += 1;
        for &(id, triangle, bound, _, _, normal) in &changes {
            face_normals[id] = normal;
            if triangles[id] != triangle {
                triangles[id] = triangle;
                incident[a].push(id);
            }
            if bounds[id] != bound {
                grid.update(id, bound);
                bounds[id] = bound;
            }
        }
        incident[b].clear();
        remaining -= 2;
        qem_neighbours(a, &incident, &triangles, &mut adjacent_a);
        for &b in &adjacent_a {
            heap.push(qem_candidate(a, b, &positions, &quadrics, &versions));
        }
        if remaining < grid_rebuild / 4 {
            grid = QemGrid::new(&bounds, &alive, area, cancelled)?;
            grid_rebuild = remaining;
        }
    }

    Some(qem_compact(
        &positions,
        &normals,
        triangles
            .into_iter()
            .zip(mesh.positive.iter().copied())
            .enumerate()
            .filter_map(|(id, face)| alive[id].then_some(face)),
        mesh.truncated,
    ))
}

fn qem_compact(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    triangles: impl Iterator<Item = ([u32; 3], bool)>,
    truncated: bool,
) -> Mesh {
    let mut result = Mesh {
        truncated,
        ..Mesh::default()
    };
    let mut remap = vec![u32::MAX; positions.len()];
    for (triangle, positive) in triangles {
        let triangle = triangle.map(|v| {
            let v = v as usize;
            if remap[v] == u32::MAX {
                remap[v] = result.positions.len() as u32;
                result.positions.push(positions[v]);
                result.normals.push(normals[v]);
            }
            remap[v]
        });
        result.triangles.push(triangle);
        result.positive.push(positive);
    }
    result
}

type QemBounds = ([f64; 3], [f64; 3]);

fn unit_normal(n: [f64; 3]) -> [f64; 3] {
    let length = dot(n, n).sqrt();
    if length > 0.0 && length.is_finite() {
        n.map(|v| v / length)
    } else {
        [0.0; 3]
    }
}

fn qem_add_assign(a: &mut [f64; 10], b: [f64; 10]) {
    for (a, b) in a.iter_mut().zip(b) {
        *a += b;
    }
}

fn qem_error(q: &[f64; 10], p: [f64; 3]) -> f64 {
    let [x, y, z] = p;
    (q[0] * x * x
        + 2.0 * q[1] * x * y
        + 2.0 * q[2] * x * z
        + 2.0 * q[3] * x
        + q[4] * y * y
        + 2.0 * q[5] * y * z
        + 2.0 * q[6] * y
        + q[7] * z * z
        + 2.0 * q[8] * z
        + q[9])
        .max(0.0)
}

pub(super) fn qem_optimum(q: &[f64; 10]) -> Option<[f64; 3]> {
    let [a, b, c, d, e, f] = [q[0], q[1], q[2], q[4], q[5], q[7]];
    let aa = d * f - e * e;
    let ab = c * e - b * f;
    let ac = b * e - c * d;
    let dd = a * f - c * c;
    let de = b * c - a * e;
    let ff = a * d - b * b;
    let determinant = a * aa + b * ab + c * ac;
    let matrix_norm = (a.abs() + b.abs() + c.abs())
        .max(b.abs() + d.abs() + e.abs())
        .max(c.abs() + e.abs() + f.abs());
    let adjugate_norm = (aa.abs() + ab.abs() + ac.abs())
        .max(ab.abs() + dd.abs() + de.abs())
        .max(ac.abs() + de.abs() + ff.abs());
    // Reject a solve whose reciprocal one-norm condition is below 1e-10.
    if determinant <= 1e-10 * matrix_norm * adjugate_norm || !determinant.is_finite() {
        return None;
    }
    let point = [
        -(aa * q[3] + ab * q[6] + ac * q[8]) / determinant,
        -(ab * q[3] + dd * q[6] + de * q[8]) / determinant,
        -(ac * q[3] + de * q[6] + ff * q[8]) / determinant,
    ];
    point.iter().all(|v| v.is_finite()).then_some(point)
}

#[derive(Clone, Copy)]
struct QemCollapse {
    cost: f64,
    point: [f32; 3],
    a: u32,
    b: u32,
    va: u32,
    vb: u32,
    alternative: u8,
}

impl PartialEq for QemCollapse {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for QemCollapse {}

impl PartialOrd for QemCollapse {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for QemCollapse {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.a.cmp(&self.a))
            .then_with(|| other.b.cmp(&self.b))
            .then_with(|| other.va.cmp(&self.va))
            .then_with(|| other.vb.cmp(&self.vb))
            .then_with(|| other.alternative.cmp(&self.alternative))
            .then_with(|| other.point[0].total_cmp(&self.point[0]))
            .then_with(|| other.point[1].total_cmp(&self.point[1]))
            .then_with(|| other.point[2].total_cmp(&self.point[2]))
    }
}

fn qem_candidate(
    a: usize,
    b: usize,
    positions: &[[f32; 3]],
    quadrics: &[[f64; 10]],
    versions: &[u32],
) -> QemCollapse {
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    let mut q = quadrics[a];
    qem_add_assign(&mut q, quadrics[b]);
    let (point, alternative) = if let Some(point) = qem_optimum(&q) {
        (point.map(|v| v as f32), 0)
    } else {
        (qem_fallbacks(a, b, positions, &q)[0], 1)
    };
    // Placements stay in f32 so validation uses exactly the returned geometry.
    QemCollapse {
        cost: qem_error(&q, point.map(f64::from)),
        point,
        a: a as u32,
        b: b as u32,
        va: versions[a],
        vb: versions[b],
        alternative,
    }
}

fn qem_fallbacks(a: usize, b: usize, positions: &[[f32; 3]], q: &[f64; 10]) -> [[f32; 3]; 3] {
    let midpoint = std::array::from_fn(|i| {
        ((f64::from(positions[a][i]) + f64::from(positions[b][i])) * 0.5) as f32
    });
    let mut points = [positions[a], positions[b], midpoint];
    points.sort_unstable_by(|&a, &b| {
        qem_error(q, a.map(f64::from)).total_cmp(&qem_error(q, b.map(f64::from)))
    });
    points
}

fn qem_neighbours(
    v: usize,
    incident: &[Vec<usize>],
    triangles: &[[u32; 3]],
    neighbours: &mut Vec<usize>,
) {
    neighbours.clear();
    for &face in &incident[v] {
        neighbours.extend(
            triangles[face]
                .iter()
                .map(|&v| v as usize)
                .filter(|&other| other != v),
        );
    }
    neighbours.sort_unstable();
    neighbours.dedup();
}

fn qem_heap(
    positions: &[[f32; 3]],
    quadrics: &[[f64; 10]],
    versions: &[u32],
    incident: &[Vec<usize>],
    triangles: &[[u32; 3]],
    cancelled: &dyn Fn() -> bool,
) -> Option<std::collections::BinaryHeap<QemCollapse>> {
    let edge_count = incident.iter().map(Vec::len).sum::<usize>() / 2;
    let mut edges = Vec::with_capacity(edge_count);
    let mut neighbours = Vec::new();
    for a in 0..positions.len() {
        if a.is_multiple_of(256) && cancelled() {
            return None;
        }
        qem_neighbours(a, incident, triangles, &mut neighbours);
        for &b in &neighbours {
            if b > a {
                edges.push(qem_candidate(a, b, positions, quadrics, versions));
            }
        }
    }
    Some(std::collections::BinaryHeap::from(edges))
}

const SIN_3_DEGREES_SQUARED: f64 = 0.0027390523158633317;

// |normal|² divided by this product gives sin² of the smallest angle.
// The area stays measurable even when a needle's cosine rounds to one.
fn largest_edge_product([a, b, c]: [[f64; 3]; 3]) -> f64 {
    let [ab, bc, ca] = [sub(a, b), sub(b, c), sub(c, a)].map(|e| dot(e, e));
    (ab * bc).max(bc * ca).max(ca * ab)
}

pub(super) fn qem_shape_ok(old_normal: [f64; 3], new_normal: [f64; 3], new: [[f64; 3]; 3]) -> bool {
    let old_length2 = dot(old_normal, old_normal);
    let new_length2 = dot(new_normal, new_normal);
    if old_length2 == 0.0
        || new_length2 == 0.0
        || !new_length2.is_finite()
        || dot(old_normal, new_normal) < 0.2 * (old_length2 * new_length2).sqrt()
    {
        return false;
    }
    new_length2 >= SIN_3_DEGREES_SQUARED * largest_edge_product(new)
}

fn qem_bounds(points: [[f64; 3]; 3]) -> QemBounds {
    (
        std::array::from_fn(|axis| points[0][axis].min(points[1][axis]).min(points[2][axis])),
        std::array::from_fn(|axis| points[0][axis].max(points[1][axis]).max(points[2][axis])),
    )
}

/// Report intersections beyond the faces' topologically shared edge or vertex.
pub(super) fn qem_triangles_intersect(
    a: [[f64; 3]; 3],
    normal_a: [f64; 3],
    b: [[f64; 3]; 3],
    normal_b: [f64; 3],
    vertices: ([u32; 3], [u32; 3]),
) -> bool {
    let shared_a = vertices.0.map(|v| vertices.1.contains(&v));
    let shared_b = vertices.1.map(|v| vertices.0.contains(&v));
    let common = shared_a.iter().filter(|&&shared| shared).count();
    if common == 0 {
        return qem_overlap(a, normal_a, b, normal_b);
    }
    if common == 3 {
        return true;
    }
    if common == 2 {
        let ia = shared_a.iter().position(|&shared| !shared).unwrap_or(0);
        let ib = shared_b.iter().position(|&shared| !shared).unwrap_or(0);
        let same_winding = vertices.0[(ia + 1) % 3] == vertices.1[(ib + 1) % 3];
        let sides = dot(normal_a, normal_b) * if same_winding { 1. } else { -1. };
        if sides <= 0. {
            return false;
        }
        // Noncoplanar faces can meet only on the common edge. Coplanar faces
        // with their third corners on the same side overlap beyond that edge.
        let offset = sub(b[ib], a[(ia + 1) % 3]);
        let tolerance = 64.
            * f64::EPSILON
            * normal_a.iter().map(|v| v.abs()).sum::<f64>()
            * offset.into_iter().fold(0_f64, |v, x| v.max(x.abs()));
        return dot(normal_a, offset).abs() <= tolerance;
    }
    let ia = shared_a.iter().position(|&shared| shared).unwrap_or(0);
    let ib = shared_b.iter().position(|&shared| shared).unwrap_or(0);
    let origin = a[ia];
    let a = a.map(|p| sub(p, origin));
    let b = b.map(|p| sub(p, origin));
    let extent = a
        .iter()
        .chain(&b)
        .flatten()
        .fold(0_f64, |largest, &v| largest.max(v.abs()));
    let same_side = |normal: [f64; 3], points: [[f64; 3]; 3], common: usize| {
        let p = dot(normal, points[(common + 1) % 3]);
        let q = dot(normal, points[(common + 2) % 3]);
        let tolerance = 64. * f64::EPSILON * normal.iter().map(|v| v.abs()).sum::<f64>() * extent;
        (p > tolerance && q > tolerance) || (p < -tolerance && q < -tolerance)
    };
    if same_side(normal_a, b, ib) || same_side(normal_b, a, ia) {
        return false;
    }
    // Any intersection extending from the common vertex reaches the opposite
    // edge of at least one face. Treat that edge as a degenerate triangle.
    let opposite = |t: [[f64; 3]; 3], common: usize| {
        [
            t[(common + 1) % 3],
            t[(common + 2) % 3],
            t[(common + 2) % 3],
        ]
    };
    qem_overlap(opposite(a, ia), [0.; 3], b, normal_b)
        || qem_overlap(a, normal_a, opposite(b, ib), [0.; 3])
}

/// Separating axes include in-plane edge normals, so coplanar overlap counts.
fn qem_overlap(a: [[f64; 3]; 3], normal_a: [f64; 3], b: [[f64; 3]; 3], normal_b: [f64; 3]) -> bool {
    let origin = a[0];
    let a = a.map(|p| sub(p, origin));
    let b = b.map(|p| sub(p, origin));
    let extent = a
        .iter()
        .chain(&b)
        .flatten()
        .fold(0.0_f64, |largest, &v| largest.max(v.abs()));
    let separated = |axis: [f64; 3]| {
        let pa = a.map(|p| dot(p, axis));
        let pb = b.map(|p| dot(p, axis));
        let min_a = pa[0].min(pa[1]).min(pa[2]);
        let max_a = pa[0].max(pa[1]).max(pa[2]);
        let min_b = pb[0].min(pb[1]).min(pb[2]);
        let max_b = pb[0].max(pb[1]).max(pb[2]);
        let tolerance = 64.0 * f64::EPSILON * axis.iter().map(|v| v.abs()).sum::<f64>() * extent;
        max_a < min_b - tolerance || max_b < min_a - tolerance
    };
    // Cached face normals usually reject disjoint pairs before the edge axes.
    if separated(normal_a) || separated(normal_b) {
        return false;
    }
    let edges_a = [sub(a[1], a[0]), sub(a[2], a[1]), sub(a[0], a[2])];
    let edges_b = [sub(b[1], b[0]), sub(b[2], b[1]), sub(b[0], b[2])];
    for edge_a in edges_a {
        if separated(cross(normal_a, edge_a)) {
            return false;
        }
        for edge_b in edges_b {
            if separated(cross(edge_a, edge_b)) {
                return false;
            }
        }
    }
    for edge_b in edges_b {
        if separated(cross(normal_b, edge_b)) {
            return false;
        }
    }
    true
}

// Bounds map into a bounded, collision-free uniform spatial hash. Clamping
// outside coordinates to the border keeps every possible intersection candidate.
struct QemGrid {
    buckets: Vec<Vec<usize>>,
    ranges: Vec<([usize; 3], [usize; 3])>,
    size: [usize; 3],
    origin: [f64; 3],
    inverse_cell: f64,
}

impl QemGrid {
    fn new(
        bounds: &[QemBounds],
        alive: &[bool],
        area: f64,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Self> {
        let mut origin = [f64::INFINITY; 3];
        let mut maximum = [f64::NEG_INFINITY; 3];
        let mut count = 0usize;
        for (&bound, &alive) in bounds.iter().zip(alive) {
            if alive {
                count += 1;
                for axis in 0..3 {
                    origin[axis] = origin[axis].min(bound.0[axis]);
                    maximum[axis] = maximum[axis].max(bound.1[axis]);
                }
            }
        }
        let extent = (0..3).fold(0.0_f64, |v, axis| v.max(maximum[axis] - origin[axis]));
        let mut cell = (2.5 * (area / count as f64).sqrt())
            .max(extent * 1e-8)
            .max(1e-12);
        let size = loop {
            let size: [usize; 3] = std::array::from_fn(|axis| {
                ((maximum[axis] - origin[axis]) / cell).ceil() as usize + 1
            });
            let cells = size.into_iter().fold(1usize, usize::saturating_mul);
            if cells <= 2_000_000 {
                break size;
            }
            cell *= (cells as f64 / 2_000_000.).cbrt().max(1.1);
        };
        let mut grid = Self {
            buckets: vec![Vec::new(); size.into_iter().product()],
            ranges: vec![([0; 3], [0; 3]); bounds.len()],
            size,
            origin,
            inverse_cell: 1.0 / cell,
        };
        for (id, (&bound, &alive)) in bounds.iter().zip(alive).enumerate() {
            if id.is_multiple_of(1024) && cancelled() {
                return None;
            }
            if alive {
                grid.ranges[id] = grid.range(bound);
                grid.insert(id);
            }
        }
        Some(grid)
    }

    fn range(&self, bound: QemBounds) -> ([usize; 3], [usize; 3]) {
        let cell = |p: [f64; 3]| {
            std::array::from_fn(|axis| {
                (((p[axis] - self.origin[axis]) * self.inverse_cell).max(0.) as usize)
                    .min(self.size[axis] - 1)
            })
        };
        (cell(bound.0), cell(bound.1))
    }

    fn insert(&mut self, id: usize) {
        let (low, high) = self.ranges[id];
        for z in low[2]..=high[2] {
            for y in low[1]..=high[1] {
                let row = (z * self.size[1] + y) * self.size[0];
                for x in low[0]..=high[0] {
                    self.buckets[row + x].push(id);
                }
            }
        }
    }

    fn remove(&mut self, id: usize) {
        let (low, high) = self.ranges[id];
        for z in low[2]..=high[2] {
            for y in low[1]..=high[1] {
                let row = (z * self.size[1] + y) * self.size[0];
                for x in low[0]..=high[0] {
                    let bucket = &mut self.buckets[row + x];
                    if let Some(index) = bucket.iter().position(|&other| other == id) {
                        bucket.swap_remove(index);
                    }
                }
            }
        }
    }

    fn update(&mut self, id: usize, bound: QemBounds) {
        let (low, high) = self.range(bound);
        let (old_low, old_high) = self.ranges[id];
        if (low, high) == (old_low, old_high) {
            return;
        }
        for z in old_low[2]..=old_high[2] {
            for y in old_low[1]..=old_high[1] {
                let row = (z * self.size[1] + y) * self.size[0];
                for x in old_low[0]..=old_high[0] {
                    if x < low[0]
                        || x > high[0]
                        || y < low[1]
                        || y > high[1]
                        || z < low[2]
                        || z > high[2]
                    {
                        let bucket = &mut self.buckets[row + x];
                        if let Some(index) = bucket.iter().position(|&other| other == id) {
                            bucket.swap_remove(index);
                        }
                    }
                }
            }
        }
        for z in low[2]..=high[2] {
            for y in low[1]..=high[1] {
                let row = (z * self.size[1] + y) * self.size[0];
                for x in low[0]..=high[0] {
                    if x < old_low[0]
                        || x > old_high[0]
                        || y < old_low[1]
                        || y > old_high[1]
                        || z < old_low[2]
                        || z > old_high[2]
                    {
                        self.buckets[row + x].push(id);
                    }
                }
            }
        }
        self.ranges[id] = (low, high);
    }

    fn query(
        &self,
        bound: QemBounds,
        omitted: &[bool],
        seen: &mut [u32],
        stamp: &mut u32,
        out: &mut Vec<usize>,
    ) {
        *stamp = stamp.wrapping_add(1);
        if *stamp == 0 {
            seen.fill(0);
            *stamp = 1;
        }
        out.clear();
        let (low, high) = self.range(bound);
        for z in low[2]..=high[2] {
            for y in low[1]..=high[1] {
                let row = (z * self.size[1] + y) * self.size[0];
                for x in low[0]..=high[0] {
                    for &id in &self.buckets[row + x] {
                        if seen[id] != *stamp {
                            seen[id] = *stamp;
                            if !omitted[id] {
                                out.push(id);
                            }
                        }
                    }
                }
            }
        }
    }
}
