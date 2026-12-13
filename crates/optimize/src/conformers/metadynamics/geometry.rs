//! Connectivity from the drawing and the initial 3D coordination environment.

use super::*;
use reshiki_qcdata::double_bond_cosine;

pub(super) struct Screen {
    pairs: Vec<(usize, usize, f64, f64)>,
    handedness: Vec<([usize; 4], f64)>,
    double_bonds: Vec<([usize; 4], bool)>,
    max_gap: f64,
    pub(super) opposite: Vec<[usize; 3]>,
    pub(super) rotors: Vec<Rotor>,
}

impl Screen {
    pub(super) fn new(
        numbers: &[u8],
        bonds: &[(usize, usize, u8)],
        seed: &[Vector],
        mut edges: Vec<[usize; 2]>,
    ) -> Result<(Self, Vec<[usize; 2]>), Error> {
        let metal = |i: usize| is_metal_atomic_number(numbers[i].into());
        let mut graph = vec![vec![]; numbers.len()];
        for &[a, b] in &edges {
            graph[a].push(b);
            graph[b].push(a);
        }
        let mut pairs = Vec::new();
        for a in 0..seed.len() {
            for b in a + 1..seed.len() {
                let distance = length(subtract(seed[a], seed[b]));
                let radius =
                    (covalent_radius(numbers[a]) + covalent_radius(numbers[b])) * ANGSTROM_PER_BOHR;
                let coordination = metal(a) || metal(b);
                if distance < 0.45 * radius {
                    return Err(Error::Invalid(format!(
                        "Atoms {} and {} overlap in the 3D model",
                        a + 1,
                        b + 1
                    )));
                }
                // Missing H parents are common in staged metal complexes. Allow
                // a hydride to have two metal contacts. Keep all η-bound contacts.
                let cutoff = if coordination { 1.25 } else { 1.15 };
                if !graph[a].contains(&b) && distance <= cutoff * radius {
                    graph[a].push(b);
                    graph[b].push(a);
                    edges.push([a, b]);
                }
                let (min, max) = if graph[a].contains(&b) {
                    (0.60 * distance.min(radius), 1.30 * distance.max(radius))
                } else {
                    // Reject incipient new bonds and steric overlaps, allowing
                    // a short contact already present in the supplied model.
                    ((1.05 * radius).min(0.90 * distance), f64::INFINITY)
                };
                pairs.push((a, b, min * min, max * max));
            }
        }
        let mut handedness = vec![];
        let mut record_handedness = |atoms| {
            let sign = volume(seed, atoms);
            if sign.abs() > 0.1 {
                handedness.push((atoms, sign));
            }
        };
        let mut opposite = vec![];
        for (i, adjacent) in graph.iter().enumerate() {
            // In an η⁵/η⁶ piano stool the cap carbons each touch two other
            // donors, whereas the three legs are independent. Exchanging two
            // legs preserves distances to the metal but inverts its configuration.
            if metal(i) && matches!(adjacent.len(), 8 | 9) {
                let mut legs = Vec::new();
                let stool = adjacent.iter().all(|&j| {
                    match graph[j].iter().filter(|k| adjacent.contains(k)).count() {
                        0 => {
                            legs.push(j);
                            true
                        }
                        2 => numbers[j] == 6,
                        _ => false,
                    }
                });
                if stool && let &[a, b, c] = legs.as_slice() {
                    record_handedness([a, b, c, i]);
                }
            }
            if metal(i) && matches!(adjacent.len(), 4..=6) {
                // Identify opposite pairs at clearly resolved centres. A site
                // exchange can preserve every metal–donor distance.
                let mut axes = Vec::new();
                for (index, &a) in adjacent.iter().enumerate() {
                    for &b in &adjacent[index + 1..] {
                        if cosine(seed, [a, i, b]) < -0.9 {
                            axes.push([a, i, b]);
                        }
                    }
                }
                let unpaired: Vec<_> = adjacent
                    .iter()
                    .copied()
                    .filter(|atom| !axes.iter().any(|axis| axis.contains(atom)))
                    .collect();
                // A multiply bound ligand can put two atoms opposite a
                // single donor. Avoid assigning axes to such ambiguous sites.
                if 2 * axes.len() + unpaired.len() == adjacent.len() {
                    let resolved = match (axes.as_slice(), unpaired.as_slice()) {
                        // Square planar.
                        ([_, _], []) => true,
                        // Preserve handedness too. Reversing just one axis
                        // maintains the pairing but inverts the stereocentre.
                        ([[a, _, _], [b, _, _], [c, _, _]], []) | ([[a, _, _], [b, _, _]], [c]) => {
                            record_handedness([*a, *b, *c, i]);
                            true
                        }
                        // Trigonal bipyramid. Require three equatorial sites
                        // to avoid imposing an axis on distorted complexes.
                        ([[a, _, b]], [u, v, _])
                            if unpaired.iter().all(|&j| {
                                cosine(seed, [*a, i, j]).abs() < 0.35
                                    && cosine(seed, [*b, i, j]).abs() < 0.35
                            }) =>
                        {
                            record_handedness([*a, *u, *v, i]);
                            true
                        }
                        _ => false,
                    };
                    if resolved {
                        opposite.extend(axes);
                        continue;
                    }
                }
            }
            if let &[a, b, c, d] = adjacent.as_slice() {
                record_handedness([a, b, c, d]);
            }
        }
        // Track the same substituents throughout the search. This compares
        // sides, so it needs neither CIP priorities nor a fixed viewing axis.
        let mut double_bonds = Vec::new();
        let mut double_count = vec![0; numbers.len()];
        for &(a, b, order) in bonds {
            if order == 2 {
                double_count[a] += 1;
                double_count[b] += 1;
            }
        }
        let substituent = |i: usize, other: usize| {
            let mut adjacent = graph[i]
                .iter()
                .copied()
                .filter(|&j| j != other && !metal(j));
            let first = adjacent.next()?;
            let Some(second) = adjacent.next() else {
                return Some(first);
            };
            // Equivalent terminal atoms (e.g. =CH₂) cannot define E/Z.
            if adjacent.next().is_some()
                || (numbers[first] == numbers[second]
                    && graph[first].len() == 1
                    && graph[second].len() == 1)
            {
                return None;
            }
            Some(if numbers[first] == 1 { second } else { first })
        };
        for &(a, b, order) in bonds {
            // Cumulated double bonds do not define independent E/Z axes.
            if order != 2 || metal(a) || metal(b) || double_count[a] != 1 || double_count[b] != 1 {
                continue;
            }
            if let (Some(left), Some(right)) = (substituent(a, b), substituent(b, a)) {
                let atoms = [left, a, b, right];
                if let Some(side) = double_bond_side(seed, atoms) {
                    double_bonds.push((atoms, side));
                }
            }
        }
        let mut rotors = vec![];
        // A substituted η5 face has a collective rotation which cannot be
        // represented by turning any single metal–carbon contact. Only move
        // a pendant ligand, never a bridge, tether or another bound donor.
        for (m, donors) in graph.iter().enumerate().filter(|(i, _)| metal(*i)) {
            let mut seen = vec![false; numbers.len()];
            for &root in donors {
                if seen[root] || numbers[root] != 6 {
                    continue;
                }
                let mut moved = vec![root];
                seen[root] = true;
                let mut bound = Vec::new();
                let mut next = 0;
                let mut shared = false;
                while next < moved.len() {
                    let i = moved[next];
                    next += 1;
                    for &j in &graph[i] {
                        if j == m {
                            bound.push(i);
                        } else if metal(j) {
                            shared = true;
                        } else if !seen[j] {
                            seen[j] = true;
                            moved.push(j);
                        }
                    }
                }
                let Ok(face) = <[usize; 5]>::try_from(bound) else {
                    continue;
                };
                if shared
                    || !face.iter().all(|&i| {
                        numbers[i] == 6 && graph[i].iter().filter(|j| face.contains(j)).count() == 2
                    })
                {
                    continue;
                }
                // Cp and Cp* are invariant under a one-site rotation.
                let heavy = moved.iter().filter(|&&i| numbers[i] != 1).count();
                if heavy == 5
                    || (heavy == 10
                        && face
                            .iter()
                            .all(|&i| graph[i].iter().filter(|&&j| numbers[j] == 6).count() == 3))
                {
                    continue;
                }
                rotors.push(Rotor {
                    axis: Axis::Face {
                        metal: m,
                        ring: face,
                    },
                    moved,
                });
            }
        }
        for &(a, b, order) in bonds {
            if order != 1 || metal(a) || metal(b) || numbers[a] == 1 || numbers[b] == 1 {
                continue;
            }
            // Delete the central bond. Reaching the other endpoint means a ring,
            // including a chelate ring closed through a metal centre.
            let mut moved = vec![b];
            let mut seen = vec![false; numbers.len()];
            seen[b] = true;
            let mut next = 0;
            while next < moved.len() {
                let i = moved[next];
                next += 1;
                for &j in &graph[i] {
                    if !seen[j] && !(i == b && j == a) {
                        seen[j] = true;
                        moved.push(j);
                    }
                }
            }
            if seen[a] {
                continue;
            }
            let neighbor = |i: usize, exclude: usize| {
                graph[i]
                    .iter()
                    .copied()
                    .find(|&j| j != exclude && numbers[j] != 1)
            };
            if let (Some(left), Some(right)) = (neighbor(a, b), neighbor(b, a)) {
                rotors.push(Rotor {
                    axis: Axis::Bond([left, a, b, right]),
                    moved,
                });
            }
        }
        Ok((
            Self {
                pairs,
                handedness,
                double_bonds,
                opposite,
                max_gap: 1.5 * largest_gap(seed),
                rotors,
            },
            edges,
        ))
    }

