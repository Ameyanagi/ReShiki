//! Solid angle of the union of atom shadows, measured on the unit sphere.
//! Only exposed small-circle arcs contribute to the integral. The pictures
//! sample the result independently and cannot change the reported value.
use super::dot3;
use std::f64::consts::{PI, TAU};

type V3 = [f64; 3];

/// The directions u blocked by one atom satisfy n·u ≥ cos(alpha).
#[derive(Clone, Copy, Debug)]
pub struct Cap {
    n: V3,
    cos: f64,
    sin: f64,
}

impl Cap {
    /// The viewpoint must be outside or on the van der Waals surface.
    pub fn from_sphere(offset: V3, radius: f64) -> Option<Self> {
        let distance = dot3(offset, offset).sqrt();
        if !(radius > 0. && distance >= radius && distance.is_finite()) {
            return None;
        }
        let sin = radius / distance;
        Some(Self {
            n: offset.map(|v| v / distance),
            sin,
            cos: (1. - sin * sin).sqrt(),
        })
    }
}

#[derive(Clone, Debug)]
pub struct Coverage {
    caps: Vec<Cap>,
    pub steradians: f64,
}

impl Coverage {
    pub fn new(mut shadows: Vec<Cap>) -> Self {
        // A nearer or larger atom often hides several others. Remove
        // contained and duplicate caps before tracing the union boundary.
        shadows.sort_unstable_by(|a, b| b.sin.total_cmp(&a.sin));
        let mut caps: Vec<Cap> = Vec::new();
        for cap in shadows {
            if !caps.iter().any(|other| {
                dot3(other.n, cap.n)
                    >= other.cos * cap.cos + other.sin * cap.sin - 4. * f64::EPSILON
            }) {
                caps.push(cap);
            }
        }
        let steradians = area(&caps);
        Self { caps, steradians }
    }

    pub fn fraction(&self) -> f64 {
        self.steradians / (4. * PI)
    }

    /// Full opening angle of a circular cone that covers the same area.
    pub fn equivalent_degrees(&self) -> f64 {
        2. * (1. - 2. * self.fraction()).acos().to_degrees()
    }

    /// Change only the viewing frame, retaining the integrated area.
    pub fn rotated(&self, rotate: impl Fn(V3) -> V3) -> Self {
        let caps = self
            .caps
            .iter()
            .map(|c| Cap {
                n: rotate(c.n),
                ..*c
            })
            .collect();
        Self {
            caps,
            steradians: self.steradians,
        }
    }

    pub fn covered(&self, direction: V3) -> bool {
        self.caps
            .iter()
            .any(|cap| dot3(direction, cap.n) >= cap.cos)
    }

    /// Lambert azimuthal equal-area projection. Each disk shows 2π sr.
    /// Turn around the north axis for the back view, keeping north up.
    pub fn hemisphere(&self, back: bool) -> image::RgbaImage {
        const SIZE: u32 = 256;
        let sign = if back { -1. } else { 1. };
        image::RgbaImage::from_fn(SIZE, SIZE, |i, j| {
            let x = (2. * f64::from(i) + 1.) / f64::from(SIZE) - 1.;
            let y = 1. - (2. * f64::from(j) + 1.) / f64::from(SIZE);
            let s = x * x + y * y;
            if s > 1. {
                return image::Rgba([0; 4]);
            }
            let scale = (2. - s).sqrt();
            let covered = self.covered([sign * x * scale, y * scale, sign * (1. - s)]);
            let mut rgb = if covered {
                [232_u8, 151, 56]
            } else {
                [26, 101, 126]
            };
            if s > 0.972 || x.abs().min(y.abs()) < 0.006 {
                rgb = rgb.map(|c| (f32::from(c) * 0.52 + 122.) as u8);
            }
            image::Rgba([rgb[0], rgb[1], rgb[2], 255])
        })
    }
}

fn cross([x, y, z]: V3, [a, b, c]: V3) -> V3 {
    [y * c - z * b, z * a - x * c, x * b - y * a]
}

