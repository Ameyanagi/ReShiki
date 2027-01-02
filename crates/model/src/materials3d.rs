//! Geometry algorithms for molecules, crystals and surfaces: superposition,
//! short contacts, adsorption sites, lattice reduction and interface slabs.
//!
//! Cells are three lattice vectors as rows (`cell[0]` is **a**), so a
//! Cartesian position is `f · cell` for fractional coordinates `f`.
//! Lengths are in ångström.

mod ternary;
pub use ternary::{TernaryHull, TernarySample};

use crate::editing::covalent_radius;

type V3 = [f64; 3];
type M3 = [[f64; 3]; 3];

/// Sites in one connected component, each with its cell offset from the first site.
pub struct PeriodicComponent {
    pub sites: Vec<(usize, [i32; 3])>,
    /// A bond path connects a site to its own periodic image. In that case
    /// no choice of offsets can unwrap this network into a finite molecule.
    pub extended: bool,
}

/// Each bond joins site a to the indicated image of site b. A single
/// boundary crossing is compatible with a finite molecule. Only a cycle
/// with a nonzero net lattice translation establishes a periodic network.
pub fn periodic_components(
    n: usize,
    links: impl IntoIterator<Item = (usize, usize, [i32; 3])>,
) -> impl Iterator<Item = PeriodicComponent> {
    let mut neighbours: Vec<Vec<(usize, [i32; 3])>> = vec![vec![]; n];
    for (a, b, image) in links {
        if let Some(list) = neighbours.get_mut(a) {
            list.push((b, image));
        }
        if let Some(list) = neighbours.get_mut(b) {
            list.push((a, image.map(|v| -v)));
        }
    }
    let mut offset: Vec<Option<[i32; 3]>> = vec![None; n];
    (0..n).filter_map(move |start| {
        let first = offset.get_mut(start)?;
        if first.is_some() {
            return None;
        }
        *first = Some([0; 3]);
        let mut sites = vec![(start, [0; 3])];
        let mut extended = false;
        let mut cursor = 0;
        while let Some(&(i, ti)) = sites.get(cursor) {
            cursor += 1;
            for &(j, image) in neighbours.get(i).into_iter().flatten() {
                let want = [ti[0] + image[0], ti[1] + image[1], ti[2] + image[2]];
                match offset.get_mut(j) {
                    Some(slot @ None) => {
                        *slot = Some(want);
                        sites.push((j, want));
                    }
                    Some(Some(tj)) => extended |= *tj != want,
                    None => {}
                }
            }
        }
        Some(PeriodicComponent { sites, extended })
    })
}

const LATERAL_SHIFTS: [(f64, f64); 9] = [
    (-1., -1.),
    (-1., 0.),
    (-1., 1.),
    (0., -1.),
    (0., 0.),
    (0., 1.),
    (1., -1.),
    (1., 0.),
    (1., 1.),
];

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn finite(a: V3) -> bool {
    a.iter().all(|x| x.is_finite())
}
fn det3(m: M3) -> f64 {
    dot(m[0], cross(m[1], m[2]))
}
/// Rotate a column vector: `m · v`.
fn mat_vec(m: M3, v: V3) -> V3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}
fn centroid(points: &[V3]) -> V3 {
    let sum = points.iter().fold([0.; 3], |s, p| add(s, *p));
    scale(sum, 1. / points.len().max(1) as f64)
}

/// Fractional coordinates of `cart` in `cell`, or `None` for a flat cell.
fn fractional(cell: M3, cart: V3) -> Option<V3> {
    let [a, b, c] = cell;
    let volume = det3(cell);
    if !volume.is_finite() || volume.abs() < 1e-9 {
        return None;
    }
    // Rows of the inverse transpose are the reciprocal vectors.
    Some([
        dot(cart, cross(b, c)) / volume,
        dot(cart, cross(c, a)) / volume,
        dot(cart, cross(a, b)) / volume,
    ])
}
fn cartesian(cell: M3, f: V3) -> V3 {
    add(
        add(scale(cell[0], f[0]), scale(cell[1], f[1])),
        scale(cell[2], f[2]),
    )
}

/// The shortest periodic image of `d` in `cell`. Reduces the basis via
/// Minkowski reduction before the 27-neighbor search so arbitrarily skewed
/// cells return the exact Wigner–Seitz minimum image.
pub fn minimum_image_delta(cell: [[f64; 3]; 3], d: [f64; 3]) -> [f64; 3] {
    minimum_image_search(Some(cell))(d)
}

/// Reduce a cell once for a batch of pair displacements. Without a
/// periodic cell the returned function leaves displacements unchanged.
pub fn minimum_image_search(cell: Option<M3>) -> impl Fn(V3) -> V3 {
    let reduced = cell.map(|c| reduce_cell_minkowski(c).0);
    move |d| reduced.map_or(d, |basis| minimum_image(basis, d))
}

fn minimum_image(basis: M3, d: V3) -> V3 {
    let Some(f) = fractional(basis, d) else {
        return d;
    };
    let wrapped = cartesian(
        basis,
        [
            f[0] - f[0].round(),
            f[1] - f[1].round(),
            f[2] - f[2].round(),
        ],
    );
    let mut best = wrapped;
    for i in -1..=1 {
        for j in -1..=1 {
            for k in -1..=1 {
                let image = add(
                    wrapped,
                    cartesian(basis, [f64::from(i), f64::from(j), f64::from(k)]),
                );
                if dot(image, image) < dot(best, best) {
                    best = image;
                }
            }
        }
    }
    best
}

// ---------------------------------------------------------------------------
// Kabsch superposition (Horn's quaternion method)
// ---------------------------------------------------------------------------

/// The best rigid superposition of a mobile structure onto a reference.
#[derive(Debug, Clone, PartialEq)]
pub struct KabschAlignment {
    pub rmsd_ang: f64,
    pub max_deviation_ang: f64,
    /// A proper rotation (`det == +1`) applied as `rotation · x`.
    pub rotation: [[f64; 3]; 3],
    /// Added after rotating: `aligned = rotation · mobile + translation`.
    pub translation: [f64; 3],
    pub aligned: Vec<[f64; 3]>,
}

type M4 = [[f64; 4]; 4];

fn at4(m: &M4, i: usize, j: usize) -> f64 {
    m.get(i).and_then(|row| row.get(j)).copied().unwrap_or(0.)
}
fn set4(m: &mut M4, i: usize, j: usize, value: f64) {
    if let Some(x) = m.get_mut(i).and_then(|row| row.get_mut(j)) {
        *x = value;
    }
}

