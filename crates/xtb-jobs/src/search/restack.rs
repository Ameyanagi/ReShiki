//! Build new stacking sequences from smaller cells discovered in the same search.
//! Lattice vectors are columns here. Keep the lateral offset of each stacking
//! vector so a rhombohedral repeat is not silently replaced by a vertical one.
use super::{Candidate, Rng, Structure, geometry, matching};
use glam::{DMat3, DVec3};
use reshiki_model::materials3d::reduce_cell_minkowski;

struct Layer {
    // Independent entries of the two-dimensional Gram matrix.
    metric: DVec3,
    // Lateral shift in fractional coordinates, height in angstroms.
    repeat: DVec3,
    sites: Vec<DVec3>,
}

impl Layer {
    fn from(parent: &Structure) -> Self {
        let cell = DMat3::from_cols_array_2d(&reduce_cell_minkowski(parent.cell_ang).0);
        let inverse = cell.inverse();
        // Choose the largest spacing between successive parallel faces.
        let k = (0..3)
            .min_by(|&i, &j| {
                inverse
                    .row(i)
                    .length_squared()
                    .total_cmp(&inverse.row(j).length_squared())
            })
            .unwrap();
        let mut a = cell.col((k + 1) % 3);
        let mut b = cell.col((k + 2) % 3);
        if a.length_squared() > b.length_squared() {
            std::mem::swap(&mut a, &mut b);
        }
        if a.dot(b) < 0. {
            b = -b;
        }
        let normal = a.cross(b).normalize();
        let mut c = cell.col(k);
        if normal.dot(c) < 0. {
            c = -c;
        }
        let to_fractional = DMat3::from_cols(a, b, c).inverse();
        Self {
            metric: DVec3::new(a.length_squared(), a.dot(b), b.length_squared()),
            repeat: DMat3::from_cols(a, b, normal).inverse() * c,
            sites: parent
                .positions_ang
                .iter()
                .map(|&p| to_fractional * DVec3::from_array(p))
                .collect(),
        }
    }
}

#[derive(Clone, Copy)]
enum Move {
    Turn,
    Shift,
    Slide,
    Join { sign: f64, flip: f64 },
}

// Both parents have the same sorted atom list. Interleave their sites so the
// resulting species order agrees with the target worker's composition.
fn stack(
    numbers: &[u8],
    left: &Layer,
    right: &Layer,
    anchors: [usize; 2],
    op: Move,
) -> Option<Structure> {
    let metric = (left.metric + right.metric) * 0.5;
    let a = DVec3::X * metric.x.sqrt();
    let bx = metric.y / a.x;
    let b = DVec3::new(bx, (metric.z - bx * bx).sqrt(), 0.);
    let (sign, flip, shift) = match op {
        Move::Turn => (-1., 1., DVec3::ZERO),
        Move::Shift => (-1., 1., (a - b) / 3.),
        Move::Slide => (-1., 1., a * 0.5),
        Move::Join { sign, flip } => (sign, flip, DVec3::ZERO),
    };
    let basis = DMat3::from_cols(a, b, DVec3::Z);
    let c1 = basis * left.repeat;
    let c2 = basis * (right.repeat * DVec3::new(sign * flip, sign * flip, 1.));
    let cell = DMat3::from_cols(a, b, c1 + c2);
    let lower = DMat3::from_cols(a, b, c1);
    let upper = DMat3::from_cols(a * sign, b * sign, c2);
    let inverse = cell.inverse();
    let mut child = Structure {
        numbers: Vec::with_capacity(2 * numbers.len()),
        positions_ang: Vec::with_capacity(2 * numbers.len()),
        cell_ang: cell.to_cols_array_2d(),
    };
    // Sites on a cut stay together despite small relaxation errors.
    let wrap = |x: f64| (x + 1e-4).rem_euclid(1.) - 1e-4;
    for (i, &z) in numbers.iter().enumerate() {
        let mut p = left.sites[i] - left.sites[anchors[0]];
        let mut q = right.sites[i] - right.sites[anchors[1]];
        p.z = wrap(p.z);
        q.z = wrap(flip * q.z);
        for pos in [lower * p, upper * q + c1 + shift] {
            child.numbers.push(z);
            child
                .positions_ang
                .push((cell * (inverse * pos).rem_euclid(DVec3::ONE)).to_array());
        }
    }
    geometry::valid(&child).then_some(child)
}

pub(super) struct Restacker<'a> {
    layers: Vec<(&'a Candidate, Layer)>,
    seen: Vec<Structure>,
    rng: Rng,
}

