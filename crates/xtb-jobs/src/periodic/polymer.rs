//! Fixed-topology, explicit-H polymer MD for periodic PE, iPP and PET.
//! Parameter choices and limitations are in docs/polymer-force-field.md.

use super::{Failure, GPA_PER_EV_PER_ANG3, Mat3, Point};
use glam::{DMat3, DVec3, IVec3};
use neighbors::Cell;
use std::collections::HashMap;

mod neighbors;
mod parameters;
#[cfg(test)]
mod tests;

const KJ_MOL_PER_EV: f64 = 96.485_332_123_31;
const COULOMB: f64 = 1_389.354_576_44; // kJ Å / (mol e²)
const CUTOFF: f64 = 9.;
const SKIN: f64 = 1.;

#[derive(Clone, Copy)]
struct Neighbor {
    atom: usize,
    image: IVec3,
    edge: usize,
}

struct Bond {
    i: usize,
    j: usize,
    shift: DVec3,
    r0: f64,
    k: f64,
}

/// In each term, the low bit on a bond index reverses its orientation.
struct Angle {
    edges: [usize; 2],
    theta: f64,
    k: f64,
}

struct Torsion {
    edges: [usize; 3],
    coeff: [f64; 4],
}

struct Pair {
    i: usize,
    j: usize,
    shift: DVec3,
    params: usize,
}

struct Interaction {
    c12: f64,
    c6: f64,
    charge: f64,
    energy_cut: f64,
    derivative_cut: f64,
}

impl Interaction {
    /// Unshifted potential and r·dU/dr.
    #[inline]
    fn raw(&self, inv: f64) -> (f64, f64) {
        let inv2 = inv * inv;
        let inv6 = inv2 * inv2 * inv2;
        let rep = self.c12 * inv6 * inv6;
        let attr = self.c6 * inv6;
        let coul = self.charge * inv;
        (rep - attr + coul, 6. * attr - 12. * rep - coul)
    }
}

pub(super) struct Polymer {
    cell: Cell,
    pos: Vec<DVec3>,
    bonds: Vec<Bond>,
    angles: Vec<Angle>,
    torsions: Vec<Torsion>,
    excluded: HashMap<(usize, usize, IVec3), usize>,
    site: Vec<usize>,
    interactions: Vec<Interaction>,
    site_count: usize,
    pairs: Vec<Pair>,
    reference: Vec<DVec3>,
}