/// Eigenvalues and eigenvectors (as columns of the second matrix) of a
/// symmetric 4×4 matrix by cyclic Jacobi rotations.
fn jacobi4(mut a: M4) -> ([f64; 4], M4) {
    let mut v: M4 = [
        [1., 0., 0., 0.],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    for _ in 0..64 {
        let off: f64 = (0..4)
            .flat_map(|i| (0..4).filter(move |j| *j != i).map(move |j| (i, j)))
            .map(|(i, j)| at4(&a, i, j).powi(2))
            .sum();
        if off < 1e-24 {
            break;
        }
        for p in 0..3 {
            for q in p + 1..4 {
                let apq = at4(&a, p, q);
                if apq.abs() < 1e-300 {
                    continue;
                }
                let theta = (at4(&a, q, q) - at4(&a, p, p)) / (2. * apq);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.).sqrt());
                let c = 1. / (t * t + 1.).sqrt();
                let s = t * c;
                for k in 0..4 {
                    let (akp, akq) = (at4(&a, k, p), at4(&a, k, q));
                    set4(&mut a, k, p, c * akp - s * akq);
                    set4(&mut a, k, q, s * akp + c * akq);
                }
                for k in 0..4 {
                    let (apk, aqk) = (at4(&a, p, k), at4(&a, q, k));
                    set4(&mut a, p, k, c * apk - s * aqk);
                    set4(&mut a, q, k, s * apk + c * aqk);
                }
                for k in 0..4 {
                    let (vkp, vkq) = (at4(&v, k, p), at4(&v, k, q));
                    set4(&mut v, k, p, c * vkp - s * vkq);
                    set4(&mut v, k, q, s * vkp + c * vkq);
                }
            }
        }
    }
    (
        [at4(&a, 0, 0), at4(&a, 1, 1), at4(&a, 2, 2), at4(&a, 3, 3)],
        v,
    )
}

/// Superimpose `mobile` onto `reference`, atom `i` onto atom `i`.
///
/// Horn's quaternion method always yields a proper rotation, so mirror
/// images are never "aligned" by a reflection, and collinear or planar
/// structures are handled without special cases. `None` when the lists
/// differ in length, are empty or hold non-finite coordinates.
pub fn kabsch_align(mobile: &[[f64; 3]], reference: &[[f64; 3]]) -> Option<KabschAlignment> {
    if mobile.is_empty()
        || mobile.len() != reference.len()
        || !mobile.iter().chain(reference).all(|p| finite(*p))
    {
        return None;
    }
    let (cm, cr) = (centroid(mobile), centroid(reference));
    let mut s = [[0.; 3]; 3];
    for (m, r) in mobile.iter().zip(reference) {
        let (x, y) = (sub(*m, cm), sub(*r, cr));
        for (row, xa) in s.iter_mut().zip(x) {
            for (cell, yb) in row.iter_mut().zip(y) {
                *cell += xa * yb;
            }
        }
    }
    let [[sxx, sxy, sxz], [syx, syy, syz], [szx, szy, szz]] = s;
    let n: M4 = [
        [sxx + syy + szz, syz - szy, szx - sxz, sxy - syx],
        [syz - szy, sxx - syy - szz, sxy + syx, szx + sxz],
        [szx - sxz, sxy + syx, -sxx + syy - szz, syz + szy],
        [sxy - syx, szx + sxz, syz + szy, -sxx - syy + szz],
    ];
    let (values, vectors) = jacobi4(n);
    let best = values
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.total_cmp(b))
        .map_or(0, |(i, _)| i);
    let q = [0, 1, 2, 3].map(|k| at4(&vectors, k, best));
    let length = q.iter().map(|x| x * x).sum::<f64>().sqrt();
    let [w, x, y, z] = if length > 0. {
        q.map(|c| c / length)
    } else {
        [1., 0., 0., 0.]
    };
    let rotation = [
        [
            w * w + x * x - y * y - z * z,
            2. * (x * y - w * z),
            2. * (x * z + w * y),
        ],
        [
            2. * (x * y + w * z),
            w * w - x * x + y * y - z * z,
            2. * (y * z - w * x),
        ],
        [
            2. * (x * z - w * y),
            2. * (y * z + w * x),
            w * w - x * x - y * y + z * z,
        ],
    ];
    let translation = sub(cr, mat_vec(rotation, cm));
    let aligned: Vec<V3> = mobile
        .iter()
        .map(|p| add(mat_vec(rotation, *p), translation))
        .collect();
    let deviations = aligned
        .iter()
        .zip(reference)
        .map(|(a, r)| norm(sub(*a, *r)));
    let (sum, max) = deviations.fold((0., 0_f64), |(sum, max), d| (sum + d * d, max.max(d)));
    Some(KabschAlignment {
        rmsd_ang: (sum / mobile.len() as f64).sqrt(),
        max_deviation_ang: max,
        rotation,
        translation,
        aligned,
    })
}

// ---------------------------------------------------------------------------
// Short contacts
// ---------------------------------------------------------------------------

/// Two atoms closer than a fraction of their covalent radii sum.
#[derive(Debug, Clone, PartialEq)]
pub struct ClashContact {
    pub a: usize,
    pub b: usize,
    pub distance_ang: f64,
    pub covalent_sum_ang: f64,
    /// `distance_ang / covalent_sum_ang`; smaller is more severe.
    pub ratio: f64,
}

/// Pairs closer than `threshold_ratio` times their covalent radii sum, most
/// severe first. With a `cell`, distances are periodic minimum images.
///
/// Bonded atoms sit near a ratio of 1, so a threshold near 0.7 reports only
/// genuine clashes.
pub fn find_clashes(
    elements: &[&str],
    positions: &[[f64; 3]],
    cell: Option<[[f64; 3]; 3]>,
    threshold_ratio: f64,
) -> Vec<ClashContact> {
    let radii: Vec<f64> = elements.iter().map(|e| covalent_radius(e)).collect();
    let image = minimum_image_search(cell);
    let mut contacts = Vec::new();
    for (a, (pa, ra)) in positions.iter().zip(&radii).enumerate() {
        for (b, (pb, rb)) in positions.iter().zip(&radii).enumerate().skip(a + 1) {
            let d = image(sub(*pb, *pa));
            let distance = norm(d);
            let sum = ra + rb;
            let ratio = distance / sum;
            if ratio.is_finite() && ratio < threshold_ratio {
                contacts.push(ClashContact {
                    a,
                    b,
                    distance_ang: distance,
                    covalent_sum_ang: sum,
                    ratio,
                });
            }
        }
    }
    contacts.sort_by(|x, y| x.ratio.total_cmp(&y.ratio));
    contacts
}