fn area(caps: &[Cap]) -> f64 {
    let Some(first) = caps.first() else {
        return 0.;
    };
    // Stokes' theorem on the unit sphere. The area form has primitive
    // (k × u)·du / (1 + k·u) away from −k. Put that pole safely inside
    // the largest shadow and add back its full-sphere winding of 4π.
    let k = first.n.map(|x| -x);
    let mut omega = 4. * PI;
    let mut hidden = Vec::new();
    'circle: for (i, &Cap { n, cos, sin }) in caps.iter().enumerate() {
        // u(t) = cos n + sin (e cos t + f sin t), with e × f = n.
        let mut e = if n[0].abs() < 0.85 {
            [0., n[2], -n[1]]
        } else {
            [-n[2], 0., n[0]]
        };
        let len = dot3(e, e).sqrt();
        e = e.map(|v| v / len);
        let f = cross(n, e);
        hidden.clear();
        for (j, other) in caps.iter().enumerate() {
            if i == j {
                continue;
            }
            let z = dot3(n, other.n);
            let threshold = other.cos - cos * z;
            let x = dot3(other.n, e);
            let y = dot3(other.n, f);
            let amplitude = sin * x.hypot(y);
            if threshold <= -amplitude {
                continue 'circle;
            }
            if threshold >= amplitude {
                continue;
            }
            let half = (threshold / amplitude).acos();
            let start = (y.atan2(x) - half).rem_euclid(TAU);
            let end = start + 2. * half;
            hidden.push((start, end.min(TAU)));
            if end > TAU {
                hidden.push((0., end - TAU));
            }
        }
        hidden.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        // On each visible interval the integrand is
        // −cos + (p + cos)/(1 + k·u), since u × u' = n − cos u.
        // The half-angle substitution evaluates the second term with
        // atan2, retaining the winding even for an arc longer than π.
        let p = dot3(k, n);
        let q = p + cos;
        let integrate = |a: f64, b: f64| {
            let h = (b - a) * 0.5;
            if i == 0 {
                return -2. * h * (1. + cos);
            }
            if h == PI {
                return TAU * (q.signum() - cos);
            }
            let m = (a + b) * 0.5;
            let (sm, cm) = m.sin_cos();
            let denom = (1. + p * cos) * h.cos() + sin * (dot3(k, e) * cm + dot3(k, f) * sm);
            2. * ((q * h.sin()).atan2(denom) - h * cos)
        };
        let mut previous = 0.;
        for &(start, end) in &hidden {
            if start > previous {
                omega += integrate(previous, start);
            }
            previous = previous.max(end);
        }
        if previous < TAU {
            omega += integrate(previous, TAU);
        }
    }
    omega.clamp(0., 4. * PI)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cap(axis: V3, degrees: f64) -> Cap {
        Cap::from_sphere(axis, degrees.to_radians().sin()).unwrap()
    }
    const X: V3 = [1., 0., 0.];
    const Y: V3 = [0., 1., 0.];
    const Z: V3 = [0., 0., 1.];

    #[test]
    fn solid_single_duplicate_and_nested_shadows() {
        let a = Cap::from_sphere([0., 0., 3.4], 1.7).unwrap();
        let result = Coverage::new(vec![a, a, cap(Z, 15.)]);
        assert!((result.steradians - 0.84178721447693).abs() < 1e-12);
        assert!((result.equivalent_degrees() - 60.).abs() < 1e-10);
        assert!((100. * result.fraction() - 6.69872981078).abs() < 1e-9);
        assert!(result.covered(Z));
        assert!(!result.covered(X));
        assert!(Cap::from_sphere([0., 0., 1.4], 1.7).is_none());
        assert_eq!(Coverage::new(vec![]).steradians, 0.);
    }

    #[test]
    fn solid_lenses_tangencies_and_disconnected_regions() {
        for (shadows, expected) in [
            (
                vec![cap(X, 60.), cap(Z, 60.)],
                6. * (1. / 3_f64.sqrt()).acos(),
            ),
            (
                vec![cap(X, 45.), cap(Y, 45.)],
                4. * PI * (1. - 0.5_f64.sqrt()),
            ),
            (
                vec![cap(X, 20.), cap(Z, 20.), cap(Y, 20.)],
                6. * PI * (1. - 20_f64.to_radians().cos()),
            ),
            (vec![cap(X, 90.), cap(Y, 90.)], 3. * PI),
            (vec![cap(X, 90.), cap(Y, 90.), cap(Z, 90.)], 3.5 * PI),
            (vec![cap(X, 90.), cap([-1., 0., 0.], 90.)], 4. * PI),
        ] {
            let coverage = Coverage::new(shadows);
            assert!(
                (coverage.steradians - expected).abs() < 1e-9,
                "{coverage:?} vs {expected}"
            );
        }
    }

    #[test]
    fn solid_multi_atom_overlap_matches_direct_ray_sphere_intersections() {
        // Count a direction once even where three or more spheres overlap.
        let atoms = [
            ([2.1, 0.4, 0.8], 1.70),
            ([1.8, 1.9, 1.2], 1.52),
            ([0.9, 0.2, 2.2], 1.80),
            ([1.3, -1.2, 1.5], 1.55),
            ([-2.5, 0.7, -0.6], 1.20),
        ];
        let result = Coverage::new(
            atoms
                .iter()
                .map(|&(p, r)| Cap::from_sphere(p, r).unwrap())
                .collect(),
        );
        let samples = 100_000;
        let turn = PI * (3. - 5_f64.sqrt());
        let hits = (0..samples)
            .filter(|&i| {
                let z = (2. * f64::from(i) + 1.) / f64::from(samples) - 1.;
                let r = (1. - z * z).sqrt();
                let (s, c) = (turn * f64::from(i)).sin_cos();
                let direction = [r * c, r * s, z];
                atoms.iter().any(|&(p, radius)| {
                    let along = dot3(p, direction);
                    along > 0. && dot3(p, p) - along * along <= radius * radius
                })
            })
            .count();
        let sampled = hits as f64 / f64::from(samples);
        assert!((result.fraction() - sampled).abs() < 0.0005);
    }

    #[test]
    fn solid_areas_are_invariant_to_order_rotation_and_projection() {
        let mut caps = vec![
            cap(X, 66.),
            cap(Y, 51.),
            cap(Z, 72.),
            cap([0.6, 0., 0.8], 40.),
        ];
        let original = Coverage::new(caps.clone());
        let (s, c) = 1.217_f64.sin_cos();
        for cap in &mut caps {
            let [x, y, z] = cap.n;
            cap.n = [x * c - y * s, y * c + x * s, z];
        }
        caps.reverse();
        let rotated = Coverage::new(caps);
        assert!((rotated.steradians - original.steradians).abs() < 1e-12);
        let map = Coverage::new(vec![cap(Z, 30.)]);
        for back in [false, true] {
            let pixels = map.hemisphere(back);
            let occupied = pixels
                .pixels()
                .filter(|p| p.0[0] > p.0[2] && p.0[3] != 0)
                .count();
            assert_eq!(occupied > 0, !back);
        }
    }
}