impl<'a> Restacker<'a> {
    pub(super) fn new(parents: &[(&'a Candidate, usize)], seed: u64) -> Self {
        Self {
            layers: parents
                .iter()
                .filter(|(_, copies)| *copies == 2)
                .map(|(p, _)| (*p, Layer::from(&p.structure)))
                .collect(),
            seen: vec![],
            rng: Rng(seed),
        }
    }

    pub(super) fn propose(
        &mut self,
        index: usize,
    ) -> Option<(Structure, &'static str, Vec<usize>)> {
        let n = self.layers.len();
        if n == 0 {
            return None;
        }
        let numbers = &self.layers[0].0.structure.numbers;
        for trial in 0..8 {
            let i = if trial == 0 {
                index % n
            } else {
                self.rng.index(n)
            };
            let mut j = i;
            let (op, name) = match index {
                2 | 6 if n > 1 => {
                    j = (i + 1 + self.rng.index(n - 1)) % n;
                    let mut sign = || if self.rng.unit() < 0.5 { 1. } else { -1. };
                    (
                        Move::Join {
                            sign: sign(),
                            flip: sign(),
                        },
                        "layer_join",
                    )
                }
                3 => (Move::Shift, "layer_shift"),
                5 => (Move::Slide, "layer_slide"),
                _ => (Move::Turn, "layer_turn"),
            };
            let first = self.rng.index(numbers.len());
            let second = if i == j {
                first
            } else {
                let z = numbers[first];
                let start = numbers.partition_point(|&a| a < z);
                start + self.rng.index(numbers.partition_point(|&a| a <= z) - start)
            };
            let (p, left) = &self.layers[i];
            let (q, right) = &self.layers[j];
            if let Some(child) = stack(numbers, left, right, [first, second], op)
                && !matching::equivalent(&p.structure, &child)
                && !self.seen.iter().any(|s| matching::equivalent(s, &child))
            {
                self.seen.push(child.clone());
                return Some((
                    child,
                    name,
                    if i == j { vec![p.id] } else { vec![p.id, q.id] },
                ));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent(skew: f64) -> Structure {
        Structure {
            numbers: vec![8, 14],
            cell_ang: [[3.4, 0., 0.], [1., 3.4, 0.], [skew, 0.5, 5.]],
            positions_ang: vec![[0.; 3], [0.5, 0.5, 2.5]],
        }
    }

    #[test]
    fn turn_preserves_spacing_and_cancels_the_in_plane_offset() {
        let s = parent(1.2);
        let layer = Layer::from(&s);
        let child = stack(&s.numbers, &layer, &layer, [0, 0], Move::Turn).unwrap();
        assert_eq!(child.numbers, [8, 8, 14, 14]);
        let cell = DMat3::from_cols_array_2d(&child.cell_ang);
        assert!((cell.determinant() - 2. * 3.4 * 3.4 * 5.).abs() < 1e-10);
        assert!((cell.z_axis - 10. * DVec3::Z).length() < 1e-10);
        // A simple translation of two identical copies would be equivalent.
        assert!(!matching::equivalent(&s, &child));
        let p: Vec<_> = child
            .positions_ang
            .iter()
            .copied()
            .map(DVec3::from_array)
            .collect();
        let displacement = (p[2] - p[0]) + (p[3] - p[1]);
        let frac = cell.inverse() * displacement;
        assert!((frac.x - frac.x.round()).abs() < 1e-10);
        assert!((frac.y - frac.y.round()).abs() < 1e-10);
    }

    #[test]
    fn periodic_wrapping_does_not_change_the_cut_or_registry() {
        let mut s = parent(1.2);
        let orig = Layer::from(&s);
        let a = stack(&s.numbers, &orig, &orig, [1, 1], Move::Shift).unwrap();
        for i in 0..3 {
            s.positions_ang[1][i] += s.cell_ang[0][i] - s.cell_ang[2][i];
        }
        let wrapped = Layer::from(&s);
        let b = stack(&s.numbers, &wrapped, &wrapped, [1, 1], Move::Shift).unwrap();
        assert!(matching::equivalent(&a, &b));
    }

    #[test]
    fn joins_mix_parent_metrics_and_reject_short_contacts() {
        let s = parent(1.2);
        let mut t = parent(-0.6);
        t.cell_ang[0][0] = 3.1;
        t.cell_ang[2][2] = 6.;
        let left = Layer::from(&s);
        let right = Layer::from(&t);
        let op = Move::Join {
            sign: -1.,
            flip: -1.,
        };
        let child = stack(&s.numbers, &left, &right, [0, 0], op).unwrap();
        assert_eq!(child.numbers, [8, 8, 14, 14]);
        assert!((child.cell_ang[2][2] - 11.).abs() < 1e-10);
        assert!(geometry::valid(&child));
        t.positions_ang[1] = [0.1; 3];
        assert!(stack(&s.numbers, &left, &Layer::from(&t), [0, 0], op).is_none());
    }

    #[test]
    fn parent_ids_and_moves_replay_with_no_duplicate_starts() {
        let parents: Vec<_> = [1.2, -0.6, 0.1]
            .into_iter()
            .enumerate()
            .map(|(i, x)| Candidate {
                id: i + 1,
                species: vec!["O", "Si"],
                structure: parent(x),
                energy_ev_per_atom: -5.,
                formation_ev_per_atom: None,
                above_hull_ev_per_atom: None,
                fmax_ev_per_ang: 0.,
                stress_max_gpa: 0.,
                backend: String::new(),
            })
            .collect();
        let seeds: Vec<_> = parents.iter().map(|c| (c, 2)).collect();
        let mut first = Restacker::new(&seeds, 42);
        let mut second = Restacker::new(&seeds, 42);
        let mut ops = vec![];
        for index in 0..8 {
            let a = first.propose(index);
            let b = second.propose(index);
            assert_eq!(
                serde_json::to_string(&a).unwrap(),
                serde_json::to_string(&b).unwrap()
            );
            if let Some((_, name, ids)) = a {
                assert_eq!(ids.len(), if name == "layer_join" { 2 } else { 1 });
                ops.push(name);
            }
        }
        assert!(ops.contains(&"layer_join") && ops.contains(&"layer_turn"));
        for (i, a) in first.seen.iter().enumerate() {
            assert!(first.seen[..i].iter().all(|b| !matching::equivalent(a, b)));
        }
        assert!(Restacker::new(&[(&parents[0], 3)], 42).propose(0).is_none());
    }
}
