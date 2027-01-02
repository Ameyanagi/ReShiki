//! Lower convex envelope for three-component crystal searches.
use super::dot;
use std::collections::{BTreeMap, BTreeSet};

const ENERGY_TOLERANCE: f64 = 1e-10; // eV per atom
const SCALE: f64 = 1e12; // integer units per eV
const HEIGHT_TOLERANCE: i128 = (ENERGY_TOLERANCE * SCALE) as i128;

/// Samples correspond to the input order. Tie lines join input indices.
pub struct TernaryHull {
    pub samples: Vec<TernarySample>,
    pub ties: Vec<[usize; 2]>,
}

pub struct TernarySample {
    reference: f64,
    floor: f64,
    /// Lower-hull vertex indices and atom fractions at this composition.
    pub mixture: Vec<(usize, f64)>,
}

impl TernarySample {
    /// Formation energy and energy above the sampled hull, both in eV/atom.
    pub fn distances(&self, energy: f64) -> (f64, f64) {
        let formation = energy - self.reference;
        let above = formation - self.floor;
        (formation, if above > ENERGY_TOLERANCE { above } else { 0. })
    }
}

// Homogeneous coordinates [n_A, n_B, n_C, cell formation energy] let us
// classify visibility and triangle containment by exact determinant signs.
// Only the topology uses rounded energies. Mixtures use the original values.
type Counts = [i128; 3];