// ---------------------------------------------------------------------------
// Adsorption sites
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceSiteKind {
    Top,
    Bridge,
    HollowFcc,
    HollowHcp,
    Hollow4Fold,
}

#[derive(Debug, Clone)]
pub struct SurfaceSite {
    pub kind: SurfaceSiteKind,
    /// Where an adsorbate atom goes, in the primary cell.
    pub position: [f64; 3],
    /// The outward surface normal.
    pub normal: [f64; 3],
    /// Indices of the surface atoms that define the site, ascending.
    pub anchor_atoms: Vec<usize>,
    /// An adsorbate atom already sits above this site.
    pub occupied: bool,
}

/// Atoms closer than this along the normal belong to the same layer.
pub const LAYER_TOLERANCE: f64 = 0.7;
/// Neighbors are up to this factor of the nearest-neighbor distance apart.
const NEIGHBOR_FACTOR: f64 = 1.15;
/// An adsorbate within this lateral distance occupies a site.
const OCCUPIED_RADIUS: f64 = 1.8;

/// Periodic geometry in the slab plane, retaining the input cell for display.
pub struct SurfaceLattice {
    cell: M3,
    plane: Plane,
    /// In-plane lattice translations, as Cartesian vectors.
    lateral: [V3; 9],
}

impl SurfaceLattice {
    pub fn new(cell: M3) -> Option<Self> {
        fractional(cell, [0.; 3])?;
        // In a sheared input cell a nearest neighbor can be several tiles
        // away. Search adjacent images in the equivalent reduced basis.
        let plane = Plane::new(reduce_slab_in_plane(cell).0)?;
        let lateral = LATERAL_SHIFTS.map(|(i, j)| add(scale(plane.a, i), scale(plane.b, j)));
        Some(Self {
            cell,
            plane,
            lateral,
        })
    }

    fn centered(&self, p: V3) -> V3 {
        let (u, v) = self.plane.in_plane(p);
        sub(
            p,
            add(
                scale(self.plane.a, u.round()),
                scale(self.plane.b, v.round()),
            ),
        )
    }

    /// Shortest in-plane separation, independent of height above the slab.
    pub fn lateral_distance(&self, p: V3, q: V3) -> f64 {
        let d = self.centered(sub(q, p));
        let normal = self.plane.normal;
        let d = sub(d, scale(normal, dot(d, normal)));
        self.lateral
            .iter()
            .map(|t| norm(add(d, *t)))
            .fold(f64::INFINITY, f64::min)
    }
    /// Wrap a position into the primary cell along **a** and **b** only.
    fn wrap(&self, p: V3) -> V3 {
        match fractional(self.cell, p) {
            Some(f) => cartesian(self.cell, [f[0].rem_euclid(1.), f[1].rem_euclid(1.), f[2]]),
            None => p,
        }
    }
}

/// Enumerate adsorption sites on the upper surface of a slab whose surface
/// plane is spanned by `cell[0]` and `cell[1]`.
///
/// Determine substrate elements from the lower half of the slab after
/// excluding known adsorbate indices. Top, bridge, three-fold hollow
/// (fcc when no second-layer atom lies beneath, hcp when one does) and
/// four-fold hollow sites are found on the top substrate layer, including
/// those that cross a cell boundary. Sites are placed `height_ang` above
/// their anchor atoms.
pub fn enumerate_adsorption_sites(
    elements: &[&str],
    positions: &[[f64; 3]],
    known_adsorbates: &[usize],
    cell: [[f64; 3]; 3],
    height_ang: f64,
) -> Vec<SurfaceSite> {
    if elements.len() != positions.len() {
        return Vec::new();
    }
    let Some((surface, heights)) = slab_geometry(positions, cell) else {
        return Vec::new();
    };
    // Substrate elements: those present in the lower half of the slab.
    let mut substrate: Vec<_> = (0..positions.len())
        .map(|i| !known_adsorbates.contains(&i))
        .collect();
    let mut sorted: Vec<_> = heights
        .iter()
        .zip(&substrate)
        .filter_map(|(&h, &keep)| keep.then_some(h))
        .collect();
    if sorted.is_empty() {
        return Vec::new();
    }
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.);
    let substrate_elements: Vec<&str> = elements
        .iter()
        .zip(&heights)
        .zip(&substrate)
        .filter_map(|((&e, &h), &keep)| (keep && h <= median).then_some(e))
        .collect();
    for (keep, element) in substrate.iter_mut().zip(elements) {
        *keep &= substrate_elements.contains(element);
    }
    // On oxide/compound slabs, an adsorbed *O or *OH shares an element with the
    // bulk slab. Peel off sparse top layers that sit well above a denser terrace
    // so adsorbates are never mistaken for the top substrate layer.
    let mut sub_indices: Vec<usize> = (0..positions.len())
        .filter(|&i| substrate.get(i) == Some(&true))
        .collect();
    sub_indices.sort_by(|&a, &b| {
        heights
            .get(a)
            .copied()
            .unwrap_or(0.)
            .total_cmp(&heights.get(b).copied().unwrap_or(0.))
    });
    let mut layers: Vec<(f64, Vec<usize>)> = Vec::new();
    for idx in sub_indices {
        let h = heights.get(idx).copied().unwrap_or(0.);
        if let Some((mean_h, members)) = layers.last_mut()
            && (h - *mean_h).abs() < LAYER_TOLERANCE
        {
            let count = members.len() as f64;
            *mean_h = (*mean_h * count + h) / (count + 1.);
            members.push(idx);
        } else {
            layers.push((h, vec![idx]));
        }
    }
    while layers.len() >= 2 {
        let typical = layers
            .iter()
            .take(layers.len() - 1)
            .map(|(_, m)| m.len())
            .max()
            .unwrap_or(1);
        let Some((top_h, top_members)) = layers.last() else {
            break;
        };
        let prev_h = layers
            .get(layers.len() - 2)
            .map(|(h, _)| *h)
            .unwrap_or(*top_h);
        if top_members.len() * 2 < typical && top_h - prev_h > 0.85 {
            if let Some((_, removed)) = layers.pop() {
                for idx in removed {
                    if let Some(slot) = substrate.get_mut(idx) {
                        *slot = false;
                    }
                }
            }
        } else {
            break;
        }
    }
    surface_sites(surface, positions, &heights, &substrate, height_ang)
}