impl Polymer {
    pub(super) fn new(numbers: &[u8], positions: &[[f64; 3]], cell: Mat3) -> Result<Self, Failure> {
        if numbers.is_empty()
            || numbers.len() != positions.len()
            || !numbers.iter().all(|z| matches!(z, 1 | 6 | 8))
        {
            return Err(Failure::Other(
                "Polymer FF requires explicit-H PE, iPP or PET with one position per atom".into(),
            ));
        }
        let cell = Cell::new(cell)?;
        let mut pos = Vec::with_capacity(positions.len());
        for &p in positions {
            let s = cell.inv * DVec3::from_array(p);
            if !s.is_finite() {
                return Err(Failure::Other(
                    "Polymer FF requires finite coordinates".into(),
                ));
            }
            pos.push(cell.matrix * (s - s.floor()));
        }

        let mut graph = vec![Vec::new(); pos.len()];
        let mut bonds = Vec::new();
        let mut overlap = false;
        cell.pairs(&pos, 1.82, |i, j, image, r2| {
            let range: f64 = match (numbers[i], numbers[j]) {
                (6, 6) => 1.82,
                (6, 1) | (1, 6) => 1.30,
                (6, 8) | (8, 6) => 1.63,
                _ => 0.,
            };
            if r2 < 0.75 * 0.75 {
                overlap = true;
            }
            if r2 >= range * range {
                return;
            }
            let edge = 2 * bonds.len();
            graph[i].push(Neighbor {
                atom: j,
                image,
                edge,
            });
            graph[j].push(Neighbor {
                atom: i,
                image: -image,
                edge: edge + 1,
            });
            bonds.push(Bond {
                i,
                j,
                shift: cell.matrix * image.as_dvec3(),
                r0: 0.,
                k: 0.,
            });
        });
        if overlap {
            return Err(Failure::Other(
                "Overlapping atoms in Polymer FF input".into(),
            ));
        }
        let kinds = parameters::assign(numbers, &graph)?;
        let mut angles = Vec::new();
        let mut torsions = Vec::new();
        let mut excluded = HashMap::new();
        for (j, neighbors) in graph.iter().enumerate() {
            for (n, a) in neighbors.iter().enumerate() {
                for b in &neighbors[..n] {
                    let (degrees, k) = parameters::angle(kinds[a.atom], kinds[j], kinds[b.atom]);
                    angles.push(Angle {
                        edges: [a.edge, b.edge],
                        theta: degrees.to_radians(),
                        k,
                    });
                }
                // Exclude only paths to the same periodic image. Store half
                // strength for 1–4 unless a shorter path already excludes it.
                excluded.insert((j, a.atom, a.image), 0);
                for b in &graph[a.atom] {
                    excluded.insert((j, b.atom, a.image + b.image), 0);
                    for c in &graph[b.atom] {
                        excluded
                            .entry((j, c.atom, a.image + b.image + c.image))
                            .or_insert(1);
                    }
                }
            }
        }
        for (idx, bond) in bonds.iter_mut().enumerate() {
            let (j, k) = (bond.i, bond.j);
            (bond.r0, bond.k) = parameters::bond(kinds[j], kinds[k]);
            for a in &graph[j] {
                if a.edge / 2 == idx {
                    continue;
                }
                for b in &graph[k] {
                    if b.edge / 2 == idx {
                        continue;
                    }
                    let coeff =
                        parameters::torsion(kinds[a.atom], kinds[j], kinds[k], kinds[b.atom]);
                    torsions.push(Torsion {
                        edges: [a.edge, 2 * idx, b.edge],
                        coeff,
                    });
                }
            }
        }
        let mut sites = Vec::new();
        let mut site = Vec::with_capacity(pos.len());
        for (i, &kind) in kinds.iter().enumerate() {
            let h = graph[i].iter().filter(|a| numbers[a.atom] == 1).count();
            let p = parameters::site(kind, h);
            let index = sites.iter().position(|&s| s == p).unwrap_or_else(|| {
                sites.push(p);
                sites.len() - 1
            });
            site.push(index);
        }
        let mut interactions = Vec::new();
        for &(s, e, q) in &sites {
            for &(t, f, p) in &sites {
                for factor in [1., 0.5] {
                    let sigma6 = (s * t).powi(3);
                    let c6 = 4. * factor * (e * f).sqrt() * sigma6;
                    let mut v = Interaction {
                        c6,
                        c12: c6 * sigma6,
                        charge: factor * q * p * COULOMB,
                        energy_cut: 0.,
                        derivative_cut: 0.,
                    };
                    let (energy, rd) = v.raw(1. / CUTOFF);
                    v.energy_cut = energy;
                    v.derivative_cut = rd / CUTOFF;
                    interactions.push(v);
                }
            }
        }
        Ok(Self {
            cell,
            pos,
            bonds,
            angles,
            torsions,
            excluded,
            site,
            site_count: sites.len(),
            interactions,
            pairs: Vec::new(),
            reference: Vec::new(),
        })
    }

