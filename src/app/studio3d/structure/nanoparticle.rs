//! Centered, nonperiodic nanoparticle sites in Å, before assigning atoms or bonds.

use super::{MAX_STUDIO_ATOMS, add3, dot3, len3, scale3};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NanoparticleShape {
    Fcc,
    Bcc,
    Hcp,
    Cuboctahedron,
    TruncatedOctahedron,
    Icosahedron,
    TruncatedIcosahedron,
}

#[derive(Debug)]
pub(in super::super) struct NanoparticleGeometry {
    pub positions: Vec<[f64; 3]>,
    /// Largest distance from the origin to an atom center, in Å.
    pub radius: f64,
}

impl NanoparticleShape {
    /// Filled cuboctahedra and Mackay icosahedra have 10n² + 2 atoms on shell n.
    /// For a regular truncated octahedron n counts intervals per edge.
    fn shell_atoms(self, n: usize) -> usize {
        if self == Self::TruncatedOctahedron {
            16 * n * n * n + 15 * n * n + 6 * n + 1
        } else {
            (10 * n * n * n + 15 * n * n + 11 * n + 3) / 3
        }
    }

    pub(in super::super) fn max_shells(self) -> Option<usize> {
        match self {
            Self::Cuboctahedron | Self::TruncatedOctahedron | Self::Icosahedron => Some(
                (1..)
                    .take_while(|&n| self.shell_atoms(n) <= MAX_STUDIO_ATOMS)
                    .count(),
            ),
            _ => None,
        }
    }