/// Use an explicit substrate mask from a structure with known bonding.
/// Supported clusters and low-coverage terraces are valid surface sites.
pub fn adsorption_sites_on_substrate(
    positions: &[V3],
    substrate: &[bool],
    cell: M3,
    height_ang: f64,
) -> Vec<SurfaceSite> {
    if substrate.len() != positions.len() {
        return Vec::new();
    }
    let Some((surface, heights)) = slab_geometry(positions, cell) else {
        return Vec::new();
    };
    surface_sites(surface, positions, &heights, substrate, height_ang)
}

fn slab_geometry(positions: &[V3], cell: M3) -> Option<(SurfaceLattice, Vec<f64>)> {
    if positions.is_empty() {
        return None;
    }
    let surface = SurfaceLattice::new(cell)?;
    let heights = positions
        .iter()
        .map(|p| dot(*p, surface.plane.normal))
        .collect();
    Some((surface, heights))
}

fn surface_sites(
    surface: SurfaceLattice,
    positions: &[V3],
    heights: &[f64],
    substrate: &[bool],
    height_ang: f64,
) -> Vec<SurfaceSite> {
    let normal = surface.plane.normal;
    let lateral = &surface.lateral;
    let substrate_heights = || {
        heights
            .iter()
            .zip(substrate)
            .filter(|(_, s)| **s)
            .map(|(h, _)| *h)
    };
    let top_height = substrate_heights().fold(f64::NEG_INFINITY, f64::max);
    let top: Vec<_> = positions
        .iter()
        .zip(heights)
        .zip(substrate)
        .enumerate()
        .filter(|(_, ((_, h), keep))| **keep && top_height - **h < LAYER_TOLERANCE)
        .map(|(i, ((p, _), _))| (i, surface.centered(*p)))
        .collect();
    let second_height = substrate_heights()
        .filter(|h| top_height - h >= LAYER_TOLERANCE)
        .fold(f64::NEG_INFINITY, f64::max);
    let second: Vec<V3> = positions
        .iter()
        .zip(heights)
        .zip(substrate)
        .filter(|((_, h), s)| **s && (second_height - **h).abs() < LAYER_TOLERANCE)
        .map(|((p, _), _)| *p)
        .collect();
    let adsorbates: Vec<V3> = positions
        .iter()
        .zip(substrate)
        .filter(|(_, s)| !**s)
        .map(|(p, _)| *p)
        .collect();

    // Every in-plane neighbor image of every top atom: (atom, image position).
    let images: Vec<(usize, V3)> = top
        .iter()
        .flat_map(|&(i, p)| lateral.iter().map(move |t| (i, add(p, *t))))
        .collect();

    let mut sites: Vec<SurfaceSite> = Vec::new();
    let mut push = |kind: SurfaceSiteKind, anchors: &[(usize, V3)]| {
        let points: Vec<V3> = anchors.iter().map(|(_, p)| *p).collect();
        let center = surface.wrap(add(centroid(&points), scale(normal, height_ang)));
        if sites
            .iter()
            .any(|s| s.kind == kind && surface.lateral_distance(s.position, center) < 0.2)
        {
            return;
        }
        let mut anchor_atoms: Vec<usize> = anchors.iter().map(|(i, _)| *i).collect();
        anchor_atoms.sort_unstable();
        anchor_atoms.dedup();
        let occupied = adsorbates.iter().any(|a| {
            dot(*a, normal) > top_height && surface.lateral_distance(*a, center) < OCCUPIED_RADIUS
        });
        sites.push(SurfaceSite {
            kind,
            position: center,
            normal,
            anchor_atoms,
            occupied,
        });
    };

    for anchor in &top {
        push(SurfaceSiteKind::Top, std::slice::from_ref(anchor));
    }
    for &(i, p) in &top {
        // Islands on the same terrace can have different lattice spacings.
        // Find this anchor's first shell, still limiting contacts to 5 Å.
        let mut around: Vec<_> = images
            .iter()
            .filter_map(|&(j, q)| {
                let d = norm(sub(q, p));
                (d > 0.1 && d <= 5.).then_some((j, q, d))
            })
            .collect();
        let nearest = around
            .iter()
            .map(|&(_, _, d)| d)
            .fold(f64::INFINITY, f64::min);
        let cutoff = (nearest * NEIGHBOR_FACTOR).min(5.);
        around.retain(|&(_, _, d)| d <= cutoff);
        for &(j, q, _) in &around {
            push(SurfaceSiteKind::Bridge, &[(i, p), (j, q)]);
        }
        for (k, &(j, q, pq)) in around.iter().enumerate() {
            for &(l, r, pr) in around.iter().skip(k + 1) {
                let (u, v) = (sub(q, p), sub(r, p));
                let side = norm(sub(r, q));
                if side > 0.1 && side <= cutoff {
                    let center = scale(add(add(p, q), r), 1. / 3.);
                    // The same hollow must have the same registry from all three anchors.
                    let shortest_edge = pq.min(pr).min(side);
                    let hcp = second
                        .iter()
                        .any(|s| surface.lateral_distance(*s, center) < 0.3 * shortest_edge);
                    let kind = if hcp {
                        SurfaceSiteKind::HollowHcp
                    } else {
                        SurfaceSiteKind::HollowFcc
                    };
                    push(kind, &[(i, p), (j, q), (l, r)]);
                } else if (dot(u, v) / (pq * pr)).abs() < 0.2 {
                    // A right angle: the fourth corner closes a square.
                    let corner = add(q, v);
                    if let Some((m, s)) = images.iter().find(|(_, s)| norm(sub(*s, corner)) < 0.3) {
                        push(
                            SurfaceSiteKind::Hollow4Fold,
                            &[(i, p), (j, q), (l, r), (*m, *s)],
                        );
                    }
                }
            }
        }
    }
    sites
}

// ---------------------------------------------------------------------------
// Lattice reduction and crystal systems
// ---------------------------------------------------------------------------

