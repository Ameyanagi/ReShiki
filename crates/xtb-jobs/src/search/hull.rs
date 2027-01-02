//! Lower convex envelope of the sampled binary energies, all in eV per atom.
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
}