    pub(super) fn accepts(&self, x: &[Vector]) -> bool {
        self.pairs.iter().all(|&(a, b, min, max)| {
            let delta = subtract(x[a], x[b]);
            let squared = dot(delta, delta);
            squared >= min && squared <= max
        }) && self
            .handedness
            .iter()
            .all(|&(atoms, sign)| volume(x, atoms) * sign > 0.)
            && self
                .double_bonds
                .iter()
                .all(|&(atoms, side)| double_bond_side(x, atoms) == Some(side))
            && self.opposite.iter().all(|&axis| cosine(x, axis) < -0.65)
            && largest_gap(x) <= self.max_gap
    }
}

// The longest edge in a Euclidean minimum spanning tree bounds how far a
// separate ligand or counterion can drift without inventing bonds to it.
// Prim's algorithm permits the nearest pair between two fragments to change.
fn largest_gap(x: &[Vector]) -> f64 {
    let mut remaining: Vec<_> = (1..x.len()).map(|i| (i, f64::INFINITY)).collect();
    let mut largest: f64 = 0.;
    let mut current = 0;
    while !remaining.is_empty() {
        let mut next = 0;
        let mut best = f64::INFINITY;
        for (slot, (atom, nearest)) in remaining.iter_mut().enumerate() {
            let delta = subtract(x[current], x[*atom]);
            *nearest = nearest.min(dot(delta, delta));
            if *nearest < best {
                next = slot;
                best = *nearest;
            }
        }
        current = remaining.swap_remove(next).0;
        largest = largest.max(best);
    }
    largest.sqrt()
}