fn row(m: &M3, i: usize) -> V3 {
    m.get(i).copied().unwrap_or([0.; 3])
}
fn set_row(m: &mut M3, i: usize, value: V3) {
    if let Some(r) = m.get_mut(i) {
        *r = value;
    }
}
type U3 = [[i64; 3]; 3];
fn urow(m: &U3, i: usize) -> [i64; 3] {
    m.get(i).copied().unwrap_or([0; 3])
}
fn set_urow(m: &mut U3, i: usize, value: [i64; 3]) {
    if let Some(r) = m.get_mut(i) {
        *r = value;
    }
}

/// Reduce a cell to a Minkowski-reduced basis of the same lattice: the
/// shortest, most nearly orthogonal vectors. Returns the reduced cell and the
/// unimodular integer matrix `U` (`det U = +1`) with `reduced = U · cell`,
/// so volume, handedness and every lattice point are kept. A flat or
/// non-finite cell is returned unchanged with the identity.
pub fn reduce_cell_minkowski(cell: [[f64; 3]; 3]) -> ([[f64; 3]; 3], [[i32; 3]; 3]) {
    let identity = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
    let volume = det3(cell);
    if !cell.iter().all(|v| finite(*v)) || !volume.is_finite() || volume.abs() < 1e-9 {
        return (cell, identity);
    }
    let mut b = cell;
    let mut u: U3 = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
    let shorter = |candidate: V3, current: V3| {
        dot(candidate, candidate) < dot(current, current) * (1. - 1e-12)
    };
    for _ in 0..1000 {
        let mut changed = false;
        // Size reduction: subtract the rounded projection on each other vector.
        for i in 0..3 {
            for j in (0..3).filter(|j| *j != i) {
                let (bi, bj) = (row(&b, i), row(&b, j));
                let k = (dot(bi, bj) / dot(bj, bj)).round();
                if k != 0. && k.is_finite() && k.abs() < 1e9 {
                    let candidate = sub(bi, scale(bj, k));
                    if shorter(candidate, bi) {
                        set_row(&mut b, i, candidate);
                        let (ui, uj) = (urow(&u, i), urow(&u, j));
                        let k = k as i64;
                        set_urow(
                            &mut u,
                            i,
                            [0, 1, 2].map(|c| {
                                ui.get(c).copied().unwrap_or(0)
                                    - k * uj.get(c).copied().unwrap_or(0)
                            }),
                        );
                        changed = true;
                    }
                }
            }
        }
        // Minkowski conditions in 3D: no b_i ± b_j ± b_k is shorter than b_i.
        for i in 0..3 {
            let (j, k) = ((i + 1) % 3, (i + 2) % 3);
            for (ej, ek) in LATERAL_SHIFTS {
                if ej == 0. && ek == 0. {
                    continue;
                }
                let bi = row(&b, i);
                let candidate = add(add(bi, scale(row(&b, j), ej)), scale(row(&b, k), ek));
                if shorter(candidate, bi) {
                    set_row(&mut b, i, candidate);
                    let (ui, uj, uk) = (urow(&u, i), urow(&u, j), urow(&u, k));
                    let (ej, ek) = (ej as i64, ek as i64);
                    set_urow(
                        &mut u,
                        i,
                        [0, 1, 2].map(|c| {
                            let at = |r: [i64; 3]| r.get(c).copied().unwrap_or(0);
                            at(ui) + ej * at(uj) + ek * at(uk)
                        }),
                    );
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    // Shortest first.
    let mut order = [0, 1, 2];
    order.sort_by(|x, y| dot(row(&b, *x), row(&b, *x)).total_cmp(&dot(row(&b, *y), row(&b, *y))));
    let mut reduced = order.map(|i| row(&b, i));
    let mut matrix = order.map(|i| urow(&u, i));
    let det = |m: U3| {
        let [[a, b, c], [d, e, f], [g, h, i]] = m;
        a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
    };
    if det(matrix) < 0 {
        // Flip only the shortest basis vector so `c` (longest vector) is never inverted.
        reduced[0] = scale(reduced[0], -1.);
        matrix[0] = matrix[0].map(|x| -x);
    }
    if matrix.iter().flatten().any(|x| i32::try_from(*x).is_err()) {
        return (cell, identity);
    }
    (
        reduced,
        matrix.map(|r| r.map(|x| i32::try_from(x).unwrap_or(0))),
    )
}

/// 2D Gauss/Lagrange reduction of the in-plane slab vectors `(a, b)` while
/// keeping the vacuum vector `c` untouched and preserving orientation (`det U = +1`).
pub fn reduce_slab_in_plane(cell: [[f64; 3]; 3]) -> ([[f64; 3]; 3], [[i32; 3]; 3]) {
    let identity = [[1, 0, 0], [0, 1, 0], [0, 0, 1]];
    let area = norm(cross(cell[0], cell[1]));
    if !area.is_finite() || area < 1e-9 || !finite(cell[2]) {
        return (cell, identity);
    }
    let mut a = cell[0];
    let mut b = cell[1];
    let mut ua: [i64; 2] = [1, 0];
    let mut ub: [i64; 2] = [0, 1];
    for _ in 0..64 {
        let mut changed = false;
        let la2 = dot(a, a);
        if la2 > 1e-18 {
            let k = (dot(b, a) / la2).round() as i64;
            if k != 0 {
                let cand = sub(b, scale(a, k as f64));
                if dot(cand, cand) < dot(b, b) - 1e-12 * dot(b, b).max(1.) {
                    b = cand;
                    ub = [ub[0] - k * ua[0], ub[1] - k * ua[1]];
                    changed = true;
                }
            }
        }
        let lb2 = dot(b, b);
        if lb2 > 1e-18 {
            let k = (dot(a, b) / lb2).round() as i64;
            if k != 0 {
                let cand = sub(a, scale(b, k as f64));
                if dot(cand, cand) < dot(a, a) - 1e-12 * dot(a, a).max(1.) {
                    a = cand;
                    ua = [ua[0] - k * ub[0], ua[1] - k * ub[1]];
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    if dot(b, b) < dot(a, a) - 1e-12 {
        // Swap (a, b) and negate the new `a` to keep det = +1 and `c` unchanged.
        std::mem::swap(&mut a, &mut b);
        std::mem::swap(&mut ua, &mut ub);
        a = scale(a, -1.);
        ua = [-ua[0], -ua[1]];
    }
    let det2 = ua[0] * ub[1] - ua[1] * ub[0];
    if det2 < 0 {
        a = scale(a, -1.);
        ua = [-ua[0], -ua[1]];
    }
    let u = [
        [
            i32::try_from(ua[0]).unwrap_or(1),
            i32::try_from(ua[1]).unwrap_or(0),
            0,
        ],
        [
            i32::try_from(ub[0]).unwrap_or(0),
            i32::try_from(ub[1]).unwrap_or(1),
            0,
        ],
        [0, 0, 1],
    ];
    if ua.iter().chain(&ub).any(|x| i32::try_from(*x).is_err()) {
        return (cell, identity);
    }
    ([a, b, cell[2]], u)
}

/// The lattice system of `cell` from its metric symmetry, ignoring atoms:
/// `"Cubic"`, `"Hexagonal"`, `"Tetragonal"`, `"Trigonal"` (rhombohedral),
/// `"Orthorhombic"`, `"Monoclinic"` or `"Triclinic"`. Primitive cells of
/// centered lattices are recognized, so an fcc primitive cell is cubic.
/// Lengths within `tol_len` ångström and angles within `tol_ang_deg`
/// degrees count as equal.
pub fn detect_crystal_system(cell: [[f64; 3]; 3], tol_len: f64, tol_ang_deg: f64) -> &'static str {
    let (reduced, _) = reduce_cell_minkowski(cell);
    let volume = det3(reduced);
    if !volume.is_finite() || volume.abs() < 1e-9 {
        return "Triclinic";
    }
    // Lattice vectors with coefficients in {-1, 0, 1}. For a reduced basis
    // they include the image of every basis vector under each lattice
    // symmetry operation.
    let mut candidates: Vec<([i64; 3], V3)> = Vec::new();
    for i in -1..=1_i64 {
        for j in -1..=1_i64 {
            for k in -1..=1_i64 {
                if (i, j, k) != (0, 0, 0) {
                    let v = cartesian(reduced, [i as f64, j as f64, k as f64]);
                    candidates.push(([i, j, k], v));
                }
            }
        }
    }
    let angle = |a: V3, b: V3| {
        (dot(a, b) / (norm(a) * norm(b)))
            .clamp(-1., 1.)
            .acos()
            .to_degrees()
    };
    let basis = reduced;
    let images: Vec<Vec<&([i64; 3], V3)>> = basis
        .iter()
        .map(|b| {
            candidates
                .iter()
                .filter(|(_, v)| (norm(*v) - norm(*b)).abs() <= tol_len)
                .collect()
        })
        .collect();
    let (Some(first), Some(second), Some(third)) = (images.first(), images.get(1), images.get(2))
    else {
        return "Triclinic";
    };
    let [a, b, c] = basis;
    let (alpha, beta, gamma) = (angle(b, c), angle(a, c), angle(a, b));
    let mut operations = 0;
    for (ma, va) in first {
        for (mb, vb) in second {
            if (angle(*va, *vb) - gamma).abs() > tol_ang_deg {
                continue;
            }
            for (mc, vc) in third {
                if (angle(*va, *vc) - beta).abs() > tol_ang_deg
                    || (angle(*vb, *vc) - alpha).abs() > tol_ang_deg
                {
                    continue;
                }
                let [[p, q, r], [s, t, w], [x, y, z]] = [*ma, *mb, *mc];
                let det = p * (t * z - w * y) - q * (s * z - w * x) + r * (s * y - t * x);
                if det.abs() == 1 {
                    operations += 1;
                }
            }
        }
    }
    match operations {
        48.. => "Cubic",
        24.. => "Hexagonal",
        16.. => "Tetragonal",
        12.. => "Trigonal",
        8.. => "Orthorhombic",
        4.. => "Monoclinic",
        _ => "Triclinic",
    }
}

// ---------------------------------------------------------------------------
// Interfaces
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceAtom {
    pub element: String,
    pub xyz: [f64; 3],
    /// From the top slab rather than the bottom one.
    pub from_top: bool,
    /// Index of the originating atom in `top_atoms` (when `from_top`) or `bottom_atoms`.
    pub source_index: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceMatchPreview {
    pub strain_percent: f64,
    pub bottom_repeat: [u8; 2],
    pub top_repeat: [u8; 2],
    pub atom_count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InterfaceSlab {
    pub cell: [[f64; 3]; 3],
    pub atoms: Vec<InterfaceAtom>,
    /// The largest principal stretch of the top slab, in percent.
    pub strain_percent: f64,
    /// Effective repeats / multiplicity of the bottom slab along **a** and **b**.
    pub bottom_repeat: [u8; 2],
    /// Effective repeats / multiplicity of the top slab along **a** and **b**.
    pub top_repeat: [u8; 2],
}

/// The largest supercell an interface may have.
const MAX_INTERFACE_ATOMS: usize = reshiki_qcdata::MAX_FRAME_ATOMS;

/// A 2D frame in a slab's surface plane.
struct Plane {
    a: V3,
    b: V3,
    normal: V3,
}

impl Plane {
    fn new(cell: M3) -> Option<Self> {
        let [a, b, c] = cell;
        let n = cross(a, b);
        let length = norm(n);
        if !length.is_finite() || length < 1e-9 || !finite(c) {
            return None;
        }
        let mut normal = scale(n, 1. / length);
        if dot(normal, c) < 0. {
            normal = scale(normal, -1.);
        }
        Some(Self { a, b, normal })
    }
    /// In-plane coordinates `(u, v)` with lateral position `u a + v b`.
    fn in_plane(&self, p: V3) -> (f64, f64) {
        let lateral = sub(p, scale(self.normal, dot(p, self.normal)));
        let area = dot(cross(self.a, self.b), self.normal);
        (
            dot(cross(lateral, self.b), self.normal) / area,
            dot(cross(self.a, lateral), self.normal) / area,
        )
    }
    /// `a` and `b` transformed by a 2×2 integer supercell matrix `m`, in an orthonormal 2D frame along `a'`.
    fn supercell_vectors(&self, m: [[i32; 2]; 2]) -> (V3, V3) {
        let a = add(
            scale(self.a, f64::from(m[0][0])),
            scale(self.b, f64::from(m[0][1])),
        );
        let b = add(
            scale(self.a, f64::from(m[1][0])),
            scale(self.b, f64::from(m[1][1])),
        );
        (a, b)
    }
    fn supercell_metric(&self, m: [[i32; 2]; 2]) -> Option<[[f64; 2]; 2]> {
        let (a, b) = self.supercell_vectors(m);
        let la = norm(a);
        let lb = norm(b);
        if la < 1e-9 || lb < 1e-9 {
            return None;
        }
        let x = scale(a, 1. / la);
        let y = cross(self.normal, x);
        let by = dot(b, y);
        if by.abs() < 1e-9 {
            return None;
        }
        Some([[la, 0.], [dot(b, x), by]])
    }
}

#[derive(Clone, Copy)]
struct SupercellCand {
    mat: [[i32; 2]; 2],
    det: usize,
    is_diagonal: bool,
    display_repeat: [u8; 2],
    metric: [[f64; 2]; 2],
}

fn generate_2d_supercells(plane: &Plane, max_repeat: u8) -> Vec<SupercellCand> {
    let lim = i32::from(max_repeat);
    let max_det = (lim * lim) as usize;
    let mut cands = Vec::new();
    // 1. Diagonal supercells first (cleanest representation when strain ties).
    for ma in 1..=lim {
        for mb in 1..=lim {
            let mat = [[ma, 0], [0, mb]];
            if let Some(metric) = plane.supercell_metric(mat) {
                cands.push(SupercellCand {
                    mat,
                    det: (ma * mb) as usize,
                    is_diagonal: true,
                    display_repeat: [ma as u8, mb as u8],
                    metric,
                });
            }
        }
    }
    // 2. General Zur-McGill 2x2 integer supercells (handles hexagonal/rectangular matching).
    let off = (lim - 1).max(1);
    for m00 in 1..=lim {
        for m01 in -off..=off {
            for m10 in -off..=lim {
                for m11 in 1..=lim {
                    if m01 == 0 && m10 == 0 {
                        continue;
                    }
                    let det = m00 * m11 - m01 * m10;
                    if det <= 0 || det as usize > max_det {
                        continue;
                    }
                    let mat = [[m00, m01], [m10, m11]];
                    let Some(metric) = plane.supercell_metric(mat) else {
                        continue;
                    };
                    // Reject severely skewed supercells (keep inter-vector angle within [45°, 135°]).
                    let lb = (metric[1][0].powi(2) + metric[1][1].powi(2)).sqrt();
                    let cos_g = (metric[1][0] / lb).abs();
                    if cos_g > 0.72 {
                        continue;
                    }
                    let d_u8 = (det as usize).min(255) as u8;
                    cands.push(SupercellCand {
                        mat,
                        det: det as usize,
                        is_diagonal: false,
                        display_repeat: [d_u8, 1],
                        metric,
                    });
                }
            }
        }
    }
    cands
}

/// Enumerate the exact `det(m)` integer lattice shifts `(i, j)` whose fractional
/// supercell coordinates lie in `[0, 1) × [0, 1)`.
fn supercell_lattice_shifts(m: [[i32; 2]; 2]) -> Vec<(i32, i32)> {
    let [[m00, m01], [m10, m11]] = m;
    let det = m00 * m11 - m01 * m10;
    if det <= 0 {
        return Vec::new();
    }
    let corners = [(0, 0), (m00, m01), (m10, m11), (m00 + m10, m01 + m11)];
    let i_min = corners.iter().map(|c| c.0).min().unwrap_or(0) - 1;
    let i_max = corners.iter().map(|c| c.0).max().unwrap_or(0) + 1;
    let j_min = corners.iter().map(|c| c.1).min().unwrap_or(0) - 1;
    let j_max = corners.iter().map(|c| c.1).max().unwrap_or(0) + 1;
    let mut shifts = Vec::with_capacity(det as usize);
    for i in i_min..=i_max {
        for j in j_min..=j_max {
            // (u, v) = (i, j) · m⁻¹ = ((i*m11 - j*m10)/det, (-i*m01 + j*m00)/det)
            let num_u = i * m11 - j * m10;
            let num_v = -i * m01 + j * m00;
            if num_u >= 0 && num_u < det && num_v >= 0 && num_v < det {
                shifts.push((i, j));
            }
        }
    }
    shifts
}

fn find_best_interface_match(
    lower: &Plane,
    bottom_atom_count: usize,
    upper: &Plane,
    top_atom_count: usize,
    max_repeat: u8,
    max_strain_pct: f64,
) -> Option<(f64, usize, SupercellCand, SupercellCand)> {
    let bottom_cands = generate_2d_supercells(lower, max_repeat);
    let top_cands = generate_2d_supercells(upper, max_repeat);
    let search = |diagonal_only: bool| -> Option<(f64, usize, SupercellCand, SupercellCand)> {
        let mut best: Option<(f64, usize, SupercellCand, SupercellCand)> = None;
        for bc in bottom_cands
            .iter()
            .filter(|c| !diagonal_only || c.is_diagonal)
        {
            for tc in top_cands.iter().filter(|c| !diagonal_only || c.is_diagonal) {
                let count = bc.det * bottom_atom_count + tc.det * top_atom_count;
                if count > MAX_INTERFACE_ATOMS {
                    continue;
                }
                let strain = stretch(tc.metric, bc.metric) * 100.;
                if strain > max_strain_pct {
                    continue;
                }
                let better = best
                    .is_none_or(|(s, n, ..)| strain < s - 1e-9 || (strain < s + 1e-9 && count < n));
                if better {
                    best = Some((strain, count, *bc, *tc));
                }
            }
        }
        best
    };
    // Prefer symmetry-preserving diagonal supercells when a match exists within max_strain_pct;
    // fall back to general 2×2 Zur-McGill supercells for mismatched lattice symmetries (e.g. hex/rect).
    search(true).or_else(|| search(false))
}

/// Preview whether two slabs admit a low-strain interface match (and the best strain %)
/// without building the full atomic coordinates.
pub fn preview_interface_match(
    bottom_cell: [[f64; 3]; 3],
    bottom_atom_count: usize,
    top_cell: [[f64; 3]; 3],
    top_atom_count: usize,
    max_repeat: u8,
    max_strain_pct: f64,
) -> Option<InterfaceMatchPreview> {
    if bottom_atom_count == 0 || top_atom_count == 0 || max_repeat == 0 {
        return None;
    }
    let lower = Plane::new(bottom_cell)?;
    let upper = Plane::new(top_cell)?;
    let (strain_percent, atom_count, bc, tc) = find_best_interface_match(
        &lower,
        bottom_atom_count,
        &upper,
        top_atom_count,
        max_repeat,
        max_strain_pct,
    )?;
    Some(InterfaceMatchPreview {
        strain_percent,
        bottom_repeat: bc.display_repeat,
        top_repeat: tc.display_repeat,
        atom_count,
    })
}

/// The largest principal stretch, minus one, that maps 2D basis `from`
/// (rows) onto `to`.
fn stretch(from: [[f64; 2]; 2], to: [[f64; 2]; 2]) -> f64 {
    // Row vectors: to = from · F, so F = from⁻¹ · to.
    let [[a, b], [c, d]] = from;
    let det = a * d - b * c;
    if det.abs() < 1e-12 {
        return f64::INFINITY;
    }
    let inverse = [[d / det, -b / det], [-c / det, a / det]];
    let f = |i: usize, j: usize| -> f64 {
        let (r, t) = (inverse.get(i).copied().unwrap_or([0.; 2]), to);
        r[0] * t[0].get(j).copied().unwrap_or(0.) + r[1] * t[1].get(j).copied().unwrap_or(0.)
    };
    let [[f00, f01], [f10, f11]] = [[f(0, 0), f(0, 1)], [f(1, 0), f(1, 1)]];
    // Eigenvalues of Fᵀ F give squared principal stretches.
    let (p, q, r) = (
        f00 * f00 + f10 * f10,
        f00 * f01 + f10 * f11,
        f01 * f01 + f11 * f11,
    );
    let mean = (p + r) / 2.;
    let spread = (((p - r) / 2.).powi(2) + q * q).sqrt();
    let (big, small) = ((mean + spread).sqrt(), (mean - spread).max(0.).sqrt());
    (big - 1.).abs().max((small - 1.).abs())
}

/// Stack `top` on `bottom`, both slabs with their surface in the **ab**
/// plane. Searches general 2×2 in-plane Zur–McGill supercell matrices up to
/// `max_repeat` for the match with the least strain at most `max_strain_pct`
/// percent that fits a calculation frame, strains the top slab onto the bottom
/// lattice, places it `interface_gap_ang` above the bottom slab's highest
/// atom and adds `vacuum_ang` along the new **c**.
#[allow(clippy::too_many_arguments)]
pub fn build_interface_slab(
    bottom_cell: [[f64; 3]; 3],
    bottom_atoms: &[(&str, [f64; 3])],
    top_cell: [[f64; 3]; 3],
    top_atoms: &[(&str, [f64; 3])],
    interface_gap_ang: f64,
    vacuum_ang: f64,
    max_repeat: u8,
    max_strain_pct: f64,
) -> Result<InterfaceSlab, String> {
    if bottom_atoms.is_empty() || top_atoms.is_empty() {
        return Err("Both slabs need atoms".into());
    }
    if max_repeat == 0 {
        return Err("The largest repeat must be at least 1".into());
    }
    if !(interface_gap_ang.is_finite() && interface_gap_ang >= 0.)
        || !(vacuum_ang.is_finite() && vacuum_ang >= 0.)
        || !(max_strain_pct.is_finite() && max_strain_pct >= 0.)
    {
        return Err("Gap, vacuum and strain must be finite and not negative".into());
    }
    if !bottom_atoms
        .iter()
        .chain(top_atoms)
        .all(|(_, p)| finite(*p))
    {
        return Err("Atom positions must be finite".into());
    }
    let (Some(lower), Some(upper)) = (Plane::new(bottom_cell), Plane::new(top_cell)) else {
        return Err("A slab cell has parallel or zero in-plane vectors".into());
    };

    let Some((strain_percent, count, bc, tc)) = find_best_interface_match(
        &lower,
        bottom_atoms.len(),
        &upper,
        top_atoms.len(),
        max_repeat,
        max_strain_pct,
    ) else {
        return Err(format!(
            "No supercell up to {max_repeat}×{max_repeat} matches within {max_strain_pct}% strain and {MAX_INTERFACE_ATOMS} atoms"
        ));
    };
    let (a, b) = lower.supercell_vectors(bc.mat);
    let normal = lower.normal;

    let mut atoms = Vec::with_capacity(count);
    for (i, j) in supercell_lattice_shifts(bc.mat) {
        let shift = add(scale(lower.a, f64::from(i)), scale(lower.b, f64::from(j)));
        for (source_index, (element, p)) in bottom_atoms.iter().enumerate() {
            atoms.push(InterfaceAtom {
                element: (*element).into(),
                xyz: add(*p, shift),
                from_top: false,
                source_index,
            });
        }
    }
    let bottom_high = atoms
        .iter()
        .map(|atom| dot(atom.xyz, normal))
        .fold(f64::NEG_INFINITY, f64::max);
    let top_low = top_atoms
        .iter()
        .map(|(_, p)| dot(*p, upper.normal))
        .fold(f64::INFINITY, f64::min);
    let [[t00, t01], [t10, t11]] = tc.mat;
    let t_det = f64::from(t00 * t11 - t01 * t10);
    // Map each top supercell lattice point through M_top⁻¹ into fractional (u, v) of the interface cell.
    for (i, j) in supercell_lattice_shifts(tc.mat) {
        for (source_index, (element, p)) in top_atoms.iter().enumerate() {
            let (u0, v0) = upper.in_plane(*p);
            let pu = u0 + f64::from(i);
            let pv = v0 + f64::from(j);
            let u = (pu * f64::from(t11) - pv * f64::from(t10)) / t_det;
            let v = (-pu * f64::from(t01) + pv * f64::from(t00)) / t_det;
            let height = dot(*p, upper.normal) - top_low + bottom_high + interface_gap_ang;
            atoms.push(InterfaceAtom {
                element: (*element).into(),
                xyz: add(add(scale(a, u), scale(b, v)), scale(normal, height)),
                from_top: true,
                source_index,
            });
        }
    }
    let heights = atoms.iter().map(|atom| dot(atom.xyz, normal));
    let low = heights.clone().fold(f64::INFINITY, f64::min);
    let high = heights.fold(f64::NEG_INFINITY, f64::max);
    // Center the slab with half the vacuum on each side.
    let lift = vacuum_ang / 2. - low;
    for atom in &mut atoms {
        atom.xyz = add(atom.xyz, scale(normal, lift));
    }
    let c = scale(normal, (high - low + vacuum_ang).max(1.));
    Ok(InterfaceSlab {
        cell: [a, b, c],
        atoms,
        strain_percent,
        bottom_repeat: bc.display_repeat,
        top_repeat: tc.display_repeat,
    })
}

#[cfg(test)]
mod tests;