    /// `spacing` is the minimum neighbor distance in Å. In a Mackay cluster it
    /// is the center-to-vertex step, so surface edges have steps ~1.05146 times
    /// longer. On the hollow 60-site cage it is the edge length.
    /// Only lattice spheres use `radius`. Only filled polyhedra use `shells`.
    pub(in super::super) fn generate(
        self,
        spacing: f64,
        radius: f64,
        shells: usize,
    ) -> Result<NanoparticleGeometry, String> {
        if !(0.4..=12.).contains(&spacing) {
            return Err("Neighbor spacing must be 0.4–12 Å.".into());
        }
        let limit = || format!("Particle exceeds the {MAX_STUDIO_ATOMS}-atom limit.");
        let mut positions = Vec::new();
        if let Some(max) = self.max_shells() {
            if !(1..=max).contains(&shells) {
                let unit = if self == Self::TruncatedOctahedron {
                    "edge steps"
                } else {
                    "shells"
                };
                return Err(format!(
                    "Choose 1–{max} {unit} for the {MAX_STUDIO_ATOMS}-atom limit."
                ));
            }
            positions.reserve_exact(self.shell_atoms(shells));
        }
        match self {
            Self::Fcc | Self::Bcc | Self::Hcp => {
                if !radius.is_finite() || radius < spacing {
                    return Err("Radius must be at least the neighbor spacing.".into());
                }
                let r = radius / spacing;
                // In spacing units each lattice cell has volume per atom < 1,
                // and diameter < 3. All cells intersecting the inner sphere
                // of radius r-3 fit in the cut. Bound the loop before casting.
                if r > 3. + (3. * MAX_STUDIO_ATOMS as f64 / (4. * PI)).cbrt() {
                    return Err(limit());
                }
                let root3 = 3_f64.sqrt();
                // Compare integer squared norms so a boundary shell enters
                // as a whole, including after converting the input to Å.
                let r2 = r * r * (1. + 8. * f64::EPSILON);
                let sites = cube((root3 * r).ceil() as i32).filter(|&[i, j, k]| {
                    let q = i * i + j * j + k * k;
                    if self == Self::Fcc {
                        q % 2 == 0 && f64::from(q) <= 2. * r2
                    } else if self == Self::Bcc {
                        (i - j) % 2 == 0 && (j - k) % 2 == 0 && f64::from(q) <= 3. * r2
                    } else {
                        // ABAB stacking. Both adjacent B layers shift by
                        // (a1+a2)/3, with layer height sqrt(2/3).
                        let b = k.rem_euclid(2);
                        let norm3 = 3 * (i * i + i * j + j * j + b * (i + j)) + b + 2 * k * k;
                        f64::from(norm3) <= 3. * r2
                    }
                });
                let count = sites.clone().take(MAX_STUDIO_ATOMS + 1).count();
                if count > MAX_STUDIO_ATOMS {
                    return Err(limit());
                }
                positions.reserve_exact(count);
                positions.extend(sites.map(|site| {
                    let [i, j, k] = site.map(f64::from);
                    if self == Self::Hcp {
                        let b = k.rem_euclid(2.);
                        scale3(
                            [
                                i + (j + b) / 2.,
                                (3. * j + b) / (2. * root3),
                                k * (2. / 3_f64).sqrt(),
                            ],
                            spacing,
                        )
                    } else {
                        let unit = if self == Self::Fcc {
                            FRAC_1_SQRT_2
                        } else {
                            1. / root3
                        };
                        scale3([i, j, k], spacing * unit)
                    }
                }));
            }
            Self::Cuboctahedron | Self::TruncatedOctahedron => {
                // FCC in half-cell units clipped by {100} and {111} planes.
                // The vertices are permutations of (n,n,0) or (2n,n,0).
                // The latter cut has an interstitial center for odd n.
                let n = shells as i32;
                let extent = if self == Self::Cuboctahedron {
                    n
                } else {
                    2 * n
                };
                let plane = extent + n;
                for site in cube(extent) {
                    let sum: i32 = site.map(i32::abs).into_iter().sum();
                    if sum <= plane && (plane - sum) % 2 == 0 {
                        positions.push(scale3(site.map(f64::from), spacing * FRAC_1_SQRT_2));
                    }
                }
            }
            Self::Icosahedron | Self::TruncatedIcosahedron => {
                // A regular icosahedron of edge 2. Distinct vertices are
                // adjacent exactly when their dot product is positive.
                let p = (1. + 5_f64.sqrt()) / 2.;
                let vertices = [
                    [0., 1., p],
                    [0., 1., -p],
                    [0., -1., p],
                    [0., -1., -p],
                    [1., p, 0.],
                    [1., -p, 0.],
                    [-1., p, 0.],
                    [-1., -p, 0.],
                    [p, 0., 1.],
                    [p, 0., -1.],
                    [-p, 0., 1.],
                    [-p, 0., -1.],
                ];
                let cage = self == Self::TruncatedIcosahedron;
                if cage {
                    if 60 > MAX_STUDIO_ATOMS {
                        return Err(limit());
                    }
                    positions.reserve_exact(60);
                } else {
                    positions.push([0.; 3]);
                }
                let unit = if cage {
                    spacing / 2.
                } else {
                    spacing / (1. + p * p).sqrt()
                };
                let vertices = vertices.map(|v| scale3(v, unit));
                // Partition the 20 tetrahedra into rays, open edge sectors and
                // face interiors. Every seam belongs to exactly one loop.
                let n = if cage { 0 } else { shells };
                for (i, &a) in vertices.iter().enumerate() {
                    for h in 1..=n {
                        positions.push(scale3(a, h as f64));
                    }
                    for (j, &b) in vertices.iter().enumerate().skip(i + 1) {
                        if dot3(a, b) < 0. {
                            continue;
                        }
                        if cage {
                            // Trisect each edge, keeping just the two new vertices.
                            positions.push(add3(scale3(a, 2.), b));
                            positions.push(add3(a, scale3(b, 2.)));
                            continue;
                        }
                        for h in 1..n {
                            for k in 1..=n - h {
                                positions.push(add3(scale3(a, h as f64), scale3(b, k as f64)));
                            }
                        }
                        for &c in vertices.iter().skip(j + 1) {
                            if dot3(a, c) < 0. || dot3(b, c) < 0. {
                                continue;
                            }
                            for h in 1..n {
                                for k in 1..n - h {
                                    let ab = add3(scale3(a, h as f64), scale3(b, k as f64));
                                    for l in 1..=n - h - k {
                                        positions.push(add3(ab, scale3(c, l as f64)));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let radius = positions.iter().map(|&p| len3(p)).fold(0., f64::max);
        Ok(NanoparticleGeometry { positions, radius })
    }
}

fn cube(bound: i32) -> impl Iterator<Item = [i32; 3]> + Clone {
    (-bound..=bound).flat_map(move |i| {
        (-bound..=bound).flat_map(move |j| (-bound..=bound).map(move |k| [i, j, k]))
    })
}

#[cfg(test)]
mod tests {
    use super::super::sub3;
    use super::{NanoparticleShape::*, *};
    use std::collections::HashSet;

    const D: f64 = 2.775;
    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-8
    }

    fn checked(
        shape: NanoparticleShape,
        r: f64,
        shells: usize,
        expected: usize,
    ) -> NanoparticleGeometry {
        let particle = shape.generate(D, r * D, shells).unwrap();
        let points = &particle.positions;
        assert_eq!(points.len(), expected, "{shape:?} r={r} n={shells}");
        let key = |p: [f64; 3]| p.map(|v| (v * 1e7).round() as i64);
        let sites: HashSet<_> = points.iter().copied().map(key).collect();
        assert_eq!(sites.len(), expected);
        let center = scale3(
            points.iter().copied().fold([0.; 3], add3),
            1. / expected as f64,
        );
        assert!(near(len3(center), 0.), "{shape:?} {center:?}");
        for &p in points {
            assert!(p.into_iter().all(f64::is_finite));
            if shape == Hcp {
                // The atom-centered AB stack has threefold symmetry and a
                // basal mirror, not point inversion around the central atom.
                let [x, y, z] = p;
                let t = 3_f64.sqrt();
                assert!(sites.contains(&key([x, y, -z])));
                assert!(sites.contains(&key([(-x - t * y) / 2., (t * x - y) / 2., z])));
            } else {
                assert!(sites.contains(&key(scale3(p, -1.))));
            }
            if expected < 1000 {
                let nearest = points
                    .iter()
                    .filter(|&&q| q != p)
                    .map(|&q| len3(sub3(p, q)))
                    .fold(f64::INFINITY, f64::min);
                assert!(near(nearest, D), "{shape:?} {p:?}: {nearest}");
            }
        }
        particle
    }

    #[test]
    fn spherical_cuts_include_whole_shells_in_the_right_stacking_order() {
        for (shape, first, second, second_count, two) in [
            (Fcc, 13, 2_f64.sqrt(), 19, 55),
            (Bcc, 9, 2. / 3_f64.sqrt(), 15, 59),
            (Hcp, 13, 2_f64.sqrt(), 19, 57),
        ] {
            for (r, n) in [
                (1., first),
                (second - 1e-6, first),
                (second, second_count),
                (2., two),
            ] {
                let p = checked(shape, r, 0, n);
                assert!(p.positions.contains(&[0.; 3]));
                assert!(p.radius <= r * D + 1e-8);
            }
        }
        let height = (2. / 3_f64).sqrt();
        let hcp = checked(Hcp, 2. * height, 0, 21);
        for sign in [-1., 1.] {
            let offset = scale3([0.5, 1. / (2. * 3_f64.sqrt()), sign * height], D);
            assert!(
                hcp.positions
                    .iter()
                    .any(|&p| near(len3(sub3(p, offset)), 0.))
            );
            assert!(
                !hcp.positions
                    .iter()
                    .any(|&p| near(len3(add3(p, offset)), 0.))
            );
            assert!(
                hcp.positions
                    .iter()
                    .any(|&p| near(len3(sub3(p, [0., 0., sign * 2. * height * D])), 0.))
            );
        }
    }

    #[test]
    fn complete_fcc_polyhedra_alternate_truncated_centers() {
        for (n, cubo, truncated) in [(1, 13, 38), (2, 55, 201), (3, 147, 586), (4, 309, 1289)] {
            let p = checked(Cuboctahedron, 0., n, cubo);
            assert!(p.positions.contains(&[0.; 3]));
            assert!(near(p.radius, D * n as f64));
            assert_eq!(
                p.positions
                    .iter()
                    .filter(|&&v| near(len3(v), p.radius))
                    .count(),
                12
            );
            let p = checked(TruncatedOctahedron, 0., n, truncated);
            assert_eq!(p.positions.contains(&[0.; 3]), n % 2 == 0);
            assert!(near(p.radius, D * n as f64 * 2.5_f64.sqrt()));
            assert_eq!(
                p.positions
                    .iter()
                    .filter(|&&v| near(len3(v), p.radius))
                    .count(),
                24
            );
        }
    }

    #[test]
    fn mackay_has_twelve_radial_spokes_and_five_longer_edges_at_each_corner() {
        let edge = 4. * D / (10. + 2. * 5_f64.sqrt()).sqrt();
        for (n, count) in [(1, 13), (2, 55), (3, 147), (4, 309)] {
            let p = checked(Icosahedron, 0., n, count);
            assert!(p.positions.contains(&[0.; 3]));
            assert!(near(p.radius, D * n as f64));
            let corners = p
                .positions
                .iter()
                .copied()
                .filter(|&v| near(len3(v), p.radius));
            assert_eq!(corners.clone().count(), 12);
            for a in corners {
                let neighbors = |d| {
                    p.positions
                        .iter()
                        .filter(|&&b| near(len3(sub3(a, b)), d))
                        .count()
                };
                assert_eq!(neighbors(D), 1);
                assert_eq!(neighbors(edge), 5);
            }
        }
    }

    #[test]
    fn truncated_icosahedron_is_a_hollow_three_connected_cage() {
        let p = checked(TruncatedIcosahedron, 0., 0, 60);
        let radius = D * (58. + 18. * 5_f64.sqrt()).sqrt() / 4.;
        for &a in &p.positions {
            assert!(near(len3(a), radius));
            assert_eq!(
                p.positions
                    .iter()
                    .filter(|&&b| near(len3(sub3(a, b)), D))
                    .count(),
                3
            );
        }
    }

    #[test]
    fn reject_bad_dimensions_and_stop_at_the_last_complete_shell() {
        for spacing in [f64::NAN, f64::INFINITY, -1., 0., 0.399, 12.01] {
            assert!(TruncatedIcosahedron.generate(spacing, 0., 0).is_err());
        }
        for (shape, max, count) in [
            (Cuboctahedron, 13, 8217),
            (Icosahedron, 13, 8217),
            (TruncatedOctahedron, 8, 9201),
        ] {
            assert_eq!(shape.max_shells(), Some(max));
            checked(shape, 0., max, count);
            for n in [0, max + 1, usize::MAX] {
                assert!(shape.generate(D, 0., n).is_err());
            }
        }
        // Six times the squared distance to the last fitting and first oversized shell.
        for (shape, last, next, count) in [
            (Fcc, 840., 846., 9909),
            (Bcc, 902., 904., 9985),
            (Hcp, 846., 850., 9987),
        ] {
            checked(shape, (last / 6_f64).sqrt(), 0, count);
            for radius in [
                f64::NAN,
                f64::INFINITY,
                f64::MAX,
                -1.,
                0.,
                D - 0.001,
                D * (next / 6_f64).sqrt(),
            ] {
                assert!(shape.generate(D, radius, 0).is_err());
            }
        }
    }
}