fn product(a: Counts, b: Counts) -> i128 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Counts, b: Counts) -> Counts {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

struct Point {
    counts: Counts,
    atoms: i128,
    reference: f64,
    formation: f64,
    height: i128,
}

struct Face {
    vertices: [usize; 3],
    normals: [Counts; 3],
    area: i128,
    plane: [i128; 3],
}

impl Face {
    #[allow(clippy::indexing_slicing)] // Vertices are indices into the original points.
    fn new(vertices: [usize; 3], points: &[Point]) -> Option<Self> {
        let [a, b, c] = vertices.map(|i| points[i].counts);
        let normals = [cross(b, c), cross(c, a), cross(a, b)];
        let area = product(a, normals[0]);
        // A point on a binary edge produces a zero-area triangle.
        if area <= 0 {
            return None;
        }
        let heights = vertices.map(|i| points[i].height);
        let plane = std::array::from_fn(|k| product(heights, normals.map(|n| n[k])));
        Some(Self {
            vertices,
            normals,
            area,
            plane,
        })
    }

    fn residual(&self, p: &Point) -> i128 {
        product(self.plane, p.counts) - p.height * self.area
    }
}

impl TernaryHull {
    /// Build from atom counts (1–256 atoms per cell) and eV per atom.
    /// Returns None for missing elements or values outside the supported range.
    #[allow(clippy::indexing_slicing)] // All vertices refer to the unchanged input order.
    pub fn build(input: Vec<([usize; 3], f64)>) -> Option<Self> {
        let mut order = Vec::with_capacity(input.len());
        for (i, &(counts, energy)) in input.iter().enumerate() {
            let atoms = counts.map(|n| n as i128).into_iter().sum::<i128>();
            if !(1..=256).contains(&atoms) || !energy.is_finite() {
                return None;
            }
            order.push((counts.map(|n| n as i128), atoms, i));
        }
        // Compare atomic fractions by cross multiplication, retaining the
        // lowest energy (first on ties) for each composition and its supercells.
        order.sort_by(|&(x, n, i), &(y, m, j)| {
            x.map(|v| v * m)
                .cmp(&y.map(|v| v * n))
                .then(input[i].1.total_cmp(&input[j].1))
        });
        order.dedup_by(|a, b| a.0.map(|v| v * b.1) == b.0.map(|v| v * a.1));
        let [a, b, c] = [0, 1, 2].map(|k| order.iter().find(|p| p.0[k] == p.1).map(|p| p.2));
        let corners = [a?, b?, c?];
        let references = corners.map(|i| input[i].1);
        let mut points = Vec::with_capacity(input.len());
        for (counts, energy) in input {
            let divisor = counts.into_iter().fold(0, |mut a, mut b| {
                while b != 0 {
                    (a, b) = (b, a % b);
                }
                a
            });
            let counts = counts.map(|n| (n / divisor) as i128);
            let atoms = counts.iter().sum::<i128>();
            let reference = dot(counts.map(|n| n as f64 / atoms as f64), references);
            let formation = energy - reference;
            let scaled = (formation * atoms as f64 * SCALE).round();
            // The 4x4 determinant sums 24 products with three counts <= 2^8.
            if !scaled.is_finite() || scaled.abs() > (1_i128 << 96) as f64 {
                return None;
            }
            points.push(Point {
                counts,
                atoms,
                reference,
                formation,
                height: scaled as i128,
            });
        }

        let mut faces = vec![Face::new(corners, &points)?];
        for (_, _, i) in order {
            let p = &points[i];
            // A tolerance may skip a whole insertion. Applying one per face
            // can leave holes in the visible patch and make triangles overlap.
            if !faces
                .iter()
                .any(|f| f.residual(p) > HEIGHT_TOLERANCE * p.atoms * f.area)
            {
                continue;
            }
            let mut boundary = BTreeSet::new();
            faces.retain(|f| {
                if f.residual(p) <= 0 {
                    return true;
                }
                let [a, b, c] = f.vertices;
                for (u, v) in [(a, b), (b, c), (c, a)] {
                    if !boundary.remove(&(v, u)) {
                        boundary.insert((u, v));
                    }
                }
                false
            });
            faces.extend(
                boundary
                    .into_iter()
                    .filter_map(|(a, b)| Face::new([a, b, i], &points)),
            );
        }

        #[cfg(test)]
        {
            let area: f64 = faces
                .iter()
                .map(|f| {
                    let [a, b, c] = f.vertices.map(|i| points[i].atoms);
                    f.area as f64 / (a * b * c) as f64
                })
                .sum();
            assert!((area - 1.).abs() < 1e-9, "projected area {area}");
        }
        let mut edges = BTreeMap::<_, &Face>::new();
        for face in &faces {
            let [a, b, c] = face.vertices;
            for (u, v, opposite) in [(a, b, c), (b, c, a), (c, a, b)] {
                let edge = [u.min(v), u.max(v)];
                let p = &points[opposite];
                // Suppress triangulation diagonals within a flat face.
                if let Some(other) = edges.insert(edge, face)
                    && other.residual(p).abs() <= HEIGHT_TOLERANCE * p.atoms * other.area
                {
                    edges.remove(&edge);
                }
            }
        }
        let mut samples = Vec::with_capacity(points.len());
        for point in &points {
            // A supporting plane can extend outside its own triangle. Take
            // the floor and the decomposition from the same containing face.
            let (face, weights) = faces.iter().find_map(|face| {
                let w = face.normals.map(|n| product(n, point.counts));
                w.iter().all(|&v| v >= 0).then_some((face, w))
            })?;
            let mixture: Vec<_> = face
                .vertices
                .into_iter()
                .zip(weights)
                .filter(|&(_, w)| w > 0)
                .map(|(i, w)| {
                    (
                        i,
                        (w * points[i].atoms) as f64 / (face.area * point.atoms) as f64,
                    )
                })
                .collect();
            let floor = mixture.iter().map(|&(i, w)| w * points[i].formation).sum();
            samples.push(TernarySample {
                reference: point.reference,
                floor,
                mixture,
            });
        }
        Some(Self {
            samples,
            ties: edges.into_keys().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Input = ([usize; 3], f64);
    const CORNERS: [Input; 3] = [([1, 0, 0], 0.), ([0, 1, 0], 0.), ([0, 0, 1], 0.)];

    // Independent oracle: try every triangle in the two-dimensional composition
    // plot and minimize the energy over all mixtures containing each query.
    fn check_mixtures(input: &[Input]) {
        let points: Vec<_> = input
            .iter()
            .map(|&(x, _)| {
                let n = x.iter().sum::<usize>() as f64;
                [x[0] as f64 / n, x[1] as f64 / n]
            })
            .collect();
        let hull = TernaryHull::build(input.to_vec()).unwrap();
        for (i, sample) in hull.samples.iter().enumerate() {
            let [x, y] = points[i];
            let mut best = f64::INFINITY;
            for (a, &[ax, ay]) in points.iter().enumerate() {
                for (b, &[bx, by]) in points.iter().enumerate().take(a) {
                    for (c, &[cx, cy]) in points.iter().enumerate().take(b) {
                        let area = (bx - ax) * (cy - ay) - (cx - ax) * (by - ay);
                        if area.abs() < 1e-12 {
                            continue;
                        }
                        let u = ((x - ax) * (cy - ay) - (y - ay) * (cx - ax)) / area;
                        let v = ((y - ay) * (bx - ax) - (x - ax) * (by - ay)) / area;
                        if u >= -1e-12 && v >= -1e-12 && u + v <= 1. + 1e-12 {
                            best = best
                                .min((1. - u - v) * input[a].1 + u * input[b].1 + v * input[c].1);
                        }
                    }
                }
            }
            let (_, above) = sample.distances(input[i].1);
            assert!(
                (input[i].1 - above - best).abs() < 1.1e-10,
                "{i}: {input:?}"
            );
            let mut mix = [0.; 3];
            for &(j, w) in &sample.mixture {
                assert!(w > 0.);
                mix[0] += w * points[j][0];
                mix[1] += w * points[j][1];
                mix[2] += w * input[j].1;
            }
            assert!((mix[0] - x).abs() < 1e-12 && (mix[1] - y).abs() < 1e-12);
            assert!((mix[2] - best).abs() < 1.1e-10, "{i}: {input:?}");
        }
    }

    #[test]
    fn nearly_coplanar_faces_do_not_overlap() {
        let mut input = CORNERS.to_vec();
        input.extend([
            ([1, 3, 4], -0.5),
            ([3, 4, 6], -7. / 13.),
            ([1, 1, 1], -2. / 3. - 5e-11),
            ([4, 2, 5], -6. / 11. - 1.5e-10),
            ([3, 2, 2], -61. / 70.),
            // A per-face tolerance produced a spurious +0.65 eV floor at B.
            ([0, 2, 0], 1.),
        ]);
        for order in [
            [0, 1, 2],
            [1, 2, 0],
            [2, 0, 1],
            [1, 0, 2],
            [2, 1, 0],
            [0, 2, 1],
        ] {
            let mut permuted: Vec<_> = input
                .iter()
                .map(|&(x, e)| (order.map(|i| x[i]), e))
                .collect();
            check_mixtures(&permuted);
            permuted.reverse();
            check_mixtures(&permuted);
        }
    }

    #[test]
    fn noisy_planes_match_all_three_phase_mixtures() {
        let mut seed = 731_u32;
        let mut random = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as usize
        };
        for _ in 0..64 {
            let mut input = CORNERS.to_vec();
            for _ in 0..9 {
                let x = [random() % 7, random() % 7, 1 + random() % 7];
                let n = x.iter().sum::<usize>() as f64;
                let noise = (random() % 9) as f64 - 4.;
                input.push((x, -(x[0] as f64 + 2. * x[1] as f64) / n + noise * 5e-11));
            }
            check_mixtures(&input);
            input.reverse();
            check_mixtures(&input);
        }
    }

    #[test]
    fn rejects_values_outside_determinant_bounds() {
        for invalid in [([0; 3], 0.), ([usize::MAX; 3], 0.), ([1; 3], f64::MAX)] {
            let mut input = CORNERS.to_vec();
            input.push(invalid);
            assert!(TernaryHull::build(input).is_none());
        }
    }
}
