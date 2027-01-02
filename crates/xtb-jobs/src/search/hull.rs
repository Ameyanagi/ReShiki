//! Lower convex envelopes of the sampled energies, all in eV per atom.
pub(super) use reshiki_model::materials3d::TernaryHull;

pub(super) struct Hull {
    vertices: Vec<(f64, f64)>,
}
impl Hull {
    pub fn build(mut points: Vec<(f64, f64)>) -> Option<Self> {
        points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        points.dedup_by(|a, b| a.0 == b.0);
        if points.first()?.0 != 0. || points.last()?.0 != 1. {
            return None;
        }
        let mut vertices: Vec<(f64, f64)> = Vec::new();
        for (x, y) in points {
            while let [.., (a, u), (b, v)] = vertices[..] {
                if (v - u) * (x - b) < (y - v) * (b - a) {
                    break;
                }
                vertices.pop();
            }
            vertices.push((x, y));
        }
        Some(Self { vertices })
    }
    pub fn distances(&self, x: f64, e: f64) -> (f64, f64) {
        let last = self.vertices.len() - 1;
        let formation = e - ((1. - x) * self.vertices[0].1 + x * self.vertices[last].1);
        let i = self.vertices.partition_point(|p| p.0 < x).max(1);
        let (a, u) = self.vertices[i - 1];
        let (b, v) = self.vertices[i];
        let mix = if x == b {
            v
        } else {
            u + (v - u) * (x - a) / (b - a)
        };
        (formation, (e - mix).max(0.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixtures_polymorphs_and_reference_shift() {
        for (a, b) in [(0., 0.), (-7., 13.)] {
            let at = |x: f64, e: f64| (x, e + a * (1. - x) + b * x);
            let h = Hull::build(vec![
                at(1., 0.),
                at(0., 0.),
                at(0.5, -1.),
                at(0.5, -2.),
                at(0.25, -0.75),
                at(0.75, 0.),
            ])
            .unwrap();
            for (x, e, above) in [
                (0., 0., 0.),
                (0.25, -0.75, 0.25),
                (0.5, -1., 1.),
                (0.5, -2., 0.),
                (0.75, 0., 1.),
                (1., 0., 0.),
            ] {
                assert_eq!(h.distances(x, at(x, e).1), (e, above));
            }
        }
        assert!(Hull::build(vec![(0., 0.), (0.5, -1.)]).is_none());
        assert!(Hull::build(vec![(0.5, -1.), (1., 0.)]).is_none());
    }

    const A: [usize; 3] = [1, 0, 0];
    const B: [usize; 3] = [0, 1, 0];
    const C: [usize; 3] = [0, 0, 1];

    #[test]
    fn ternary_requires_each_reference_and_accepts_a_flat_hull() {
        for (u, v) in [(A, B), (B, C), (C, A)] {
            assert!(TernaryHull::build(vec![(u, 0.), (v, 0.), ([1; 3], 0.)]).is_none());
        }
        let h = TernaryHull::build(vec![
            (A, 0.),
            (B, 0.),
            (C, 0.),
            ([1; 3], 0.),
            ([1, 2, 1], 2.),
        ])
        .unwrap();
        assert_eq!(h.samples[4].distances(2.), (2., 2.));
    }

    #[test]
    fn ternary_mixture_of_three_binary_phases() {
        let h = TernaryHull::build(vec![
            (A, 0.),
            (B, 0.),
            (C, 0.),
            ([0, 1, 1], -1.),
            ([1, 0, 1], -1.),
            ([1, 1, 0], -1.),
            ([1; 3], -0.75),
        ])
        .unwrap();
        assert_eq!(h.samples[6].distances(-0.75), (-0.75, 0.25));
    }

    #[test]
    fn ternary_edges_interior_and_polymorphs() {
        for [a, b, c] in [[0., 0., 0.], [-7., 13., 4.]] {
            let phases = [
                (A, 1., 1.),
                (B, 0., 0.),
                (C, 0., 0.),
                ([2, 0, 0], 0., 0.),
                ([1, 1, 0], -1., 1.),
                ([2, 2, 0], -2., 0.),
                ([1, 1, 2], -3., 0.),
                ([1, 3, 0], -0.75, 0.25),
                ([1, 1, 6], -1., 0.5),
                // A, AB and ABC2 with weights 1/4, 1/4, 1/2.
                ([2, 1, 1], 0., 2.),
            ];
            let energies = phases.map(|(counts, e, _)| {
                let [x, y, z] = counts.map(|n| n as f64 / counts.iter().sum::<usize>() as f64);
                (counts, e + a * x + b * y + c * z)
            });
            let h = TernaryHull::build(energies.to_vec()).unwrap();
            for (i, (_, e, above)) in phases.into_iter().enumerate() {
                assert_eq!(h.samples[i].distances(energies[i].1), (e, above));
            }
        }
    }
}