// Only assign a side within 60° of cis or trans. A nearly perpendicular
// seed is ambiguous, and a resolved seed must stay resolved after relaxation.
fn double_bond_side(x: &[Vector], atoms: [usize; 4]) -> Option<bool> {
    let cosine = double_bond_cosine(atoms.map(|i| x[i]))?;
    (cosine.abs() > 0.5).then_some(cosine > 0.)
}

fn cosine(x: &[Vector], [a, center, b]: [usize; 3]) -> f64 {
    let u = subtract(x[a], x[center]);
    let v = subtract(x[b], x[center]);
    dot(u, v) / (length(u) * length(v))
}

fn volume(x: &[Vector], [a, b, c, d]: [usize; 4]) -> f64 {
    dot(
        cross(subtract(x[a], x[d]), subtract(x[b], x[d])),
        subtract(x[c], x[d]),
    )
}

enum Axis {
    Bond([usize; 4]),
    Face { metal: usize, ring: [usize; 5] },
}

pub(super) struct Rotor {
    axis: Axis,
    moved: Vec<usize>,
}

impl Rotor {
    pub(super) fn is_face(&self) -> bool {
        matches!(self.axis, Axis::Face { .. })
    }

    pub(super) fn cross(&self, child: &mut [Vector], donor: &[Vector], rng: &mut Random) {
        let (origin, u, rotation) = match self.axis {
            Axis::Face { .. } => {
                self.turn_face(child, TAU * (1 + rng.index(4)) as f64 / 5.);
                return;
            }
            Axis::Bond([left, a, b, right]) => {
                let axis = |x: &[Vector]| {
                    let v = subtract(x[b], x[a]);
                    v.map(|c| c / length(v))
                };
                let angle = |x: &[Vector]| {
                    let u = axis(x);
                    let p = cross(u, subtract(x[left], x[a]));
                    let q = cross(u, subtract(x[right], x[b]));
                    dot(u, cross(p, q)).atan2(dot(p, q))
                };
                let mut rotation = angle(donor) - angle(child);
                // When both parents remain in the same well, mutate the torsion by
                // one staggered interval instead of repeatedly cloning that geometry.
                if rotation.cos() > 0.94 {
                    rotation = if rng.uniform() < 0.5 {
                        TAU / 3.
                    } else {
                        -TAU / 3.
                    };
                }
                (child[a], axis(child), rotation)
            }
        };
        self.rotate(child, origin, u, rotation);
    }

    pub(super) fn turn_face(&self, child: &mut [Vector], rotation: f64) {
        let Axis::Face { metal, ring } = self.axis else {
            return;
        };
        let origin = child[metal];
        let centroid = from_fn(|k| ring.iter().map(|&i| child[i][k]).sum::<f64>() / 5.);
        let v = subtract(centroid, origin);
        let len = length(v);
        if len < 1e-8 {
            return;
        }
        self.rotate(child, origin, v.map(|q| q / len), rotation);
    }

    fn rotate(&self, child: &mut [Vector], origin: Vector, u: Vector, rotation: f64) {
        let (s, c) = rotation.sin_cos();
        for &i in &self.moved {
            let v = subtract(child[i], origin);
            let normal = cross(u, v);
            child[i] =
                from_fn(|k| origin[k] + c * v[k] + s * normal[k] + (1. - c) * dot(u, v) * u[k]);
        }
    }
}