    pub(super) fn evaluate(&mut self, positions: &[[f64; 3]]) -> Result<Point, Failure> {
        // Unwrap each atom against its preceding position to keep topology
        // images valid across arbitrary boundary crossings.
        for (p, &xyz) in self.pos.iter_mut().zip(positions) {
            let next = DVec3::from_array(xyz);
            *p = next - self.cell.matrix * (self.cell.inv * (next - *p)).round();
        }
        let pos = &self.pos;
        let mut energy = 0.;
        let mut forces = vec![DVec3::ZERO; pos.len()];
        let mut virial = DMat3::ZERO;
        let mut edges = Vec::with_capacity(2 * self.bonds.len());
        let mut grad = vec![DVec3::ZERO; 2 * self.bonds.len()];
        let mut longest: f64 = 0.;
        for bond in &self.bonds {
            let v = pos[bond.j] - pos[bond.i] + bond.shift;
            let r = v.length();
            if !(0.5 * bond.r0..=1.6 * bond.r0).contains(&r) {
                return Err(Failure::Other(format!(
                    "Polymer FF bond {}–{} is outside its stable range. Check the geometry and reduce the time step.",
                    bond.i + 1,
                    bond.j + 1
                )));
            }
            longest = longest.max(r);
            let delta = r - bond.r0;
            energy += 0.5 * bond.k * delta * delta;
            grad[edges.len()] = v * (bond.k * delta / r);
            edges.extend([v, -v]);
        }
        for angle in &self.angles {
            let [i, j] = angle.edges;
            let (u, v) = (edges[i], edges[j]);
            let (u2, v2) = (u.length_squared(), v.length_squared());
            let inv = 1. / (u2 * v2).sqrt();
            let cos = (u.dot(v) * inv).clamp(-1., 1.);
            let delta = cos.acos() - angle.theta;
            energy += 0.5 * angle.k * delta * delta;
            let derivative = -angle.k * delta / (1. - cos * cos).sqrt();
            grad[i] += (v * inv - u * (cos / u2)) * derivative;
            grad[j] += (u * inv - v * (cos / v2)) * derivative;
        }
        for t in &self.torsions {
            let [i, j, k] = t.edges;
            let (a, b, c) = (edges[i], edges[j], edges[k]);
            let inv = 1. / b.length_squared();
            let (s, r) = (a.dot(b) * inv, c.dot(b) * inv);
            let (u, v) = (a - b * s, c - b * r);
            let (u2, v2) = (u.length_squared(), v.length_squared());
            let scale = -1. / (u2 * v2).sqrt();
            let x = scale * u.dot(v);
            let [c0, c1, c2, c3] = t.coeff;
            energy += c0 + x * (c1 + x * (c2 + x * c3));
            let d = c1 + x * (2. * c2 + 3. * x * c3);
            let gu = (v * scale - u * (x / u2)) * d;
            let gv = (u * scale - v * (x / v2)) * d;
            grad[i] += gu;
            grad[j] -= gu * s + gv * r;
            grad[k] += gv;
        }
        let mut add = |i: usize, j: usize, v: DVec3, g: DVec3| {
            forces[i] += g;
            forces[j] -= g;
            virial += DMat3::from_cols(g * v.x, g * v.y, g * v.z);
        };
        for (idx, bond) in self.bonds.iter().enumerate() {
            add(
                bond.i,
                bond.j,
                edges[2 * idx],
                grad[2 * idx] - grad[2 * idx + 1],
            );
        }

        if self.reference.is_empty()
            || pos
                .iter()
                .zip(&self.reference)
                .any(|(p, q)| p.distance_squared(*q) >= SKIN * SKIN * 0.25)
        {
            self.pairs.clear();
            // Only paths of up to three bonds need an exclusion lookup.
            let reach2 = (3. * longest).powi(2);
            self.cell.pairs(pos, CUTOFF + SKIN, |i, j, image, r2| {
                let half = if r2 > reach2 {
                    0
                } else {
                    match self.excluded.get(&(i, j, image)) {
                        Some(0) => return,
                        Some(_) => 1,
                        None => 0,
                    }
                };
                let params = 2 * (self.site[i] * self.site_count + self.site[j]) + half;
                self.pairs.push(Pair {
                    i,
                    j,
                    shift: self.cell.matrix * image.as_dvec3(),
                    params,
                });
            });
            self.reference.clone_from(pos);
        }
        for pair in &self.pairs {
            let v = pos[pair.j] - pos[pair.i] + pair.shift;
            let r2 = v.length_squared();
            if r2 >= CUTOFF * CUTOFF {
                continue;
            }
            let r = r2.sqrt();
            let inv = 1. / r;
            let param = &self.interactions[pair.params];
            let (value, rd) = param.raw(inv);
            energy += value - param.energy_cut - (r - CUTOFF) * param.derivative_cut;
            add(
                pair.i,
                pair.j,
                v,
                v * ((rd * inv - param.derivative_cut) * inv),
            );
        }
        if !energy.is_finite() || !virial.is_finite() || !forces.iter().all(|f| f.is_finite()) {
            return Err(Failure::Other(
                "Singular geometry in Polymer FF. Check the input and time step.".into(),
            ));
        }
        let scale = GPA_PER_EV_PER_ANG3 / (KJ_MOL_PER_EV * self.cell.matrix.determinant().abs());
        Ok(Point {
            energy_ev: energy / KJ_MOL_PER_EV,
            forces_ev_per_ang: forces
                .into_iter()
                .map(|f| (f / KJ_MOL_PER_EV).to_array())
                .collect(),
            stress_gpa: Some((virial * scale).to_cols_array_2d()),
        })
    }
}
